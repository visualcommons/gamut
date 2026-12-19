//! Sub-image decoding: every non-raw image IFD — preview, transparency or semantic mask, depth
//! map, enhanced image — as a [`SubImage`], plus IFD 0's depth-map description tags.

use gamut_core::{DecodeLimits, Dimensions};
use gamut_ifd::{ByteOrder, Value, extent_slices};

use super::TrackedIfd;
use super::image_data::{compression_code, decode_image_data};
use super::profile_tags::ascii_value;
use crate::subimage::{
    DepthInfo, MaskSubArea, SemanticMaskInfo, SubImage, SubImageData, SubImageKind,
};
use crate::tags;

/// Extracts the first `(numerator, denominator)` of an unsigned `RATIONAL` value.
fn rational_pair(value: Option<&Value>) -> Option<(u32, u32)> {
    value?.as_rationals()?.first().copied()
}

/// What every sub-image of one decode draws on: the caller's limits, spent as **one** pool across
/// all of them, and the bytes undecoded chunks may still copy out of the file.
///
/// Holding each sub-image to the limits separately bounded none of their sum. A sub-image IFD is a
/// few dozen bytes, and every one of them may name the same Deflate strip, so a file of `n` such
/// IFDs decoded `n` full-limit rasters (#1273). Undecoded chunks had the same shape at the input's
/// scale: distinct offsets may name overlapping bytes, so `n` chunks each naming the whole file
/// copied it `n` times. Both are now pools spent as the sub-images are read, in walk order.
pub(super) struct SubImagePool {
    /// What is left of the caller's limits: the pixel cap and the byte budget shrink by each
    /// sub-image decoded; the per-side caps stay as given.
    limits: DecodeLimits,
    /// The chunk bytes undecoded sub-images may still copy: the input's length, which chunks that
    /// do not overlap never exceed together.
    copy_bytes: usize,
}

impl SubImagePool {
    /// A pool of `limits` for the decoded sub-images and `input_len` bytes for the undecoded ones.
    pub(super) fn new(limits: DecodeLimits, input_len: usize) -> Self {
        Self {
            limits,
            copy_bytes: input_len,
        }
    }

    /// Spends a decoded `pixels`-pixel raster of `bytes` decoded bytes. `decode_image_data` held
    /// both to [`limits`](Self::limits) first, so neither subtraction can saturate.
    fn spend_decoded(&mut self, pixels: u64, bytes: usize) {
        self.limits = self
            .limits
            .with_max_pixels(self.limits.max_pixels().saturating_sub(pixels))
            .with_max_image_bytes(self.limits.max_image_bytes().saturating_sub(bytes));
    }
}

/// Decodes one non-raw image IFD into a [`SubImage`], or `None` when the IFD carries no image
/// data (or its geometry/chunks are too malformed to represent — `deconstruct` diagnoses those).
///
/// Sub-images are auxiliary, so pixel decoding is **best-effort**: a scheme or stream outside
/// decode scope (baseline-DCT JPEG previews, lossy JPEG, float JXL) falls back to carrying the
/// compressed chunks verbatim rather than failing the whole decode. So does a sub-image (or a
/// tile of one) past what is left of the caller's limits in `pool`: its verbatim chunks are bytes
/// the file already holds. A sub-image whose chunks would take the copies past the input's length
/// is `None`, as malformed chunks are, so its fields reach the verbatim channels instead.
pub(super) fn decode_sub_image(
    ifd: &TrackedIfd,
    data: &[u8],
    order: ByteOrder,
    pool: &mut SubImagePool,
) -> Option<SubImage> {
    if ifd.get(tags::STRIP_OFFSETS).is_none() && ifd.get(tags::TILE_OFFSETS).is_none() {
        return None;
    }
    let width = ifd.get_u32(tags::IMAGE_WIDTH)?;
    let height = ifd.get_u32(tags::IMAGE_LENGTH)?;
    let dimensions = Dimensions::new(width, height).ok()?;
    // `SHORT`s in TIFF 6.0, as is `Compression`: a wider value is not narrowed with `as`, which
    // misread 65537 as 1, but leaves the IFD to the verbatim channels.
    let spp = u16::try_from(ifd.get_u32(tags::SAMPLES_PER_PIXEL).unwrap_or(1)).ok()?;
    let bits = ifd
        .get_u32_vec(tags::BITS_PER_SAMPLE)
        .and_then(|v| v.first().copied())
        .unwrap_or(1);
    let bits = u16::try_from(bits).ok()?;
    let photometric = ifd
        .get_u32(tags::PHOTOMETRIC_INTERPRETATION)
        .and_then(|c| u16::try_from(c).ok())
        .unwrap_or(0);
    let kind = SubImageKind::from_code(ifd.get_u32(tags::NEW_SUBFILE_TYPE).unwrap_or(0));
    let compression = compression_code(ifd)?;

    let data_payload = match decode_image_data(
        ifd,
        data,
        order,
        pool.limits,
        width,
        height,
        usize::from(spp),
        bits,
    ) {
        Ok(samples) => {
            pool.spend_decoded(
                u64::from(width) * u64::from(height),
                samples.len().saturating_mul(2),
            );
            SubImageData::Decoded(samples)
        }
        Err(_) => SubImageData::Undecoded {
            compression,
            chunks: undecoded_chunks(ifd, data, &mut pool.copy_bytes)?,
        },
    };

    let semantic = semantic_mask_info(ifd, dimensions);
    Some(SubImage {
        kind,
        photometric,
        dimensions,
        bits_per_sample: bits,
        samples_per_pixel: spp,
        data: data_payload,
        semantic: if kind == SubImageKind::SemanticMask {
            Some(semantic.unwrap_or_default())
        } else {
            semantic
        },
        // Filled in by `decode` once every consumer has run.
        extra_tags: Vec::new(),
    })
}

/// The stored chunks of an image IFD, verbatim (strips or tiles, in offset order). Only the
/// offset/count tags are consumed; the rest of the layout and interpretation tags
/// (`RowsPerStrip`, `TileWidth`/`TileLength`, `SampleFormat`, interleave factors, …) stay in the
/// extras — the consumer of undecoded chunks needs them to interpret the data.
///
/// The copies are spent from `copy_bytes` ([`SubImagePool`]), and `None` once these chunks would
/// take them past it. What that stops carrying: undecoded chunks that, with those of earlier
/// sub-images, sum past the input's length. Only extents sharing bytes can: TIFF 6.0 (p. 19,
/// `StripOffsets`/`StripByteCounts`) gives each strip its own offset and length and is silent on
/// sharing, so a file that shares them is not refused, but such an IFD reaches the verbatim
/// channels instead, its offsets and counts included, from which the bytes can still be read.
fn undecoded_chunks(ifd: &TrackedIfd, data: &[u8], copy_bytes: &mut usize) -> Option<Vec<Vec<u8>>> {
    let (offset_tag, count_tag) = if ifd.get(tags::TILE_OFFSETS).is_some() {
        (tags::TILE_OFFSETS, tags::TILE_BYTE_COUNTS)
    } else {
        (tags::STRIP_OFFSETS, tags::STRIP_BYTE_COUNTS)
    };
    let offsets = ifd.get_u64_vec(offset_tag)?;
    let counts = ifd.get_u64_vec(count_tag)?;
    let chunks = extent_slices(&offsets, &counts, data, env!("CARGO_PKG_NAME")).ok()?;
    let total = chunks
        .iter()
        .try_fold(0usize, |sum, chunk| sum.checked_add(chunk.len()))?;
    *copy_bytes = copy_bytes.checked_sub(total)?;
    Some(chunks.into_iter().map(<[u8]>::to_vec).collect())
}

/// Reads the semantic-mask tags, when any is present. `MaskSubArea` is validated by pairing top
/// with the mask height and left with the mask width (as the SDK does — the spec's own
/// inequality text transposes the axes) and ignored when invalid, per spec.
fn semantic_mask_info(ifd: &TrackedIfd, mask_dims: Dimensions) -> Option<SemanticMaskInfo> {
    let name = ascii_value(ifd.get(tags::SEMANTIC_NAME));
    let instance_id = ascii_value(ifd.get(tags::SEMANTIC_INSTANCE_ID));
    let sub_area = ifd
        .get_u32_vec(tags::MASK_SUB_AREA)
        .filter(|v| v.len() == 4)
        .and_then(|v| {
            let area = MaskSubArea {
                top: v[0],
                left: v[1],
                full_width: v[2],
                full_height: v[3],
            };
            let fits = u64::from(area.top) + u64::from(mask_dims.height())
                <= u64::from(area.full_height)
                && u64::from(area.left) + u64::from(mask_dims.width())
                    <= u64::from(area.full_width);
            if !fits {
                // Ignored per spec, but not dropped: the rejected value surfaces in the extras.
                ifd.untouch(tags::MASK_SUB_AREA);
            }
            fits.then_some(area)
        });
    if name.is_none() && instance_id.is_none() && sub_area.is_none() {
        return None;
    }
    Some(SemanticMaskInfo {
        name,
        instance_id,
        sub_area,
    })
}

/// Reads IFD 0's depth-map description tags, when any is present.
pub(super) fn decode_depth_info(ifd0: &TrackedIfd) -> Option<DepthInfo> {
    let short = |tag: u16| ifd0.get_u32(tag).and_then(|v| u16::try_from(v).ok());
    let rational = |tag: u16| rational_pair(ifd0.get(tag));
    let info = DepthInfo {
        format: short(tags::DEPTH_FORMAT),
        near: rational(tags::DEPTH_NEAR),
        far: rational(tags::DEPTH_FAR),
        units: short(tags::DEPTH_UNITS),
        measure_type: short(tags::DEPTH_MEASURE_TYPE),
    };
    (info != DepthInfo::default()).then_some(info)
}

#[cfg(test)]
mod tests {
    use gamut_ifd::Ifd;

    use super::*;

    /// `MaskSubArea` validity pairs top with the mask *height* and left with the mask *width*
    /// (the SDK's reading; the spec's inequality text transposes the axes), each axis rejecting
    /// on its own. Boundary values distinguish the additions from any other arithmetic.
    #[test]
    fn mask_sub_area_validation_pairs_axes_exactly() {
        let dims = Dimensions::new(2, 2).unwrap(); // a 2x2 stored mask
        let area_of = |vals: Vec<u32>| {
            let mut ifd = Ifd::new();
            ifd.set(tags::SEMANTIC_NAME, Value::Ascii("m".into()));
            ifd.set(tags::MASK_SUB_AREA, Value::Long(vals));
            semantic_mask_info(&TrackedIfd::new(&ifd), dims).and_then(|s| s.sub_area)
        };
        // top + height against H_full, exactly at the boundary (3 + 2 == 5).
        assert!(area_of(vec![3, 0, 4, 5]).is_some());
        assert!(area_of(vec![4, 0, 4, 5]).is_none());
        // left + width against W_full, exactly at the boundary (3 + 2 == 5).
        assert!(area_of(vec![0, 3, 5, 4]).is_some());
        assert!(area_of(vec![0, 4, 5, 4]).is_none());
        // One failing axis alone invalidates (top overflows, left fits).
        assert!(area_of(vec![3, 0, 4, 4]).is_none());
        // A tall, narrow full mask fits a 2x2 crop — the transposed pairing would reject it.
        assert!(area_of(vec![0, 0, 2, 6]).is_some());
    }

    /// A sub-image past the caller's limits does not fail: it is carried as its stored chunks,
    /// the same fallback as a scheme outside decode scope, and decodes once the limits admit it.
    #[test]
    fn a_sub_image_past_the_limits_is_carried_undecoded() {
        let mut ifd = Ifd::new();
        ifd.set(tags::IMAGE_WIDTH, Value::Short(vec![2]));
        ifd.set(tags::IMAGE_LENGTH, Value::Short(vec![1]));
        ifd.set(tags::BITS_PER_SAMPLE, Value::Short(vec![8]));
        ifd.set(tags::STRIP_OFFSETS, Value::Long(vec![0]));
        ifd.set(tags::STRIP_BYTE_COUNTS, Value::Long(vec![2]));
        let data = |limits: DecodeLimits| {
            decode_sub_image(
                &TrackedIfd::new(&ifd),
                &[7, 9],
                ByteOrder::LittleEndian,
                &mut SubImagePool::new(limits, 2),
            )
            .expect("an image IFD")
            .data
        };
        assert_eq!(
            data(DecodeLimits::new().with_max_width(2)),
            SubImageData::Decoded(vec![7, 9])
        );
        assert_eq!(
            data(DecodeLimits::new().with_max_width(1)),
            SubImageData::Undecoded {
                compression: 1,
                chunks: vec![vec![7, 9]],
            }
        );
    }

    /// A 2 × 1 8-bit strip sub-image over the two bytes [`POOL_DATA`] holds.
    fn two_pixel_sub_image() -> Ifd {
        let mut ifd = Ifd::new();
        ifd.set(tags::IMAGE_WIDTH, Value::Short(vec![2]));
        ifd.set(tags::IMAGE_LENGTH, Value::Short(vec![1]));
        ifd.set(tags::BITS_PER_SAMPLE, Value::Short(vec![8]));
        ifd.set(tags::STRIP_OFFSETS, Value::Long(vec![0]));
        ifd.set(tags::STRIP_BYTE_COUNTS, Value::Long(vec![2]));
        ifd
    }

    /// The file [`two_pixel_sub_image`] reads.
    const POOL_DATA: [u8; 2] = [7, 9];

    /// Decodes [`two_pixel_sub_image`] twice from one `pool`, as two IFDs naming the same strip.
    fn decode_twice(pool: &mut SubImagePool) -> [Option<SubImageData>; 2] {
        let ifd = two_pixel_sub_image();
        [(), ()].map(|()| {
            decode_sub_image(
                &TrackedIfd::new(&ifd),
                &POOL_DATA,
                ByteOrder::LittleEndian,
                pool,
            )
            .map(|sub| sub.data)
        })
    }

    /// The sub-images of one decode share the pixel cap: limits that admit one two-pixel raster
    /// admit it once, and the second IFD naming the same strip is carried as its chunks.
    #[test]
    fn sub_images_share_the_pixel_cap() {
        let mut pool = SubImagePool::new(DecodeLimits::new().with_max_pixels(3), 4);
        assert_eq!(
            decode_twice(&mut pool),
            [
                Some(SubImageData::Decoded(vec![7, 9])),
                Some(SubImageData::Undecoded {
                    compression: 1,
                    chunks: vec![vec![7, 9]],
                }),
            ]
        );
    }

    /// The byte-budget twin: four bytes of `u16` samples admit the two-pixel raster once.
    #[test]
    fn sub_images_share_the_byte_budget() {
        let mut pool = SubImagePool::new(DecodeLimits::new().with_max_image_bytes(7), 4);
        let [first, second] = decode_twice(&mut pool);
        assert_eq!(first, Some(SubImageData::Decoded(vec![7, 9])));
        assert!(matches!(second, Some(SubImageData::Undecoded { .. })));
    }

    /// Undecoded chunks copy at most the input's length between them: two IFDs carrying the same
    /// two-byte strip over a two-byte file copy it once, and the second reaches no `SubImage`.
    #[test]
    fn undecoded_chunks_copy_at_most_the_input_length() {
        let refuse = DecodeLimits::new().with_max_width(1);
        let mut pool = SubImagePool::new(refuse, POOL_DATA.len());
        let [first, second] = decode_twice(&mut pool);
        assert!(matches!(first, Some(SubImageData::Undecoded { .. })));
        assert_eq!(second, None);
        // With room for both, both are carried.
        let mut pool = SubImagePool::new(refuse, 2 * POOL_DATA.len());
        assert!(decode_twice(&mut pool).iter().all(Option::is_some));
    }

    #[test]
    fn decode_depth_info_reads_when_present() {
        let mut ifd = Ifd::new();
        assert_eq!(decode_depth_info(&TrackedIfd::new(&ifd)), None);
        ifd.set(tags::DEPTH_FORMAT, Value::Short(vec![2]));
        ifd.set(tags::DEPTH_NEAR, Value::Rational(vec![(1, 10)]));
        ifd.set(tags::DEPTH_UNITS, Value::Short(vec![1]));
        let info = decode_depth_info(&TrackedIfd::new(&ifd)).expect("depth info");
        assert_eq!(info.format, Some(2));
        assert_eq!(info.near, Some((1, 10)));
        assert_eq!(info.far, None);
        assert_eq!(info.units, Some(1));
        assert_eq!(info.measure_type, None);
    }
}
