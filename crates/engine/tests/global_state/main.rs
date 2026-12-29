//! Tests that assert on process-wide state the rest of the engine's tests change (the scratch pool,
//! spill configuration, simulated memory, global caches, compositor settings). They live apart from
//! `it` so plain `cargo test` runs them without the rest of the suite.

mod artboard_export_scratch;
mod before_image_scratch;
mod color_settings_presets;
mod color_settings_text_gamma;
mod content_aware_scale_selection_scratch;
mod define_brush_scratch;
mod haze_release;
mod image_assets_scratch;
mod lut_row_cache_purge;
mod mask_cache_purge;
mod memory_gate;
mod render_cache_release;
mod render_video_scratch;
mod scratch_disk;
mod scratch_pause;
mod scratch_release;
#[cfg(not(target_arch = "wasm32"))]
mod scratch_resize_noise;
mod shape_kernel_budget;
mod smart_source_cache;
mod smart_source_peak;
mod spot_dot_gain;
mod text_gamma;

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Every test here changes or asserts on process-wide state (scratch pool, spill configuration,
/// simulated memory, global caches, compositor settings) that the others touch too, so the tests
/// take turns.
pub(crate) static PROCESS: Mutex<()> = Mutex::new(());

/// Takes the lock; a failed test that held it does not fail the next. What earlier tests closed is
/// freed first: closing the last document empties global caches on the release thread, which must
/// not happen in the middle of this test.
pub(crate) fn lock(lock: &'static Mutex<()>) -> MutexGuard<'static, ()> {
    let guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
    released();
    guard
}

/// Waits until every closed document is freed, and the caches closing the last one empties.
pub(crate) fn released() {
    while photocraft_engine_core::Session::documents_being_released() > 0 {
        std::thread::yield_now();
    }
}

/// Empties every global cache that Purge All reports, so a test that asserts on what Purge All
/// finds starts from nothing whatever ran before it in this process.
pub(crate) fn purge_all_caches() {
    let mut session = photocraft_engine::Session::new();
    if session.is_enabled("edit.purge.all") {
        let _ = session.execute("edit.purge.all", serde_json::json!({}));
    }
}
