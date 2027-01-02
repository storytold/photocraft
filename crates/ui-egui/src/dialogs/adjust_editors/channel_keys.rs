//! Photoshop's Alt+2 to Alt+6 in a Levels or Curves layer's Properties panel: each picks the Channel select's entry
//! at its position (Alt+2 the composite, Alt+3 Red, Alt+4 Green, Alt+5 Blue).
//!
//! Those keys are the application's `tools.smoothing.N` commands (`opacity_keys`), which set a painting tool's
//! Smoothing. While the Properties panel shows a Levels or Curves layer's editor, docked or in its own window, they pick
//! its channel instead, wherever key focus is; otherwise they keep setting Smoothing. One command per key keeps one
//! binding: rebinding it in Keyboard Shortcuts moves both, and the Channel select shows the key it has. The Image ›
//! Adjustments dialogs run the framework's own `ToneChannelCommands`, which win inside the modal. While a text field
//! has the keys, Alt chords stay with its text.

use std::sync::LazyLock;

use craft::ui::runtime::commands::CommandRef;
use photocraft_engine::adjust_params;

use super::is_gray;
use super::values;
use crate::PhotocraftApp;

/// The digits of the keys, in entry order: Alt+2 picks the first entry.
const DIGITS: [u8; 5] = [2, 3, 4, 5, 6];

/// The commands of the keys, in entry order, for the panel's Channel select to show their keys.
pub(crate) fn commands() -> &'static [CommandRef] {
    static REFS: LazyLock<Vec<CommandRef>> = LazyLock::new(|| DIGITS.iter().map(|d| CommandRef::new(format!("tools.smoothing.{d}"))).collect());
    &REFS
}

/// How many entries the Channel select of the layer the Properties panel shows has, while the panel shows the controls
/// of a Levels or Curves layer, docked or floating; `None` otherwise: behind another tab, in a hidden dock, or on the
/// layer's mask page. An idle panel draws no pass of its own, so its record's pass is no test here.
fn shown_entries(app: &PhotocraftApp) -> Option<usize> {
    if !crate::panels::properties_shown_last_frame(app.ctx()) {
        return None;
    }
    let (layer, adj) = crate::panels::properties_adjustment(app)?;
    if app.adjust_session.as_ref()?.layer != layer || !matches!(photocraft_engine::commands::adjustment_kind(adj), "levels" | "curves") {
        return None;
    }
    let mode = app.session.active()?.doc.mode;
    Some(values::tone_channels(adjust_params::default_space(mode), is_gray(mode), None).len())
}

/// Takes the Alt+`digit` key when the Properties panel shows a Levels or Curves editor: shows the entry it picks, and
/// takes one past the list without changing anything. False when the panel shows no such editor, or for a digit that
/// picks no entry, so the key sets Smoothing.
pub(crate) fn pick(app: &mut PhotocraftApp, digit: u8) -> bool {
    let Some(at) = DIGITS.iter().position(|d| *d == digit) else { return false };
    let Some(len) = shown_entries(app) else { return false };
    let shown_in = match app.adjust_session.as_mut() {
        Some(record) if at < len => {
            record.channel = at;
            Some(record.shown_in)
        }
        _ => None,
    };
    // The fired key renews the panel's content version (`shortcut_dispatch::run_fired`), so its next pass runs the
    // body again: in its own window when it floats, and in the main window's pass, which draws a floating panel's
    // window.
    if let Some(viewport) = shown_in {
        app.ctx().request_repaint_of(egui::ViewportId::ROOT);
        app.ctx().request_repaint_of(viewport);
    }
    true
}
