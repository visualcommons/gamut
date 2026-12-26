// Round trip through the generated `Gamut` module; `mise run test-swift-bindings` compiles
// and runs it.

import Foundation
import Gamut

let width: UInt32 = 6
let height: UInt32 = 4
let pixels = Int(width * height)

func check(_ condition: Bool, _ what: String, line: Int = #line) {
    guard condition else {
        print("swift_smoke.swift:\(line): \(what)")
        exit(1)
    }
}

func ramp(_ channels: Int) -> Data {
    Data((0..<pixels * channels).map { UInt8($0 * 37 % 256) })
}

/// 16-bit samples as the encoder takes them: bytes in the machine's own order.
func ramp16(_ channels: Int) -> Data {
    (0..<pixels * channels).map { UInt16($0 * 2741 % 65536) }.withUnsafeBytes { Data($0) }
}

/// The typed error `call` throws; anything else fails the test.
func thrown<T>(line: Int = #line, _ call: () throws -> T) -> GamutError {
    do {
        _ = try call()
    } catch let error as GamutError {
        return error
    } catch {
        check(false, "an error of another type was thrown: \(error)", line: line)
    }
    check(false, "nothing was thrown", line: line)
    fatalError()
}

// Every layout encodes to a file that parses back to the size that went in.
let lossless = try AvifEncoder(settings: AvifEncoderSettings())
for encoded in [
    try lossless.encodeRgb8(samples: ramp(3), width: width, height: height),
    try lossless.encodeRgba8(samples: ramp(4), width: width, height: height),
    try lossless.encodeGray8(samples: ramp(1), width: width, height: height),
    try lossless.encodeRgb16(samples: ramp16(3), width: width, height: height),
    try lossless.encodeRgba16(samples: ramp16(4), width: width, height: height),
] {
    check(encoded.data[4..<12] == Data("ftypavif".utf8), "the file is an AVIF")
    check(encoded.c2paSlot == nil, "no C2PA slot was asked for")
    let size = try AvifImage.parse(data: encoded.data).dimensions()
    check(size == ImageDimensions(width: width, height: height), "the size survives")
}

// Settings of every kind cross the boundary: integers, booleans, enums, byte strings and the
// data-carrying C2PA enum.
let exif = Data([0x4D, 0x4D, 0, 0x2A, 0, 0, 0, 8, 0, 0])
let encoded = try AvifEncoder(
    settings: AvifEncoderSettings(
        quality: 50,
        alphaQuality: 80,
        chroma: .cs444,
        matrix: 6,
        fullRange: false,
        alphaMode: .premultiplied,
        iccProfile: Data("icc bytes".utf8),
        exif: exif,
        xmp: Data("<x:xmpmeta/>".utf8),
        c2pa: .store(data: Data("a manifest!!".utf8))
    )
).encodeRgba8(samples: ramp(4), width: width, height: height)
guard let slot = encoded.c2paSlot else { fatalError("the C2PA slot is missing") }
let manifest = encoded.data[Int(slot.offset)..<Int(slot.offset + slot.len)]
check(manifest == Data("a manifest!!".utf8), "the slot holds the manifest")

let image = try AvifImage.parse(data: encoded.data)
check(image.exif() == Data(count: 4) + exif, "the Exif payload survives")
check(image.xmp() == Data("<x:xmpmeta/>".utf8), "the XMP packet survives")
check(image.iccProfile() == Data("icc bytes".utf8), "the ICC profile survives")
check(image.isPremultiplied(), "the file is declared premultiplied")
check(try image.av1c()?.isEmpty == false, "the av1C record is there")
let primary = try image.primaryCodestream()
let alpha = try image.alphaCodestream()
check(encoded.data.range(of: primary) != nil, "the file holds the primary codestream")
check(alpha.flatMap { encoded.data.range(of: $0) } != nil, "the file holds the alpha codestream")
check(primary != alpha, "colour and alpha are separate codestreams")

// What a file does not carry is nil.
let plain = try AvifImage.parse(
    data: lossless.encodeRgb8(samples: ramp(3), width: width, height: height).data)
check(try plain.alphaCodestream() == nil, "no alpha")
check(plain.exif() == nil && plain.xmp() == nil && plain.iccProfile() == nil, "no metadata")
check(!plain.isPremultiplied(), "not premultiplied")

// Failures throw the typed errors, from constructors and methods alike.
for error in [
    thrown { try lossless.encodeRgb8(samples: Data(), width: width, height: height) },
    thrown { try AvifImage.parse(data: Data(count: 16)) },
] {
    guard case .InvalidInput(let message) = error else { fatalError("not InvalidInput: \(error)") }
    check(!message.isEmpty, "the error carries a message")
}
let refused = thrown { try AvifEncoder(settings: AvifEncoderSettings(matrix: 999)) }
guard case .Unsupported(let message) = refused else { fatalError("not Unsupported: \(refused)") }
check(message.contains("999"), "the message names the refused value")
