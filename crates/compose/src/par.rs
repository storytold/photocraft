//! Whether compositing uses several threads (Preferences › Performance › Multithreaded
//! compositing), and the parallel loops that follow it. Every item is computed on its own, so the
//! result is the same either way.
//!
//! Off, the work runs in order on the calling thread rather than in a one-thread pool: a caller
//! waiting on such a pool while holding something a queued tile needs would deadlock (#276).
use std::sync::atomic::{AtomicBool, Ordering};

static MULTITHREADED: AtomicBool = AtomicBool::new(true);

/// Turn multithreaded compositing on or off for renders that start from now on.
pub fn set_multithreaded(on: bool) {
    MULTITHREADED.store(on, Ordering::Relaxed);
}

/// Whether compositing may use several threads: never on wasm.
pub fn multithreaded() -> bool {
    cfg!(not(target_arch = "wasm32")) && MULTITHREADED.load(Ordering::Relaxed)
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
