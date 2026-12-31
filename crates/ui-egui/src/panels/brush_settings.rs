//! The Brush Settings tab on the framework's `BrushSettingsPanel`: the section list, the shown
//! section's controls (`brush_sections`) and the stroke strip.

use craft::draw::ui::brush_settings::{BrushSection, BrushSectionEvent, BrushSettingsPanel, BrushStrokeStrip, StripImage};
use craft::ui::contract::{Bind, ShowContainer as _};
use craft::ui::layout_components::Stack;
use craft::ui::primitives::Revision;
use photocraft_engine::BrushSettings;

use super::brush_panel::brushes::{BrushKey, preset_params};
use super::brush_panel::{CHECKBOX_ONLY_START, SECTIONS, bitmap_document, no_brush_settings, section_cleared, section_flag, section_lock, section_usable};
use super::brush_sections::SectionOut;
use super::brush_settings_events::{apply_action, apply_section_events};
use super::{brush_preview, brush_sections};
use crate::PhotocraftApp;
use crate::state::Tool;
use crate::theme::Tokens;

const SHAPE_DYNAMICS: usize = 1;
const TRANSFER: usize = 6;

/// The section rows for `brush`: switches from [`CHECKBOX_ONLY_START`], an enable box and a lock
/// on every section but Brush Tip Shape. A section `tool` (with `eraser_mode`, the Eraser's Mode,
/// and `bitmap`, a Bitmap document) does not use shows greyed and takes no input, and some show their box clear; the stored flag
/// and lock stay ([`section_usable`], [`section_cleared`]).
fn sections(brush: &mut BrushSettings, pressure_size: bool, pressure_opacity: bool, tool: Tool, eraser_mode: &str, bitmap: bool) -> Vec<BrushSection<usize>> {
    (0..SECTIONS.len())
        .map(|i| {
            let name = tl!(SECTIONS[i].0);
            let cleared = section_cleared(tool, eraser_mode, i);
            let on = section_flag(brush, i).map(|flag| !cleared && (*flag || (i == SHAPE_DYNAMICS && pressure_size) || (i == TRANSFER && pressure_opacity)));
            let row = match (i >= CHECKBOX_ONLY_START, on) {
                (true, on) => BrushSection::switch(i, name, on.unwrap_or(false)),
                (false, Some(on)) => BrushSection::pane(i, name).enabled(on),
                (false, None) => BrushSection::pane(i, name),
            }
            .available(section_usable(tool, eraser_mode, bitmap, i));
            match section_lock(brush, i) {
                Some(lock) => row.locked(*lock),
                None => row,
            }
        })
        .collect()
}

pub(super) fn brush_settings(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    brush_sections::note_preset_change(app);
    let ctx = ui.ctx().clone();
    let text = Tokens::get(&ctx).text;
    let before = (*app.session.tools.brush).clone();
    let mut brush = before.clone();
    // Older UI state and control clients could select any of the 13 entries. Switch rows have
    // no pane, so those selections recover to Brush Tip Shape.
    if app.ui.brush_section >= CHECKBOX_ONLY_START {
        app.ui.brush_section = 0;
    }
    let tool = app.ui.tool;
    let pressure_size = brush_sections::pressure_toggles_shown(tool) && brush.pressure_size;
    let pressure_opacity = brush_sections::pressure_toggles_shown(tool) && brush.pressure_opacity;
    let eraser_mode = app.ui.tool_options.eraser_mode.clone();
    let bitmap = bitmap_document(app);
    let rows = sections(&mut brush, pressure_size, pressure_opacity, tool, &eraser_mode, bitmap);
    // A tool that uses none of the settings has no stroke to preview.
    let no_stroke = no_brush_settings(tool);
    let can_update =
        app.session.tools.current_preset.as_deref().is_some_and(|name| app.session.tools.presets.iter().any(|p| p.name.eq_ignore_ascii_case(name)));
    // The section is bound through a copy so the pane closure can borrow the whole app.
    let mut section = app.ui.brush_section;
    // A frame can run the pane twice and egui gives a frame's input events to the first pass only: the reports of
    // every pass add up. The framework panel greys out the pane of a section that is off.
    let mut reported = SectionOut::default();
    let pencil = tool == Tool::Pencil;
    // The stack's body can run twice in a pass, so each run builds its own panel. It fills its group's room, so the
    // pane scrolls and the strip with its buttons stays in view in a short group.
    let mut effective = before.clone();
    if !no_stroke {
        effective.shape_dynamics.enabled |= pressure_size;
        effective.transfer.enabled |= pressure_opacity;
    }
    let shown = brush_preview::strip_brush(&effective, app.stylus.pen_seen());
    let out = Stack::new().fill().show(ui, |ui, _| {
        let strip = BrushStrokeStrip::new(
            tl!("Stroke preview"),
            Revision::of(&(brush_preview::preview_sig(&shown), text, no_stroke, pencil)),
            StripImage::new(|size| {
                if no_stroke {
                    egui::ColorImage::filled(size, egui::Color32::TRANSPARENT)
                } else if pencil {
                    brush_preview::stroke_image(&brush_preview::pencil_brush(&shown), size, text)
                } else {
                    brush_preview::stroke_image(&shown, size, text)
                }
            }),
        );
        let panel = BrushSettingsPanel::new(tl!("Brush Settings"), &rows, Bind::bound(&mut section))
            .link_row()
            .strip(strip)
            .new_available(crate::paint_mouse::has_brush_preset(app));
        let panel = if can_update { panel.can_update() } else { panel };
        panel.show(ui, |ui, _, section| {
            // A page the tool or mode does not use stays greyed even when it was selected before the tool or mode
            // changed (the pane only greys itself while its own box is clear, and Brush Tip Shape has no box). The
            // Mixer Brush's retained panes keep taking input, as before.
            if tool != Tool::MixerBrush && !section_usable(tool, &eraser_mode, bitmap, *section) {
                ui.disable();
            }
            reported.merge(brush_sections::section_body(app, ui, &mut brush, *section, tool));
        })
    });
    app.ui.brush_section = section;
    if let Some(alert) = &reported.out_of_range {
        crate::tools::option_cells::range_alert(app, ui, alert);
    }
    if let Some((name, nth)) = reported.picked.as_ref().and_then(BrushKey::preset_name) {
        super::brush_panel::run_or_status(app, "brush.presets.setCurrent", preset_params(name, nth));
    }
    if let Some(mut out) = out.inner {
        // The bar controls effective Transfer while the toggle is on. Keep the stored checkbox
        // intact so turning pressure off immediately restores the preset's Transfer setting.
        if pressure_opacity {
            out.sections.retain(|event| !matches!(event, BrushSectionEvent::Enable { key: TRANSFER, .. }));
        }
        if pressure_size {
            out.sections.retain(|event| !matches!(event, BrushSectionEvent::Enable { key: SHAPE_DYNAMICS, .. }));
        }
        if apply_section_events(&mut brush, &mut app.ui.brush_section, out.sections) {
            let _ = crate::menus::invoke(app, &ctx, "window.panel.brushes", serde_json::json!({}));
        }
        if let Some(action) = out.action {
            apply_action(app, &mut brush, action);
        }
    }
    super::brush_panel::commit_keyed(app, &before, &brush, reported.key);
}

#[cfg(test)]
#[path = "brush_settings_rows_per_tool_tests.rs"]
mod brush_settings_rows_per_tool_tests;

#[cfg(test)]
#[path = "brush_settings_invalid_entry_alert_tests.rs"]
mod brush_settings_invalid_entry_alert_tests;

#[cfg(test)]
#[path = "brush_settings_pencil_preview_tests.rs"]
mod brush_settings_pencil_preview_tests;
