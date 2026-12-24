//! Pins that the generated Python module works against the built library: `python_smoke.py` and the
//! README's example both run. It lives here because what it tests is the linked `cdylib`,
//! which the crate's unit tests are not part of.
//!
//! Needs `python3` on `PATH`; without it the tests fail rather than pass unrun.
#![cfg(feature = "avif")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use uniffi::{GenerateOptions, TargetLanguage};

/// The `cdylib`, built once per test run.
///
/// Cargo builds one for this test too, but promises no path to it, and a search of the build
/// directory can find another feature set's. So this asks Cargo for it by name, in the profile and
/// target directory of a `cargo test` run, where little or nothing is left to compile.
fn cdylib() -> &'static Path {
    static LIBRARY: OnceLock<PathBuf> = OnceLock::new();
    LIBRARY.get_or_init(|| {
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).parent().unwrap();
        let status = Command::new(env!("CARGO"))
            .args(["build", "--lib", "--all-features", "--profile", "test"])
            .args([
                "--manifest-path",
                concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
            ])
            .arg("--target-dir")
            .arg(target)
            .status()
            .unwrap();
        assert!(status.success(), "building the library failed");
        target.join("debug").join(format!(
            "{}gamut_uniffi{}",
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_SUFFIX
        ))
    })
}

/// Generates the module into a directory of its own named `case`, beside a copy of the library,
/// and runs `script` against it.
fn run_python(case: &str, script: &Path) {
    let library = cdylib();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(case);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(library, dir.join(library.file_name().unwrap())).unwrap();
    uniffi::generate(GenerateOptions {
        languages: vec![TargetLanguage::Python],
        source: library.to_path_buf().try_into().unwrap(),
        out_dir: dir.clone().try_into().unwrap(),
        ..GenerateOptions::default()
    })
    .unwrap();
    let output = Command::new("python3")
        .arg(script)
        .env("PYTHONPATH", &dir)
        // Outside the checkout: the module must not lean on the working directory, and a `python3`
        // that is a version-manager shim must not read the config of a copied, untrusted tree.
        .current_dir(std::env::temp_dir())
        .output()
        .expect("python3 must be on PATH");
    assert!(
        output.status.success(),
        "{} failed:\n{}",
        script.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn generated_module_round_trips_an_avif() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/python_smoke.py");
    run_python("smoke", &script);
}

#[test]
fn readme_example_runs() {
    let example = include_str!("../README.md")
        .split_once("```python\n")
        .and_then(|(_, rest)| rest.split_once("```"))
        .expect("README.md has a python block")
        .0;
    let script = Path::new(env!("CARGO_TARGET_TMPDIR")).join("readme_example.py");
    std::fs::write(&script, example).unwrap();
    run_python("readme", &script);
}
