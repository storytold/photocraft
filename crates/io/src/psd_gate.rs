//! Process-wide serialization gate for PSD/PSB pixel decoding.
//!
//! Prevents concurrent PSD imports from spending the same headroom at the same time (a rayon
//! worker is the exception, see below), using cancellation-aware waiting outside the UI
//! thread. Reentrant/nested decodes on the same thread are admitted without deadlocking and
//! share the enclosing attempt's budget. Approval prompts never hold this lock.
//!
//! Nested callers check cancellation and take the reentrant guard before calling
//! `consume_attempt_allowance`, so a cancelled or refused nested import never spends its
//! parent's remaining allowance; a failed charge deducts nothing.
//!
//! A thread of a rayon pool never waits for the gate: while another thread holds it, the
//! worker decodes alongside the holder (see [`acquire_decode_admission`]). Such an import is
//! not kept apart from the holder's: each runs its own memory checks against the memory free
//! at that moment, so the two can count the same headroom.

use std::cell::Cell;
use std::marker::PhantomData;
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread::ThreadId;
#[cfg(any(test, not(target_arch = "wasm32")))]
use std::time::Duration;

use crate::IoError;

struct GateState {
    active: bool,
    owner: Option<ThreadId>,
}

static GATE: OnceLock<(Mutex<GateState>, Condvar)> = OnceLock::new();

/// Returns the process-wide decode gate, creating its mutex and condition variable on first use.
fn get_gate() -> &'static (Mutex<GateState>, Condvar) {
    GATE.get_or_init(|| (Mutex::new(GateState { active: false, owner: None }), Condvar::new()))
}

thread_local! {
    static NESTED_DEPTH: Cell<usize> = const { Cell::new(0) };
    static ATTEMPT_ALLOWANCE: Cell<Option<u64>> = const { Cell::new(None) };
}

/// What an admission frame replaced on its thread: the frame of an import that this thread
/// was decoding when it began another, independent one (a pool worker picks up other queued
/// imports while it waits for its own parallel work).
struct OuterFrame {
    depth: usize,
    allowance: Option<u64>,
}

/// RAII guard releasing decode admission when dropped.
/// Non-Send and non-Sync to prevent cross-thread leakage or premature release.
pub(crate) struct AdmissionGuard {
    /// Whether this guard took the gate, so that dropping it frees the gate. Nested guards and
    /// a pool worker admitted alongside the holder never take it.
    owns_gate: bool,
    /// The state of the import this pool worker was decoding when this guard began an
    /// independent one on it, put back when the guard is dropped.
    outer: Option<OuterFrame>,
    _marker: PhantomData<*const ()>,
}

impl Drop for AdmissionGuard {
    fn drop(&mut self) {
        let depth = NESTED_DEPTH.with(|d| {
            let val = d.get().saturating_sub(1);
            d.set(val);
            val
        });
        if depth == 0 {
            ATTEMPT_ALLOWANCE.with(|a| a.set(None));
            if let Some(outer) = self.outer.take() {
                NESTED_DEPTH.with(|d| d.set(outer.depth));
                ATTEMPT_ALLOWANCE.with(|a| a.set(outer.allowance));
            }
            if !self.owns_gate {
                return;
            }
            let (mutex, cvar) = get_gate();
            let mut state = mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            state.active = false;
            state.owner = None;
            cvar.notify_one();
        }
    }
}

/// Returns whether the current thread currently holds decode admission.
pub(crate) fn is_holding_admission() -> bool {
    NESTED_DEPTH.with(|d| d.get() > 0)
}

/// Returns whether an import starting on the current thread is nested in an attempt of its own
/// thread, so that it shares that attempt's allowance and skips its own memory check.
///
/// On a thread of a rayon pool none is, whether the thread holds the gate or was admitted
/// alongside the holder: it decodes one import, and any other import it picks up from the pool
/// meanwhile is independent of it. The thread cannot tell such an import from one that a cancel
/// or progress callback of its own import starts, so that one is independent too: it runs its
/// own memory checks instead of spending the first import's allowance. Treating both as nested
/// would refuse independent imports for a budget that is not theirs.
pub(crate) fn in_enclosing_attempt() -> bool {
    is_holding_admission() && rayon::current_thread_index().is_none()
}

/// Sets the remaining memory allowance for the active import attempt on the current thread.
pub(crate) fn set_active_attempt_budget(allowance: u64) {
    ATTEMPT_ALLOWANCE.with(|a| a.set(Some(allowance)));
}

/// Consumes `bytes` from the enclosing attempt's remaining allowance, or returns
/// [`IoError::PsdImportBudget`] if the required amount exceeds what remains.
///
/// `u64::MAX` is a format estimate's saturated overflow sentinel, not a requirement: it is
/// refused even when the remaining allowance is also `u64::MAX` (the native unknown-memory
/// attempt cap), and a refusal never spends the parent's allowance.
pub(crate) fn consume_attempt_allowance(bytes: u64) -> Result<(), IoError> {
    ATTEMPT_ALLOWANCE.with(|a| match a.get() {
        Some(remaining) => {
            if bytes == u64::MAX || bytes > remaining {
                return Err(IoError::PsdImportBudget { required: bytes, limit: remaining, free_memory: None });
            }
            a.set(Some(remaining - bytes));
            Ok(())
        }
        None => {
            // Unknown allowance during reentrant gate must fail closed.
            Err(IoError::PsdImportBudget { required: bytes, limit: 0, free_memory: None })
        }
    })
}

/// The enclosing attempt's remaining allowance, for tests that assert a nested import was
/// charged instead of resetting the parent attempt's budget.
#[cfg(test)]
pub(crate) fn active_attempt_remaining() -> Option<u64> {
    ATTEMPT_ALLOWANCE.with(|a| a.get())
}

/// Acquires process-wide admission to decode PSD pixels, or awaits completion of an active decode.
///
/// If the import is nested in one of the current thread (see [`in_enclosing_attempt`]), it is
/// admitted immediately without waiting on the condvar. Otherwise, it polls `ctl.check()` every
/// 50 ms while waiting so cancellation halts the wait immediately.
///
/// A thread of a rayon pool is never made to wait: while the gate is held, by another thread or
/// by an import of its own, it is admitted alongside the holder and leaves the gate to it. Work
/// stealing can start this import on a worker in the middle of a job of the holder's own
/// parallel decode (a worker waiting for a job it split off runs other queued jobs meanwhile,
/// such as a caller's next `par_iter` item), and the holder can neither finish nor release the
/// gate until that job returns. The caller's memory admission still runs before and after this
/// call. An import such a worker picks up while it decodes its own is independent: it starts
/// its own attempt, and the guard puts the first import's state back when dropped.
pub(crate) fn acquire_decode_admission(ctl: &photocraft_raster::Interrupt) -> Result<AdmissionGuard, IoError> {
    let current_thread = std::thread::current().id();
    let (mutex, _cvar) = get_gate();
    let mut state = mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

    // Nested in an attempt of this thread, which holds the gate.
    if in_enclosing_attempt() {
        ctl.check().map_err(|_| IoError::Cancelled)?;
        NESTED_DEPTH.with(|d| d.set(d.get().saturating_add(1)));
        return Ok(AdmissionGuard { owns_gate: false, outer: None, _marker: PhantomData });
    }

    // A pool worker in the middle of an import starts an independent one: the first import's
    // allowance and depth wait, untouched, until this one ends.
    let outer = is_holding_admission().then(|| OuterFrame { depth: NESTED_DEPTH.with(Cell::get), allowance: ATTEMPT_ALLOWANCE.with(Cell::get) });

    if state.active && rayon::current_thread_index().is_some() {
        ctl.check().map_err(|_| IoError::Cancelled)?;
        NESTED_DEPTH.with(|d| d.set(1));
        ATTEMPT_ALLOWANCE.with(|a| a.set(None));
        return Ok(AdmissionGuard { owns_gate: false, outer, _marker: PhantomData });
    }

    #[cfg(target_arch = "wasm32")]
    if state.active {
        // Stateless wasm is single-threaded: contention cannot be resolved by waiting on Condvar.
        return Err(IoError::Unsupported("concurrent PSD decoding is not supported on wasm".into()));
    }

    #[cfg(not(target_arch = "wasm32"))]
    while state.active {
        ctl.check().map_err(|_| IoError::Cancelled)?;
        let (next_state, _) = _cvar.wait_timeout(state, Duration::from_millis(50)).unwrap_or_else(std::sync::PoisonError::into_inner);
        state = next_state;
    }

    ctl.check().map_err(|_| IoError::Cancelled)?;
    state.active = true;
    state.owner = Some(current_thread);
    NESTED_DEPTH.with(|d| d.set(1));
    ATTEMPT_ALLOWANCE.with(|a| a.set(None));

    Ok(AdmissionGuard { owns_gate: true, outer, _marker: PhantomData })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[test]
    fn reentrant_admission_does_not_deadlock() {
        let ctl = photocraft_raster::Interrupt::NONE;
        let guard1 = acquire_decode_admission(&ctl).unwrap();
        assert!(is_holding_admission());

        // Nested admission on the same thread
        let guard2 = acquire_decode_admission(&ctl).unwrap();
        assert!(is_holding_admission());

        drop(guard2);
        assert!(is_holding_admission());
        drop(guard1);
        assert!(!is_holding_admission());

        // Can acquire again after release
        let _guard3 = acquire_decode_admission(&ctl).unwrap();
        assert!(is_holding_admission());
    }

    #[test]
    fn unknown_allowance_during_reentrant_gate_fails_closed() {
        let ctl = photocraft_raster::Interrupt::NONE;
        let _guard = acquire_decode_admission(&ctl).unwrap();
        // Allowance is None (unknown)
        let res = consume_attempt_allowance(100);
        assert!(matches!(res, Err(IoError::PsdImportBudget { limit: 0, .. })));
    }

    #[test]
    fn nested_allowance_consumption_deducts_and_caps() {
        let ctl = photocraft_raster::Interrupt::NONE;
        let _guard = acquire_decode_admission(&ctl).unwrap();
        set_active_attempt_budget(5000);

        assert!(consume_attempt_allowance(2000).is_ok());
        assert_eq!(ATTEMPT_ALLOWANCE.with(|a| a.get()), Some(3000));

        assert!(consume_attempt_allowance(3001).is_err());
        assert!(consume_attempt_allowance(1000).is_ok());
        assert_eq!(ATTEMPT_ALLOWANCE.with(|a| a.get()), Some(2000));
    }

    /// A saturated estimate is not a charge, even when the parent's allowance is the same
    /// saturated value: it is refused and spends nothing.
    #[test]
    fn a_saturated_nested_charge_is_refused_and_spends_nothing() {
        let ctl = photocraft_raster::Interrupt::NONE;
        let _guard = acquire_decode_admission(&ctl).unwrap();
        set_active_attempt_budget(u64::MAX);

        let err = consume_attempt_allowance(u64::MAX).expect_err("the overflow sentinel is never a charge");
        assert!(matches!(err, IoError::PsdImportBudget { required, limit, .. } if required == u64::MAX && limit == u64::MAX));
        assert_eq!(active_attempt_remaining(), Some(u64::MAX), "a refused sentinel charge leaves the parent's allowance untouched");

        // One byte below the sentinel is an ordinary, enormous charge.
        assert!(consume_attempt_allowance(u64::MAX - 1).is_ok());
        assert_eq!(active_attempt_remaining(), Some(1));
    }

    /// Wait (at most 10 s) until a thread waiting at the gate has checked its interrupt `n`
    /// times. It checks once on every pass of the wait loop, which it only enters while another
    /// thread holds admission, so the count says it is waiting there rather than not there yet.
    fn until_checked(checks: &AtomicUsize, n: usize) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while checks.load(Ordering::SeqCst) < n {
            assert!(std::time::Instant::now() < deadline, "the second thread never waited at the gate");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn gate_serializes_concurrent_threads() {
        let ctl = photocraft_raster::Interrupt::NONE;
        let guard = acquire_decode_admission(&ctl).unwrap();

        let checks = Arc::new(AtomicUsize::new(0));
        let thread_acquired = Arc::new(AtomicBool::new(false));

        let t_checks = Arc::clone(&checks);
        let t_acquired = Arc::clone(&thread_acquired);
        let handle = std::thread::spawn(move || {
            let counted = || {
                t_checks.fetch_add(1, Ordering::SeqCst);
                false
            };
            let ctl = photocraft_raster::Interrupt::cancel_only(&counted);
            let g = acquire_decode_admission(&ctl).unwrap();
            t_acquired.store(true, Ordering::SeqCst);
            drop(g);
        });

        // Two passes of the wait loop: the thread has waited on the condvar at least once.
        until_checked(&checks, 2);
        assert!(!thread_acquired.load(Ordering::SeqCst), "second thread must block while guard held");

        drop(guard);
        handle.join().unwrap();
        assert!(thread_acquired.load(Ordering::SeqCst), "second thread must acquire after release");
    }

    #[test]
    fn blocked_wait_aborts_on_cancellation() {
        let ctl = photocraft_raster::Interrupt::NONE;
        let guard = acquire_decode_admission(&ctl).unwrap();

        let checks = Arc::new(AtomicUsize::new(0));
        let cancelled = Arc::new(AtomicBool::new(false));
        let c_flag = Arc::clone(&cancelled);

        let (flag_for_thread, t_checks) = (Arc::clone(&cancelled), Arc::clone(&checks));
        let handle = std::thread::spawn(move || {
            // Read the flag before counting: once the count moves, that check has said "go on".
            let cancelled = || {
                let cancelled = flag_for_thread.load(Ordering::SeqCst);
                t_checks.fetch_add(1, Ordering::SeqCst);
                cancelled
            };
            let progress = |_: f32| {};
            let interrupt = photocraft_raster::Interrupt::new(&cancelled, &progress);
            acquire_decode_admission(&interrupt).map(drop)
        });

        // The thread is in the wait loop, blocked behind the guard.
        until_checked(&checks, 1);
        // Cancel waiting thread
        c_flag.store(true, Ordering::SeqCst);

        let res = handle.join().unwrap();
        assert!(matches!(res, Err(IoError::Cancelled)), "waiting thread must abort with Cancelled");

        // First thread releases guard
        drop(guard);

        // Subsequent acquire succeeds cleanly
        let next_guard = acquire_decode_admission(&ctl);
        assert!(next_guard.is_ok(), "gate must remain functional after cancelled wait");
    }

    /// Work stealing can start an import on a pool worker in the middle of a job of the gate
    /// holder's own parallel decode, and the holder cannot release the gate before that job
    /// returns (#24782). Here the holder's job itself asks for admission: it must be admitted,
    /// not left waiting, or neither thread moves again. The waiting side gives up after 10 s, so
    /// a regression fails instead of hanging.
    #[test]
    fn a_pool_worker_running_the_holders_work_is_admitted_without_waiting() {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        let started = std::time::Instant::now();
        let gave_up = || started.elapsed() > Duration::from_secs(10);
        let admitted = pool.install(|| {
            let _holder = acquire_decode_admission(&photocraft_raster::Interrupt::NONE).unwrap();
            let taken = AtomicBool::new(false);
            let ((), nested) = rayon::join(
                // The holder stays in its own half until the other worker has taken the second
                // half, then waits for that half as it waits for its parallel work.
                || {
                    while !taken.load(Ordering::SeqCst) && !gave_up() {
                        std::thread::yield_now();
                    }
                },
                || {
                    taken.store(true, Ordering::SeqCst);
                    let interrupt = photocraft_raster::Interrupt::cancel_only(&gave_up);
                    acquire_decode_admission(&interrupt).map(|_guard| is_holding_admission())
                },
            );
            nested
        });
        assert!(matches!(admitted, Ok(true)), "a worker running the holder's work waited at the gate: {admitted:?}");
    }

    /// A worker admitted alongside the holder can pick up another import from the pool while
    /// it decodes its own. That import is not nested in the first: it gets its own attempt, and
    /// the first one's allowance and depth are back when it ends. The holder is a thread outside
    /// the pool that keeps the gate until the worker is done, so the worker is admitted
    /// alongside it even when another test held the gate first.
    #[test]
    fn an_import_picked_up_by_an_admitted_pool_worker_is_not_nested_in_its_import() {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
        let started = std::time::Instant::now();
        let gave_up = || started.elapsed() > Duration::from_secs(10);
        let (held, gate_held) = std::sync::mpsc::channel::<()>();
        let (done, worker_done) = std::sync::mpsc::channel::<()>();
        let seen = std::thread::scope(move |scope| {
            scope.spawn(move || {
                let _holder = acquire_decode_admission(&photocraft_raster::Interrupt::NONE).unwrap();
                held.send(()).unwrap();
                // Keeps the gate until the worker's side is over and drops its sender.
                let _ = worker_done.recv();
            });
            gate_held.recv().unwrap();
            let seen = pool.install(|| {
                let interrupt = photocraft_raster::Interrupt::cancel_only(&gave_up);
                let first = acquire_decode_admission(&interrupt).unwrap();
                set_active_attempt_budget(7);
                let first_is_enclosing = in_enclosing_attempt();

                let second = acquire_decode_admission(&interrupt).unwrap();
                let second_allowance = active_attempt_remaining();
                set_active_attempt_budget(100);
                drop(second);
                let after_second = (is_holding_admission(), active_attempt_remaining());
                drop(first);
                (first_is_enclosing, second_allowance, after_second, is_holding_admission())
            });
            drop(done);
            seen
        });
        assert_eq!(seen, (false, None, (true, Some(7)), false), "the picked-up import shared or reset the first import's attempt");
    }

    /// The holder itself can be a pool worker, and it picks up queued imports the same way while it waits for its own
    /// parallel work (#34697). Such an import opens however little the holder's file has left, and the holder keeps
    /// the gate, its allowance and its depth.
    #[test]
    fn an_import_picked_up_by_the_holding_pool_worker_is_not_charged_to_the_holders_file() {
        use craft_psd::{Compression, Version, testgen};

        let bytes = testgen::small(Version::Psd, Compression::Raw).to_bytes().unwrap();
        let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
        let started = std::time::Instant::now();
        pool.install(|| {
            // Another test may hold the gate; a worker is then admitted alongside it, which is not the case tested here.
            let holder = loop {
                let guard = acquire_decode_admission(&photocraft_raster::Interrupt::NONE).unwrap();
                if guard.owns_gate {
                    break guard;
                }
                drop(guard);
                assert!(started.elapsed() < Duration::from_secs(10), "the worker never got the gate");
                std::thread::yield_now();
            };
            set_active_attempt_budget(1);

            let opened = crate::import("picked-up.psd", &bytes).map(|result| result.document.size.area());
            assert!(matches!(opened, Ok(area) if area > 0), "refused for the holder's allowance: {opened:?}");

            assert_eq!(active_attempt_remaining(), Some(1), "the holder's allowance is as it was");
            assert!(is_holding_admission(), "the holder's import goes on");
            assert!(get_gate().0.lock().unwrap().active, "the picked-up import must not free the holder's gate");
            drop(holder);
            assert!(!is_holding_admission());
        });
    }
}
