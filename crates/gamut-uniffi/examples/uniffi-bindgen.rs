//! The UniFFI bindings generator, pinned to the `uniffi` version the library is built with.
//! `mise run gen-python-bindings` runs it.

fn main() {
    uniffi::uniffi_bindgen_main();
}
