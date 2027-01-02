//! Window › Brush Settings (F5) and Window › Brushes: Photoshop's brush panels, drawn by the dock.
//!
//! Brush Settings: the section list with enable boxes on the left (clicking a controls section
//! shows and enables it; the last five rows only toggle), the selected section's controls on the right (see [`crate::brush_sections`]),
//! and a live stroke preview strip below, rendered with the real brush engine and cached on the
//! settings (it re-renders only when they change). Brushes ([`brushes`]): the presets in
//! collapsible groups with tip thumbnails and stroke previews, a size field and a search field.
//!
//! The panels never write the session brush themselves: each frame's edits become one
//! `tools.setBrush` call carrying only the changed fields (Rule 1), so the journal, the control
//! channel and the MCP server see exactly what the panel did and can do the same. A drag's calls
//! share a `coalesce` key, so a whole gesture is one journal entry ([`commit_keyed`]).
//!
//! The lock beside a section name keeps that section's settings when another preset is picked
//! (`locks` in the brush, applied by the engine).

use craft::ui::contract::CommandSet;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_engine::BrushSettings;
use photocraft_engine::paint;
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

pub(crate) mod brushes;
pub(crate) mod export;

pub use crate::brush_preview::{preview_pixels, preview_sig};
pub use photocraft_engine::brush_cmds::brush_patch;

/// Sections in Photoshop's order. The bool says whether the section has an enable box.
pub const SECTIONS: [(&str, bool); 13] = [
    ("Brush Tip Shape", false),
    ("Shape Dynamics", true),
    ("Scattering", true),
    ("Texture", true),
    ("Dual Brush", true),
    ("Color Dynamics", true),
    ("Transfer", true),
    ("Brush Pose", true),
    ("Noise", true),
    ("Wet Edges", true),
    ("Build-up", true),
    ("Smoothing", true),
    ("Protect Texture", true),
];

/// The final five entries are switches, not sections with a properties pane.
pub(super) const CHECKBOX_ONLY_START: usize = 8;

/// Whether `tool` uses none of Brush Settings: the Move tool paints nothing (#27445), and Color Replacement and Spot
/// Healing take only the size and tip values of their options bar (#28358). The whole panel is greyed: every check box
/// clear, every value field and the stroke preview empty. The stored brush stays.
pub(super) fn no_brush_settings(tool: crate::state::Tool) -> bool {
    use crate::state::Tool;
    matches!(tool, Tool::Move | Tool::ColorReplacement | Tool::SpotHealing)
}

/// Whether Brush Settings page `i` is live for `tool`, with `eraser_mode` the Eraser's Mode and `bitmap` whether the
/// active document is in Bitmap mode. A greyed page's name is dimmed and its check box and lock take no input.
///
/// - The tools of [`no_brush_settings`] grey every page.
/// - The Mixer Brush greys Dual Brush, Color Dynamics, Noise and Wet Edges.
/// - The Eraser greys Color Dynamics and Wet Edges in Brush mode (#27445), Build-up too in Pencil mode, and every page
///   in Block mode, which erases a fixed square (#25421).
/// - The Clone Stamp greys Color Dynamics and Smoothing, the Pencil Wet Edges, and the Brush Wet Edges in a Bitmap
///   document (#27445).
/// - The Pencil, Art History Brush, Background Eraser, Blur, Sharpen, Smudge and Healing Brush grey Build-up (#25420).
///
/// Other tools keep every page live. Stored flags are unchanged either way.
pub(super) fn section_usable(tool: crate::state::Tool, eraser_mode: &str, bitmap: bool, i: usize) -> bool {
    use crate::state::Tool;
    if no_brush_settings(tool) {
        return false;
    }
    match (tool, eraser_mode) {
        (Tool::Eraser, "block") => false,
        (Tool::MixerBrush, _) => !matches!(i, 4 | 5 | 8 | 9),
        (Tool::Eraser, "pencil") => !matches!(i, 5 | 9 | 10),
        (Tool::Eraser, _) => !matches!(i, 5 | 9),
        (Tool::CloneStamp, _) => !matches!(i, 5 | 11),
        (Tool::Pencil, _) => !matches!(i, 9 | 10),
        (Tool::ArtHistoryBrush | Tool::BackgroundEraser | Tool::Blur | Tool::Sharpen | Tool::Smudge | Tool::Healing, _) => i != 10,
        (Tool::Brush, _) => !(bitmap && i == 9),
        _ => true,
    }
}

/// Whether Brush Settings page `i` shows its box clear whatever its stored flag: Build-up for the Pencil (whose
/// strokes ignore it) and in the Eraser's Pencil mode, and every page in its Block mode (#25421) and with the tools of [`no_brush_settings`].
/// The flag itself is kept, so a tool or mode that uses the page shows it again.
pub(super) fn section_cleared(tool: crate::state::Tool, eraser_mode: &str, i: usize) -> bool {
    match (tool, eraser_mode) {
        (crate::state::Tool::Eraser, "pencil") => i == 10,
        (crate::state::Tool::Eraser, "block") => true,
        (crate::state::Tool::Pencil, _) => i == 10,
        _ => no_brush_settings(tool),
    }
}

/// Whether the active document is in Bitmap mode, where the Brush has no Wet Edges ([`section_usable`]).
pub(super) fn bitmap_document(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Bitmap)
}

/// The enable flag behind section `i` (None for Brush Tip Shape).
pub fn section_flag(b: &mut BrushSettings, i: usize) -> Option<&mut bool> {
    Some(match i {
        1 => &mut b.shape_dynamics.enabled,
        2 => &mut b.scattering.enabled,
        3 => &mut b.texture.enabled,
        4 => &mut b.dual_brush.enabled,
        5 => &mut b.color_dynamics.enabled,
        6 => &mut b.transfer.enabled,
        7 => &mut b.pose.enabled,
        8 => &mut b.noise,
        9 => &mut b.wet_edges,
        10 => &mut b.build_up,
        11 => &mut b.smoothing.enabled,
        12 => &mut b.protect_texture,
        _ => return None,
    })
}

/// The lock behind section `i` (every section but Brush Tip Shape has one, as in Photoshop).
pub fn section_lock(b: &mut BrushSettings, i: usize) -> Option<&mut bool> {
    let l = &mut b.locks;
    Some(match i {
        1 => &mut l.shape_dynamics,
        2 => &mut l.scattering,
        3 => &mut l.texture,
        4 => &mut l.dual_brush,
        5 => &mut l.color_dynamics,
        6 => &mut l.transfer,
        7 => &mut l.pose,
        8 => &mut l.noise,
        9 => &mut l.wet_edges,
        10 => &mut l.build_up,
        11 => &mut l.smoothing,
        12 => &mut l.protect_texture,
        _ => return None,
    })
}

/// Send the panel's edits (`before` → `after`) through `tools.setBrush`.
pub fn commit(app: &mut PhotocraftApp, before: &BrushSettings, after: &BrushSettings) {
    send(app, before, after, None);
}

/// [`commit`] as part of an edit gesture: every call of one gesture carries the same `coalesce`
/// `key` (from `crate::history_keys::coalesce` of the edit event; `None` for a step of its own), so
/// the engine journals the gesture as a single `tools.setBrush` (Rule 1: one command per gesture).
pub(crate) fn commit_keyed(app: &mut PhotocraftApp, before: &BrushSettings, after: &BrushSettings, key: Option<String>) {
    send(app, before, after, key);
}

fn send(app: &mut PhotocraftApp, before: &BrushSettings, after: &BrushSettings, key: Option<String>) -> bool {
    if before == after {
        return false;
    }
    let patch = brush_patch(before, after);
    if patch.as_object().is_some_and(Map::is_empty) {
        return false;
    }
    let mut p = json!({ "brush": patch });
    if let Some(k) = key {
        p["coalesce"] = json!(k);
    }
    if let Err(e) = app.run("tools.setBrush", p) {
        app.ui.status = e;
    }
    true
}

/// Group label for presets saved without a group.
pub const UNGROUPED: &str = photocraft_engine::brush_key_cmds::UNGROUPED;

/// A fresh "Brush N" name.
pub(crate) fn new_preset_name(presets: &[paint::BrushPreset]) -> String {
    // The same case-insensitive lookup saving uses: "Brush 1" next to "brush 1" would replace it.
    (1..).map(|n| format!("Brush {n}")).find(|n| paint::presets::find(presets, n).is_none()).unwrap_or_else(|| "Brush".into())
}

pub(crate) fn run_or_status(app: &mut PhotocraftApp, id: &str, p: Value) {
    if let Err(e) = app.run(id, p) {
        app.ui.status = e;
    }
}

/// Clear brush controls: turns off every section except Smoothing and resets their options
/// to the defaults (Photoshop), keeping locked sections intact.
pub fn clear_brush_controls(current: &BrushSettings) -> BrushSettings {
    let mut b = current.clone();
    let d = BrushSettings::default();
    let l = &current.locks;
    if !l.shape_dynamics {
        b.shape_dynamics = d.shape_dynamics;
    }
    if !l.scattering {
        b.scattering = d.scattering;
    }
    if !l.texture {
        b.texture = d.texture;
    }
    if !l.dual_brush {
        b.dual_brush = d.dual_brush;
    }
    if !l.color_dynamics {
        b.color_dynamics = d.color_dynamics;
    }
    if !l.transfer {
        b.transfer = d.transfer;
    }
    if !l.pose {
        b.pose = d.pose;
    }
    if !l.noise {
        b.noise = d.noise;
    }
    if !l.wet_edges {
        b.wet_edges = d.wet_edges;
    }
    if !l.build_up {
        b.build_up = d.build_up;
        b.build_up_rate = d.build_up_rate;
    }
    if !l.protect_texture {
        b.protect_texture = d.protect_texture;
    }
    b
}

/// `current` with every lock open and each section that was locked as `preset`, the current preset's brush, has it
/// (#27457). Smoothing stays the tool's, as when a preset is picked. Without a preset, or while its library is still
/// loading, the sections keep their settings.
fn reset_locked_sections(current: &BrushSettings, preset: Option<&BrushSettings>) -> BrushSettings {
    let mut b = current.clone();
    b.locks = photocraft_paint::brush::SectionLocks::default();
    let Some(mut p) = preset.cloned() else { return b };
    // The Dual Brush tip keeps its size relative to the brush, as when the preset is picked.
    p.resize_with_dual_brush(current.size);
    let l = &current.locks;
    if l.shape_dynamics {
        b.shape_dynamics = p.shape_dynamics.clone();
    }
    if l.scattering {
        b.scattering = p.scattering.clone();
    }
    if l.texture {
        b.texture = p.texture.clone();
    }
    if l.dual_brush {
        b.dual_brush = p.dual_brush.clone();
    }
    if l.color_dynamics {
        b.color_dynamics = p.color_dynamics.clone();
    }
    if l.transfer {
        b.transfer = p.transfer.clone();
    }
    if l.pose {
        b.pose = p.pose.clone();
    }
    if l.noise {
        b.noise = p.noise;
    }
    if l.wet_edges {
        b.wet_edges = p.wet_edges;
    }
    if l.build_up {
        b.build_up = p.build_up;
        b.build_up_rate = p.build_up_rate;
    }
    if l.protect_texture {
        b.protect_texture = p.protect_texture;
    }
    b
}

/// Copy the current brush's Texture settings to other painting tools that have Texture enabled.
pub fn copy_texture_to_other_tools(app: &mut PhotocraftApp) {
    let texture = app.session.tools.brush.texture.clone();
    for (_, brush) in &mut app.ui.tool_brushes {
        if brush.texture.enabled {
            brush.texture = texture.clone();
        }
    }
}

/// The rows of the Brush Settings panel menu that are the panel's own; the dock adds Close and
/// the group rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "brushSettingsPanel")]
pub(crate) enum BrushSettingsCommand {
    /// Open the New Brush Preset dialog.
    #[command(label = "New Brush Preset…")]
    NewPreset,
    /// Turn off every unlocked section except Smoothing and reset its options.
    #[command(label = "Clear Brush Controls")]
    ClearControls,
    /// Unlock every section and put the locked ones except Smoothing back to the current preset.
    #[command(label = "Reset All Locked Settings")]
    ResetLocks,
    /// Copy the Texture settings to the other tools that have Texture on.
    #[command(label = "Copy Texture to Other Tools")]
    CopyTexture,
}

/// The Brush Settings panel menu's rows (pn.PC12), in production's order.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    let row = |command: BrushSettingsCommand| PanelRow::Command(CommandRef::from(command));
    vec![
        row(BrushSettingsCommand::NewPreset),
        PanelRow::Separator,
        row(BrushSettingsCommand::ClearControls),
        row(BrushSettingsCommand::ResetLocks),
        row(BrushSettingsCommand::CopyTexture),
    ]
}

/// What the menu's commands may do now: New needs a tool with a brush preset (#28237), Reset needs a lock, Copy Texture needs Texture on.
pub(crate) fn command_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    let brush = &app.session.tools.brush;
    vec![
        (CommandRef::from(BrushSettingsCommand::NewPreset), CommandState::new().enabled(crate::paint_mouse::has_brush_preset(app))),
        (CommandRef::from(BrushSettingsCommand::ResetLocks), CommandState::new().enabled(brush.locks != photocraft_paint::brush::SectionLocks::default())),
        (CommandRef::from(BrushSettingsCommand::CopyTexture), CommandState::new().enabled(brush.texture.enabled)),
    ]
}

/// What [`command_states`] reads.
#[derive(craft::ui::contract::MemoProps)]
struct StatesFacts<'a> {
    brush: &'a craft::ui::contract::Tracked<BrushSettings>,
    has_preset: bool,
}

/// [`command_states`], derived from [`StatesFacts`].
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let facts = StatesFacts { brush: &app.session.tools.brush, has_preset: crate::paint_mouse::has_brush_preset(app) };
    crate::app::framework::derived_states(app, name, &facts, || command_states(app))
}

/// Runs a fired menu command; false for a command this panel does not own.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(command) = BrushSettingsCommand::from_ref(command) else { return false };
    match command {
        // Every way of making a preset opens the dialog, which names it and says what it captures.
        BrushSettingsCommand::NewPreset => {
            let _ = crate::brush_preset_dialog::open(app, None);
        }
        BrushSettingsCommand::ClearControls => {
            let before = (*app.session.tools.brush).clone();
            let cleared = clear_brush_controls(&before);
            commit(app, &before, &cleared);
        }
        BrushSettingsCommand::ResetLocks => {
            let tools = &app.session.tools;
            let preset = tools.current_preset_index().and_then(|i| tools.presets.get(i)).map(|p| &p.brush);
            let before = (*tools.brush).clone();
            let after = reset_locked_sections(&before, preset);
            if before != after {
                let mut patch = brush_patch(&before, &after);
                // `brush_patch` names no pattern id that is gone, and the picker would keep showing the old pattern.
                if before.texture.pattern_id.is_some() && after.texture.pattern_id.is_none() {
                    patch["texture"]["patternId"] = Value::Null;
                }
                run_or_status(app, "tools.setBrush", json!({ "brush": patch }));
            }
        }
        BrushSettingsCommand::CopyTexture => copy_texture_to_other_tools(app),
    }
    true
}

#[cfg(test)]
#[path = "brush_settings_reset_locked_tests.rs"]
mod brush_settings_reset_locked_tests;
#[cfg(test)]
mod brushes_delete_key_tests;
#[cfg(test)]
mod brushes_drop_group_tests;
#[cfg(test)]
mod brushes_empty_area_menu_tests;
#[cfg(test)]
mod brushes_inline_rename_tests;
#[cfg(test)]
mod brushes_search_group_tests;
#[cfg(test)]
mod brushes_view_remembered_tests;
#[cfg(test)]
mod new_preset_enabled_tests;

#[cfg(test)]
mod last_painting_tool_tests;
#[cfg(test)]
mod tests;
