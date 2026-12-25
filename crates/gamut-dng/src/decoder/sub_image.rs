//! Sub-image decoding: every non-raw image IFD — preview, transparency or semantic mask, depth
//! map, enhanced image — as a [`SubImage`], plus IFD 0's depth-map description tags.

use std::ops::Range;
use std::sync::Arc;

use gamut_core::{DecodeLimits, Dimensions};
use gamut_ifd::{ByteOrder, Value, extent_slices};

use super::TrackedIfd;
use super::image_data::{DecodedSamples, compression_code, decode_image_data};
use super::profile_tags::ascii_value;
use crate::subimage::{
    DepthInfo, MaskSubArea, SemanticMaskInfo, SubImage, SubImageChunks, SubImageData, SubImageKind,
};
use crate::tags;
use crate::values::PhotometricInterpretation;

/// Extracts the first `(numerator, denominator)` of an unsigned `RATIONAL` value.
fn rational_pair(value: Option<&Value>) -> Option<(u32, u32)> {
    value?.as_rationals()?.first().copied()
}

/// What every sub-image of one decode draws on: the caller's limits, spent as **one** pool across
/// all of them.
///
/// Holding each sub-image to the limits separately bounded none of their sum. A sub-image IFD is a
/// few dozen bytes, and every one of them may name the same Deflate strip, so a file of `n` such
/// IFDs decoded `n` full-limit rasters (#1273). The pool is spent as the sub-images are read, in
/// walk order. (Undecoded chunks had the same shape at the input's scale, `n` chunks each naming
/// the whole file copying it `n` times; [`share_undecoded`] removes that one structurally.)
pub(super) struct SubImagePool {
    /// What is left of the caller's limits: the pixel cap and the byte budget shrink by each
    /// sub-image decoded; the per-side caps stay as given.
    limits: DecodeLimits,
}

impl SubImagePool {
    /// A pool of `limits` for the decoded sub-images.
    pub(super) fn new(limits: DecodeLimits) -> Self {
        Self { limits }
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

/// A sub-image as [`decode_sub_image`] reads it, before [`share_undecoded`] gives its undecoded
/// chunks their buffer.
///
/// The chunks' ranges of the input are held here, beside the sub-image, rather than in its
/// [`SubImageChunks`]: those are ranges of the chunks' own buffer, and every value of that type
/// keeps each one inside it. Until it is shared, an undecoded sub-image carries no chunks.
pub(super) struct ReadSubImage {
    /// The sub-image; an undecoded one's chunks are empty.
    sub: SubImage,
    /// Its chunks' ranges of the input, in offset-array order; empty when it decoded.
    input_ranges: Vec<Range<usize>>,
}

/// Decodes one non-raw image IFD into a [`ReadSubImage`], or `None` when the IFD carries no image
/// data (or its geometry/chunks are too malformed to represent — `deconstruct` diagnoses those).
///
/// Sub-images are auxiliary, so pixel decoding is **best-effort**: a scheme or stream outside
/// decode scope (a planar preview, a damaged JPEG, float JXL) falls back to carrying the
/// compressed chunks verbatim rather than failing the whole decode. So does a sub-image (or a
/// tile of one) past what is left of the caller's limits in `pool`: its verbatim chunks are bytes
/// the file already holds. Undecoded chunks come back as ranges of the input; [`share_undecoded`]
/// gives them their buffer once every sub-image is read.
///
/// An IFD that is `None` reads as if this had not run: every tag it consumed is consumed again
/// only by whatever channel the IFD reaches instead, so its `ImageWidth`, offsets, counts and the
/// rest surface there verbatim rather than being dropped.
pub(super) fn decode_sub_image(
    ifd: &TrackedIfd,
    data: &[u8],
    order: ByteOrder,
    pool: &mut SubImagePool,
) -> Option<ReadSubImage> {
    let mark = ifd.consumed();
    let sub = read_sub_image(ifd, data, order, pool);
    if sub.is_none() {
        ifd.unconsume_since(mark);
    }
    sub
}

/// [`decode_sub_image`] before it restores the consumed tags of an IFD it leaves.
fn read_sub_image(
    ifd: &TrackedIfd,
    data: &[u8],
    order: ByteOrder,
    pool: &mut SubImagePool,
) -> Option<ReadSubImage> {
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
    let mut photometric = ifd
        .get_u32(tags::PHOTOMETRIC_INTERPRETATION)
        .and_then(|c| u16::try_from(c).ok())
        .unwrap_or(0);
    let kind = SubImageKind::from_code(ifd.get_u32(tags::NEW_SUBFILE_TYPE).unwrap_or(0));
    let compression = compression_code(ifd)?;

    let mut input_ranges = Vec::new();
    let mark = ifd.consumed();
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
        Ok(DecodedSamples {
            samples,
            rgb_from_ycbcr,
        }) => {
            if rgb_from_ycbcr {
                photometric = u16::from(PhotometricInterpretation::Rgb);
            }
            pool.spend_decoded(
                u64::from(width) * u64::from(height),
                samples.len().saturating_mul(2),
            );
            SubImageData::Decoded(samples)
        }
        Err(_) => {
            // The chunks go out as stored, so every layout tag the attempt read goes with them.
            ifd.unconsume_since(mark);
            input_ranges = undecoded_ranges(ifd, data)?;
            SubImageData::Undecoded {
                compression,
                chunks: SubImageChunks::from(Vec::new()),
            }
        }
    };

    let semantic = semantic_mask_info(ifd, dimensions);
    let sub = SubImage {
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
    };
    Some(ReadSubImage { sub, input_ranges })
}

/// The stored chunks of an image IFD, verbatim (strips or tiles, in offset order). Only the
/// offset/count tags are consumed; the rest of the layout and interpretation tags
/// (`RowsPerStrip`, `TileWidth`/`TileLength`, `SampleFormat`, interleave factors, …) stay in the
/// extras — the consumer of undecoded chunks needs them to interpret the data.
///
/// Nothing is copied here: the chunks come back as their ranges of `data`, and
/// [`share_undecoded`] copies the bytes they name once for every sub-image of the decode.
fn undecoded_ranges(ifd: &TrackedIfd, data: &[u8]) -> Option<Vec<Range<usize>>> {
    let (offset_tag, count_tag) = if ifd.get(tags::TILE_OFFSETS).is_some() {
        (tags::TILE_OFFSETS, tags::TILE_BYTE_COUNTS)
    } else {
        (tags::STRIP_OFFSETS, tags::STRIP_BYTE_COUNTS)
    };
    let offsets = ifd.get_u64_vec(offset_tag)?;
    let counts = ifd.get_u64_vec(count_tag)?;
    let chunks = extent_slices(&offsets, &counts, data, env!("CARGO_PKG_NAME")).ok()?;
    // Each chunk is a subslice of `data`, so its address less `data`'s is its offset: the range
    // `extent_slices` has just checked, without converting the `u64`s a second time.
    let ranges = chunks
        .iter()
        .map(|chunk| {
            let start = chunk.as_ptr().addr() - data.as_ptr().addr();
            start..start + chunk.len()
        })
        .collect();
    Some(ranges)
}

/// Gives every undecoded sub-image's chunks, still ranges of `data` ([`undecoded_ranges`]), one
/// shared buffer: the bytes of `data` that some chunk names, each copied once. This is the one
/// place an undecoded sub-image's [`SubImageChunks`] is built, and it builds each range inside the
/// buffer.
///
/// TIFF 6.0 (p. 19, `StripOffsets`/`StripByteCounts`) gives each strip an offset and a length and
/// is silent on two of them sharing bytes, and a DNG's previews may name the same strip. Copying
/// each chunk out on its own let `n` chunks naming the whole file copy it `n` times (#1273); the
/// buffer is at most the input's length however the chunks overlap, so every conformant sub-image
/// is carried and none is demoted to make room.
///
/// The ranges are swept in order of their starts. `covered` is the furthest input byte copied so
/// far, and the run of input bytes copied up to it, from the start of the range that opened the
/// run, is the buffer's tail; a later range starts no earlier, so one starting `k` bytes before it
/// starts `k` bytes before the buffer's end, and one starting at or past it after the buffer's
/// end. It copies only what lies past `covered`. That is one expression for both cases, with no
/// comparison choosing between them: overlapping, touching and disjoint ranges differ only in what
/// `saturating_sub` and `max` return.
pub(super) fn share_undecoded(read: Vec<ReadSubImage>, data: &[u8]) -> Vec<SubImage> {
    let mut spans: Vec<(usize, Range<usize>)> = read
        .iter()
        .flat_map(|read| read.input_ranges.iter().cloned())
        .enumerate()
        .collect();
    spans.sort_unstable_by_key(|(_, span)| span.start);
    let mut bytes = Vec::new();
    let mut covered = 0usize;
    let mut starts = vec![0; spans.len()];
    for (i, span) in spans {
        starts[i] = bytes.len() - covered.saturating_sub(span.start);
        let fresh = data.get(span.start.max(covered)..span.end.max(covered));
        bytes.extend_from_slice(fresh.unwrap_or_default());
        covered = covered.max(span.end);
    }
    let shared: Arc<[u8]> = bytes.into();
    let mut starts = starts.into_iter();
    let mut sub_images = Vec::with_capacity(read.len());
    for read in read {
        let mut sub = read.sub;
        if let SubImageData::Undecoded { chunks, .. } = &mut sub.data {
            let ranges = read
                .input_ranges
                .iter()
                .zip(starts.by_ref())
                .map(|(range, start)| start..start + range.len())
                .collect();
            *chunks = SubImageChunks::shared(Arc::clone(&shared), ranges);
        }
        sub_images.push(sub);
    }
    sub_images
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
        let data = |limits: DecodeLimits| {
            let mut pool = SubImagePool::new(limits);
            decode_shared(&two_pixel_sub_image(), &POOL_DATA, 1, &mut pool)
                .pop()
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
                chunks: vec![vec![7, 9]].into(),
            }
        );
    }

    /// Reads `ifd` over `data` `n` times from one `pool`, as `n` IFDs naming the same chunks, and
    /// shares the undecoded chunks among them as `decode` does.
    fn decode_shared(ifd: &Ifd, data: &[u8], n: usize, pool: &mut SubImagePool) -> Vec<SubImage> {
        let read = (0..n)
            .filter_map(|_| {
                decode_sub_image(&TrackedIfd::new(ifd), data, ByteOrder::LittleEndian, pool)
            })
            .collect();
        share_undecoded(read, data)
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
    fn decode_twice(pool: &mut SubImagePool) -> Vec<SubImageData> {
        decode_shared(&two_pixel_sub_image(), &POOL_DATA, 2, pool)
            .into_iter()
            .map(|sub| sub.data)
            .collect()
    }

    /// The sub-images of one decode share the pixel cap: limits that admit one two-pixel raster
    /// admit it once, and the second IFD naming the same strip is carried as its chunks.
    #[test]
    fn sub_images_share_the_pixel_cap() {
        let mut pool = SubImagePool::new(DecodeLimits::new().with_max_pixels(3));
        assert_eq!(
            decode_twice(&mut pool),
            [
                SubImageData::Decoded(vec![7, 9]),
                SubImageData::Undecoded {
                    compression: 1,
                    chunks: vec![vec![7, 9]].into(),
                },
            ]
        );
    }

    /// The byte-budget twin: four bytes of `u16` samples admit the two-pixel raster once.
    #[test]
    fn sub_images_share_the_byte_budget() {
        let mut pool = SubImagePool::new(DecodeLimits::new().with_max_image_bytes(7));
        let subs = decode_twice(&mut pool);
        assert_eq!(subs[0], SubImageData::Decoded(vec![7, 9]));
        assert!(matches!(subs[1], SubImageData::Undecoded { .. }));
    }

    /// Two undecoded IFDs naming one strip are both carried, over one buffer holding the strip
    /// once: neither is demoted, and nothing is copied twice.
    #[test]
    fn undecoded_sub_images_naming_one_strip_share_its_bytes() {
        let mut pool = SubImagePool::new(DecodeLimits::new().with_max_width(1));
        let subs = decode_twice(&mut pool);
        let [
            SubImageData::Undecoded { chunks: first, .. },
            SubImageData::Undecoded { chunks: second, .. },
        ] = subs.as_slice()
        else {
            panic!("two undecoded sub-images: {subs:?}");
        };
        assert_eq!(*first, SubImageChunks::from(vec![POOL_DATA.to_vec()]));
        assert_eq!(first, second);
        assert!(Arc::ptr_eq(first.bytes(), second.bytes()));
        assert_eq!(first.bytes()[..], POOL_DATA);
    }

    /// A sub-image read as undecoded, whose chunks are the ranges `ranges` of [`SHARE_DATA`].
    fn undecoded(ranges: Vec<Range<usize>>) -> ReadSubImage {
        ReadSubImage {
            sub: SubImage {
                kind: SubImageKind::Preview,
                photometric: 1,
                dimensions: Dimensions::new(1, 1).expect("1 × 1"),
                bits_per_sample: 8,
                samples_per_pixel: 1,
                data: SubImageData::Undecoded {
                    compression: 7,
                    chunks: SubImageChunks::from(Vec::new()),
                },
                semantic: None,
                extra_tags: Vec::new(),
            },
            input_ranges: ranges,
        }
    }

    /// The input [`share_undecoded_copies_each_named_byte_once`] shares: byte `i` is `i`.
    const SHARE_DATA: [u8; 20] = {
        let mut data = [0; 20];
        let mut i = 0;
        while i < data.len() {
            data[i] = i as u8;
            i += 1;
        }
        data
    };

    /// Every chunk reads back the input bytes its range names, whether it overlaps, nests in,
    /// touches or stands apart from the others, in any order and across sub-images, and the
    /// shared buffer holds the union of the ranges exactly once. A decoded sub-image between them
    /// is left alone.
    #[test]
    fn share_undecoded_copies_each_named_byte_once() {
        let first = vec![10..12, 2..6];
        let second = vec![4..8, 12..14, 16..16, 3..5];
        let mut read = vec![undecoded(first.clone()), undecoded(second.clone())];
        let mut decoded = undecoded(Vec::new());
        decoded.sub.data = SubImageData::Decoded(vec![1]);
        read.insert(1, decoded);
        let subs = share_undecoded(read, &SHARE_DATA);
        assert_eq!(subs[1].data, SubImageData::Decoded(vec![1]));
        for (sub, ranges) in [(&subs[0], first), (&subs[2], second)] {
            let SubImageData::Undecoded { chunks, .. } = &sub.data else {
                panic!("undecoded: {sub:?}");
            };
            let expected: Vec<&[u8]> = ranges.into_iter().map(|r| &SHARE_DATA[r]).collect();
            assert_eq!(chunks.iter().collect::<Vec<_>>(), expected);
            // The union: 2..8 and 10..14.
            assert_eq!(chunks.bytes()[..], [2, 3, 4, 5, 6, 7, 10, 11, 12, 13]);
        }
    }

    /// An image IFD the reader leaves returns every tag it consumed, so the IFD's channel carries
    /// its `ImageWidth`, offsets, counts and the rest verbatim; tags consumed before it stay
    /// consumed. `BitsPerSample` past `u16` leaves it after the geometry is read.
    #[test]
    fn an_ifd_left_unread_returns_the_tags_it_consumed() {
        let mut ifd = two_pixel_sub_image();
        ifd.set(tags::BITS_PER_SAMPLE, Value::Long(vec![65536]));
        ifd.set(tags::DNG_VERSION, Value::Byte(vec![1, 4, 0, 0]));
        ifd.set(tags::NEW_SUBFILE_TYPE, Value::Long(vec![1]));
        let tracked = TrackedIfd::new(&ifd);
        tracked.touch(tags::DNG_VERSION);
        tracked.touch(tags::NEW_SUBFILE_TYPE);
        let mut pool = SubImagePool::new(DecodeLimits::new());
        assert!(
            decode_sub_image(&tracked, &POOL_DATA, ByteOrder::LittleEndian, &mut pool).is_none()
        );
        let remaining: Vec<u16> = tracked.remaining().iter().map(|t| t.tag).collect();
        assert_eq!(
            remaining,
            [
                tags::IMAGE_WIDTH,
                tags::IMAGE_LENGTH,
                tags::BITS_PER_SAMPLE,
                tags::STRIP_OFFSETS,
                tags::STRIP_BYTE_COUNTS,
            ]
        );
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
