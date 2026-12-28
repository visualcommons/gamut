//! The *Photo* scenario: a real photograph shown as it would print through a real profile.
//!
//! Everything here starts from file bytes, whether a bundled sample or a file dropped on the
//! window. [`open`] sorts them by content: a PNG or JPEG becomes a [`Photo`], decoded by
//! `gamut-png`/`gamut-jpeg` with the colour profile it embeds, and an ICC profile becomes a
//! [`Printer`] to proof on.

use gamut_icc::{ColorSpace, IccProfile, KnownTag, TagData};

use crate::formats::{self, Container};
use crate::profiles::display_srgb;

/// The samples, as paths from the repository root. They live in git submodules, so none is
/// committed here, and the app runs without the ones that are not checked out.
pub const SAMPLES: [&str; 4] = [
    "third_party/libavif/tests/data/weld_16bit.png",
    "third_party/libavif/tests/data/seine_sdr_different_gainmap_srgb.jpg",
    "third_party/exiv2/test/data/large.icc",
    "third_party/mozjpeg/testimages/test1.icc",
];

/// The longest side a photo is previewed at. Larger ones are reduced first: the proof runs per
/// pixel, and the screen shows no more than this.
pub const MAX_SIDE: u32 = 640;

/// A decoded photograph, reduced to at most [`MAX_SIDE`].
#[derive(Debug, Clone)]
pub struct Photo {
    /// The file name.
    pub name: String,
    /// Interleaved RGB8 samples, in [`profile`](Self::profile)'s space.
    pub rgb8: Vec<u8>,
    /// The preview's width.
    pub width: u32,
    /// The preview's height.
    pub height: u32,
    /// The embedded profile, or built-in sRGB when the file has no usable one.
    pub profile: IccProfile,
    /// Where [`profile`](Self::profile) came from, and the file's own size.
    pub note: String,
}

/// A profile to proof on.
#[derive(Debug, Clone)]
pub struct Printer {
    /// The profile's description and file name.
    pub name: String,
    /// The profile.
    pub profile: IccProfile,
}

/// What a file turned out to be.
#[derive(Debug, Clone)]
pub enum Opened {
    /// A photograph.
    Photo(Photo),
    /// An ICC profile.
    Printer(Printer),
}

/// Opens a PNG, a JPEG or an ICC profile, told apart by content.
///
/// # Errors
///
/// A message for a file that is none of the three, or that does not decode or parse.
pub fn open(name: &str, bytes: &[u8]) -> Result<Opened, String> {
    let container = if bytes.starts_with(b"\x89PNG") {
        Container::Png
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        Container::Jpeg
    } else if bytes.get(36..40) == Some(b"acsp") {
        let profile = IccProfile::parse(bytes).map_err(|e| format!("{name}: {e}"))?;
        return Ok(Opened::Printer(Printer {
            name: format!("{} ({name})", description(&profile)),
            profile,
        }));
    } else {
        return Err(format!("{name}: not a PNG, a JPEG or an ICC profile"));
    };
    let decoded = formats::decode(container, bytes).map_err(|e| format!("{name}: {e}"))?;
    let (profile, tag) = match decoded.icc.as_deref().map(IccProfile::parse) {
        None => (
            display_srgb(),
            "no embedded profile, read as sRGB".to_owned(),
        ),
        Some(Ok(p)) if p.header.data_color_space == ColorSpace::Rgb => {
            let tag = format!("embedded profile: {}", description(&p));
            (p, tag)
        }
        Some(Ok(_)) => (
            display_srgb(),
            "embedded profile is not RGB, read as sRGB".to_owned(),
        ),
        Some(Err(e)) => (
            display_srgb(),
            format!("embedded profile refused ({e}), read as sRGB"),
        ),
    };
    let note = format!("{} × {}, {tag}", decoded.width, decoded.height);
    let (rgb8, width, height) = reduce(&decoded.rgb8, decoded.width, decoded.height, MAX_SIDE);
    Ok(Opened::Photo(Photo {
        name: name.to_owned(),
        rgb8,
        width,
        height,
        profile,
        note,
    }))
}

/// The profile's `desc` text.
fn description(profile: &IccProfile) -> String {
    match profile.get(KnownTag::ProfileDescription) {
        Some(TagData::TextDescription(t)) => t.ascii.clone(),
        Some(TagData::MultiLocalizedUnicode(m)) => m.first().unwrap_or_default().to_owned(),
        Some(TagData::Text(t)) => t.clone(),
        _ => "unnamed profile".to_owned(),
    }
}

/// Box-averages RGB8 `pixels` so that neither side exceeds `max`. The average is taken over code
/// values, not light: good enough for a preview, and it leaves every pixel in the photo's own
/// space.
fn reduce(pixels: &[u8], width: u32, height: u32, max: u32) -> (Vec<u8>, u32, u32) {
    let long = width.max(height);
    if long <= max {
        return (pixels.to_vec(), width, height);
    }
    let scaled = |side: u32| (u64::from(side) * u64::from(max) / u64::from(long)).max(1);
    let (w, h) = (scaled(width) as usize, scaled(height) as usize);
    let (src_w, src_h) = (width as usize, height as usize);
    let mut out = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        let rows = y * src_h / h..(y + 1) * src_h / h;
        for x in 0..w {
            let columns = x * src_w / w..(x + 1) * src_w / w;
            let count = rows.len() * columns.len();
            let mut sum = [0usize; 3];
            for row in rows.clone() {
                for column in columns.clone() {
                    let at = (row * src_w + column) * 3;
                    for (s, &v) in sum.iter_mut().zip(&pixels[at..at + 3]) {
                        *s += usize::from(v);
                    }
                }
            }
            #[expect(clippy::cast_possible_truncation, reason = "a mean of bytes is a byte")]
            out.extend(sum.map(|s| ((s + count / 2) / count) as u8));
        }
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "each side is at most `max`, a u32"
    )]
    let size = (w as u32, h as u32);
    (out, size.0, size.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::{Battery, ProfileKind};
    use crate::scene;

    #[test]
    fn a_photo_keeps_its_embedded_profile() {
        let battery = Battery::build().expect("battery builds");
        let icc = &battery.get(ProfileKind::DisplayP3).bytes;
        let pixels = scene::chart_rgb8();
        let file = formats::encode(Container::Png, &pixels, scene::WIDTH, scene::HEIGHT, icc)
            .expect("encodes");
        let Ok(Opened::Photo(photo)) = open("chart.png", &file) else {
            panic!("a PNG opens as a photo");
        };
        assert_eq!(photo.rgb8, pixels);
        assert_eq!(
            Some(&photo.profile),
            battery.profile(ProfileKind::DisplayP3)
        );
    }

    #[test]
    fn an_unusable_embedded_profile_reads_as_srgb() {
        let battery = Battery::build().expect("battery builds");
        for kind in [ProfileKind::Printer, ProfileKind::Truncated] {
            let icc = &battery.get(kind).bytes;
            let file = formats::encode(Container::Png, &[9; 12], 2, 2, icc).expect("encodes");
            let Ok(Opened::Photo(photo)) = open("x.png", &file) else {
                panic!("a PNG opens as a photo");
            };
            assert_eq!(photo.profile, display_srgb(), "{kind:?}");
        }
    }

    #[test]
    fn an_icc_file_opens_as_a_printer_and_anything_else_is_refused() {
        let battery = Battery::build().expect("battery builds");
        let bytes = &battery.get(ProfileKind::Printer).bytes;
        assert!(matches!(open("p.icc", bytes), Ok(Opened::Printer(_))));
        assert!(open("notes.txt", b"hello").is_err());
    }

    #[test]
    fn reduce_averages_each_box() {
        // 4 × 2 → 2 × 1: each output pixel is the mean of a 2 × 2 box.
        let row = [[0u8; 3], [10; 3], [100; 3], [200; 3]].concat();
        let pixels = [row.clone(), row].concat();
        assert_eq!(
            reduce(&pixels, 4, 2, 2),
            (vec![5, 5, 5, 150, 150, 150], 2, 1)
        );
        assert_eq!(reduce(&pixels, 4, 2, 4), (pixels, 4, 2));
    }
}
