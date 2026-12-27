# gamut-meridian

`gamut-meridian` is the home of Meridian, an experimental lossy JPEG XL encoder for photographs from
cameras. **There is no encoder here yet**, only its design.

It has two purposes: to show that a second, real encoder can sit behind `gamut-jxl`'s backend seam, and to
find out how many bytes a narrow encoder can save over libjxl at the same visual quality. It may well turn
out that it cannot; a recorded negative result is a valid end.

- [`DESIGN.md`](DESIGN.md): the pipeline, the experiments, and the bar each has to pass.
- [`STATUS.md`](STATUS.md): scope, and what is deferred.
- [`references/jxl`](../../references/jxl/README.md): the sources the design rests on.

The crate is not published, so neither the `gamut` umbrella nor the CLI can use it.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).
