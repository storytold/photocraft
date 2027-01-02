//! The History panel: the framework's `HistoryPanel` over the active document's snapshots and
//! states. This module builds its rows and maps its events to engine commands.

use craft::behavior::IconId;
use craft::ui::patterns::panels::{HistoryEvent, HistoryFooter, HistoryKey, HistoryPanel, HistoryRow};
use craft::ui::primitives::textures::{ThumbSource, ThumbnailOptions, Thumbnails};

use super::{HistorySource, PhotocraftApp, json};
use crate::app::thumbs::SnapshotThumbs;

pub(super) fn history(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    forget_stale_selection(app);
    let reveal = take(app);
    let thumbnails = Thumbnails::<u64>::in_context(&ctx, "photocraft.history", ThumbnailOptions::new());
    let events = {
        let shown: &PhotocraftApp = app;
        let st = shown.session.active();
        let rows = shown_rows(shown);
        let thumbs = st.map(|st| SnapshotThumbs::new(shown, st.doc.id));
        // With no document open the panel takes no input, so its buttons stay in place, greyed (#30375).
        let mut panel = HistoryPanel::new(&rows, current_key(shown))
            .source(st.and_then(source_key))
            .can_delete(|key| can_delete(shown, key))
            .footer(footer(shown))
            .enabled(st.is_some());
        if let Some(key) = reveal {
            panel = panel.reveal(key);
        }
        if let Some(thumbs) = &thumbs {
            panel = panel.thumbnails(&thumbnails, thumbs as &dyn ThumbSource<u64>);
        }
        // The panel reports what this pass's input did; a second pass of the frame gets none.
        panel.show(ui).events
    };
    for event in events {
        apply(app, event);
    }
}

/// The rows the panel lists for the active document, from the cache while nothing they show changed.
pub(crate) fn shown_rows(app: &PhotocraftApp) -> std::sync::Arc<[HistoryRow]> {
    let Some(st) = app.session.active() else { return Vec::new().into() };
    let held = crate::type_tool::typing_mask_rows(app, st);
    app.doc_queries.history_rows(&app.session, st, held, || rows(st, held))
}

/// The panel's rows: the snapshots first (the first is the document as opened), then the states
/// oldest to newest ending with the current one, then the redo states, next redo first. A state's key is
/// its row id, which stays when the states before it go. The `held` newest states, up to the current
/// one, are left out: a Type Mask being typed holds them until its commit (#13097).
pub(crate) fn rows(st: &photocraft_engine::DocState, held: usize) -> Vec<HistoryRow> {
    let mut rows: Vec<HistoryRow> = st.snapshots().iter().map(|snap| HistoryRow::snapshot(snap.id, snap.name.clone())).collect();
    let past = st.history.past_len();
    let labels = st.history.entries().into_iter().chain(st.history.redo_labels().map(str::to_string));
    for (i, label) in labels.enumerate() {
        if i <= past && i + held > past {
            continue;
        }
        let Some(id) = st.history.row_id(i) else { continue };
        // The icon follows the engine's stable English name; only the text the panel shows is translated.
        let icon = step_icon(&label);
        // The source state a step kept (#12844) is listed last, dimmed and with its name in italics.
        rows.push(HistoryRow::state(id, step_text(&label)).icon(icon).redo(i > past).italic(st.history.is_kept_source(id)));
    }
    rows
}

/// The text a state row shows for the engine's step name `label`: the application-owned names of the Content-Aware Move
/// tool are translated (each spelled out so `cargo xtask i18n-coverage` lists it); every other name is shown as the
/// engine wrote it. Snapshot names are the user's own and never pass through here. It matches on the label text, so a
/// script that passes the same `historyName` gets the translated text too.
pub(crate) fn step_text(label: &str) -> String {
    match label {
        "Content-Aware Move Tool" => tl!("Content-Aware Move Tool").to_string(),
        "Content-Aware Move Selection" => tl!("Content-Aware Move Selection").to_string(),
        other => other.to_string(),
    }
}

/// The row shown selected: the selected snapshot, else the current state (Photoshop highlights one row). While a Type
/// Mask is typed, the state before it: the mask's own states are not listed until it commits (#13097).
pub(crate) fn current_key(app: &PhotocraftApp) -> Option<HistoryKey> {
    if let Some(id) = selected_snapshot(app) {
        return Some(HistoryKey::Snapshot(id));
    }
    state_key(app, app.session.active()?)
}

/// The row of `st`'s current state (a Type Mask being typed holds the rows after it).
fn state_key(app: &PhotocraftApp, st: &photocraft_engine::DocState) -> Option<HistoryKey> {
    let row = st.history.past_len().checked_sub(crate::type_tool::typing_mask_rows(app, st))?;
    st.history.row_id(row).map(HistoryKey::State)
}

/// The row that is the History Brush's source: the open snapshot by default (#12845).
pub(crate) fn source_key(st: &photocraft_engine::DocState) -> Option<HistoryKey> {
    match photocraft_engine::history_source_cmds::source(st)? {
        HistorySource::State(row) => st.history.row_id(row).map(HistoryKey::State),
        HistorySource::Snapshot(id) => Some(HistoryKey::Snapshot(id)),
    }
}

/// Which rows the trash takes (#5324): a snapshot always; a state never the oldest; a later (redo)
/// state only with Allow Non-Linear History, when the engine offers it.
pub(crate) fn can_delete(app: &PhotocraftApp, key: &HistoryKey) -> bool {
    let Some(st) = app.session.active() else { return false };
    match *key {
        HistoryKey::Snapshot(id) => st.snapshots().iter().any(|snap| snap.id == id),
        HistoryKey::State(id) => match st.history.row_of(id) {
            None | Some(0) => false,
            Some(row) if row > st.history.past_len() => st.history.non_linear && app.session.is_enabled("history.deleteState"),
            // The shown current row is the state before a Type Mask being typed: deleting it would drop the mask's base.
            Some(_) => crate::type_tool::typing_mask_rows(app, st) == 0,
        },
        _ => false,
    }
}

/// The footer buttons. They stay in place, as in the reference (#30375): with no document open all three show, greyed
/// by the disabled panel, and the trash always shows, greyed while the current row is one it cannot delete ([`can_delete`]:
/// only the first state, or a Type Mask being typed). With a snapshot selected it deletes that.
fn footer(app: &PhotocraftApp) -> HistoryFooter {
    let all = HistoryFooter::default().delete(true);
    if app.session.active().is_none() {
        return all.new_snapshot(true).new_document(true);
    }
    all.new_snapshot(app.session.is_enabled("history.newSnapshot")).new_document(app.session.is_enabled("history.newDocument"))
}

/// The active document and where its history stands at one moment: what [`file`] compares across a
/// command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HistoryMark {
    document: Option<photocraft_doc::DocId>,
    spot: Option<HistorySpot>,
}

/// The active document and its history spot now.
pub(crate) fn mark(app: &PhotocraftApp) -> HistoryMark {
    let st = app.session.active();
    HistoryMark { document: st.map(|st| st.doc.id), spot: st.map(history_spot) }
}

/// Called after a command ran, with the [`mark`] taken before it. When the history moved (a new step,
/// Undo, a state row) or another document came up, files the current state's row for the panel's next
/// draw, which scrolls it into view only if it is hidden (#5909). Other changes (a layer click, a
/// channel eye) and a selected snapshot leave the list where the user put it. The command dispatch
/// and the frame's job poll (`jobs_ui::tick`) call this beside `layer_reveal::file`.
pub(crate) fn file(app: &mut PhotocraftApp, before: HistoryMark) {
    if before != mark(app) && selected_snapshot(app).is_none() {
        app.ui.history_reveal = current_key(app);
    }
}

/// Where the history of every open document stands, by id: what [`moved_unseen`] compares across a
/// job that can end in a document that is not in view.
pub(crate) fn marks_all(app: &PhotocraftApp) -> Vec<(photocraft_doc::DocId, HistorySpot)> {
    app.session.documents().iter().map(|st| (st.doc.id, history_spot(st))).collect()
}

/// The documents other than the active one whose history moved since `before` (taken with
/// [`marks_all`]), with the row of their current state. A document that was not open then is left out.
pub(crate) fn moved_unseen(app: &PhotocraftApp, before: &[(photocraft_doc::DocId, HistorySpot)]) -> Vec<(photocraft_doc::DocId, HistoryKey)> {
    let shown = app.session.active().map(|st| st.doc.id);
    app.session
        .documents()
        .iter()
        .filter(|st| Some(st.doc.id) != shown)
        .filter_map(|st| {
            let (_, was) = before.iter().find(|(id, _)| *id == st.doc.id)?;
            if *was == history_spot(st) { None } else { state_key(app, st).map(|key| (st.doc.id, key)) }
        })
        .collect()
}

/// The pending reveal, for the panel's draw. The first pass of a frame takes it, so a second pass in
/// the same frame reveals nothing again, and a hidden panel reveals when it is shown again.
pub(crate) fn take(app: &mut PhotocraftApp) -> Option<HistoryKey> {
    app.ui.history_reveal.take()
}

/// Runs what the user did in the panel as engine commands. Rows that move the document and the footer's
/// buttons wait while Free Transform is open: it owns Undo (`transform_tool::intercept`), and stepping
/// the history under its box would leave it transforming pixels that changed.
pub(crate) fn apply(app: &mut PhotocraftApp, event: HistoryEvent) {
    let Some(st) = app.session.active() else { return };
    let waits = app.ui.transform.is_some();
    let selected = selected_snapshot(app);
    let past = st.history.past_len();
    // The states a Type Mask being typed holds are part of the current state (#13097).
    let held = crate::type_tool::typing_mask_rows(app, st);
    let mut snapshot_picked = None;
    let (cmd, params) = match event {
        HistoryEvent::Select(HistoryKey::State(id)) => {
            let Some(row) = st.history.row_of(id) else { return };
            if row == past || (held > 0 && row + held >= past && row <= past) {
                // The current state is already the document: clicking it only selects it.
                if selected.is_some() {
                    app.ui.history_snapshot = None;
                }
                return;
            }
            if waits {
                return;
            }
            ("history.selectState", json!({"state": row}))
        }
        HistoryEvent::Select(HistoryKey::Snapshot(id)) => {
            if waits {
                return;
            }
            snapshot_picked = Some(id);
            ("history.selectSnapshot", json!({"snapshot": id}))
        }
        HistoryEvent::SetSource(HistoryKey::State(id)) => {
            let Some(row) = st.history.row_of(id) else { return };
            ("history.setSource", json!({"state": row}))
        }
        HistoryEvent::SetSource(HistoryKey::Snapshot(id)) => ("history.setSource", json!({"snapshot": id})),
        HistoryEvent::Rename { snapshot, text, .. } => ("history.renameSnapshot", json!({"snapshot": snapshot, "name": text})),
        // With a snapshot selected the trash deletes it, as in Photoshop (#5324); otherwise it deletes
        // the current state, never the oldest.
        HistoryEvent::Delete(None) => {
            if waits {
                return;
            }
            match selected {
                // The snapshot above it becomes current (#30344).
                Some(id) => ("history.deleteSnapshot", delete_snapshot_params(app, id, true)),
                // While a Type Mask is typed the current state is the mask's: the trash waits for its commit or cancel.
                None if past > 0 && held == 0 => ("history.deleteState", json!({})),
                None => return,
            }
        }
        HistoryEvent::Delete(Some(key)) => {
            if waits || !can_delete(app, &key) {
                return;
            }
            match key {
                HistoryKey::Snapshot(id) => ("history.deleteSnapshot", delete_snapshot_params(app, id, selected == Some(id))),
                HistoryKey::State(id) => {
                    let Some(row) = st.history.row_of(id) else { return };
                    ("history.deleteState", json!({"state": row}))
                }
                _ => return,
            }
        }
        // ⌥-click opens New Snapshot (name, From) instead, as in Photoshop; with History Options ›
        // Show New Snapshot Dialog by Default a plain click does too.
        HistoryEvent::NewSnapshot { mods, .. } => {
            if waits {
                return;
            }
            if mods.alt || photocraft_engine::history_options_cmds::show_new_snapshot_dialog(&app.session) {
                crate::snapshot_dialog::open(app);
                return;
            }
            ("history.newSnapshot", json!({}))
        }
        HistoryEvent::NewDocument => {
            // Held before its picker opens, not only when the picked state runs.
            if waits || crate::retouch_ui::wait::blocks(app, "history.newDocument") {
                return;
            }
            // Keep the existing recordable command while Actions is recording. A picker
            // choice refers to this document's retained history and requires local confirmation.
            if app.session.recording.target.is_none() {
                if let Err(reason) = crate::dialogs::history_copy::open(app) {
                    app.ui.status = reason.as_str().to_owned();
                    app.ui.status_error = true;
                }
                return;
            }
            ("history.newDocument", json!({}))
        }
        _ => return,
    };
    // Waiting Remove strokes hold what would change the image under them; the status bar keeps their hint (#33029).
    if crate::retouch_ui::wait::blocks(app, waits_as(app, cmd, &params)) {
        return;
    }
    match app.run(cmd, params) {
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        // The snapshot stays selected while the document is the state the click made.
        Ok(out) => {
            if let Some(id) = snapshot_picked {
                select_snapshot(app, id);
            }
            if cmd == "history.deleteSnapshot" {
                after_delete_snapshot(app, &out);
            }
        }
    }
}

/// The params of `history.deleteSnapshot` for snapshot `id`. `selected` goes in only when the delete returns the
/// document to the snapshot above (`id` is the selected one and `history_cmds::delete_returns_to` names one). A delete
/// that only takes the snapshot off the list keeps the old form, so a step recorded from it still runs on an engine
/// without the key.
pub(crate) fn delete_snapshot_params(app: &PhotocraftApp, id: u64, selected: bool) -> serde_json::Value {
    if selected && delete_returns(app, id) { json!({"snapshot": id, "selected": true}) } else { json!({"snapshot": id}) }
}

/// Whether deleting snapshot `id` as the selected one returns the document to the snapshot above it.
fn delete_returns(app: &PhotocraftApp, id: u64) -> bool {
    app.session.active().is_some_and(|st| photocraft_engine::history_cmds::delete_returns_to(st, id).is_some())
}

/// The command whose waits `cmd` with `params` gets. Deleting the selected snapshot returns the document to the
/// snapshot above it (#30344), so it waits as a click on that snapshot does: for a drawn crop frame
/// (`crop_ui::holds_history`) and for waiting Remove strokes (`retouch_ui::wait`). Deleting another snapshot, or one the
/// engine returns from to none (`history_cmds::delete_returns_to`, such as the topmost one), moves nothing and keeps
/// its own id.
pub(crate) fn waits_as<'a>(app: &PhotocraftApp, cmd: &'a str, params: &serde_json::Value) -> &'a str {
    if cmd != "history.deleteSnapshot" || params.get("selected").and_then(serde_json::Value::as_bool) != Some(true) {
        return cmd;
    }
    let returns = params.get("snapshot").and_then(serde_json::Value::as_u64).is_some_and(|id| delete_returns(app, id));
    if returns { "history.selectSnapshot" } else { cmd }
}

/// After `history.deleteSnapshot` with `selected`: the snapshot above the deleted one is the selected row,
/// at the state its return made (#30344). Deleting the topmost snapshot selects none.
pub(crate) fn after_delete_snapshot(app: &mut PhotocraftApp, out: &serde_json::Value) {
    if let Some(id) = out.get("selected").and_then(serde_json::Value::as_u64) {
        select_snapshot(app, id);
    }
}

/// The icon of a History step, from its name.
pub(crate) fn step_icon(step: &str) -> IconId {
    IconId::new(match step {
        // A smart-filter edit carries the filter's own name ("Selective Color", "Fill Light"…), which must not pick the icon.
        s if s.starts_with("Edit Filter Effect") => "adjustments",
        s if s.contains("Brush") || s.contains("Eraser") => "brush",
        // Applying a patch or a content-aware move edits pixels; only these tools' lassos are selection steps.
        "Patch Selection" | "Content-Aware Move Selection" => "adjustments",
        // The Layers panel's controls (layer.setProps).
        "Master Opacity Change" | "Fill Opacity Change" | "Blending Change" => "layers",
        // The Layers panel's fx drag (layer.layerStyle.transferEffects).
        "Move all layer effects" | "Duplicate all layer effects" => "layers",
        s if s.contains("Layer") => "layers",
        s if s.contains("Select") || s.contains("Marquee") || s.contains("Deselect") || s.contains("Lasso") => "rect_dashed",
        // Select > Modify > Border's and Feather's steps are named without "Select" in them (#26943, #29826).
        "Border" | "Feather" => "rect_dashed",
        // The selections the Patch and Content-Aware Move tools draw (select.lasso's historyName).
        "Patch Tool" | "Content-Aware Move Tool" => "rect_dashed",
        s if s.contains("Fill") => "paint_bucket",
        // The opening state: "Open" for a file, "New" for a document from File › New (#14029).
        "Open" | "New" => "image",
        _ => "adjustments",
    })
}

/// Where the history stood after a snapshot click: the number of past states, the current state's
/// id and name, the number of redo states and the newest past state. Including `current_id`
/// distinguishes repeated same-named steps even at History States = 1 where no past state stays.
pub(crate) type HistorySpot = (usize, u64, Option<String>, usize, Option<usize>);

fn history_spot(st: &photocraft_engine::DocState) -> HistorySpot {
    let newest = st.history.past_len().checked_sub(1).and_then(|i| st.history.state(i)).map(|d| std::sync::Arc::as_ptr(&d) as usize);
    (st.history.past_len(), st.history.current_id(), st.history.entries().pop(), st.history.redo_labels().count(), newest)
}

/// Select snapshot `id` at the history's current state, as a click on its row does (#5324).
pub(crate) fn select_snapshot(app: &mut PhotocraftApp, id: u64) {
    let Some(st) = app.session.active() else { return };
    app.ui.history_snapshot = Some((st.doc.id, id, history_spot(st)));
    // The command that made the state filed a reveal before the snapshot was selected; the list stays on the snapshot row.
    app.ui.history_reveal = None;
}

/// The selected snapshot: the one last clicked, while it still exists and the history is still at
/// the state that click made. Any other step (an edit, Undo, a state row) deselects it, as in
/// Photoshop.
pub(crate) fn selected_snapshot(app: &PhotocraftApp) -> Option<u64> {
    let st = app.session.active()?;
    let (doc, id, spot) = app.ui.history_snapshot.as_ref()?;
    (*doc == st.doc.id && *spot == history_spot(st) && st.snapshots().iter().any(|snap| snap.id == *id)).then_some(*id)
}

/// Drops a selection that no longer holds, so the history returning to the same spot later does not
/// bring it back. Every command settles it as it ends, so the next trash target never depends on
/// whether the panel drew in between: Undo of a Delete Snapshot brings the snapshot back unselected.
pub(crate) fn forget_stale_selection(app: &mut PhotocraftApp) {
    if app.ui.history_snapshot.is_some() && selected_snapshot(app).is_none() {
        app.ui.history_snapshot = None;
    }
}

#[cfg(test)]
#[path = "layers_opacity_history_name_tests.rs"]
mod layers_opacity_history_name_tests;
