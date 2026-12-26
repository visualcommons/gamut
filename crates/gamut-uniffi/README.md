# gamut-uniffi

`gamut-uniffi` generates idiomatic bindings to the gamut image codecs with
[UniFFI](https://mozilla.github.io/uniffi-rs/). **Python**, **Swift** and **Kotlin** are the
supported target languages.

Part of the [gamut](../../README.md) workspace. For C, and for languages that prefer to bind a C ABI
themselves, use [`gamut-ffi`](../gamut-ffi) instead.

## Usage

The crate is not published to crates.io, and no language has a published package yet. Build the
library and generate its bindings from a checkout, one task per language.

The generator, which the crate's tests build too, does not compile when Cargo's home directory is
reached through a symlink: `uniffi_bindgen` stops with ``couldn't read `…/askama.toml` ``. Give
Cargo the resolved path instead:

```sh
export CARGO_HOME="$(realpath "${CARGO_HOME:-$HOME/.cargo}")"
```

### Python

The module is `gamut`. It needs `python3` 3.10 or newer.

```sh
mise run gen-python-bindings   # writes gamut.py and the native library to target/python/
PYTHONPATH=target/python python3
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

### Swift

The module is `Gamut`, and it compiles in the Swift 6 language mode. mise fetches the Swift compiler
(about 1 GB) the first time. It does not put `swiftc` on `PATH`, so the command below asks mise for the
version `mise.toml` pins; with a compiler of your own, call its `swiftc` directly.

```sh
mise run gen-swift-bindings   # writes the module and the native library to target/swift/
mise exec "$(mise config get vars.swift)" -- \
  swiftc main.swift -I target/swift -Xcc -fmodule-map-file=target/swift/GamutFFI.modulemap \
  -L target/swift -lGamut -lgamut_uniffi -Xlinker -rpath -Xlinker "$PWD/target/swift"
```

```swift
import Foundation
import Gamut

let (width, height): (UInt32, UInt32) = (64, 48)
let pixels = Data(count: Int(width * height * 3))  // interleaved 8-bit RGB

let settings = AvifEncoderSettings(quality: 60, xmp: Data("<x:xmpmeta/>".utf8))
let encoded = try AvifEncoder(settings: settings).encodeRgb8(
    samples: pixels, width: width, height: height)

let image = try AvifImage.parse(data: encoded.data)
let size = try image.dimensions()
precondition(size == ImageDimensions(width: 64, height: 48))
precondition(image.xmp() == Data("<x:xmpmeta/>".utf8))

do {
    _ = try AvifImage.parse(data: Data("not an AVIF file".utf8))
} catch GamutError.InvalidInput(let message) {
    print(message)
}
```

### Kotlin

The package is `io.github.visualcommons.gamut`, for the JVM. It calls the native library through
[JNA](https://github.com/java-native-access/jna), which must be on the classpath at run time. mise
fetches the JDK, the Kotlin compiler and JNA the first time. It does not put the first two on `PATH`,
so the commands below ask mise for the versions `mise.toml` pins; with a JDK and compiler of your own,
call `kotlinc` and `kotlin` directly.

```sh
mise run gen-kotlin-bindings   # writes gamut.jar, native library included, and jna.jar to target/kotlin/
java="$(mise config get vars.java)" kotlin="$(mise config get vars.kotlin)"
mise exec "$java" "$kotlin" -- kotlinc Main.kt -cp target/kotlin/gamut.jar -d classes
mise exec "$java" "$kotlin" -- kotlin -cp classes:target/kotlin/gamut.jar:target/kotlin/jna.jar MainKt
```

```kotlin
import io.github.visualcommons.gamut.*

fun main() {
    val (width, height) = 64u to 48u
    val pixels = ByteArray((width * height * 3u).toInt()) // interleaved 8-bit RGB

    val settings = AvifEncoderSettings(quality = 60u, xmp = "<x:xmpmeta/>".encodeToByteArray())
    val encoded = AvifEncoder(settings).use { it.encodeRgb8(pixels, width, height) }

    AvifImage.parse(encoded.data).use { image ->
        check(image.dimensions() == ImageDimensions(width = 64u, height = 48u))
        check(image.xmp().contentEquals("<x:xmpmeta/>".encodeToByteArray()))
    }

    try {
        AvifImage.parse("not an AVIF file".encodeToByteArray())
    } catch (error: GamutException.InvalidInput) {
        println(error.message)
    }
}
```

## Packaging

How the Swift and Kotlin bindings are to be packaged, and for which targets, is settled; building and
publishing the packages is not done yet. A Python wheel's targets are not settled.

| Language | Package | Targets |
| --- | --- | --- |
| Swift | a Swift package: `Gamut.swift` over a binary target, an XCFramework of static libraries with the `GamutFFI` headers | macOS (arm64, x86-64), iOS (arm64), iOS simulator (arm64, x86-64) |
| Kotlin on the JVM | one JAR with every platform's native library in it, depending on `net.java.dev.jna:jna` | Linux, macOS (x86-64, arm64 each), Windows (x86-64) |
| Kotlin on Android | an AAR, depending on JNA's own AAR | `arm64-v8a`, `x86_64` |

`gen-kotlin-bindings` already lays its JAR out that way, for the machine it runs on. The tests run
every language on x86-64 Linux only. Swift works there from a checkout but gets no package: an
XCFramework holds Apple platforms only.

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

Images cross as byte strings (`bytes`, `Data`, `ByteArray`), through a buffer UniFFI allocates:
samples and files are copied into it and again out of it, in each direction, and 16-bit samples once
more to align them.

Names follow each language's own convention: `encode_rgb8` in Python is `encodeRgb8` in Swift and
Kotlin. Errors are typed: `GamutError.InvalidInput`, `.Unsupported` and `.Io` in Python and Swift,
and the same names under `GamutException` in Kotlin. A Kotlin `AvifEncoder` or `AvifImage` is
`AutoCloseable`; closing it frees the native object at once rather than when the garbage collector
finds it.

## Not bound

- **Other formats.** They join as `gamut-ffi`'s consumer boundary grows (issue #242).
- **Codestream backends.** A `gamut-codec-abi` vtable has no UniFFI spelling; push one through
  `gamut-ffi`.
- **WebAssembly and JavaScript.** Not planned here: UniFFI has no built-in JavaScript generator.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license). A built
library also contains UniFFI's runtime, which is MPL-2.0.
