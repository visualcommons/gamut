# Dependencies

How a dependency that a user of gamut can notice is versioned, and what updating one means for the
crates that use it. Which crates depend on what is
[`AGENTS.md`](../AGENTS.md#workspace-layout)'s, and how crates are versioned and released is its
[Versioning](../AGENTS.md#versioning) section's.

## Features name a capability, not a version

`gamut-jxl`'s `encode` feature and `gamut`'s `jxl` feature turn JPEG XL on. Neither names a libjxl
version, and no feature like `libjxl-0_13` should be added:

- `gamut-jxl-sys` declares `links = "jxl"`, so Cargo allows one libjxl in a program. Features add up
  across a dependency graph, so two crates asking for different versions could never both be served.
- Every version would be another set of hand-written declarations to maintain and test.

The crate version selects libjxl. `gamut_jxl::LIBJXL_VERSION` says which one that is.

## Pins

| Requirement | Used for |
| --- | --- |
| Exact (`=x.y.z`) | A shipped dependency whose ABI is transcribed by hand. Only `jpegxl-src`: `gamut-jxl-sys` declares libjxl's C API itself, and another libjxl could differ without a compile error. |
| Caret (`x.y`) | Every other shipped dependency. |

Development tools under `tooling/` pin exactly where they need one particular release, and each says
why beside the pin.

## What an update means for the crates that use it

| Dependency | Which | Effect of an update |
| --- | --- | --- |
| Its types or trait implementations are in a public API | `geocoordinates` in `gamut-exif` (optional), `serde` in `gamut-core` and `gamut-color` (optional) | A release that is incompatible under SemVer is a **breaking** change to that crate. |
| It is a native library that decides encoded bytes | libjxl, through `jpegxl-src` | A **minor** version of `gamut-jxl-sys` while it is 0.x, so a published `gamut-jxl` never picks it up untested. `gamut-jxl` itself changes as its own behaviour does. |
| It is internal | `jxl`, `quick-xml`, `miniz_oxide`, `md-5`, `crc32fast` and the rest | A patch, unless behaviour a caller can see changes. |

An update that makes a reader refuse input it used to accept is such a change. Compare the old and
new behaviour, and record what is no longer accepted in the crate's `STATUS.md`, as `AGENTS.md`'s
rule on narrowing a contract asks.

## When a gamut crate breaks

A crate whose public API has another gamut crate's types breaks when that crate does, and `gamut`
re-exports nearly all of them. release-plz does not know this: it chooses a crate's version from the
commits that touch the crate's own files. Someone has to raise the others:

1. Run `mise run check-release-majors` on the release pull request's branch. It names every crate
   whose version is compatible but must not be.
2. Merge a breaking (`!`) commit to `master` that changes a file of each of them, such as a line in its
   `README.md` about what moved. Do not edit the release branch: release-plz overwrites it.
3. Let release-plz refresh the release pull request. CI runs the same check there and holds the merge
   until it passes.

The check counts every normal dependency as public unless
[`tooling/release-majors/private-deps.txt`](../tooling/release-majors/private-deps.txt) lists it. A
change that puts a listed dependency's types into a public API removes its line.

## Finding out about updates

Dependabot opens the pull requests; [`.github/dependabot.yml`](../.github/dependabot.yml) says what
it covers and what to do before merging one.

The submodules under `third_party/` are not covered. They are reference libraries and sample
files that only tests use, so no user can notice them. Refresh one when a test needs something newer.

## Updating libjxl

A pull request that only changes the pin does not build. Someone has to:

1. Set the version in `crates/gamut-jxl-sys/Cargo.toml` and in its `build.rs`.
2. Compare the public headers of the two releases, and correct the declarations in
   `crates/gamut-jxl-sys/src/`. Add the option ids that are new.
3. Read the release notes, and `lib/jxl/encode.cc` and `enc_frame.cc`, for defaults that changed. For each, decide
   whether `gamut-jxl` takes it or sends the old value, and add a test comparing gamut's bytes with a
   direct libjxl encode. Check also that **older** decoders still read the new default correctly:
   0.13.0's smoothing of recompressed JPEGs did not survive that check.
4. Compare the CMake options and added sources in `jpegxl-src`'s `CMakeLists.txt` with the copy in `build.rs`'s
   `build_emscripten`.
5. Raise `gamut-jxl-sys`'s minor version with `mise run bump`.
6. Run `cargo test -p gamut-jxl-sys -p gamut-jxl -p gamut-dng --all-features`. The WebAssembly build
   is tested only in the Extended workflow, on `master`.

`tooling/jpegli-oracle` has its own `jpegxl-src` pin and stays behind: libjxl 0.12 removed jpegli.
