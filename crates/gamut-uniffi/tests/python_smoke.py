"""Round trip through the generated `gamut` module; `python_smoke.rs` generates it and runs this."""

import array

import gamut

WIDTH, HEIGHT = 6, 4
PIXELS = WIDTH * HEIGHT


def ramp(channels):
    return bytes(i * 37 % 256 for i in range(PIXELS * channels))


def raises(error, call):
    try:
        call()
    except error as raised:
        assert str(raised), "the error carries a message"
    else:
        raise AssertionError(f"{error.__name__} was not raised")


# Every layout encodes to a file that parses back to the size that went in.
lossless = gamut.AvifEncoder(gamut.AvifEncoderSettings())
samples16 = array.array("H", (i * 2741 % 65536 for i in range(PIXELS * 4)))
for encoded in (
    lossless.encode_rgb8(ramp(3), WIDTH, HEIGHT),
    lossless.encode_rgba8(ramp(4), WIDTH, HEIGHT),
    lossless.encode_gray8(ramp(1), WIDTH, HEIGHT),
    lossless.encode_rgb16(samples16[: PIXELS * 3].tobytes(), WIDTH, HEIGHT),
    lossless.encode_rgba16(samples16.tobytes(), WIDTH, HEIGHT),
):
    assert encoded.data[4:12] == b"ftypavif"
    assert encoded.c2pa_slot is None
    size = gamut.AvifImage.parse(encoded.data).dimensions()
    assert (size.width, size.height) == (WIDTH, HEIGHT)

# Settings of every kind cross the boundary: integers, booleans, enums, byte strings and the
# data-carrying C2PA enum.
exif = b"MM\x00\x2a\x00\x00\x00\x08\x00\x00"
encoded = gamut.AvifEncoder(
    gamut.AvifEncoderSettings(
        quality=50,
        alpha_quality=80,
        chroma=gamut.ChromaSubsampling.CS444,
        matrix=6,
        full_range=False,
        alpha_mode=gamut.AvifAlphaMode.PREMULTIPLIED,
        icc_profile=b"icc bytes",
        exif=exif,
        xmp=b"<x:xmpmeta/>",
        c2pa=gamut.AvifC2pa.STORE(data=b"a manifest!!"),
    )
).encode_rgba8(ramp(4), WIDTH, HEIGHT)
slot = encoded.c2pa_slot
assert encoded.data[slot.offset : slot.offset + slot.len] == b"a manifest!!"

image = gamut.AvifImage.parse(encoded.data)
assert image.exif() == bytes(4) + exif
assert image.xmp() == b"<x:xmpmeta/>"
assert image.icc_profile() == b"icc bytes"
assert image.is_premultiplied()
assert image.av1c()
primary, alpha = image.primary_codestream(), image.alpha_codestream()
assert primary and alpha and primary != alpha
assert primary in encoded.data and alpha in encoded.data

# What a file does not carry is None.
plain = gamut.AvifImage.parse(lossless.encode_rgb8(ramp(3), WIDTH, HEIGHT).data)
assert plain.alpha_codestream() is None
assert plain.exif() is None and plain.xmp() is None and plain.icc_profile() is None
assert not plain.is_premultiplied()

# Failures raise the typed errors, from constructors and methods alike.
raises(gamut.GamutError.InvalidInput, lambda: lossless.encode_rgb8(b"", WIDTH, HEIGHT))
raises(gamut.GamutError.InvalidInput, lambda: gamut.AvifImage.parse(bytes(16)))
raises(
    gamut.GamutError.Unsupported,
    lambda: gamut.AvifEncoder(gamut.AvifEncoderSettings(matrix=999)),
)
