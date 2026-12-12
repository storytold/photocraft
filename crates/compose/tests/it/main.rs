//! The crate's integration tests, linked into one test binary.

mod artboard;
mod brightness_contrast_extreme_brightness;
mod buffer_reuse;
mod clipped_pass_through_group;
mod hdr_pass_through;
mod interrupt_surface;
mod shape_split_cache;
mod shape_split_source_budget;
mod spot_dot_gain;

use std::sync::{Mutex, MutexGuard, PoisonError};

/// The shape split cache is process-wide: tests that purge it or count on it keeping their tiles take turns.
pub(crate) static SHAPE_SPLIT_CACHE: Mutex<()> = Mutex::new(());

/// Takes the lock above; a failed test that held it does not fail the next.
pub(crate) fn lock_shape_split_cache() -> MutexGuard<'static, ()> {
    SHAPE_SPLIT_CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}
