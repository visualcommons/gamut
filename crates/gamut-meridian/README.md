# gamut-meridian

`gamut-meridian` is the home of Meridian, an experimental lossy JPEG XL encoder for photographs from
cameras. At high quality its files are smaller than those of libjxl effort 7 by all three metrics, also on
photographs that had no part in its tuning, for about five times the CPU time ([`STATUS.md`](STATUS.md)).
**It is an experiment:** no person has compared the pictures yet.

```rust
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
use gamut_jxl::{Distance, JxlEncoder};
use gamut_meridian::MeridianEncoder;

let pixels = [128u8; 16 * 16 * 3];
let image = ImageRef::<Rgb8>::new(&pixels, Dimensions::new(16, 16)?)?;
let stream = JxlEncoder::lossy(Distance::new(1.0)?)
    .with_backend(MeridianEncoder::new())
    .encode_to_vec(image)?;
# Ok::<(), gamut_core::Error>(())
```

It has two purposes: to show that a second, real encoder can sit behind `gamut-jxl`'s backend seam, and to
find out how many bytes a narrow encoder can save over libjxl at the same visual quality. It may well turn
out that it cannot; a recorded negative result is a valid end.

- [`DESIGN.md`](DESIGN.md): the pipeline, the experiments, and the bar each has to pass.
- [`STATUS.md`](STATUS.md): scope, and what is deferred.
- [`references/jxl`](../../references/jxl/README.md): the sources the design rests on.

The crate is not published, so neither the `gamut` umbrella nor the CLI can use it.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).

Tables and constants taken from libjxl are named where they stand. They are under its BSD 3-clause licence,
[`LICENSE-libjxl`](LICENSE-libjxl).
