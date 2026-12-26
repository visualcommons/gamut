//! UniFFI bindings for the gamut image codecs. Python, Swift and Kotlin are the supported target
//! languages; `uniffi.toml` names what each one imports.
//!
//! The surface is the one `gamut-ffi` gives C callers for running codecs today: AVIF encode and
//! AVIF container parse (the `avif` module, behind the feature of that name). It is stated in
//! terms UniFFI can carry: owned byte strings, plain settings records, field-only enums and typed
//! errors instead of pointers, setters and status codes. Pushing a foreign codestream backend is
//! not offered: a `gamut-codec-abi` vtable has no UniFFI spelling.
//!
//! Like `gamut-ffi`'s entry points, everything here is a thin, typed call into `gamut::*`, so
//! drift in the Rust API fails this crate's build. The crate forbids `unsafe`:
//! what an `extern "C"` boundary needs of it is emitted by the `uniffi` macros.

#![forbid(unsafe_code)]

// Compiles README.md's Rust code blocks as doctests; exists only while rustdoc collects them. Its
// Python block is run by `tests/python_smoke.rs`, its Swift and Kotlin blocks by `mise run
// test-swift-bindings` and `mise run test-kotlin-bindings`.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

#[cfg(feature = "avif")]
pub mod avif;
mod error;

pub use error::GamutError;

uniffi::setup_scaffolding!("gamut");
