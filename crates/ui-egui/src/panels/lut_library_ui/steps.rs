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

/// Files added or removed by hand show up without a restart, and a favourite or recent entry whose
/// file went while the list was closed is dropped. The check lists the whole library, so a worker
/// thread does it; this thread only starts it (every two seconds) and reads the answer.
pub(super) fn watch_hand_edits(app: &mut PhotocraftApp, ui: &Ui, scans: &Scans) {
    let Some(root) = app.session.lut_library().map(|lib| lib.root().to_path_buf()) else { return };
    let Some(l) = rows::listing(app, ui) else { return };
    if scans.take_stale(l.rev) {
        let _ = app.run("lut.rescan", json!({}));
    }
    let (now, scan_id) = (ui.input(|i| i.time), Id::unique("lutlib-scan"));
    if now - memory::<f64>(ui, scan_id).unwrap_or(0.0) > 2.0 {
        remember(ui, scan_id, now);
        let marked = app.session.lut_library().map(|lib| [lib.favorites(), lib.recent()].concat()).unwrap_or_default();
        scans.start_stale_check(ui.ctx(), root, l.rev, l.packs.clone(), marked);
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_secs(2));
}

/// The keyboard cursor: its LUT's key and the row it is on (a LUT can be listed twice).
pub(super) struct Cursor {
    pub(super) key: String,
    pub(super) row: usize,
}

/// The row `key` is on now: `row` when it is still there, else the nearest row with that key (the
/// rows above changed, for example a Favorites or Recent entry was added), else `None`.
fn relocate(keys: &[Option<String>], key: &str, row: usize) -> Option<usize> {
    let has = |i: &usize| keys.get(*i).and_then(Option::as_deref) == Some(key);
    if has(&row) {
        return Some(row);
    }
    (0..keys.len()).filter(has).min_by_key(|i| i.abs_diff(row))
}

impl Cursor {
    /// Follow the cursor's LUT to the row it is on in this frame's `rows`, or drop the cursor when
    /// the LUT is no longer listed. Call it before anything reads `row`.
    pub(super) fn reconcile(&mut self, rows: &[Row], src: &Source) {
        if self.key.is_empty() {
            return;
        }
        let keys: Vec<Option<String>> = rows.iter().map(|r| src.key_of(r)).collect();
        match relocate(&keys, &self.key, self.row) {
            Some(row) => self.row = row,
            None => self.key.clear(),
        }
    }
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

#[cfg(test)]
mod tests {
    use super::relocate;

    fn keys(names: &[&str]) -> Vec<Option<String>> {
        names.iter().map(|n| (!n.is_empty()).then(|| (*n).to_string())).collect()
    }

    #[test]
    fn the_cursor_follows_its_lut_when_rows_are_added_above_it() {
        let before = keys(&["none", "", "", "a", "b", "c", "d"]);
        assert_eq!(relocate(&before, "c", 5), Some(5));
        // Starring `a` adds a Favorites header and a second row for `a` above the pack.
        let after = keys(&["none", "", "a", "", "", "a", "b", "c", "d"]);
        assert_eq!(after[5].as_deref(), Some("a"), "the old row now holds another LUT");
        assert_eq!(relocate(&after, "c", 5), Some(7));
        // A LUT listed twice keeps the cursor on the row nearest to where it was.
        let starred = keys(&["none", "", "c", "", "", "a", "b", "c", "d"]);
        assert_eq!(relocate(&starred, "c", 5), Some(7));
        assert_eq!(relocate(&after, "gone", 5), None);
    }
}
