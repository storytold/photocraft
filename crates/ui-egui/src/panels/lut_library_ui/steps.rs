//! Pieces of the LUT list's frame, kept out of `browser` so each reads on its own: watching the
//! library for files added by hand, the keyboard cursor, and the canvas preview.

use egui::{Id, Key, Modifiers, Ui};
use photocraft_doc::LayerId;
use photocraft_engine::lut_library::{LutLibrary, LutLibraryExt};
use serde_json::json;

use super::rows::{self, Row, Source};
use super::scans::Scans;
use super::{Pick, memory, pick_of, remember};
use crate::PhotocraftApp;

/// Files added or removed by hand show up without a restart. The check lists the whole library, so
/// a worker thread does it; this thread only starts it (every two seconds) and reads the answer.
pub(super) fn watch_hand_edits(app: &mut PhotocraftApp, ui: &Ui, scans: &Scans) {
    let Some(root) = app.session.lut_library().map(|lib| lib.root().to_path_buf()) else { return };
    let Some(l) = rows::listing(app, ui) else { return };
    if scans.take_stale(l.rev) {
        let _ = app.run("lut.rescan", json!({}));
    }
    let (now, scan_id) = (ui.input(|i| i.time), Id::unique("lutlib-scan"));
    if now - memory::<f64>(ui, scan_id).unwrap_or(0.0) > 2.0 {
        remember(ui, scan_id, now);
        scans.start_stale_check(ui.ctx(), root, l.rev, l.packs.clone());
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_secs(2));
}

/// The keyboard cursor: its LUT's key and the row it is on (a LUT can be listed twice).
pub(super) struct Cursor {
    pub(super) key: String,
    pub(super) row: usize,
}

/// Up / Down move `cursor` through the LUTs, Enter picks its LUT, Esc drops it. Returns the pick
/// and the row to scroll to.
pub(super) fn keys(
    ui: &Ui,
    rows: &[Row],
    src: &Source,
    applied: Option<&String>,
    cursor: &mut Cursor,
    lib: Option<&LutLibrary>,
) -> (Option<Pick>, Option<usize>) {
    let (down, up, enter, esc) = ui.input_mut(|i| {
        (
            i.consume_key(Modifiers::NONE, Key::ArrowDown),
            i.consume_key(Modifiers::NONE, Key::ArrowUp),
            i.consume_key(Modifiers::NONE, Key::Enter),
            i.consume_key(Modifiers::NONE, Key::Escape),
        )
    });
    if esc {
        cursor.key.clear();
    }
    let mut scroll_to = None;
    if down || up {
        let selectable: Vec<(usize, String)> = rows.iter().enumerate().filter_map(|(i, r)| src.key_of(r).map(|k| (i, k))).collect();
        // From the applied LUT, start at its row in the pack (the last one) rather than in Recent.
        let base = if cursor.key.is_empty() {
            selectable.iter().rposition(|(_, k)| Some(k) == applied)
        } else {
            selectable.iter().position(|(i, k)| *i == cursor.row && *k == cursor.key).or_else(|| selectable.iter().position(|(_, k)| *k == cursor.key))
        };
        let next = match (base, down) {
            (Some(p), true) => p + 1,
            (Some(p), false) => p.saturating_sub(1),
            (None, true) => 0,
            (None, false) => selectable.len().saturating_sub(1),
        };
        if let Some((i, k)) = selectable.get(next.min(selectable.len().saturating_sub(1))) {
            cursor.key = k.clone();
            cursor.row = *i;
            scroll_to = Some(*i);
        }
    }
    let pick = if enter && !cursor.key.is_empty() { rows.get(cursor.row).and_then(|r| pick_of(r, src, lib)) } else { None };
    (pick, scroll_to)
}

/// Show `preview` on the canvas for `layer` (no history), or end the list's earlier preview of it.
/// The frame is kept so `end_stale_preview` can end it once the list stops being drawn.
pub(super) fn show_preview(app: &mut PhotocraftApp, ui: &Ui, layer: LayerId, preview: Option<&Pick>) {
    let key = Id::unique("lutlib-previewing");
    let previewing: (u64, u64) = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    if let Some(p) = preview {
        app.live_adjust = Some((layer, p.params()));
        let frame = ui.ctx().cumulative_frame_nr();
        ui.ctx().data_mut(|d| d.insert_temp(key, (layer.0, frame)));
    } else if previewing.0 == layer.0 {
        if app.live_adjust.as_ref().is_some_and(|(l, _)| *l == layer) {
            app.live_adjust = None;
        }
        ui.ctx().data_mut(|d| d.insert_temp(key, (0u64, 0u64)));
    }
}
