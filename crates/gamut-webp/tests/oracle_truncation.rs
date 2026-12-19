//! Differential oracle (libwebp) for cut-short lossy files through `WebpDecoder` (issue #1264):
//! gamut accepts a truncated `VP8 ` frame exactly where libwebp does, with and without the RIFF
//! pad byte that follows an odd-sized chunk. The YUV planes of what both accept are compared at the
//! frame level by `vp8::frame::oracle_tests`; this file holds the container's half, which decides
//! whether the pad byte is there.

use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};
use gamut_riff::{RiffReader, WebpChunkId, write_simple_lossy};
use gamut_webp::{WebpDecoder, WebpEncoder};
use libwebp_oracle::fixtures::photo_like_rgba;
use libwebp_oracle::try_libwebp_decode_yuv;

/// Whether gamut and libwebp, in that order, accept the WebP file `webp`.
fn verdicts(webp: &[u8]) -> (bool, bool) {
    let ours: gamut_core::Result<ImageBuf<Rgb8>> = WebpDecoder::new().decode_image(webp);
    (ours.is_ok(), try_libwebp_decode_yuv(webp).is_some())
}

/// `WebpDecoder` accepts a cut-short lossy file exactly when libwebp does, whether or not the file
/// carries the pad byte after an odd-sized `VP8 ` chunk. libwebp decodes the frame from the rest
/// of the input, so its last partition may read that zero byte when it is there and not when a
/// final chunk omits it (which RIFF readers accept). Every prefix of each payload is tried three
/// ways: padded as written, unpadded, and unpadded with a trailing `0xff` byte past the region the
/// RIFF size declares, which gamut does not read as the pad (libwebp reads it as data). The flat
/// fixtures code every macroblock as skipped, so a cut that leaves their token partition empty is
/// decided by the pad byte alone.
#[test]
fn a_cut_short_lossy_file_is_refused_where_libwebp_refuses_it() {
    let flat = |w: u32, h: u32, grey: u8| vec![grey; (w * h * 3) as usize];
    let photo: Vec<u8> = photo_like_rgba(33, 40, 7)
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let fixtures = [
        (33, 40, photo),
        (16, 16, flat(16, 16, 128)),
        (24, 24, flat(24, 24, 60)),
        (40, 8, flat(40, 8, 200)),
    ];
    let mut pad_decides = 0;
    for (w, h, rgb) in fixtures {
        let mut file = Vec::new();
        WebpEncoder::lossy(60)
            .encode_image(
                ImageRef::<Rgb8>::new(&rgb, Dimensions::new(w, h).unwrap()).unwrap(),
                &mut file,
            )
            .unwrap();
        let payload = RiffReader::new(&file)
            .unwrap()
            .filter_map(Result::ok)
            .find(|c| matches!(WebpChunkId::from(c.fourcc), WebpChunkId::Vp8))
            .unwrap()
            .payload
            .to_vec();
        for len in 0..=payload.len() {
            let padded = write_simple_lossy(&payload[..len]).unwrap();
            pad_decides += usize::from(assert_cut_verdicts(&padded, len));
        }
    }
    assert!(pad_decides > 0, "no cut turns on the pad byte");
}

/// Checks one cut of [`a_cut_short_lossy_file_is_refused_where_libwebp_refuses_it`], `padded` as
/// `write_simple_lossy` writes it, in its three forms; returns whether the pad byte decided
/// gamut's verdict.
fn assert_cut_verdicts(padded: &[u8], len: usize) -> bool {
    let (ours, libwebp) = verdicts(padded);
    assert_eq!(ours, libwebp, "padded cut to {len}: gamut accepts {ours}");
    if len.is_multiple_of(2) {
        return false;
    }
    // Drop the pad byte and shrink the RIFF size (bytes 4..8) to match.
    let mut unpadded = padded[..padded.len() - 1].to_vec();
    let riff_size = u32::try_from(unpadded.len() - 8).unwrap();
    unpadded[4..8].copy_from_slice(&riff_size.to_le_bytes());
    let (unpadded_ours, unpadded_libwebp) = verdicts(&unpadded);
    assert_eq!(
        unpadded_ours, unpadded_libwebp,
        "unpadded cut to {len}: gamut accepts {unpadded_ours}"
    );
    // A byte past the RIFF region is not the pad, so gamut's verdict ignores it. libwebp reads it
    // as frame data, so its verdict may move: the divergence `STATUS.md` records.
    unpadded.push(0xff);
    assert_eq!(
        verdicts(&unpadded).0,
        unpadded_ours,
        "unpadded cut to {len} with a trailing byte"
    );
    ours != unpadded_ours
}
