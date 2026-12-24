//! integration · robustness — `inflate_zlib` holds its output cap **while** it allocates, not
//! after (#1275).
//!
//! `inflate_zlib` sizes its output buffer at `min(2 × input, cap)` bytes and doubles it, clamped
//! to the cap, only when the stream has filled it, reserving each step exactly. So no single
//! allocation exceeds the cap, and none exceeds twice the bytes the stream has produced. Before
//! #1275 it called `miniz_oxide`'s `decompress_to_vec_zlib_with_limit`, whose `Vec::resize`
//! reserved amortized capacity at the clamping step: the bomb below, refused under a 64 KiB cap,
//! reserved 130 752 bytes. An output-only test cannot see that, nor a rewrite onto an uncapped inflate
//! followed by a length check. These cases measure it.
//!
//! On an overcommitting kernel an oversized request succeeds as untouched virtual memory, so the
//! output alone cannot show it. This binary installs a global allocator that records the largest
//! single request each thread makes. The allocator needs `unsafe`, which the crate's
//! `#![deny(unsafe_code)]` keeps out of the lib target: that is the linkage reason these cases
//! live here rather than inline (`docs/testing.md`).
#![cfg(feature = "inflate")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use gamut_deflate::{DeflateEncoder, inflate_zlib};

thread_local! {
    /// The largest single allocation this thread has requested since [`largest_allocation_in`]
    /// last reset it. Per thread, so the harness's parallel tests do not see each other's.
    static LARGEST: Cell<usize> = const { Cell::new(0) };
}

/// Raises the calling thread's [`LARGEST`] to `size`. `try_with` because an allocation can happen
/// while the thread's locals are being torn down.
fn note_allocation(size: usize) {
    let _ = LARGEST.try_with(|largest| largest.set(largest.get().max(size)));
}

/// Forwards to [`System`], recording each request's size in [`LARGEST`].
struct MeteredAllocator;

// SAFETY: every method forwards to `System` with the caller's own arguments; recording the size
// touches only a `const`-initialised thread-local `Cell`, which never allocates.
unsafe impl GlobalAlloc for MeteredAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note_allocation(layout.size());
        // SAFETY: the caller's `alloc` contract is passed through unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note_allocation(layout.size());
        // SAFETY: the caller's `alloc_zeroed` contract is passed through unchanged.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from this allocator, i.e. from `System`, with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note_allocation(new_size);
        // SAFETY: `ptr`/`layout` came from `System` via this allocator; the contract is unchanged.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: MeteredAllocator = MeteredAllocator;

/// Runs `f` on this thread and returns its result with the largest single allocation it made.
fn largest_allocation_in<T>(f: impl FnOnce() -> T) -> (T, usize) {
    LARGEST.with(|largest| largest.set(0));
    let value = f();
    (value, LARGEST.with(Cell::get))
}

const ORIGIN: &str = "gamut-deflate-robustness";

/// The bomb's inflated length: 4 MiB of zeros, which this crate's encoder codes in about 4 KiB.
const BOMB_LEN: usize = 4 << 20;

/// A zlib stream inflating to [`BOMB_LEN`] zero bytes.
fn bomb() -> Vec<u8> {
    let mut stream = Vec::new();
    DeflateEncoder::new().zlib_compress(&vec![0u8; BOMB_LEN], &mut stream);
    stream
}

/// A bomb a thousand times its size refused under a 64 KiB cap never asks for more than the cap
/// at once: the bound is enforced as the buffer grows, before the over-cap refusal.
#[test]
fn bomb_is_refused_without_allocating_past_the_cap() {
    const CAP: usize = 64 << 10;
    let stream = bomb();
    let (outcome, largest) = largest_allocation_in(|| inflate_zlib(&stream, CAP, ORIGIN));
    let error = outcome.expect_err("the bomb inflates past the cap");
    assert_eq!(
        error.static_message(),
        Some("zlib stream inflates past the expected size")
    );
    assert!(
        largest <= CAP,
        "a {CAP}-byte cap allocated {largest} bytes at once"
    );
}

/// Under a cap far above the stream's output, the buffer grows with what the stream delivers:
/// no single allocation exceeds twice the inflated length, however large the cap.
#[test]
fn uncapped_inflation_allocates_with_the_output_delivered() {
    let stream = bomb();
    let (outcome, largest) = largest_allocation_in(|| inflate_zlib(&stream, usize::MAX, ORIGIN));
    let out = outcome.expect("the bomb inflates under an unbounded cap");
    assert_eq!(out.len(), BOMB_LEN);
    assert!(
        largest <= 2 * BOMB_LEN,
        "a {BOMB_LEN}-byte output allocated {largest} bytes at once"
    );
}
