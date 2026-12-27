//! The settings the experiment compares, all of them written down here before the held-out images
//! were coded: the quality ladder, the chroma layouts, and every encoder configuration.

use std::sync::LazyLock;

use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
use gamut_jpeg::{
    ChromaSubsampling, JpegColorMode, JpegEncoder, JpegliConfig, Process, ProgressiveScript,
    QuantTables, RdOptimization, jpegli_quality_to_distance,
};
use jpegli_oracle::{EncodeParams, XybSampling};
use mozjpeg_oracle::Tuning;

use crate::jpegli;

/// The qualities every curve is sampled at, on each encoder's own scale. They are never compared:
/// BD-rate compares bytes at equal score, interpolating between these points: on four tuning images a
/// ladder of 7 of them moved the mean gaps by 0.5 points on average against one of 12.
pub const LADDER: [u8; 16] = [
    20, 25, 30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90, 95,
];

/// How the chroma is sampled. Encoders are compared only within one layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layout {
    /// YCbCr with chroma halved both ways, gamut-jpeg's default.
    Cs420,
    /// Every component at full resolution, YCbCr or XYB.
    Cs444,
    /// XYB with only B halved both ways, jpegli's default XYB sampling. mozjpeg has no such mode.
    XybB420,
}

impl Layout {
    pub const ALL: [Self; 3] = [Self::Cs420, Self::Cs444, Self::XybB420];

    pub fn name(self) -> &'static str {
        match self {
            Self::Cs420 => "420",
            Self::Cs444 => "444",
            Self::XybB420 => "xyb-b420",
        }
    }

    /// The first component's sampling factors, the others being 1x1 in a YCbCr stream.
    pub fn luma(self) -> (u8, u8) {
        match self {
            Self::Cs420 | Self::XybB420 => (2, 2),
            Self::Cs444 => (1, 1),
        }
    }
}

/// Where gamut-jpeg's quantization tables come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tables {
    /// The frozen quality mapping over T.81 Annex K, the default.
    AnnexK,
    /// `with_jpegli`: jpegli's own tables, optionally with its adaptive quantization.
    Jpegli { adaptive: bool },
    /// `with_jpegli(..with_standard_tables(true))`: Annex K under jpegli's scaling.
    JpegliStandard { adaptive: bool },
    /// `with_quant_tables` with the tables mozjpeg writes by default. A caller can supply these;
    /// gamut-jpeg does not ship them.
    Mozjpeg,
}

/// One gamut-jpeg configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gamut {
    pub tables: Tables,
    pub rd: RdOptimization,
    pub process: Process,
    pub color: JpegColorMode,
}

/// One encoder at one fixed set of options; the quality is the only thing left open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoder {
    Gamut(Gamut),
    /// jpegli as `cjpegli` runs it: adaptive quantization, progressive level 2, fitted Huffman
    /// tables. `standard` is `cjpegli --std_quant`, `xyb` is `cjpegli --xyb`.
    Jpegli {
        standard: bool,
        xyb: bool,
    },
    /// mozjpeg as `cjpeg` runs it, at one of its `-tune-*` settings.
    Mozjpeg(Tuning),
}

/// A named configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub name: String,
    pub encoder: Encoder,
}

impl Config {
    /// Whether the stream stores XYB samples under a profile rather than YCbCr.
    pub fn is_xyb(&self) -> bool {
        match self.encoder {
            Encoder::Gamut(g) => g.color == JpegColorMode::Xyb,
            Encoder::Jpegli { xyb, .. } => xyb,
            Encoder::Mozjpeg(_) => false,
        }
    }

    /// Whether `layout` is one this configuration codes.
    pub fn codes(&self, layout: Layout) -> bool {
        match layout {
            Layout::Cs420 => !self.is_xyb(),
            Layout::Cs444 => true,
            Layout::XybB420 => self.is_xyb(),
        }
    }
}

const DEFAULT: Gamut = Gamut {
    tables: Tables::AnnexK,
    rd: RdOptimization::None,
    process: Process::Baseline,
    color: JpegColorMode::Ycbcr,
};

/// Every option of gamut-jpeg that changes what a photograph costs or how it looks: first each one
/// alone, then the combinations, all of them in the smallest process.
fn gamut() -> Vec<(&'static str, Gamut)> {
    use RdOptimization::{Trellis, TrellisAdaptive};
    let own = Tables::Jpegli { adaptive: false };
    let own_aq = Tables::Jpegli { adaptive: true };
    let std = Tables::JpegliStandard { adaptive: false };
    let std_aq = Tables::JpegliStandard { adaptive: true };
    let xyb = Gamut {
        color: JpegColorMode::Xyb,
        ..DEFAULT
    };
    let process = |process| Gamut { process, ..DEFAULT };
    let rd = |rd| Gamut { rd, ..DEFAULT };
    let tables = |tables| Gamut { tables, ..DEFAULT };
    // The mozjpeg scan script, the smallest of the processes.
    let small = |config: Gamut| Gamut {
        process: Process::Progressive(ProgressiveScript::Mozjpeg),
        ..config
    };
    let both = |tables, rd| {
        small(Gamut {
            tables,
            rd,
            ..DEFAULT
        })
    };
    vec![
        ("default", DEFAULT),
        ("optimized", process(Process::Optimized)),
        (
            "progressive",
            process(Process::Progressive(ProgressiveScript::Libjpeg)),
        ),
        ("mozscript", small(DEFAULT)),
        ("trellis", rd(Trellis)),
        ("trellis-adaptive", rd(TrellisAdaptive)),
        ("jpegli", tables(own)),
        ("jpegli-aq", tables(own_aq)),
        ("jpegli-std", tables(std)),
        ("jpegli-std-aq", tables(std_aq)),
        ("xyb", xyb),
        ("mozscript+trellis", both(Tables::AnnexK, Trellis)),
        (
            "mozscript+trellis-adaptive",
            both(Tables::AnnexK, TrellisAdaptive),
        ),
        ("mozscript+jpegli", small(tables(own))),
        ("mozscript+jpegli-aq", small(tables(own_aq))),
        ("mozscript+jpegli-std-aq", small(tables(std_aq))),
        ("mozscript+jpegli+trellis", both(own, Trellis)),
        (
            "mozscript+jpegli+trellis-adaptive",
            both(own, TrellisAdaptive),
        ),
        ("mozscript+moztables", small(tables(Tables::Mozjpeg))),
        (
            "mozscript+moztables+trellis",
            both(Tables::Mozjpeg, Trellis),
        ),
        (
            "mozscript+moztables+trellis-adaptive",
            both(Tables::Mozjpeg, TrellisAdaptive),
        ),
        ("mozscript+xyb+jpegli", small(Gamut { tables: own, ..xyb })),
        (
            "mozscript+xyb+jpegli+trellis-adaptive",
            small(Gamut {
                tables: own,
                rd: TrellisAdaptive,
                ..xyb
            }),
        ),
    ]
}

/// Every configuration: the references first, which the tuning set chooses between.
pub static CONFIGS: LazyLock<Vec<Config>> = LazyLock::new(|| {
    let mozjpeg = [
        ("tune-hvs-psnr", Tuning::HvsPsnr),
        ("tune-ms-ssim", Tuning::MsSsim),
        ("tune-ssim", Tuning::Ssim),
        ("tune-psnr", Tuning::Psnr),
    ];
    let jpegli = [
        ("default", false, false),
        ("std-quant", true, false),
        ("xyb", false, true),
    ];
    let named = |family: &str, name: &str, encoder| Config {
        name: format!("{family}:{name}"),
        encoder,
    };
    let mozjpeg = mozjpeg.map(|(name, tuning)| named("mozjpeg", name, Encoder::Mozjpeg(tuning)));
    let jpegli = jpegli
        .map(|(name, standard, xyb)| named("jpegli", name, Encoder::Jpegli { standard, xyb }));
    mozjpeg
        .into_iter()
        .chain(jpegli)
        .chain(
            gamut()
                .into_iter()
                .map(|(name, config)| named("gamut", name, Encoder::Gamut(config))),
        )
        .collect()
});

/// Codes interleaved sRGB `rgb` with `config` at `quality`.
pub fn encode(
    config: &Config,
    layout: Layout,
    rgb: &[u8],
    dims: Dimensions,
    quality: u8,
) -> Vec<u8> {
    let size = (dims.width(), dims.height());
    match config.encoder {
        Encoder::Gamut(gamut) => encode_gamut(gamut, layout, rgb, dims, quality),
        Encoder::Mozjpeg(tuning) => {
            mozjpeg_oracle::encode(rgb, size, layout.luma(), quality, tuning).expect("mozjpeg")
        }
        Encoder::Jpegli { xyb: true, .. } => {
            let sampling = match layout {
                Layout::Cs444 => XybSampling::Full,
                _ => XybSampling::SubsampledB,
            };
            let params = EncodeParams {
                quality: quality.into(),
                xyb: Some(sampling),
            };
            jpegli_oracle::encode(rgb, size.0, size.1, params).expect("jpegli")
        }
        Encoder::Jpegli { standard, .. } => {
            jpegli::encode(rgb, size, layout.luma(), quality, standard)
        }
    }
}

fn encode_gamut(
    gamut: Gamut,
    layout: Layout,
    rgb: &[u8],
    dims: Dimensions,
    quality: u8,
) -> Vec<u8> {
    let subsampling = match layout {
        // In XYB mode this halves B alone.
        Layout::Cs420 | Layout::XybB420 => ChromaSubsampling::Cs420,
        Layout::Cs444 => ChromaSubsampling::Cs444,
    };
    let encoder = JpegEncoder::new()
        .with_subsampling(subsampling)
        .with_process(gamut.process)
        .with_rd_optimization(gamut.rd)
        .with_color_mode(gamut.color);
    let jpegli = |standard, adaptive| {
        JpegliConfig::new(jpegli_quality_to_distance(quality))
            .expect("a finite distance")
            .with_standard_tables(standard)
            .with_adaptive_quantization(adaptive)
    };
    let encoder = match gamut.tables {
        Tables::AnnexK => encoder.with_quality(quality),
        Tables::Jpegli { adaptive } => encoder.with_jpegli(jpegli(false, adaptive)),
        Tables::JpegliStandard { adaptive } => encoder.with_jpegli(jpegli(true, adaptive)),
        Tables::Mozjpeg => {
            let [luma, chroma] = mozjpeg_oracle::quant_tables(quality, Tuning::HvsPsnr);
            encoder.with_quant_tables(QuantTables::new(luma, chroma).expect("non-zero entries"))
        }
    };
    let image = ImageRef::<Rgb8>::new(rgb, dims).expect("image geometry");
    encoder.encode_to_vec(image).expect("gamut-jpeg")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIMS: (u32, u32) = (48, 40);

    fn image() -> Vec<u8> {
        (0..DIMS.0 * DIMS.1)
            .flat_map(|i| {
                let (x, y) = (i % DIMS.0, i / DIMS.0);
                [(x * 5) as u8, (y * 6) as u8, ((x * y) % 251) as u8]
            })
            .collect()
    }

    /// The sampling factors (`H << 4 | V`) the frame header declares, per component.
    fn sampling(jpeg: &[u8]) -> Vec<u8> {
        let mut at = 2;
        loop {
            let (marker, len) = (
                jpeg[at + 1],
                usize::from(u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]])),
            );
            if matches!(marker, 0xC0..=0xC2) {
                let components = usize::from(jpeg[at + 9]);
                return (0..components).map(|c| jpeg[at + 11 + c * 3]).collect();
            }
            at += 2 + len;
        }
    }

    #[test]
    fn every_configuration_of_a_layout_samples_chroma_alike() {
        let (rgb, dims) = (image(), Dimensions::new(DIMS.0, DIMS.1).unwrap());
        for layout in Layout::ALL {
            let expected = match layout {
                Layout::Cs420 => [0x22, 0x11, 0x11],
                Layout::Cs444 => [0x11; 3],
                Layout::XybB420 => [0x22, 0x22, 0x11],
            };
            for config in CONFIGS.iter().filter(|c| c.codes(layout)) {
                let jpeg = encode(config, layout, &rgb, dims, 70);
                assert_eq!(sampling(&jpeg), expected, "{} {layout:?}", config.name);
            }
        }
    }

    #[test]
    fn names_are_distinct_and_carry_their_encoder() {
        for (i, config) in CONFIGS.iter().enumerate() {
            let family = match config.encoder {
                Encoder::Gamut(_) => "gamut:",
                Encoder::Jpegli { .. } => "jpegli:",
                Encoder::Mozjpeg(_) => "mozjpeg:",
            };
            assert!(config.name.starts_with(family), "{}", config.name);
            assert!(!config.name.contains(','), "{} breaks the CSV", config.name);
            assert!(
                CONFIGS[..i]
                    .iter()
                    .all(|c| c.name != config.name && c.encoder != config.encoder),
                "{} repeats a configuration",
                config.name
            );
        }
    }
}
