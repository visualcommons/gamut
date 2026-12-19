//! fuzz · robustness — `gamut_ifd`'s reader entry points, on wholly untrusted bytes.
//!
//! The sibling `ifd_read_ledger` target drives the crate's `invariants` laws over *normalised*
//! range lists. This one is the other half `docs/testing.md`'s per-crate table asks for — the
//! **driver** over the untrusted-input surface it names (`IfdReader`, `read`) — and it hands the
//! engine's bytes to the parser unchanged, because the thing under test is precisely what the
//! parser does with a byte string nobody normalised.
//!
//! Its oracle is not a law function, and deliberately so:
//!
//! - the engine's own — a panic, a hang, or an allocation past libFuzzer's RSS limit is a crash,
//!   and `gamut-ifd` is `#![forbid(unsafe_code)]` precisely so that hostile offsets end in a typed
//!   error rather than any of those;
//! - the **dual-ledger audit** (#263) is the one check here that the engine cannot make: whenever
//!   `read_audited` succeeds, every byte the parser physically read must be inside a structural
//!   claim and every `Parsed` claim must have been physically read. A parser that eats bytes it
//!   never declares — or declares bytes it never touched — produces no crash at all, and this is
//!   what sees it.
//!
//! The audit has **two halves and each is checked separately**, because a single injection
//! satisfies only one of them — which is how the second half went three rounds without a falsifier.
//! Both injections are in `IfdReader::read_chain`'s header claim and both are re-runnable as
//! `run.sh ifd_read <seeds> -- -runs=0`, reported by the committed seeds alone with no search:
//!
//! - **no byte read outside a claim.** Claim the header as `header_size() - 1` bytes — an
//!   off-by-one that leaves a byte the parser physically reads outside every structural claim.
//!   Reports *"parser read bytes it never claimed"* carrying
//!   `unclaimed_reads: [7..8]`.
//! - **no claim unread.** Claim the header as `header_size() + 1` bytes — an over-claim that
//!   declares a byte the parser never touches. Reports *"parser claimed bytes it never read"*
//!   carrying `unread_claims: [Segment { range: 0..9, kind: Header }]`.
//!
//! That second one is only reachable because of one seed. In every file whose IFD0 sits at the
//! usual offset 8, byte 8 *is* read — it is the entry count — so an over-claim of one byte lands
//! on a byte the ledger already holds and the check stays quiet; measured, the #264 cases alone
//! give exit 0 under it. `corpus/ifd_read/padding-unread-claim.tif` is a 22-byte TIFF whose header
//! points IFD0 at offset 16, leaving `8..16` as internal padding that nothing reads, and it is what
//! turns the over-claim into a report. A check whose only witness must be synthesised by the engine
//! is a check the tier is asking luck for.
//!
//! ## What this target deliberately does *not* check
//!
//! An earlier draft also compared `read(data)` against `IfdReader::open(data)?.read_file()` and
//! called it a differential between two doors. It is not one: `reader.rs` defines `read` as
//! *exactly* that expression (and the tree walk exists only as `IfdReader::read_tree`), so the
//! two sides are the same function call written twice and the comparison cannot fail for any
//! input. It is a **structure pin** on
//! the wrappers staying thin — worth having, but bounded and deterministic work, not a search.
//! It is kept where it belongs, in `crates/gamut-ifd/tests/robustness.rs`, whose `survives`
//! helper drives both doors over the exhaustive truncation and single-byte-overwrite corpus.
//! Dropping the two duplicate parses here doubles this target's execution rate.
//!
//! `tests/robustness.rs` states the audit check too, over that same bounded corpus. That corpus is
//! the reproducible per-PR gate; this is the unbounded search beside it. A crash found here is
//! **minimised and promoted into a named deterministic case in that file**; the corpus is a search
//! aid, not the regression record.

//!
//! ## The copy budget (#1274, #1316)
//!
//! A reader copies at most its input's length in directory bodies and out-of-line values. When
//! `read` succeeds, the directories it returns and the out-of-line values they hold therefore sum
//! to at most `data.len()`, and that is asserted: before #1316, entries naming one blob copied it
//! once each, and nothing here could see it because the copies were not a crash until they ran
//! out of memory. The same holds for a strict re-decode after a lenient decode of each chain
//! directory on one reader, which is asserted too: a lenient decode that skipped an entry once
//! marked its directory paid, so the re-decode copied every value uncharged (#1274 review, D1).
//! The same entry points the sibling codecs walk with — the lenient decode of
//! every chain directory, the [`audit`] walk and the C2PA summary — are driven too, for the
//! engine's own oracle.

#![no_main]

use gamut_ifd::{
    AuditedFile, IfdReader, RawIfd, StandardAuditSpec, Variant, audit, c2pa_summary, read,
    read_audited,
};
use libfuzzer_sys::fuzz_target;

/// The bytes a successful `read(data)` copied: the [`raw_copied`] of every directory of its main
/// chain, which a fresh reader walks again without error because `read` already did. Measured off
/// the records rather than the returned `TiffFile`, whose `ASCII` values can each count one byte
/// more than they occupy on disk.
fn copied(data: &[u8]) -> u64 {
    IfdReader::open(data).map_or(0, |mut reader| {
        let variant = reader.variant();
        reader
            .ifds()
            .map_while(Result::ok)
            .map(|raw| raw_copied(variant, &raw))
            .sum()
    })
}

/// The bytes a strict decode of `raw` charges, read off its records rather than the decoded
/// values: its body, and every out-of-line value at its on-disk length (`count × type size`). A
/// decoded value's `byte_len` is not that length — an `ASCII` value without its terminating NUL
/// gains one — and the decode copies shadowed entries too.
fn raw_copied(v: Variant, raw: &RawIfd) -> u64 {
    let inline = v.inline_threshold() as u64;
    let body = (v.count_size() + v.offset_size()) as u64
        + raw.entries.len() as u64 * v.entry_size() as u64;
    let values: u64 = raw
        .entries
        .iter()
        .filter_map(|entry| {
            Some(
                entry
                    .count
                    .saturating_mul(entry.field_type()?.size() as u64),
            )
        })
        .filter(|&len| len > inline)
        .sum();
    body + values
}

/// Sub-IFD pointer tags a DNG/EXIF-shaped consumer would follow.
///
/// The same three `tests/robustness.rs` walks with: `SubIFDs`, `ExifIFD`, `GPSInfoIFD`. Fixed
/// rather than drawn from the input, so every execution exercises the recursive tree walk instead
/// of spending most of its draws on an empty tag list.
const POINTER_TAGS: &[u16] = &[330, 34665, 34853];

fuzz_target!(|data: &[u8]| {
    // The byte audit: the live check, in two halves that fail for different defects. Only
    // meaningful on a parse that succeeded, because an abandoned parse has no complete claim set
    // to reconcile against.
    if let Ok(AuditedFile { report, .. }) = read_audited(data) {
        assert!(
            report.unclaimed_reads.is_empty(),
            "parser read bytes it never claimed: {report:?}"
        );
        assert!(
            report.unread_claims.is_empty(),
            "parser claimed bytes it never read: {report:?}"
        );
    }

    // The flat chain and the sub-IFD tree walk, for the engine's own oracle. A tree parse reaches
    // offsets the flat chain never visits, so it is a separate reach rather than a stronger
    // version of the flat one; neither result is compared against anything, because the only
    // available comparand is the same function under another name (see the module docs).
    if read(data).is_ok() {
        assert!(
            copied(data) <= data.len() as u64,
            "the read copied more than the input holds"
        );
    }
    let _ = IfdReader::open(data).and_then(|mut reader| reader.read_tree(POINTER_TAGS));

    // The lenient decode a codec recovers with, over every directory of the chain, on one reader,
    // each followed by a strict re-decode of the same offset — the sequence a recovering walk makes
    // when a pointer leads back to a directory it already decoded. Every re-decode that succeeds
    // was charged, by it or by a lenient decode that skipped nothing, so together they still copy
    // at most the input.
    if let Ok(mut reader) = IfdReader::open(data) {
        let variant = reader.variant();
        let raws: Vec<_> = reader.ifds().map_while(Result::ok).collect();
        let mut redecoded = 0u64;
        for raw in &raws {
            let _ = reader.decode_ifd_lenient(raw);
            if reader.decode_ifd(raw).is_ok() {
                redecoded += raw_copied(variant, raw);
            }
        }
        assert!(
            redecoded <= data.len() as u64,
            "a re-decode after a lenient decode copied uncharged values"
        );
    }
    let _ = audit(data, &StandardAuditSpec);
    let _ = c2pa_summary(data);
});
