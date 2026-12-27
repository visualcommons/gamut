JPEG XL standard is formalized by ISO/IEC 18181. The 4-part standard (Core coding system, File Format, Conformance Testing, Reference Software) would be the definitive ground truth for all implementations of JXL but as it is paywalled, we will use the reference implementation [libjxl](https://github.com/libjxl/libjxl) the oracle.

Some free references have been vendored in this directory and should be mostly sufficient along side the reference implementation:

- `libjxl` format_overview.md: <https://raw.githubusercontent.com/libjxl/libjxl/refs/heads/main/doc/format_overview.md>
- The Committee Draft of Part 1 (core spec before ISO finalization): <https://arxiv.org/pdf/1908.03565>

## Version pins (gamut-jxl)

The [`gamut-jxl`](../../crates/gamut-jxl) crate pins the reference implementations exactly, and these
versions are the ground truth its tests are gated against:

- **libjxl** — both the conformance **oracle** and the vendored **encoder core**. It is
  statically built via the BSD-3-Clause [`jpegxl-src`](https://crates.io/crates/jpegxl-src) crate,
  pinned exactly in its `Cargo.toml`, and linked through [`gamut-jxl-sys`](../../crates/gamut-jxl-sys) (which also
  exposes libjxl's decoder as the differential-test oracle).
- **jxl-rs (`jxl` crate) v0.8.0** — the pure-Rust **decode** implementation.

Bumping either is a **deliberate** change, not a routine dependency update: it must re-run the
`gamut-jxl` differential suite and the `gamut-jxl-sys` version-pin / symbol-drift tests
(`tests/version.rs`), because the
hand-written FFI declarations are transcribed against the pinned libjxl headers and drift silently
otherwise.

## Sources for Meridian

[`gamut-meridian`](../../crates/gamut-meridian/DESIGN.md) is a planned lossy encoder. These are the sources its
design rests on, all accessed on 2026-12-27.

| Source | Licence | What it supports | How that was checked |
| --- | --- | --- | --- |
| J. Sneyers et al., *The JPEG XL Image Coding System*, [arXiv:2506.05987v2](https://arxiv.org/abs/2506.05987v2) | CC BY-SA 4.0 | Profiles and levels (2.4.6); ICC profiles (4.1.3); block types, LF image, HF metadata, quantisation tables, context model, chroma from luma (6.1 to 6.4.6); Gabor-like and edge-preserving filters (7.2) | Those sections read in the PDF |
| Committee Draft, [`1908.03565.pdf`](./1908.03565.pdf) ([arXiv:1908.03565](https://arxiv.org/abs/1908.03565)) | CC BY 4.0 | Bitstream syntax. It is older than the final standard | Not yet, for this design. Each use is to be checked against libjxl |
| [libjxl v0.13.0](https://github.com/libjxl/libjxl/tree/v0.13.0) | BSD-3-Clause | Reference behaviour, ISO/IEC 18181 being paywalled | Container writing read in `lib/jxl/encode.cc` (#1405). The lossy encoder is to be read stage by stage |
| libjxl's [effort levels](https://github.com/libjxl/libjxl/blob/v0.13.0/doc/encode_effort.md), at v0.13.0 | BSD-3-Clause | What effort 7, the bar, does: variable blocks, adaptive quantisation, Gabor-like transform, chroma from luma, error diffusion, patches. Butteraugli iterations start at effort 8 | Read |
| libjxl-tiny's [coding tools](https://github.com/libjxl/libjxl-tiny/blob/main/doc/coding_tools.md) | BSD-3-Clause | What a minimal encoder leaves out: transforms beyond 8x8, 8x16 and 16x8, error diffusion, coefficient orders, adaptive contexts | Read, on `main` |
| [CID22](https://cloudinary.com/labs/cid22) | CC BY-SA 4.0 | SSIMULACRA 2 as the primary metric. Rank correlation (SRCC) with human scores: 0.882, against 0.846 for Butteraugli's 2-norm, 0.839 for its 3-norm (the guard) and 0.500 for PSNR | The page's table read. Its publisher employs the metric's author, so this is not an independent result |
| R. K. Mantiuk et al., *ColorVideoVDP*, [arXiv:2401.11485v2](https://arxiv.org/abs/2401.11485v2) | CC BY 4.0 | A guard metric that models the display and colour | **The abstract only.** The paper is to be read before the metric is used |
| [raw.pixls.us](https://raw.pixls.us/) | Each file its own; only CC0 files are used | The photographs | `experiments/1440` records each file's URL and SHA-256 (#1440) |

The first paper may be redistributed, but its PDF is 32 MB, so it is linked and not vendored. SHA-256 of the
file read: `734b39eea620d23549dd1572516a65ad0561937acfb1d7ede8c496b1aec57258`.

The source of `imazen/jxl-encoder` is AGPL-3.0. It is not a source here, and must not be read for this work.

## Vendored opsin constants

`opsin_params.h` is libjxl 0.12.0's `lib/jxl/cms/opsin_params.h` verbatim (BSD-3-Clause, header
retained): the frozen XYB opsin absorbance matrix, bias, inverse matrix, and scaled-XYB byte
encoding. Transcribed (with the derivation notes) into `references/color/README.md` for
`gamut-color`'s `xyb` module and `gamut-jpeg`'s XYB colour mode.
