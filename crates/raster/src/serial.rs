//! Lets a caller keep the work it asks for on its own thread. Code here and in the crates above
//! that spreads work over cores asks [`parallel_allowed`] first; the result is the same either way.
use std::cell::Cell;

thread_local! {
    static SERIAL: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f` with [`parallel_allowed`] false on this thread, then restores what it was (also on unwind).
pub fn on_this_thread<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            SERIAL.with(|s| s.set(self.0));
        }
    }
    let _restore = Restore(SERIAL.with(|s| s.replace(true)));
    f()
}

/// Whether work asked for on this thread may use other threads: never on wasm.
pub fn parallel_allowed() -> bool {
    cfg!(not(target_arch = "wasm32")) && !SERIAL.with(Cell::get)
}
