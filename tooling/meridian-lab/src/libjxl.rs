//! libjxl through its C API: the reference encoder, and the one decoder of every arm's streams.
//!
//! No parallel runner is ever set, so each call does all its work on the calling thread.

use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::ptr;

use gamut_color::Chromaticities;
use gamut_jxl_sys::{decode as dec, encode as enc, types as ty};

use crate::picture::Samples;
use crate::space::{ADOBE_GAMMA, Space};

unsafe extern "C" {
    /// `jxl/decode.h`. Of `color_encoding` and `icc_data` exactly one is non-null.
    fn JxlDecoderSetOutputColorProfile(
        dec: *mut dec::JxlDecoder,
        color_encoding: *const ty::JxlColorEncoding,
        icc_data: *const u8,
        icc_size: usize,
    ) -> dec::JxlDecoderStatus;
}

struct Encoder(*mut enc::JxlEncoder);

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: created by `JxlEncoderCreate`, destroyed once.
        unsafe { enc::JxlEncoderDestroy(self.0) };
    }
}

struct Decoder(*mut dec::JxlDecoder);

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: created by `JxlDecoderCreate`, destroyed once.
        unsafe { dec::JxlDecoderDestroy(self.0) };
    }
}

fn done(status: enc::JxlEncoderStatus, call: &str) {
    assert_eq!(status, enc::JxlEncoderStatus::SUCCESS, "libjxl: {call}");
}

fn color_encoding(space: Space) -> ty::JxlColorEncoding {
    let mut color = MaybeUninit::<ty::JxlColorEncoding>::zeroed();
    // SAFETY: the call writes every field it knows, over a zeroed struct of plain numbers.
    let mut color = unsafe {
        enc::JxlColorEncodingSetToSRGB(color.as_mut_ptr(), ty::JxlBool::FALSE);
        color.assume_init()
    };
    match space {
        Space::Srgb => {}
        Space::DisplayP3 => color.primaries = ty::JxlPrimaries::P3,
        Space::AdobeRgb => {
            let Chromaticities { primaries, .. } = space.gamut().chromaticities();
            color.primaries = ty::JxlPrimaries::CUSTOM;
            color.primaries_red_xy = primaries[0];
            color.primaries_green_xy = primaries[1];
            color.primaries_blue_xy = primaries[2];
            color.transfer_function = ty::JxlTransferFunction::GAMMA;
            color.gamma = 1.0 / ADOBE_GAMMA;
        }
    }
    color
}

fn format(data_type: ty::JxlDataType) -> ty::JxlPixelFormat {
    ty::JxlPixelFormat {
        num_channels: 3,
        data_type,
        endianness: ty::JxlEndianness::NATIVE,
        align: 0,
    }
}

/// A bare lossy codestream of the image, at libjxl's defaults for `effort` and `distance`.
pub fn encode(
    samples: &Samples,
    (width, height): (usize, usize),
    space: Space,
    effort: i64,
    distance: f32,
) -> Vec<u8> {
    let (bits, data_type, data, size) = match samples {
        Samples::Eight(v) => (8, ty::JxlDataType::UINT8, v.as_ptr().cast(), v.len()),
        Samples::Sixteen(v) => (16, ty::JxlDataType::UINT16, v.as_ptr().cast(), v.len() * 2),
    };
    assert_eq!(size, width * height * 3 * (bits as usize / 8), "geometry");
    // SAFETY: the encoder is created here and outlives every call; each pointer is to a live local
    // or to `samples`, whose size was just checked against the format and dimensions.
    unsafe {
        let encoder = Encoder(enc::JxlEncoderCreate(ptr::null()));
        assert!(!encoder.0.is_null(), "libjxl: out of memory");
        let mut info = MaybeUninit::<ty::JxlBasicInfo>::zeroed();
        enc::JxlEncoderInitBasicInfo(info.as_mut_ptr());
        let mut info = info.assume_init();
        info.xsize = width as u32;
        info.ysize = height as u32;
        info.bits_per_sample = bits;
        info.uses_original_profile = ty::JxlBool::FALSE;
        done(enc::JxlEncoderSetBasicInfo(encoder.0, &info), "basic info");
        let color = color_encoding(space);
        done(enc::JxlEncoderSetColorEncoding(encoder.0, &color), "colour");
        let settings = enc::JxlEncoderFrameSettingsCreate(encoder.0, ptr::null());
        done(
            enc::JxlEncoderSetFrameDistance(settings, distance),
            "distance",
        );
        let option = enc::JxlEncoderFrameSettingId::EFFORT;
        done(
            enc::JxlEncoderFrameSettingsSetOption(settings, option, effort),
            "effort",
        );
        done(
            enc::JxlEncoderAddImageFrame(settings, &format(data_type), data, size),
            "frame",
        );
        enc::JxlEncoderCloseInput(encoder.0);
        let mut out = vec![0u8; 1 << 16];
        let mut written = 0;
        loop {
            let mut next = out.as_mut_ptr().add(written);
            let mut room = out.len() - written;
            let status = enc::JxlEncoderProcessOutput(encoder.0, &mut next, &mut room);
            written = out.len() - room;
            if status != enc::JxlEncoderStatus::NEED_MORE_OUTPUT {
                done(status, "encode");
                break;
            }
            out.resize(out.len() * 2, 0);
        }
        out.truncate(written);
        out
    }
}

/// Decodes a stream of any arm to 16 bits in `space`.
pub fn decode(stream: &[u8], (width, height): (usize, usize), space: Space) -> Vec<u16> {
    let mut samples = vec![0u16; width * height * 3];
    run(stream, |decoder, status| {
        // SAFETY: `decoder` is live, `info` and `color` are locals, and `samples` has the size
        // libjxl asks for and is not touched again until the decoder is gone.
        unsafe {
            if status == dec::JxlDecoderStatus::BASIC_INFO {
                let mut info = MaybeUninit::<ty::JxlBasicInfo>::zeroed();
                let got = dec::JxlDecoderGetBasicInfo(decoder, info.as_mut_ptr());
                assert_eq!(got, dec::JxlDecoderStatus::SUCCESS, "libjxl: basic info");
                let info = info.assume_init();
                assert_eq!((info.xsize as usize, info.ysize as usize), (width, height));
            } else if status == dec::JxlDecoderStatus::COLOR_ENCODING {
                let color = color_encoding(space);
                let set = JxlDecoderSetOutputColorProfile(decoder, &color, ptr::null(), 0);
                assert_eq!(
                    set,
                    dec::JxlDecoderStatus::SUCCESS,
                    "libjxl: output profile"
                );
            } else {
                assert_eq!(status, dec::JxlDecoderStatus::NEED_IMAGE_OUT_BUFFER);
                let set = dec::JxlDecoderSetImageOutBuffer(
                    decoder,
                    &format(ty::JxlDataType::UINT16),
                    samples.as_mut_ptr().cast::<c_void>(),
                    samples.len() * 2,
                );
                assert_eq!(set, dec::JxlDecoderStatus::SUCCESS, "libjxl: output buffer");
            }
        }
    });
    samples
}

/// Decodes `stream`, calling `on` whenever libjxl reports something or needs a buffer.
fn run(stream: &[u8], mut on: impl FnMut(*mut dec::JxlDecoder, dec::JxlDecoderStatus)) {
    // SAFETY: the decoder is created here and outlives every call, and `stream` outlives it.
    unsafe {
        let decoder = Decoder(dec::JxlDecoderCreate(ptr::null()));
        assert!(!decoder.0.is_null(), "libjxl: out of memory");
        let events = dec::JxlDecoderStatus::BASIC_INFO.0
            | dec::JxlDecoderStatus::COLOR_ENCODING.0
            | dec::JxlDecoderStatus::FULL_IMAGE.0;
        dec::JxlDecoderSubscribeEvents(decoder.0, events);
        dec::JxlDecoderSetInput(decoder.0, stream.as_ptr(), stream.len());
        dec::JxlDecoderCloseInput(decoder.0);
        loop {
            match dec::JxlDecoderProcessInput(decoder.0) {
                dec::JxlDecoderStatus::FULL_IMAGE => {}
                dec::JxlDecoderStatus::SUCCESS => return,
                dec::JxlDecoderStatus::ERROR | dec::JxlDecoderStatus::NEED_MORE_INPUT => {
                    panic!("libjxl cannot decode the stream")
                }
                status => on(decoder.0, status),
            }
        }
    }
}
