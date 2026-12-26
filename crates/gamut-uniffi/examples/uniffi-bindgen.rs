//! The UniFFI bindings generator, pinned to the `uniffi` version the library is built with.
//! The `mise run gen-*-bindings` tasks run it.

fn main() {
    uniffi::uniffi_bindgen_main();
}
