//! Order-preserving fan-out over scoped threads, for the encoder's
//! [`with_threads`](crate::WebpEncoder::with_threads) budget.
//!
//! Every helper here hands results back in the order a serial loop would produce them, never in
//! completion order, so a caller that reduces them the way the serial loop did produces the same
//! bytes at every thread count. A thread the platform cannot create is not an error: its job runs
//! on the calling thread instead, which is also how a `wasm32` target without threads runs
//! everything serially. A panic on a spawned thread is resumed on the caller with its own payload.
//!
//! No dependency is added for this, as in `gamut-png` (#624): `std::thread::scope` borrows the
//! image without copying it, and one encode's handful of coarse candidates is too few for a
//! work-stealing pool to schedule any better.

use core::num::NonZeroUsize;
use std::thread::{Scope, ScopedJoinHandle};

/// Where the helpers get their threads from: the platform, or — in this module's tests — a spawner
/// that refuses every spawn, so the fallback a threadless target takes is reached on a host that
/// has threads.
trait Spawn {
    /// Spawns `job` on `scope`, or reports that no thread can be created for it.
    fn spawn<'scope, T: Send + 'scope>(
        &self,
        scope: &'scope Scope<'scope, '_>,
        job: impl FnOnce() -> T + Send + 'scope,
    ) -> std::io::Result<ScopedJoinHandle<'scope, T>>;
}

#[cfg(test)]
thread_local! {
    /// How many threads the current one has asked the platform for: the only trace a thread budget
    /// leaves, since it never changes the bytes.
    pub(crate) static SPAWNS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// The platform's threads, via [`std::thread::Builder::spawn_scoped`].
struct OsThreads;

impl Spawn for OsThreads {
    fn spawn<'scope, T: Send + 'scope>(
        &self,
        scope: &'scope Scope<'scope, '_>,
        job: impl FnOnce() -> T + Send + 'scope,
    ) -> std::io::Result<ScopedJoinHandle<'scope, T>> {
        #[cfg(test)]
        SPAWNS.set(SPAWNS.get() + 1);
        std::thread::Builder::new().spawn_scoped(scope, job)
    }
}

/// Runs `job` on every item of `items`, at most `threads` at a time, and hands each result to
/// `sink` in item order.
///
/// The items go in waves of `threads`: the calling thread takes the first of a wave while the rest
/// run on scoped threads, and the whole wave is joined before the next starts. At most `threads`
/// results are therefore alive at once beside whatever `sink` keeps, and with one thread no thread
/// is spawned and each result reaches `sink` before the next job starts, exactly as a serial loop.
pub(crate) fn for_each_in_order<I: Sync, T: Send>(
    threads: NonZeroUsize,
    items: &[I],
    job: &(impl Fn(&I) -> T + Sync),
    sink: impl FnMut(T),
) {
    for_each_in_order_on(&OsThreads, threads, items, job, sink);
}

/// [`for_each_in_order`] over the threads `spawner` hands out.
fn for_each_in_order_on<I: Sync, T: Send>(
    spawner: &impl Spawn,
    threads: NonZeroUsize,
    items: &[I],
    job: &(impl Fn(&I) -> T + Sync),
    mut sink: impl FnMut(T),
) {
    for wave in items.chunks(threads.get()) {
        let Some((first, rest)) = wave.split_first() else {
            continue;
        };
        std::thread::scope(|scope| {
            let spawned: Vec<_> = rest
                .iter()
                .map(|item| (item, spawner.spawn(scope, move || job(item))))
                .collect();
            sink(job(first));
            for (item, handle) in spawned {
                sink(match handle {
                    Ok(handle) => handle
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                    Err(_) => job(item),
                });
            }
        });
    }
}

/// Runs `a` on a scoped thread while `b` runs on the calling thread, returning both results.
///
/// `b` is the one that stays on the calling thread, so a job that must not leave it — one that
/// may reach a codestream backend — goes there. Where no thread can be spawned, `a` runs on the
/// calling thread once `b` has finished — which is why `a` is `Fn`: the spawn attempt borrows it,
/// so a refused spawn leaves it to call here.
pub(crate) fn join<A: Send, B>(a: &(impl Fn() -> A + Sync), b: impl FnOnce() -> B) -> (A, B) {
    join_on(&OsThreads, a, b)
}

/// [`join`] over the thread `spawner` hands out.
fn join_on<A: Send, B>(
    spawner: &impl Spawn,
    a: &(impl Fn() -> A + Sync),
    b: impl FnOnce() -> B,
) -> (A, B) {
    std::thread::scope(|scope| {
        let spawned = spawner.spawn(scope, a);
        let b = b();
        let a = match spawned {
            Ok(handle) => handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(_) => a(),
        };
        (a, b)
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn n(threads: usize) -> NonZeroUsize {
        NonZeroUsize::new(threads).unwrap()
    }

    /// Whatever the thread count — one, fewer than the items, a divisor of them, more than them —
    /// every item is run once and the results arrive in item order.
    #[test]
    fn for_each_in_order_hands_results_over_in_item_order() {
        let items: Vec<u32> = (0..11).collect();
        for threads in [1, 2, 3, 4, 11, 16] {
            let mut got = Vec::new();
            for_each_in_order(n(threads), &items, &|&i| i * 10, |r| got.push(r));
            assert_eq!(
                got,
                items.iter().map(|i| i * 10).collect::<Vec<_>>(),
                "{threads} threads"
            );
        }
        let mut none = Vec::new();
        for_each_in_order(n(4), &[] as &[u32], &|&i| i, |r| none.push(r));
        assert!(none.is_empty());
    }

    /// No more than `threads` jobs run at once: each job records how many were running when it
    /// started, and a wave never exceeds the budget.
    #[test]
    fn for_each_in_order_runs_at_most_threads_jobs_at_once() {
        let items: Vec<u32> = (0..12).collect();
        for threads in [1, 3] {
            let running = Mutex::new((0usize, 0usize)); // (now, peak)
            let job = |_: &u32| {
                {
                    let mut r = running.lock().unwrap();
                    r.0 += 1;
                    r.1 = r.1.max(r.0);
                }
                std::thread::yield_now();
                running.lock().unwrap().0 -= 1;
            };
            for_each_in_order(n(threads), &items, &job, |()| {});
            assert!(running.lock().unwrap().1 <= threads, "{threads} threads");
        }
    }

    /// A panicking job's own payload reaches the caller, not the scope's generic one.
    #[test]
    fn for_each_in_order_resumes_a_spawned_panic_with_its_payload() {
        let items = [0u32, 1];
        let caught = std::panic::catch_unwind(|| {
            for_each_in_order(
                n(2),
                &items,
                &|&i| assert!(i == 0, "job {i} failed"),
                |()| {},
            );
        })
        .expect_err("the second job panics");
        assert_eq!(caught.downcast_ref::<String>().unwrap(), "job 1 failed");
    }

    #[test]
    fn join_returns_both_results_in_place() {
        assert_eq!(join(&|| 1u8, || "b"), (1, "b"));
    }

    /// A platform with no threads to give, as `wasm32` without atomics: every spawn is refused.
    struct NoThreads;

    impl Spawn for NoThreads {
        fn spawn<'scope, T: Send + 'scope>(
            &self,
            _: &'scope Scope<'scope, '_>,
            _: impl FnOnce() -> T + Send + 'scope,
        ) -> std::io::Result<ScopedJoinHandle<'scope, T>> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
    }

    /// With every spawn refused, each refused job still runs — on the calling thread — and its
    /// result still arrives in item order, at a budget that would otherwise spawn.
    #[test]
    fn for_each_in_order_runs_refused_jobs_on_the_caller_in_item_order() {
        let items: Vec<u32> = (0..7).collect();
        let caller = std::thread::current().id();
        let mut got = Vec::new();
        for_each_in_order_on(
            &NoThreads,
            n(3),
            &items,
            &|&i| (i * 10, std::thread::current().id()),
            |r| got.push(r),
        );
        assert_eq!(
            got,
            items.iter().map(|i| (i * 10, caller)).collect::<Vec<_>>()
        );
    }

    /// With the spawn refused, `a` still runs — on the calling thread — and lands in its own slot.
    #[test]
    fn join_runs_a_refused_job_on_the_caller() {
        let caller = std::thread::current().id();
        assert_eq!(
            join_on(&NoThreads, &|| (1u8, std::thread::current().id()), || "b"),
            ((1, caller), "b")
        );
    }

    #[test]
    fn join_resumes_a_spawned_panic_with_its_payload() {
        let caught = std::panic::catch_unwind(|| join(&|| panic!("alpha failed"), || ()))
            .expect_err("the spawned job panics");
        assert_eq!(caught.downcast_ref::<&str>(), Some(&"alpha failed"));
    }
}
