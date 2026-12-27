//! Compiles `src/jpegli_shim.c`, which calls the jpegli that `jpegli-oracle` links. The libjpeg
//! headers come from the `third_party/libjpeg-turbo` submodule and the `jconfig.h` beside them is
//! the one `jpegli-oracle` generates, so both see the same structures.

use std::path::PathBuf;

fn main() {
    let dir = |key: &str| PathBuf::from(std::env::var(key).unwrap_or_else(|_| panic!("no {key}")));
    let turbo = dir("CARGO_MANIFEST_DIR").join("../../third_party/libjpeg-turbo/src");
    assert!(
        turbo.join("jpeglib.h").exists(),
        "libjpeg-turbo headers not found under {} — run `git submodule update --init \
         third_party/libjpeg-turbo`",
        turbo.display()
    );
    let generated = dir("OUT_DIR").join("include");
    std::fs::create_dir_all(&generated).expect("create include dir");
    std::fs::write(
        generated.join("jconfig.h"),
        "#define JPEG_LIB_VERSION 62\n\
         #define MEM_SRCDST_SUPPORTED 1\n\
         #ifndef BITS_IN_JSAMPLE\n#define BITS_IN_JSAMPLE 8\n#endif\n",
    )
    .expect("write jconfig.h");
    cc::Build::new()
        .file("src/jpegli_shim.c")
        .include(&generated)
        .include(&turbo)
        .compile("jpeg_gap_jpegli_shim");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/jpegli_shim.c");
}
