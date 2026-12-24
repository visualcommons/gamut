//! Builds a static `libavif` (with the vendored dav1d as its only decoder) from the
//! `third_party/libavif` and `third_party/dav1d` submodules, and generates FFI bindings
//! for its public decode API.
//!
//! Two stages, both hermetic (no system dav1d/libavif is ever consulted):
//!   1. meson-build + install the vendored dav1d into an `OUT_DIR` prefix, exposing a
//!      `dav1d.pc` so libavif's `AVIF_CODEC_DAV1D=SYSTEM` finds exactly that build;
//!   2. cmake-build a static `libavif.a` against that prefix.
//!
//! Everything lands under `OUT_DIR`, so `cargo clean` fully resets the build.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env("OUT_DIR"));
    let third_party = manifest_dir.join("../../third_party");
    let dav1d_src = third_party.join("dav1d");
    let avif_src = third_party.join("libavif");

    assert!(
        dav1d_src.join("meson.build").exists() && avif_src.join("CMakeLists.txt").exists(),
        "vendored dav1d/libavif not found under {} — dav1d is `update = none` in .gitmodules, so \
         a recursive submodule update fetches libavif but not dav1d; run \
         `mise run fetch-av1-oracles`",
        third_party.display()
    );

    // ---- Stage 1: build + install vendored dav1d into an OUT_DIR prefix. -------------------
    // dav1d's meson does `find_program('nasm')` to assemble its x86 SIMD; `path` is the
    // process PATH with a vendored nasm prepended (unchanged on non-x86). Only this stage
    // needs it — the stage-2 cmake build of libavif has no nasm dependency (libavif's own
    // asm is gated on the SVT/AVM codecs, which we disable).
    let path = path_with_nasm();

    let dav1d_build = out_dir.join("dav1d-build");
    let dav1d_prefix = out_dir.join("dav1d-prefix");
    if !dav1d_build.join("build.ninja").exists() {
        run(Command::new("meson")
            .env("PATH", &path)
            .arg("setup")
            .arg(&dav1d_build)
            .arg(&dav1d_src)
            .arg(format!("--prefix={}", path_str(&dav1d_prefix)))
            // Pin the libdir to `lib` (not the Debian multiarch `lib/<triple>` or `lib64`) so the
            // installed `libdav1d.a` and `dav1d.pc` land at a path we can hand to rustc and
            // pkg-config deterministically across platforms.
            .arg("--libdir=lib")
            .args([
                "--default-library=static",
                "--buildtype=release",
                "-Denable_tools=false",
                "-Denable_tests=false",
                "-Denable_docs=false",
            ]));
    }
    // Build, then install without rebuilding. `meson install` on its own compiles the asm
    // objects by driving ninja internally, and it takes no job-count option — so the compile
    // would run at ninja's own default of NCPUS + 2, ignoring the dial every other native build
    // here honours. Doing the build as an explicit bounded `ninja` and passing `--no-rebuild`
    // leaves `meson install` with nothing to compile. (Same dav1d that `dav1d-oracle` builds.)
    // Both still need the vendored nasm on PATH for the asm objects.
    run(Command::new("ninja")
        .env("PATH", &path)
        .arg("-C")
        .arg(&dav1d_build)
        .arg("-j")
        .arg(build_env::build_parallelism().to_string()));
    run(Command::new("meson")
        .env("PATH", &path)
        .arg("install")
        .arg("--no-rebuild")
        .arg("-C")
        .arg(&dav1d_build));
    let pkgconfig = dav1d_prefix.join("lib").join("pkgconfig");

    // ---- Stage 2: cmake-build a static libavif against that dav1d. -------------------------
    let avif_build = out_dir.join("avif-build");
    configure(
        Command::new("cmake")
            .env("PKG_CONFIG_PATH", &pkgconfig)
            .arg("-S")
            .arg(&avif_src)
            .arg("-B")
            .arg(&avif_build)
            .args([
                "-DCMAKE_BUILD_TYPE=Release",
                "-DBUILD_SHARED_LIBS=OFF",
                "-DAVIF_CODEC_DAV1D=SYSTEM",
                "-DAVIF_LIBYUV=OFF",
                "-DAVIF_LIBSHARPYUV=OFF",
                "-DAVIF_JPEG=OFF",
                "-DAVIF_ZLIBPNG=OFF",
                "-DAVIF_BUILD_APPS=OFF",
                "-DAVIF_BUILD_TESTS=OFF",
            ])
            .arg(format!("-DCMAKE_PREFIX_PATH={}", path_str(&dav1d_prefix))),
        &avif_build,
    );
    // `--parallel` takes an explicit count. Bare, it becomes `make -j` with no limit *and*
    // overrides CMAKE_BUILD_PARALLEL_LEVEL, so the shared dial would be silently ignored.
    run(Command::new("cmake")
        .env("PKG_CONFIG_PATH", &pkgconfig)
        .arg("--build")
        .arg(&avif_build)
        .arg("--parallel")
        .arg(build_env::build_parallelism().to_string()));

    // ---- Link. The `avif_static` target merges dav1d into `libavif.a`, but we also offer the
    // installed `libdav1d.a` so platforms whose merge is a no-op still resolve dav1d. -------
    println!("cargo:rustc-link-search=native={}", path_str(&avif_build));
    println!(
        "cargo:rustc-link-search=native={}",
        path_str(&dav1d_prefix.join("lib"))
    );
    println!("cargo:rustc-link-lib=static=avif");
    println!("cargo:rustc-link-lib=static=dav1d");
    if env("CARGO_CFG_TARGET_OS") != "macos" {
        println!("cargo:rustc-link-lib=dylib=m");
        println!("cargo:rustc-link-lib=dylib=pthread");
    }

    // ---- Bindings. -------------------------------------------------------------------------
    let bindings = bindgen::Builder::default()
        .header(path_str(&manifest_dir.join("wrapper.h")))
        .clang_arg(format!("-I{}", path_str(&avif_src.join("include"))))
        .allowlist_function("avif.*")
        .allowlist_type("avif.*")
        .allowlist_var("AVIF_.*")
        .prepend_enum_name(false)
        .layout_tests(false)
        .generate()
        .expect("generate libavif FFI bindings");
    bindings
        .write_to_file(out_dir.join("bindings.rs"))
        .expect("write libavif bindings");

    println!("cargo:rerun-if-changed=wrapper.h");
    println!("cargo:rerun-if-changed=build.rs");
    // Re-run when the vendored nasm tarball is swapped (e.g. a version bump).
    println!("cargo:rerun-if-changed={}", nasm_vendor::tarball_path());
    println!(
        "cargo:rerun-if-changed={}",
        path_str(&avif_src.join("include/avif/avif.h"))
    );
}

/// The process `PATH` with the vendored nasm directory prepended, so meson's
/// `find_program('nasm')` resolves to it. On arches/platforms where no vendored nasm is
/// built (non-x86, non-Unix), returns the unchanged `PATH`.
fn path_with_nasm() -> std::ffi::OsString {
    // Base on the launcher-shim-filtered PATH, not the raw one: `run` applies the same
    // filtering but deliberately will not overwrite a PATH the command already sets, so the
    // filtering has to happen here for these commands.
    let base = build_env::BuildEnv::detect().path();
    match nasm_vendor::ensure_nasm() {
        Some(dir) => std::env::join_paths(std::iter::once(dir).chain(std::env::split_paths(&base)))
            .expect("join PATH with vendored nasm dir"),
        None => base,
    }
}

/// Reads a required build-time env var, panicking (this is a build script) if absent.
fn env(key: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| panic!("missing build env var {key}"))
}

/// `Path` → `&str`, panicking on non-UTF-8 paths (none exist in this build tree).
fn path_str(p: &Path) -> String {
    p.to_str()
        .unwrap_or_else(|| panic!("non-UTF-8 path: {}", p.display()))
        .to_string()
}

/// Configures the CMake build tree `build` with `cmd`, on every run of this script (issue #1349).
///
/// A configure that fails still leaves `CMakeCache.txt` behind, holding whatever it had cached, the
/// compiler included. That file is therefore no proof of a finished configure, and a plain retry
/// would keep a broken compiler after `CC`/`CXX` were corrected. So a marker is written once a
/// configure succeeds and withdrawn before the next one, and where it is missing `--fresh` discards
/// the old cache. Over a finished tree the cache and the objects stay, so rebuilds are incremental.
fn configure(cmd: &mut Command, build: &Path) {
    let finished = build.join("gamut-configured");
    if std::fs::remove_file(&finished).is_err() {
        cmd.arg("--fresh");
    }
    run(cmd);
    std::fs::write(&finished, "").unwrap_or_else(|e| panic!("write {}: {e}", finished.display()));
}

/// Runs a build subcommand, aborting the build with its output on failure.
fn run(cmd: &mut Command) {
    // Normalise any compiler-launcher env (sccache/ccache) into the single position cmake
    // defines for it, so this build is hermetic to exactly what it configures. See the
    // `build-env` crate docs; `GAMUT_BUILD_KEEP_ENV=1` opts out.
    build_env::sanitize(cmd);
    let status = cmd
        .status()
        .unwrap_or_else(|e| panic!("failed to spawn {cmd:?}: {e}"));
    assert!(status.success(), "command failed ({status}): {cmd:?}");
}
