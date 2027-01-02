//! The cross-check of `oracle.rs` on large canvases: a pull request leaves it to the `coverage` run
//! (`docs/testing.md`, "Slow tests").

use super::*;

#[test]
fn libwebp_decodes_gamut_lossless_to_source_on_large_canvases() {
    // The sizes that exercise gamut's entropy-image / long-back-reference encoder.
    assert_libwebp_decodes_gamut_lossless(LARGE_DIMENSIONS);
}
