//! Whether compositing uses several threads (Preferences › Performance › Multithreaded
//! compositing), and the parallel loops that follow it. Every item is computed on its own, so the
//! result is the same either way.
//!
//! Off, the work runs in order on the calling thread rather than in a one-thread pool: a caller
//! waiting on such a pool while holding something a queued tile needs would deadlock (#276).
use std::sync::atomic::{AtomicBool, Ordering};

static MULTITHREADED: AtomicBool = AtomicBool::new(true);

/// Turn multithreaded compositing on or off. Each parallel loop reads it as it starts, so it
/// applies from the next loop on: work already handed to other threads is not stopped, and a render
/// that is running can switch part-way (the pixels are the same either way). The setting is
/// process-wide: the last session to apply its preferences decides it.
pub fn set_multithreaded(on: bool) {
    MULTITHREADED.store(on, Ordering::Relaxed);
}

/// Whether compositing may use several threads: never on wasm.
pub fn multithreaded() -> bool {
    cfg!(not(target_arch = "wasm32")) && MULTITHREADED.load(Ordering::Relaxed)
}

/// Runs `f`, which calls into a crate below that spreads its own work over cores: on this thread
/// alone when multithreaded compositing is off.
pub(crate) fn nested<R>(f: impl FnOnce() -> R) -> R {
    if multithreaded() { f() } else { photocraft_raster::serial::on_this_thread(f) }
}

/// [`nested`] for code that only uses rayon and cannot be told to stay on this thread (the shared
/// develop code): off, its jobs run one after another in a one-thread pool. `f` must take no lock
/// of this crate, so that waiting for the pool cannot deadlock.
pub(crate) fn nested_rayon<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    #[cfg(not(target_arch = "wasm32"))]
    if !multithreaded() {
        static ONE: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
        // Tried again next time when the system has no thread to give. The work itself can't be
        // done without rayon, so until then it runs as it does with the setting on.
        if ONE.get().is_none()
            && let Ok(pool) = rayon::ThreadPoolBuilder::new().num_threads(1).build()
        {
            let _ = ONE.set(pool);
        }
        if let Some(pool) = ONE.get() {
            return pool.install(f);
        }
    }
    f()
}

/// `f(index, chunk)` for every `len`-long chunk of `v` (the last may be shorter).
pub(crate) fn for_each_chunk<T: Send>(v: &mut [T], len: usize, f: impl Fn(usize, &mut [T]) + Sync + Send) {
    #[cfg(not(target_arch = "wasm32"))]
    if multithreaded() {
        use rayon::prelude::*;
        v.par_chunks_mut(len).enumerate().for_each(|(i, chunk)| f(i, chunk));
        return;
    }
    v.chunks_mut(len).enumerate().for_each(|(i, chunk)| f(i, chunk));
}

/// `f` of every item, in the items' order.
pub(crate) fn map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    #[cfg(not(target_arch = "wasm32"))]
    if multithreaded() {
        use rayon::prelude::*;
        return items.par_iter().map(f).collect();
    }
    items.iter().map(f).collect()
}

/// [`for_each_chunk`] whose `f` can fail: the first error is returned and the chunks not yet
/// started are skipped (those already running finish).
pub(crate) fn try_for_each_chunk<T: Send, E: Send>(v: &mut [T], len: usize, f: impl Fn(usize, &mut [T]) -> Result<(), E> + Sync + Send) -> Result<(), E> {
    #[cfg(not(target_arch = "wasm32"))]
    if multithreaded() {
        use rayon::prelude::*;
        return v.par_chunks_mut(len).enumerate().try_for_each(|(i, chunk)| f(i, chunk));
    }
    v.chunks_mut(len).enumerate().try_for_each(|(i, chunk)| f(i, chunk))
}
