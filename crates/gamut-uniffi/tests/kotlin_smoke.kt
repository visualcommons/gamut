// Round trip through the generated `io.github.visualcommons.gamut` package;
// `mise run test-kotlin-bindings` compiles and runs it.

import io.github.visualcommons.gamut.AvifAlphaMode
import io.github.visualcommons.gamut.AvifC2pa
import io.github.visualcommons.gamut.AvifEncoder
import io.github.visualcommons.gamut.AvifEncoderSettings
import io.github.visualcommons.gamut.AvifImage
import io.github.visualcommons.gamut.ChromaSubsampling
import io.github.visualcommons.gamut.GamutException
import io.github.visualcommons.gamut.ImageDimensions
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Collections

const val PIXELS = 6 * 4
val WIDTH = 6u
val HEIGHT = 4u

fun ramp(channels: Int) = ByteArray(PIXELS * channels) { (it * 37).toByte() }

/** 16-bit samples as the encoder takes them: bytes in the machine's own order. */
fun ramp16(channels: Int): ByteArray {
    val bytes = ByteBuffer.allocate(PIXELS * channels * 2).order(ByteOrder.nativeOrder())
    repeat(PIXELS * channels) { bytes.putShort((it * 2741).toShort()) }
    return bytes.array()
}

fun ByteArray.holds(part: ByteArray) = Collections.indexOfSubList(asList(), part.asList()) >= 0

/** Fails unless `call` throws an [E] that carries a message. */
inline fun <reified E : GamutException> throws(call: () -> Unit) {
    val thrown = try {
        call()
        null
    } catch (error: GamutException) {
        error
    }
    check(thrown is E) { "expected ${E::class}, got $thrown" }
    check(!thrown.message.isNullOrEmpty()) { "the error carries no message" }
}

fun main() {
    // Every layout encodes to a file that parses back to the size that went in.
    val lossless = AvifEncoder(AvifEncoderSettings())
    for (encoded in listOf(
        lossless.encodeRgb8(ramp(3), WIDTH, HEIGHT),
        lossless.encodeRgba8(ramp(4), WIDTH, HEIGHT),
        lossless.encodeGray8(ramp(1), WIDTH, HEIGHT),
        lossless.encodeRgb16(ramp16(3), WIDTH, HEIGHT),
        lossless.encodeRgba16(ramp16(4), WIDTH, HEIGHT),
    )) {
        check(encoded.data.decodeToString(4, 12) == "ftypavif")
        check(encoded.c2paSlot == null)
        val size = AvifImage.parse(encoded.data).use { it.dimensions() }
        check(size == ImageDimensions(WIDTH, HEIGHT))
    }

    // Settings of every kind cross the boundary: integers, booleans, enums, byte strings and the
    // data-carrying C2PA enum.
    val exif = byteArrayOf(0x4D, 0x4D, 0, 0x2A, 0, 0, 0, 8, 0, 0)
    val encoded = AvifEncoder(
        AvifEncoderSettings(
            quality = 50u,
            alphaQuality = 80u,
            chroma = ChromaSubsampling.CS444,
            matrix = 6u,
            fullRange = false,
            alphaMode = AvifAlphaMode.PREMULTIPLIED,
            iccProfile = "icc bytes".encodeToByteArray(),
            exif = exif,
            xmp = "<x:xmpmeta/>".encodeToByteArray(),
            c2pa = AvifC2pa.Store("a manifest!!".encodeToByteArray()),
        ),
    ).use { it.encodeRgba8(ramp(4), WIDTH, HEIGHT) }
    val slot = checkNotNull(encoded.c2paSlot)
    val start = slot.offset.toInt()
    check(encoded.data.decodeToString(start, start + slot.len.toInt()) == "a manifest!!")

    AvifImage.parse(encoded.data).use { image ->
        check(image.exif().contentEquals(ByteArray(4) + exif))
        check(image.xmp()?.decodeToString() == "<x:xmpmeta/>")
        check(image.iccProfile()?.decodeToString() == "icc bytes")
        check(image.isPremultiplied())
        check(checkNotNull(image.av1c()).isNotEmpty())
        val primary = image.primaryCodestream()
        val alpha = checkNotNull(image.alphaCodestream())
        check(primary.isNotEmpty() && alpha.isNotEmpty() && !primary.contentEquals(alpha))
        check(encoded.data.holds(primary) && encoded.data.holds(alpha))
    }

    // What a file does not carry is null.
    AvifImage.parse(lossless.encodeRgb8(ramp(3), WIDTH, HEIGHT).data).use { plain ->
        check(plain.alphaCodestream() == null)
        check(plain.exif() == null && plain.xmp() == null && plain.iccProfile() == null)
        check(!plain.isPremultiplied())
    }

    // Failures throw the typed errors, from constructors and methods alike.
    throws<GamutException.InvalidInput> { lossless.encodeRgb8(ByteArray(0), WIDTH, HEIGHT) }
    throws<GamutException.InvalidInput> { AvifImage.parse(ByteArray(16)) }
    throws<GamutException.Unsupported> { AvifEncoder(AvifEncoderSettings(matrix = 999u)) }
    lossless.close()
}
