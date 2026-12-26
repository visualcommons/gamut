# Experiment #1389: decoding LZW without an allocation per code

**Result: a 16-bit RGB LZW TIFF now decodes about 4 times faster, in 1.4 times the `tiff` crate's
time instead of 6.4 times.** What is left is mostly `gamut_bitstream::BitReader`, which reads one bit
at a time.

There is no `run.sh`, `run.json` or `raw/`: the command below reproduces the timing.

## Time

`cargo bench -p gamut-tiff --bench codec -- decode`: medians of 100 samples, 2026-12-26, rustc
1.100.1, on a shared 24-thread x86-64 host. The image is 1024×1024, a 16-bit RGB gradient under 6 bits
of noise. "Before" is `lzw.rs` at `master@2376497b`, under the same benchmark. The `tiff` crate is 0.11.3.

| file written by | gamut before | `tiff` | ratio | gamut after | `tiff` | ratio |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| gamut, 6 KB strips | 223.4 ms | 34.3 ms | 6.5 | 55.6 ms | 38.3 ms | 1.45 |
| `tiff`, 1 MB strips | 218.4 ms | 34.6 ms | 6.3 | 55.3 ms | 40.0 ms | 1.38 |

- The two runs had different load (averages of 5 and 9 to 15), so compare the ratios rather than the
  milliseconds.
- The 8-bit 256×256 `decode_lzw` benchmark went from 6.83 to 1.69 ms.

## What changed

The string table held a `Vec<u8>` per string. A string the table defines is the previous code's string
and the byte after it, and those are already next to each other in the output. An entry is now a range
of the output, and the table is one buffer of 3838 ranges, allocated once per strip.

The old and new decoders agreed on 300,000 generated streams, on the bytes or on the error, its
message and its byte offset. The streams were random bytes and encoder output, some of it corrupted,
with the expected length right, wrong or far too long. 259,358 of them were refused.

## What is left

The decode loop alone, without the TIFF around it, on the same image in 1 MB strips. Best of 25 runs in
a throwaway crate:

| decoder | time |
| --- | ---: |
| before | 221.9 ms |
| after | 53.1 ms |
| after, with a bit reader that loads 8 bytes at a time | 16.6 ms |
| `weezl` 0.1.12, which the `tiff` crate uses | 32.5 ms |

- **The bit reader belongs to `gamut-bitstream`**, so the fix does too:
  [#1391](https://github.com/visualcommons/gamut/issues/1391).
- **Copying short strings a byte at a time**, instead of with `extend_from_within`, made no difference:
  53.7 ms. It was not kept.
