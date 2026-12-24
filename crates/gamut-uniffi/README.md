# gamut-uniffi

`gamut-uniffi` generates idiomatic bindings to the gamut image codecs with
[UniFFI](https://mozilla.github.io/uniffi-rs/). **Python** is the supported target language.

Part of the [gamut](../../README.md) workspace. For C, and for languages that prefer to bind a C ABI
themselves, use [`gamut-ffi`](../gamut-ffi) instead.

## Usage

The crate is not published to crates.io, and there is no wheel yet. Build the library and generate
the `gamut` module from a checkout, with `python3` 3.10 or newer to import it:

```sh
mise run gen-python-bindings   # writes gamut.py and the native library to target/python/
PYTHONPATH=target/python python3
```

The generator, which the crate's tests build too, does not compile when Cargo's home directory is
reached through a symlink: `uniffi_bindgen` stops with ``couldn't read `…/askama.toml` ``. Give
Cargo the resolved path instead:

```sh
export CARGO_HOME="$(realpath "${CARGO_HOME:-$HOME/.cargo}")"
```

```python
import gamut

width, height = 64, 48
pixels = bytes(width * height * 3)  # interleaved 8-bit RGB

encoder = gamut.AvifEncoder(gamut.AvifEncoderSettings(quality=60, xmp=b"<x:xmpmeta/>"))
encoded = encoder.encode_rgb8(pixels, width, height)

image = gamut.AvifImage.parse(encoded.data)
assert image.dimensions() == gamut.ImageDimensions(width=64, height=48)
assert image.xmp() == b"<x:xmpmeta/>"

try:
    gamut.AvifImage.parse(b"not an AVIF file")
except gamut.GamutError.InvalidInput as error:
    print(error)
```

## What is bound

The surface `gamut-ffi` gives C callers for running codecs, behind the `avif` feature:

- **AVIF encode** — `AvifEncoder`, one `encode_*` method per input layout (RGB, RGBA and grey at 8
  bits, RGB and RGBA at 16). Every setting is a field of `AvifEncoderSettings`; leaving `quality`
  out encodes losslessly. A value gamut does not model, such as an unknown colour code point, is
  refused when the encoder is built. One it models but AVIF cannot code, such as `bit_depth=8` with
  16-bit input, is refused by the encode.
- **AVIF container parse** — `AvifImage`: dimensions, the primary and alpha AV1 codestreams, the
  `av1C` record, and the Exif, XMP and ICC payloads.

Features follow `gamut-ffi`'s convention: none is on by default, and each forwards the `gamut`
feature of the same name (held by `mise run check-ffi-features`). Unlike `gamut-ffi`, a format is
listed only once it has a surface here.

Images cross as `bytes`, through a buffer UniFFI allocates: samples and files are copied into it and
again out of it, in each direction, and 16-bit samples once more to align them. Errors are raised as `GamutError`
subclasses: `InvalidInput`, `Unsupported` and `Io`.

## Not bound

- **Other formats.** They join as `gamut-ffi`'s consumer boundary grows (issue #242).
- **Codestream backends.** A `gamut-codec-abi` vtable has no UniFFI spelling; push one through
  `gamut-ffi`.
- **Swift and Kotlin.** UniFFI can generate both from this same crate, but nothing here tests them,
  so neither is supported yet (issue #1347).
- **WebAssembly and JavaScript.** Not planned here: UniFFI has no built-in JavaScript generator.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license). A built
library also contains UniFFI's runtime, which is MPL-2.0.
