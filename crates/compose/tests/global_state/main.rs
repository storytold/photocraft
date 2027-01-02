//! Tests that rewrite Compose's process-wide settings, scratch store, or caches.

use std::sync::{Mutex, MutexGuard};

mod scratch_retry;
mod text_gamma;

static GLOBAL_STATE: Mutex<()> = Mutex::new(());

pub(crate) fn lock_global_state() -> MutexGuard<'static, ()> {
    GLOBAL_STATE.lock().unwrap_or_else(|e| e.into_inner())
}
