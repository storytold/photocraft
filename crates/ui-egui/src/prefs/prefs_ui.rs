//! Edit › Preferences, Keyboard Shortcuts and Menus, Color Settings and the rest of the Edit
//! menu's dialogs, plus the shell side of preferences: loading and saving them through
//! [`crate::Services`], applying the interface theme, autosave and crash recovery, and the
//! history log.
//!
//! The values live in the engine ([`photocraft_engine::prefs::Preferences`], so agents read and
//! change them with `prefs.get` / `prefs.set`); this module only edits a working copy in a dialog
//! and commits it with those commands on Apply or OK.

use std::collections::VecDeque;

use egui::Color32;
use photocraft_engine::jobs::{JobEvent, JobId, JobOutcome, Started};
use photocraft_engine::prefs::{self, AppearanceMode};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// Shell runtime state for preferences, autosave and snapping (not serialised).
#[derive(Default)]
pub struct Runtime {
    loaded: bool,
    recovery_started: bool,
    recovery_queue: VecDeque<crate::Recoverable>,
    recovery_pending: Option<(JobId, String)>,
    /// Files to open once Scratch Disk Preferences closes, a list per request (see `scratch_launch`).
    pub(crate) held_launch_files: Vec<Vec<String>>,
    log_len: usize,
    /// The open documents as the History Log last saw them, each with its opening, for its opened
    /// lines (#25931).
    log_docs: Vec<save::Opening>,
    /// Saves started whose saved line has not been written to the open document yet: the document
    /// (an id and its opening), the path and what the save encoded for it, `None` for a save
    /// prepared without a line (#25931).
    log_saving: Vec<(save::Opening, String, Option<save::SaveLines>)>,
    /// Lines for a document the History Log may not change yet (a background job's result or a
    /// suspended action waits on its allocation): written when it may, to the opening they were
    /// made for and to no other that has its id by then (#25931).
    log_pending: Vec<(save::Opening, String)>,
    /// The preferences revision last handed to the settings writer.
    saved_rev: u64,
    #[cfg(target_arch = "wasm32")]
    pub(super) saved_colors: Option<Value>,
    /// The open Keyboard Shortcuts and Menus window.
    pub(crate) shortcuts: Option<shortcuts::ShortcutsSession>,
    /// The Shortcuts For category the keyboard shortcuts dialog last showed; the next opening
    /// starts on it, Cancel and OK alike (#14315).
    pub(crate) shortcuts_area: Option<String>,
    /// The Apply to All Commands tick of the keyboard shortcuts dialog, shared by Tools and Taskspaces and kept for
    /// the next opening, Cancel and OK alike (#25170).
    pub(crate) apply_to_all_commands: bool,
    /// The Menus tab's open nodes and selected row as the last OK left them; Cancel clears them (#14338).
    pub(crate) menus_tree: shortcuts::MenusTree,
    /// The Menus tab's Menu For choice, kept between openings, Cancel and OK alike (#14447).
    pub(crate) menus_for: shortcuts::MenusFor,
    /// Style last sent to the GPU canvas.
    pub(crate) gpu_style: Option<crate::gpu_canvas::CanvasStyle>,
    /// `unitsAndRulers.showRulers` as last applied to View › Rulers.
    show_rulers: Option<bool>,
    /// The preferences revision and the Actions panel's collapsed sets as `startup::sync_action_sets` last
    /// matched them (#10585).
    action_sets_state: Option<(u64, Vec<String>)>,
    /// Tool options as last remembered in the preferences (see `tool_memory`).
    pub(crate) tool_options: Option<crate::state::ToolOptions>,
    pub(crate) selected_tool: Option<crate::state::Tool>,
    pub(crate) tool_colors: Option<[[[f32; 4]; 2]; 2]>,
    pub(crate) tool_cmyk_picks: crate::tool_memory::CmykPicks,
    pub(crate) tool_cmyk_roles: Option<crate::tool_memory::CmykRoles>,
    pub(crate) tool_cmyk_profiles_dirty: bool,
    /// Exact persistent role associations whose profile IDs have an accepted local or merged write.
    /// The tuple-keyed converter cache can contain rejected candidates for rendering.
    pub(crate) tool_cmyk_profile_write_roles: [Option<crate::tool_memory::CmykProfileWrite>; 4],
    pub(crate) group_tools: Option<Vec<crate::state::Tool>>,
    /// The tool owning the session brush and the other tools' brushes, as last remembered.
    pub(crate) tool_brushes: Option<crate::tool_memory::ToolBrushes>,
}

// ------------------------------------------------------------------ shortcuts

pub use crate::shortcuts::{default_shortcut, effective_shortcut};

#[cfg(not(target_arch = "wasm32"))]
mod agents;
mod appearance;
mod custom_rows;
mod customize_toolbar;
mod dialogs;
mod fields;
pub(crate) mod presets;
mod save;
mod scratch_launch;
pub(crate) mod shortcuts;
mod startup;

// PLAN: assumed top-w18's appearance file keeps `display_scale` and `selected_theme` and exports `theme_menu`.
pub use appearance::{active_pasteboard_slot, canvas_style, pasteboard_color, pasteboard_slot, slot_color};
pub(crate) use appearance::{
    cycle_appearance, interface_zoom, saved_look, show_selected_theme, shown_highlight, step_brightness, sync_appearance, theme_submenu,
};
#[cfg(test)]
pub(crate) use customize_toolbar::CustomizeToolbarDialog;
pub(crate) use customize_toolbar::{live_show as customize_toolbar_live_show, open as open_customize_toolbar, take as take_customize_toolbar};
// The Hover layer bounds rows (#18994) are driven from their own test module.
#[cfg(test)]
pub(crate) use custom_rows::{HOVER_WIDTH_PRESETS, hover_color_entries};
pub use dialogs::{apply_window, invoke, open_preferences, window_open};
pub(crate) use dialogs::{check_values, feed, large_tabs, overlay_preview, overlay_preview_key, take as take_window, transparency_grid_preview};
#[cfg(test)]
pub(crate) use dialogs::{preference_pages, set_draft};
pub(crate) use presets::{PRESETS_FAMILY, take as take_presets};
#[cfg(test)]
pub(crate) use save::{SAVE_FAILED_TITLE, history_log};
pub use save::{autosave_now, tick};
pub(crate) use save::{history_log_for_save, history_log_save_ended, history_log_save_prepared, history_log_save_starts, history_log_saved};
pub(crate) use save::{save_preferences, write_preferences};
pub(crate) use scratch_launch::{command_of as scratch_launch_command, take as take_scratch_launch, waiting as scratch_launch_waiting};
pub use shortcuts::{open as open_shortcuts, recording, shortcuts_open, show as show_shortcuts};
pub use startup::load;
pub(crate) use startup::{on_recovery_event, remember_rulers};

// Test modules stay after the production code: the prefs_usage test reads each file up to
// its first `#[cfg(test)] mod`.
#[cfg(test)]
mod agents_tests;
#[cfg(test)]
mod cursors_tooltips_tests;
#[cfg(test)]
mod menus_panel_menus_tests;
#[cfg(test)]
mod menus_search_tests;
#[cfg(test)]
mod menus_tab_tests;
#[cfg(test)]
mod menus_tree_tests;
#[cfg(test)]
mod modal_backdrop_tests;
#[cfg(test)]
mod recovery_tests;

#[cfg(test)]
mod menu_set_tests;
#[cfg(test)]
mod shortcut_capture_tests;
#[cfg(test)]
mod shortcut_categories_tests;
#[cfg(test)]
mod shortcut_match_case_tests;
#[cfg(test)]
mod shortcut_menu_key_rules_tests;
#[cfg(test)]
mod shortcut_menu_tree_tests;
#[cfg(test)]
mod shortcut_panel_menus_tests;
#[cfg(test)]
mod shortcut_set_tests;
#[cfg(test)]
mod shortcut_summarize_tests;
#[cfg(test)]
mod shortcut_taskspaces_tests;
#[cfg(test)]
mod shortcut_tool_key_rules_tests;
#[cfg(test)]
mod shortcut_tools_order_tests;
#[cfg(test)]
mod shortcut_undo_tests;
#[cfg(test)]
mod shortcut_use_default_tests;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tooltips_off_tests;

#[cfg(test)]
mod export_page_tests;
#[cfg(test)]
mod grid_unit_conversion_tests;

#[cfg(test)]
mod presentation_labels_tests;

#[cfg(test)]
mod workspace_page_tests;

#[cfg(test)]
mod prev_next_search_tests;

#[cfg(test)]
mod prev_next_alt_keys_tests;

#[cfg(test)]
mod enter_confirms_tests;
#[cfg(test)]
mod search_escape_tests;
#[cfg(test)]
mod search_field_place_tests;
#[cfg(test)]
mod search_results_tests;
#[cfg(test)]
mod search_suggestion_keys_tests;

#[cfg(test)]
mod large_tabs_preview_tests;

#[cfg(test)]
mod units_rulers_column_units_tests;
#[cfg(test)]
mod units_rulers_layout_tests;
#[cfg(test)]
mod units_rulers_ranges_ui_tests;
