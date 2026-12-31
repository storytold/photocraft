//! The crate's integration tests, linked into one test binary.

use std::sync::{Mutex, MutexGuard, PoisonError};

// Hold this across tests' shape-split cache access so another test cannot purge or evict their tiles.
static SHAPE_SPLIT_CACHE_LOCK: Mutex<()> = Mutex::new(());

mod artboard;
mod brightness_contrast_extreme_brightness;
mod buffer_reuse;
mod clarity_dehaze_tiles;
mod clipped_pass_through_group;
mod darker_lighter_levels;
mod filter_layer_stack;
mod hdr_pass_through;
mod hostile;
mod interrupt_surface;
mod light_tiles;
mod sampled_reduction;
mod shape_split_cache;
mod shape_split_source_budget;
mod spot_dot_gain;

/// Takes the lock above; a failed test that held it does not fail the next.
pub(crate) fn lock_shape_split_cache() -> MutexGuard<'static, ()> {
    SHAPE_SPLIT_CACHE_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}
