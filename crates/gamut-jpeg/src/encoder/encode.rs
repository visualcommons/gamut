//! The encode pipeline: the backend hand-off, the prologue and baseline-frame writers, the XYB
//! colour mode, and the [`EncodeImage`] impls that colour-convert, subsample and route each image
//! to the baseline ([`super::entropy`]) or progressive ([`crate::progressive`]) coder.

#[cfg(doc)]
use gamut_color::ChromaSubsampling;
use gamut_color::transfer::srgb_eotf;
use gamut_color::{ColorRange, bt601_rgb_to_ycbcr, xyb};
use gamut_core::{EncodeImage, Error, Gray8, ImageRef, PixelFormat, Result, Rgb8};

use super::block::{Plane, downsample};
use super::builder::{Frame, FrameQuant};
use super::entropy::{
    BaselineCoder, Component, Histograms, emit_huffman_tables, encode_scan, optimized_tables,
    standard_tables,
};
use super::{
    JpegColorMode, JpegEncoder, Process, ProgressiveScript, RdOptimization, XYB_ICC_PROFILE,
    jpegli, luma_factors,
};
use crate::backend::{self, JpegEncodeRequest, RasterRef};
#[cfg(doc)]
use crate::quant::QuantTables;
use crate::{DensityUnit, appmeta, marker, progressive, quant};

impl JpegEncoder {
    /// Offers the raster to the encode registry; on acceptance the returned stream has this
    /// encoder's metadata patched into it and is appended to `out`, and the written length is
    /// returned. `None` means no backend accepted and the caller runs the built-in encoder.
    ///
    /// `width`/`height` have already passed [`Self::check_dimensions`] and the metadata
    /// [`Self::check_metadata`], so a backend never sees a job the built-in path would reject.
    fn encode_via_backend(
        &self,
        width: u16,
        height: u16,
        format: PixelFormat,
        samples: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<Option<usize>> {
        // Caller-supplied quantization tables, a jpegli configuration, RD optimization, the XYB colour
        // mode, and a non-default progressive scan script cannot ride a `JpegEncodeRequest`, so
        // any of them pins the encode to the built-in path rather than let a backend silently
        // encode with a different configuration (the same host-side veto gamut-jxl applies to its
        // container features).
        if self.quant_tables.is_some()
            || self.jpegli.is_some()
            || self.rd != RdOptimization::None
            || self.color_mode != JpegColorMode::Ycbcr
            || matches!(self.process, Process::Progressive(script) if script != ProgressiveScript::Libjpeg)
        {
            return Ok(None);
        }
        if self.backends.is_empty() {
            return Ok(None);
        }
        let (w, h) = (u32::from(width), u32::from(height));
        let req = JpegEncodeRequest::new(
            w,
            h,
            format,
            self.quality,
            self.subsampling,
            self.process,
            self.restart_interval,
        );
        let raster = RasterRef::new(w, h, format, samples)?;
        let Some(stream) = backend::encode_with_backends(&self.backends, &req, &raster)? else {
            return Ok(None);
        };
        let patched = appmeta::patch_stream(
            &stream,
            appmeta::AppMetadata {
                exif: self.exif.as_deref(),
                xmp: self.xmp.as_deref(),
                icc: self.icc.as_deref(),
            },
        )?;
        // Unless the caller chose a density, the backend's own stands: the encoder's default says only
        // that the pixels are square.
        let patched = match (self.density_unit, self.x_density, self.y_density) {
            (DensityUnit::AspectRatio, 1, 1) => patched,
            (unit, x, y) => appmeta::replace_jfif(&patched, unit, x, y)?,
        };
        // Validation ownership: the produced stream must declare a frame of exactly the image the
        // caller asked to encode, so a backend cannot quietly resize or drop it.
        let info = crate::JpegStreamInfo::parse(&patched)?;
        if (info.width(), info.height()) != (w, Some(h)) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: backend stream declares different dimensions than the encoded image",
            ));
        }
        out.extend_from_slice(&patched);
        Ok(Some(patched.len()))
    }

    /// Writes the leading markers common to every stream: SOI, JFIF APP0, the configured metadata
    /// APP segments, and the DQT segment.
    ///
    /// JFIF mandates its APP0 first while Exif 3.0 §4.7.2.1 wants its APP1 immediately after SOI,
    /// and neither spec references the other; APP0 then APP1 is the libjpeg-family convention that
    /// XMP Part 3 §1.1.3 records readers must accept. EXIF, XMP, then ICC — all before the first
    /// SOF, as XMP Part 3 requires.
    ///
    /// Returns whether the DQT segment carries a 16-bit table ([`quant::emit_dqt`]), which makes a
    /// sequential frame extended (SOF1) rather than baseline.
    fn write_prologue(&self, out: &mut Vec<u8>, quant_tables: &[(u8, &[u16; 64])]) -> bool {
        marker::write_marker(out, marker::code::SOI);
        marker::write_app0_jfif(out, self.density_unit, self.x_density, self.y_density);
        if let Some(exif) = &self.exif {
            appmeta::write_app1_exif(out, exif);
        }
        if let Some(xmp) = &self.xmp {
            appmeta::write_app1_xmp(out, xmp);
        }
        if let Some(icc) = &self.icc {
            appmeta::write_app2_icc(out, icc);
        }
        quant::emit_dqt(out, quant_tables)
    }

    /// Writes the whole sequential frame: the frame header, one DHT segment, an optional DRI, the
    /// scan header, and the entropy-coded scan. The caller has already written the SOI/APP0/DQT
    /// prologue and appends EOI afterward. The frame is baseline (SOF0) unless `extended` — the
    /// prologue's DQT carried a 16-bit table, which baseline forbids (T.81 Table B.4) — makes it
    /// extended sequential (SOF1); nothing else about the frame differs.
    ///
    /// With [`Process::Optimized`] the scan is walked **twice**: a gather pass
    /// counts the symbols each entropy destination will code, those counts drive the Annex K.2
    /// optimal-table construction, and the emit pass writes the entropy data with the resulting
    /// tables. Marker order and segment count are identical either way — only the DHT contents and
    /// the entropy bytes differ.
    fn write_baseline_frame(
        &self,
        out: &mut Vec<u8>,
        extended: bool,
        (width, height): (u16, u16),
        sof: &[(u8, u8, u8, u8)],
        sos: &[(u8, u8, u8)],
        components: &[Component],
    ) {
        let (w, h) = (u32::from(width), u32::from(height));
        let code = if extended {
            marker::code::SOF1
        } else {
            marker::code::SOF0
        };
        marker::write_sof(out, code, width, height, sof);

        let tables = if self.process == Process::Optimized {
            let mut freq = Histograms::default();
            let mut coder = BaselineCoder::gather(&mut freq);
            encode_scan(components, w, h, self.restart_interval, &mut coder);
            coder.finish();
            optimized_tables(out, &freq)
        } else {
            let color = components.len() > 1;
            emit_huffman_tables(out, color);
            standard_tables(color)
        };

        if self.restart_interval != 0 {
            marker::write_dri(out, self.restart_interval);
        }
        marker::write_sos(out, sos);

        let mut coder = BaselineCoder::emit(out, &tables);
        encode_scan(components, w, h, self.restart_interval, &mut coder);
        coder.finish();
    }

    /// Encodes `rgb` as an XYB stream ([`JpegColorMode::Xyb`]): sRGB → linear (EOTF LUT) → XYB →
    /// scaled-XYB bytes into three planes (X, Y, B−Y), the B−Y plane box-subsampled by the
    /// configured [`ChromaSubsampling`] ratio, `(hx, vx)` from [`luma_factors`] (X and Y carry that
    /// ratio as their sampling factors,
    /// B stays 1×1 — jpegli's B-only layout), coded with component
    /// ids `R`,`G`,`B` under a no-APP0 / APP14 `transform = 0` prologue that embeds
    /// [`XYB_ICC_PROFILE`], quantized by `fq` ([`JpegEncoder::frame_quant`]). Under the quality
    /// mapping or caller tables X and Y quantize with the luminance table (destination 0), the
    /// stored B−Y with the chrominance table (destination 1) — Annex K tables are YCbCr-tuned, so
    /// that pairing is an honest placeholder (see STATUS.md) — and a caller X table
    /// ([`QuantTables::with_xyb_x`]) moves X alone to destination 2. A jpegli distance
    /// ([`JpegEncoder::with_jpegli`]) gives X, Y and B jpegli's XYB tables at destinations 0, 1
    /// and 2. The caller writes EOI.
    fn encode_xyb(
        &self,
        rgb: &[u8],
        width: u16,
        height: u16,
        (hx, vx): (u8, u8),
        fq: &FrameQuant,
        out: &mut Vec<u8>,
    ) {
        let (w, h) = (usize::from(width), usize::from(height));

        // 256-entry EOTF LUT: the only per-pixel float work left is the XYB transform itself.
        let mut eotf = [0f64; 256];
        for (i, v) in eotf.iter_mut().enumerate() {
            *v = srgb_eotf(i as f64 / 255.0);
        }

        let mut planes = [
            vec![0u8; w * h], // X
            vec![0u8; w * h], // Y
            vec![0u8; w * h], // stored B − Y
        ];
        for i in 0..w * h {
            let linear = [
                eotf[usize::from(rgb[i * 3])],
                eotf[usize::from(rgb[i * 3 + 1])],
                eotf[usize::from(rgb[i * 3 + 2])],
            ];
            let scaled = xyb::scale_xyb(xyb::linear_srgb_to_xyb(linear));
            for (plane, &s) in planes.iter_mut().zip(scaled.iter()) {
                // scale_xyb clamps to [0, 1], so the rounded value is already in 0..=255.
                plane[i] = (s * 255.0).round() as u8;
            }
        }
        let [x, y, b] = planes;
        let x_plane = Plane {
            data: x,
            width: w,
            height: h,
            coefficients: None,
        };
        let y_plane = Plane {
            data: y,
            width: w,
            height: h,
            coefficients: None,
        };
        // Only B is subsampled: X and Y take the ratio as their sampling factors (`hx`, `vx`), B
        // stays 1×1 — the same frame shape the YCbCr path gives luma and chroma.
        let b_plane = downsample(&b, w, h, usize::from(hx), usize::from(vx));

        let luma_rd = self.rd_ctx(false);
        let chroma_rd = self.rd_ctx(true);

        // Prologue: SOI, Adobe APP14 transform = 0 (no JFIF APP0 — T.871 defines the 3-component
        // JFIF stream as YCbCr), EXIF/XMP if configured, the XYB ICC profile, DQT.
        marker::write_marker(out, marker::code::SOI);
        marker::write_app14_adobe(out, 0);
        if let Some(exif) = &self.exif {
            appmeta::write_app1_exif(out, exif);
        }
        if let Some(xmp) = &self.xmp {
            appmeta::write_app1_xmp(out, xmp);
        }
        appmeta::write_app2_icc(out, XYB_ICC_PROFILE);
        let extended = quant::emit_dqt(out, &fq.dqt());

        // Component ids are the bytes 'R','G','B' (the jpegli convention for XYB streams),
        // belt-and-braces beside the APP14: either signal alone keeps a decoder from applying a
        // YCbCr inverse.
        let ids: [u8; 3] = *b"RGB";
        if let Process::Progressive(script) = self.process {
            let comps = [
                progressive::ProgComponent {
                    id: ids[0],
                    h: hx,
                    v: vx,
                    tq: fq.tq(0),
                    plane: &x_plane,
                    quant: fq.table(0),
                    rd: luma_rd.as_ref(),
                },
                progressive::ProgComponent {
                    id: ids[1],
                    h: hx,
                    v: vx,
                    tq: fq.tq(1),
                    plane: &y_plane,
                    quant: fq.table(1),
                    rd: luma_rd.as_ref(),
                },
                progressive::ProgComponent {
                    id: ids[2],
                    h: 1,
                    v: 1,
                    tq: fq.tq(2),
                    plane: &b_plane,
                    quant: fq.table(2),
                    rd: chroma_rd.as_ref(),
                },
            ];
            // XYB is not YCbCr, so mozjpeg's script choice takes its all-purpose branch.
            progressive::encode(
                out,
                width,
                height,
                &comps,
                self.restart_interval,
                script,
                false,
            );
        } else {
            let components = [
                Component {
                    h: hx,
                    v: vx,
                    plane: &x_plane,
                    quant: fq.table(0),
                    dest: 0,
                    rd: luma_rd.as_ref(),
                },
                Component {
                    h: hx,
                    v: vx,
                    plane: &y_plane,
                    quant: fq.table(1),
                    dest: 0,
                    rd: luma_rd.as_ref(),
                },
                Component {
                    h: 1,
                    v: 1,
                    plane: &b_plane,
                    quant: fq.table(2),
                    dest: 1,
                    rd: chroma_rd.as_ref(),
                },
            ];
            self.write_baseline_frame(
                out,
                extended,
                (width, height),
                &[
                    (ids[0], hx, vx, fq.tq(0)),
                    (ids[1], hx, vx, fq.tq(1)),
                    (ids[2], 1, 1, fq.tq(2)),
                ],
                &[(ids[0], 0, 0), (ids[1], 0, 0), (ids[2], 1, 1)],
                &components,
            );
        }
    }
}
impl EncodeImage<Gray8> for JpegEncoder {
    /// Encodes a grayscale image as a single-component (Y) baseline JPEG. Subsampling does not apply
    /// to a one-component image; a JFIF APP0 segment is still written.
    fn encode_image(&self, image: ImageRef<'_, Gray8>, out: &mut Vec<u8>) -> Result<usize> {
        if self.color_mode == JpegColorMode::Xyb {
            // A single-channel image has no XYB representation; silently encoding plain
            // grayscale under an "XYB" setting would misdescribe the output.
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "JPEG: XYB colour mode requires RGB input",
            ));
        }
        let (width, height) = Self::check_dimensions(image.dimensions())?;
        self.check_metadata()?;
        let fq = self.frame_quant(Frame::Gray)?;
        if let Some(written) =
            self.encode_via_backend(width, height, PixelFormat::Gray8, image.as_samples(), out)?
        {
            return Ok(written);
        }
        let start = out.len();

        let dims = (usize::from(width), usize::from(height));
        let plane = if self.jpegli_adaptive().is_some() {
            let spec = jpegli::ComponentSpec {
                sampling: (1, 1),
                tq: usize::from(fq.tq(0)),
                table: fq.table(0),
            };
            Plane::from_coefficients(jpegli::gray_coefficients(image.as_samples(), dims, spec))
        } else {
            Plane {
                data: image.as_samples().to_vec(),
                width: dims.0,
                height: dims.1,
                coefficients: None,
            }
        };
        let luma_rd = self.rd_ctx(false);

        let extended = self.write_prologue(out, &fq.dqt());
        if let Process::Progressive(script) = self.process {
            let comps = [progressive::ProgComponent {
                id: 1,
                h: 1,
                v: 1,
                tq: fq.tq(0),
                plane: &plane,
                quant: fq.table(0),
                rd: luma_rd.as_ref(),
            }];
            progressive::encode(
                out,
                width,
                height,
                &comps,
                self.restart_interval,
                script,
                false,
            );
        } else {
            let comp = Component {
                h: 1,
                v: 1,
                plane: &plane,
                quant: fq.table(0),
                dest: 0,
                rd: luma_rd.as_ref(),
            };
            self.write_baseline_frame(
                out,
                extended,
                (width, height),
                &[(1, 1, 1, fq.tq(0))],
                &[(1, 0, 0)],
                &[comp],
            );
        }

        marker::write_marker(out, marker::code::EOI);
        Ok(out.len() - start)
    }
}

impl EncodeImage<Rgb8> for JpegEncoder {
    /// Encodes an RGB image as a three-component YCbCr baseline JPEG: RGB is converted to full-range
    /// (JFIF) BT.601 YCbCr per T.871 §7, and the chroma planes are subsampled per the configured
    /// [`ChromaSubsampling`].
    fn encode_image(&self, image: ImageRef<'_, Rgb8>, out: &mut Vec<u8>) -> Result<usize> {
        let (width, height) = Self::check_dimensions(image.dimensions())?;
        self.check_metadata()?;
        // Checked before any backend runs, so a backend is never offered a layout the frame
        // cannot carry.
        let (yh, yv) = luma_factors(self.subsampling)?;
        let fq = self.frame_quant(if self.color_mode == JpegColorMode::Xyb {
            Frame::Xyb
        } else {
            Frame::Ycbcr { luma: (yh, yv) }
        })?;
        if let Some(written) =
            self.encode_via_backend(width, height, PixelFormat::Rgb8, image.as_samples(), out)?
        {
            return Ok(written);
        }
        let start = out.len();
        let (w, h) = (usize::from(width), usize::from(height));

        if self.color_mode == JpegColorMode::Xyb {
            self.encode_xyb(image.as_samples(), width, height, (yh, yv), &fq, out);
            marker::write_marker(out, marker::code::EOI);
            return Ok(out.len() - start);
        }

        let rgb = image.as_samples();
        let [luma_plane, cb_plane, cr_plane] = if let Some(config) = self.jpegli_adaptive() {
            let spec = |c: usize, sampling| jpegli::ComponentSpec {
                sampling,
                tq: usize::from(fq.tq(c)),
                table: fq.table(c),
            };
            let specs = [
                spec(0, (usize::from(yh), usize::from(yv))),
                spec(1, (1, 1)),
                spec(2, (1, 1)),
            ];
            jpegli::ycbcr_coefficients(rgb, (w, h), specs, fq.tables(), config.input_transfer())
                .map(Plane::from_coefficients)
        } else {
            // RGB → full-resolution Y/Cb/Cr planes (T.871 §7 full-range BT.601, fixed-point).
            let mut y = vec![0u8; w * h];
            let mut cb = vec![0u8; w * h];
            let mut cr = vec![0u8; w * h];
            for i in 0..w * h {
                let (yy, u, v) = bt601_rgb_to_ycbcr(
                    rgb[i * 3],
                    rgb[i * 3 + 1],
                    rgb[i * 3 + 2],
                    ColorRange::Full,
                );
                y[i] = yy;
                cb[i] = u;
                cr[i] = v;
            }
            let (sx, sy) = (usize::from(yh), usize::from(yv));
            let luma_plane = Plane {
                data: y,
                width: w,
                height: h,
                coefficients: None,
            };
            [
                luma_plane,
                downsample(&cb, w, h, sx, sy),
                downsample(&cr, w, h, sx, sy),
            ]
        };

        let luma_rd = self.rd_ctx(false);
        let chroma_rd = self.rd_ctx(true);

        let extended = self.write_prologue(out, &fq.dqt());
        if let Process::Progressive(script) = self.process {
            let comps = [
                progressive::ProgComponent {
                    id: 1,
                    h: yh,
                    v: yv,
                    tq: fq.tq(0),
                    plane: &luma_plane,
                    quant: fq.table(0),
                    rd: luma_rd.as_ref(),
                },
                progressive::ProgComponent {
                    id: 2,
                    h: 1,
                    v: 1,
                    tq: fq.tq(1),
                    plane: &cb_plane,
                    quant: fq.table(1),
                    rd: chroma_rd.as_ref(),
                },
                progressive::ProgComponent {
                    id: 3,
                    h: 1,
                    v: 1,
                    tq: fq.tq(2),
                    plane: &cr_plane,
                    quant: fq.table(2),
                    rd: chroma_rd.as_ref(),
                },
            ];
            progressive::encode(
                out,
                width,
                height,
                &comps,
                self.restart_interval,
                script,
                true,
            );
        } else {
            let components = [
                Component {
                    h: yh,
                    v: yv,
                    plane: &luma_plane,
                    quant: fq.table(0),
                    dest: 0,
                    rd: luma_rd.as_ref(),
                },
                Component {
                    h: 1,
                    v: 1,
                    plane: &cb_plane,
                    quant: fq.table(1),
                    dest: 1,
                    rd: chroma_rd.as_ref(),
                },
                Component {
                    h: 1,
                    v: 1,
                    plane: &cr_plane,
                    quant: fq.table(2),
                    dest: 1,
                    rd: chroma_rd.as_ref(),
                },
            ];
            self.write_baseline_frame(
                out,
                extended,
                (width, height),
                &[
                    (1, yh, yv, fq.tq(0)),
                    (2, 1, 1, fq.tq(1)),
                    (3, 1, 1, fq.tq(2)),
                ],
                &[(1, 0, 0), (2, 1, 1), (3, 1, 1)],
                &components,
            );
        }

        marker::write_marker(out, marker::code::EOI);
        Ok(out.len() - start)
    }
}
