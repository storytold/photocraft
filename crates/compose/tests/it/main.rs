//! The crate's integration tests, linked into one test binary.

use std::sync::Mutex;

// Hold this across tests' shape-split cache access so another test cannot purge or evict their tiles.
static SHAPE_SPLIT_CACHE_LOCK: Mutex<()> = Mutex::new(());

mod artboard;
mod brightness_contrast_extreme_brightness;
mod buffer_reuse;
mod clarity_dehaze_tiles;
mod clipped_pass_through_group;
mod darker_lighter_levels;
mod hdr_pass_through;
mod interrupt_surface;
mod shape_split_cache;
mod shape_split_source_budget;
mod spot_dot_gain;
