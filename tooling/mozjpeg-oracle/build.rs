//! Builds a static mozjpeg from the `third_party/mozjpeg` submodule (tag v4.1.5) and compiles the
//! `src/shim.c` bridge against it, all under `OUT_DIR`. The build follows `libjpeg-oracle`'s.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env("CARGO_MANIFEST_DIR"));
    let src = manifest_dir.join("../../third_party/mozjpeg");
    let build = PathBuf::from(env("OUT_DIR")).join("mozjpeg-build");
    assert!(
        src.join("CMakeLists.txt").exists(),
        "mozjpeg not found under {} — run `mise run fetch-mozjpeg`",
        src.display()
    );

    build_env::configure(
        Command::new("cmake")
            .arg("-S")
            .arg(&src)
            .arg("-B")
            .arg(&build)
            .args([
                "-DCMAKE_BUILD_TYPE=Release",
                // mozjpeg asks for CMake 2.8.12, which CMake 4 no longer emulates.
                "-DCMAKE_POLICY_VERSION_MINIMUM=3.5",
                "-DENABLE_SHARED=0",
                "-DENABLE_STATIC=1",
                // The C paths, so the build needs no assembler. The SIMD kernels compute the same
                // samples; only speed differs, and nothing times this oracle.
                "-DWITH_SIMD=0",
                "-DWITH_TURBOJPEG=0",
                // Only `cjpeg` reads PNG, and only the library is built.
                "-DPNG_SUPPORTED=0",
                // The archive is linked into a position-independent executable.
                "-DCMAKE_POSITION_INDEPENDENT_CODE=ON",
            ]),
        &build,
    );
    // An explicit count: bare `--parallel` is `make -j` with no limit.
    let mut make = Command::new("cmake");
    make.arg("--build").arg(&build).args([
        "--target",
        "jpeg-static",
        "--config",
        "Release",
        "--parallel",
        &build_env::build_parallelism().to_string(),
    ]);
    build_env::sanitize(&mut make);
    let status = make
        .status()
        .unwrap_or_else(|e| panic!("failed to spawn {make:?}: {e}"));
    assert!(status.success(), "command failed ({status}): {make:?}");

    // `jconfig.h` is generated into the build tree; the other public headers are in the source root.
    cc::Build::new()
        .file(manifest_dir.join("src/shim.c"))
        .include(&build)
        .include(&src)
        .flag_if_supported("-w")
        .compile("mozjpeg_oracle_shim");

    // After the shim, whose undefined `jpeg_*` symbols it resolves.
    println!("cargo:rustc-link-search=native={}", path_str(&build));
    println!("cargo:rustc-link-lib=static=jpeg");
    if env("CARGO_CFG_TARGET_OS") != "macos" {
        println!("cargo:rustc-link-lib=dylib=m");
    }

    println!("cargo:rerun-if-changed=src/shim.c");
    println!("cargo:rerun-if-changed=build.rs");
    println!(
        "cargo:rerun-if-changed={}",
        path_str(&src.join("jpeglib.h"))
    );
}

/// Reads a required build-time env var, panicking (this is a build script) if absent.
fn env(key: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| panic!("missing build env var {key}"))
}

/// `Path` → `&str`, panicking on non-UTF-8 paths (none exist in this build tree).
fn path_str(p: &Path) -> &str {
    p.to_str()
        .unwrap_or_else(|| panic!("non-UTF-8 path: {}", p.display()))
}
