//! Statically builds the reference libjxl (via the `jpegxl-src` crate) and emits the link
//! directives that let downstream crates call the FFI declarations in `src/`.
//!
//! `jpegxl-src` vendors the complete libjxl source (highway/brotli/skcms) inside its published
//! package and drives a hermetic cmake build entirely under `OUT_DIR`, so `cargo clean` fully resets
//! it and no git submodules or system-installed libjxl are ever consulted. The build emits the
//! `rustc-link-lib` lines for `jxl`, `jxl_cms`, `jxl_threads`, `hwy` and the brotli libraries, plus
//! the platform C++ runtime.
//!
//! Three special target situations:
//!
//! - `GAMUT_JXL_SYS_SKIP_NATIVE=1` skips the native build entirely (see below).
//! - `wasm32-unknown-emscripten` builds the **same vendored tree** with the emsdk toolchain
//!   ([`build_emscripten`]) — `jpegxl_src::build()` cannot be reused there because it cannot
//!   disable libjxl's wasm pthread flags.
//! - Any other `wasm32` target (`wasm32-unknown-unknown`, `wasm32-wasip*`) skips the native build
//!   unconditionally: no C/C++ toolchain can produce archives linkable into those targets, and
//!   `gamut-jxl` compiles its encoder out there anyway, so nothing ever references the symbols.

/// The `jpegxl-src` pin in Cargo.toml, which is also the version of the libjxl it vendors. The crate
/// exposes it as `LIBJXL_VERSION`, and the emscripten lane locates the vendored tree by it.
///
/// Bump both together, then re-verify the FFI declarations and the cmake define mirror in
/// [`build_emscripten`]. [`check_libjxl_version`] fails every native build where they disagree.
const JPEGXL_SRC_VERSION: &str = "0.13.0";

fn main() {
    // First, so that the crate also compiles where the native build is skipped.
    println!("cargo:rustc-env=GAMUT_JXL_SYS_LIBJXL_VERSION={JPEGXL_SRC_VERSION}");

    // Escape hatch for `cargo check`-only environments (the CI boxes that run `check-cross` and
    // `check-msrv`) that lack cmake or a cross C++ toolchain. This is safe because `cargo check`
    // compiles but never *links*, so the absent native library is never referenced. When set, we
    // skip the native build and emit no link lines — anything that actually links (tests, binaries)
    // must NOT set it. The build re-runs if either variable's value changes.
    println!("cargo:rerun-if-env-changed=GAMUT_JXL_SYS_SKIP_NATIVE");
    println!("cargo:rerun-if-env-changed=GAMUT_JXL_SYS_LIBJXL_DIR");
    println!("cargo:rerun-if-env-changed=CMAKE_BUILD_PARALLEL_LEVEL");
    println!("cargo:rerun-if-env-changed=NUM_JOBS");
    if std::env::var("GAMUT_JXL_SYS_SKIP_NATIVE").as_deref() == Ok("1") {
        println!(
            "cargo:warning=GAMUT_JXL_SYS_SKIP_NATIVE=1: skipping the libjxl static build; \
             gamut-jxl-sys will not link (check-only)."
        );
        return;
    }

    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    match (arch.as_str(), os.as_str()) {
        // wasm without emscripten: no C/C++ toolchain targets this ABI, so a native libjxl can
        // never link here. Skip unconditionally (no env var needed) — gamut-jxl gates the encoder
        // out on these targets, so the symbols are never referenced.
        ("wasm32", other) if other != "emscripten" => {
            println!(
                "cargo:warning=gamut-jxl-sys: no native libjxl for wasm32-{other}; emitting no \
                 link lines (gamut-jxl compiles its encoder out on this target)."
            );
        }
        // emscripten: build the same vendored libjxl with the emsdk toolchain.
        ("wasm32", "emscripten") => {
            build_emscripten();
            emit_include_metadata();
        }
        // Everything else: the stock native build.
        _ => {
            jpegxl_src::build();
            emit_include_metadata();
        }
    }
}

/// Compilers to run at once in the vendored libjxl build.
///
/// Precedence is `CMAKE_BUILD_PARALLEL_LEVEL`, then `NUM_JOBS` (cargo's own job count, derived
/// from `--jobs`/`CARGO_BUILD_JOBS`), then the core count — matching `tooling/build-env`'s
/// `build_parallelism`, which governs the dev-only oracles. The logic is duplicated rather than
/// shared because this crate is published and must not take a path dependency on a dev-only
/// workspace crate.
///
/// This mirrors what the native path already does: the `cmake` crate passes `--parallel
/// $NUM_JOBS` to a Ninja build and forwards cargo's jobserver to a Makefile one, so the native
/// libjxl build is bounded by cargo's job count. Applying the same resolution here keeps the
/// emscripten path from being the one build that ignores an operator-set dial.
///
/// Never returns zero: `-j0` means "unlimited" to make.
fn build_parallelism() -> usize {
    ["CMAKE_BUILD_PARALLEL_LEVEL", "NUM_JOBS"]
        .into_iter()
        .find_map(|var| {
            std::env::var(var)
                .ok()?
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
        })
        .or_else(|| std::thread::available_parallelism().ok().map(Into::into))
        .unwrap_or(1)
}

/// Publishes the installed libjxl headers to dependent build scripts as `DEP_JXL_INCLUDE`
/// (`links = "jxl"` + `cargo:include=`), so a crate compiling C/C++ against this exact libjxl —
/// e.g. the dev-only Adobe DNG SDK oracle — uses matching headers rather than a vendored copy.
///
/// The cmake install prefix is this build script's `OUT_DIR` (both `jpegxl_src::build()` and
/// [`build_emscripten`] install there), so the headers land under `OUT_DIR/include`.
fn emit_include_metadata() {
    let include = std::path::PathBuf::from(env("OUT_DIR")).join("include");
    assert!(
        include.join("jxl").join("decode.h").exists(),
        "libjxl build did not install headers under {}",
        include.display()
    );
    check_libjxl_version(&include.join("jxl").join("version.h"));
    println!("cargo:include={}", include.display());
}

/// Panics unless the libjxl just built reports [`JPEGXL_SRC_VERSION`] in its `version.h`, so a
/// `jpegxl-src` bump that forgets the constant fails every native build and not only the tests.
fn check_libjxl_version(header: &std::path::Path) {
    let text = std::fs::read_to_string(header)
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", header.display()));
    let part = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix("#define ")?.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or_else(|| panic!("{} does not define {name}", header.display()))
    };
    let built = [
        part("JPEGXL_MAJOR_VERSION "),
        part("JPEGXL_MINOR_VERSION "),
        part("JPEGXL_PATCH_VERSION "),
    ]
    .join(".");
    assert!(
        built == JPEGXL_SRC_VERSION,
        "built libjxl {built}, but JPEGXL_SRC_VERSION in build.rs is {JPEGXL_SRC_VERSION}: set it \
         to the jpegxl-src pin, and re-verify the FFI declarations against the new headers"
    );
}

/// Reads a required build-time env var, panicking (this is a build script) if absent.
fn env(key: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| panic!("missing build env var {key}"))
}

/// Builds the vendored libjxl for `wasm32-unknown-emscripten` and emits its link directives.
///
/// Mirrors the option list in jpegxl-src's `CMakeLists.txt` (keep the two in sync on pin bumps),
/// with two wasm-specific differences:
///
/// - `JPEGXL_ENABLE_WASM_THREADS=OFF`: gamut-jxl never uses the parallel runner (`jxl_threads` is
///   not even linked), and Rust's emscripten target links without `-pthread`, which would reject
///   pthread-flavoured (shared-memory/atomics) objects.
/// - The C++ runtime is `c++` plus `c++abi`, which emscripten ships as separate archives. Both must
///   be named: rustc drives the final link through `emcc`, which since emsdk 6.0.6 links them only
///   when invoked as `em++` (`DEFAULT_TO_CXX` is off). `emcc` maps each name to the variant that
///   matches the link's exception and threading mode. [`build_cxx_throw_shim`] supplies the one
///   helper that naming them does not.
///
/// The `cmake` crate wraps configure/build in `emcmake`/`emmake` automatically for `*-emscripten`
/// targets; emsdk (`emcc` on `PATH`) must be installed and activated.
fn build_emscripten() {
    let source = vendored_libjxl_dir();
    let mut config = cmake::Config::new(&source);
    config
        .define("BUILD_TESTING", "OFF")
        .define("BUILD_SHARED_LIBS", "OFF")
        .define("JPEGXL_ENABLE_TOOLS", "OFF")
        .define("JPEGXL_ENABLE_DOXYGEN", "OFF")
        .define("JPEGXL_ENABLE_MANPAGES", "OFF")
        .define("JPEGXL_ENABLE_BENCHMARK", "OFF")
        .define("JPEGXL_ENABLE_EXAMPLES", "OFF")
        .define("JPEGXL_ENABLE_JNI", "OFF")
        .define("JPEGXL_ENABLE_SJPEG", "OFF")
        .define("JPEGXL_ENABLE_OPENEXR", "OFF")
        .define("JPEGXL_BUNDLE_LIBPNG", "OFF")
        .define("JPEGXL_ENABLE_WASM_THREADS", "OFF");
    // Build parallelism, resolved by [`build_parallelism`] so this path agrees with the native
    // one. libjxl's C++ translation units are among the most memory-hungry things this workspace
    // compiles, so on a many-core machine under a memory cap (a container, a systemd slice, a
    // mutation-testing run with several build scenarios in flight) the core count is far too many
    // compilers at once, and the failure is an OOM kill rather than a slow build.
    config.env(
        "CMAKE_BUILD_PARALLEL_LEVEL",
        build_parallelism().to_string(),
    );
    let prefix = config.build();

    let lib_dir = ["lib", "lib64"]
        .iter()
        .map(|dir| prefix.join(dir))
        .find(|dir| dir.exists())
        .unwrap_or_else(|| panic!("no lib/ or lib64/ under {}", prefix.display()));
    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    for lib in [
        "jxl",
        "jxl_cms",
        "hwy",
        "brotlidec",
        "brotlienc",
        "brotlicommon",
    ] {
        println!("cargo:rustc-link-lib=static={lib}");
    }
    build_cxx_throw_shim();
    // Not `static=`: rustc would search for the archive itself, and `emcc` must pick the variant.
    for lib in ["c++", "c++abi"] {
        println!("cargo:rustc-link-lib={lib}");
    }
}

/// Builds and links the throw helper that `emcc`'s debug libc++abi expects.
///
/// An unoptimised link (`-O0`: Cargo's `dev` profile, and every doctest) gets the debug libc++abi,
/// which throws through `__throw_exception_with_stack_trace`. Emscripten defines that in a
/// JavaScript library it includes only when linking as C++, so naming the archives leaves it
/// undefined. This definition throws the way the release libc++abi does, through libunwind, and so
/// drops only the stack trace. It is an archive member, which an optimised link never pulls in.
///
/// The alternative, `-sDEFAULT_TO_CXX`, is a linker argument, and Cargo does not pass those on from
/// a dependency's build script: every program using this crate would have to set it.
fn build_cxx_throw_shim() {
    let dir = std::path::PathBuf::from(env("OUT_DIR")).join("cxx-throw-shim");
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|err| panic!("cannot create {}: {err}", dir.display()));
    for (name, text) in [
        (
            "CMakeLists.txt",
            "cmake_minimum_required(VERSION 3.16)\n\
             project(gamut_jxl_cxx_throw C)\n\
             add_library(gamut_jxl_cxx_throw STATIC throw.c)\n\
             install(TARGETS gamut_jxl_cxx_throw ARCHIVE DESTINATION lib)\n",
        ),
        (
            "throw.c",
            "int _Unwind_RaiseException(void *exception);\n\
             void __throw_exception_with_stack_trace(void *exception) {\n  \
               _Unwind_RaiseException(exception);\n\
             }\n",
        ),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, text)
            .unwrap_or_else(|err| panic!("cannot write {}: {err}", path.display()));
    }
    let prefix = cmake::Config::new(&dir).out_dir(&dir).build();
    println!(
        "cargo:rustc-link-search=native={}",
        prefix.join("lib").display()
    );
    println!("cargo:rustc-link-lib=static=gamut_jxl_cxx_throw");
}

/// Locates jpegxl-src's vendored libjxl source tree.
///
/// `GAMUT_JXL_SYS_LIBJXL_DIR` overrides the search (for `cargo vendor` layouts and source
/// mirrors); otherwise the extracted jpegxl-src package is found under Cargo's registry sources.
/// `jpegxl_src::source_dir()` is private upstream, so the path cannot simply be asked for —
/// tracked for upstreaming.
fn vendored_libjxl_dir() -> std::path::PathBuf {
    use std::path::PathBuf;

    if let Some(dir) = std::env::var_os("GAMUT_JXL_SYS_LIBJXL_DIR") {
        let dir = PathBuf::from(dir);
        assert!(
            dir.is_dir(),
            "GAMUT_JXL_SYS_LIBJXL_DIR is not a directory: {}",
            dir.display()
        );
        return dir;
    }

    #[allow(deprecated)] // `home_dir` is un-deprecated since Rust 1.87; the lint name lags.
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".cargo")))
        .expect("neither CARGO_HOME nor a home directory is available");
    let src_root = cargo_home.join("registry").join("src");
    let needle = format!("jpegxl-src-{JPEGXL_SRC_VERSION}");
    if let Ok(entries) = std::fs::read_dir(&src_root) {
        for index_dir in entries.flatten() {
            let candidate = index_dir.path().join(&needle).join("libjxl");
            if candidate.is_dir() {
                return candidate;
            }
        }
    }
    panic!(
        "could not locate the vendored libjxl of {needle} under {}; set GAMUT_JXL_SYS_LIBJXL_DIR \
         to a libjxl source tree (e.g. for cargo-vendor setups), and if the jpegxl-src pin was \
         bumped update JPEGXL_SRC_VERSION in build.rs to match",
        src_root.display()
    );
}
