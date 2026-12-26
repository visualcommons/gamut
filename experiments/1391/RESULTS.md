# Experiment #1391: reading bit fields from a loaded word

**Result: a 16-bit RGB LZW TIFF now decodes about 2.9 times faster, in 0.56 times the `tiff` crate's
time instead of 1.6 times.** `BitReader::get_bits` alone is about 2 to 19 times faster, more for wider
fields.

There is no `run.sh`, `run.json` or `raw/`: the commands below reproduce the timing.

2026-12-26, rustc 1.100.1, on a shared 24-thread x86-64 host that was busy throughout. "Before" is
`bitreader.rs` at `master@f031598d`, under the same benchmarks. Both versions were built first and then
run alternately, twice each, in one session. The tables give the fastest of 100 samples, the better of
the two runs, because the load moved the medians by up to 1.8 times between runs of the same binary.

## The reader

`cargo bench -p gamut-bitstream --bench entropy -- bitreader`: 4096 fields of one width. The one-minute
load average was 32.

| field width | before | after | ratio |
| ---: | ---: | ---: | ---: |
| 1 bit | 9.41 µs | 5.08 µs | 1.9 |
| 8 bits | 27.46 µs | 4.63 µs | 5.9 |
| 12 bits | 37.52 µs | 5.36 µs | 7.0 |
| 32 bits | 88.74 µs | 4.57 µs | 19.4 |

## LZW decoding

`cargo bench -p gamut-tiff --bench codec -- decode`: the 1024×1024 image of
[#1389](../1389/RESULTS.md). The `tiff` crate is 0.11.3. The one-minute load average was 32 to 58.

| file written by | gamut before | gamut after | `tiff` | after, against `tiff` |
| --- | ---: | ---: | ---: | ---: |
| gamut, 6 KB strips | 54.59 ms | 19.09 ms | 33.74 ms | 0.57 |
| `tiff`, 1 MB strips | 54.84 ms | 18.78 ms | 34.02 ms | 0.55 |

- The medians agree on the order. After the change gamut took 20.9 and 19.5 ms in the first run and
  20.0 and 24.7 ms in the second, where the `tiff` crate took 34.9, 35.0, 50.6 and 60.2 ms.
- The 8-bit 256×256 `decode_lzw` benchmark went from 1.70 to 0.55 ms.

## What changed

`get_bits` loads the 8 bytes at the cursor as a big-endian word and shifts the field out of it. With
fewer than 8 bytes left it loads those and zeroes after them, which the length check keeps out of every
field. The reader still holds only its bytes and a bit position.
