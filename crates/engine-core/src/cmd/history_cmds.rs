//! History panel actions beyond stepping (#1117): Delete (the trash button) and New Document (the
//! "Create new document from current state" button). Stepping to a state is Edit › Undo / Redo.
//!
//! States are indexed like [`photocraft_ops::History::entries`]: 0 is the oldest state still
//! held, the last index is the current document.
//!
//! Snapshots (#2966, the camera button) are named copies of the document that outlive the
//! states: `history.newSnapshot` takes one, `history.selectSnapshot` brings it back as a new,
//! undoable state. That state stands on the snapshot and is no row of the History panel
//! ([`stands_on`], [`listed_rows`], #30337). Snapshots live on
//! [`crate::DocState::snapshots`] for the session only, as in
//! Photoshop, and are addressed by an id that is never reused. Their tiles are shared
//! copy-on-write with the document and its history; the tiles only snapshots hold count against
//! the history's pixel budget ([`crate::DocState::trim_history`]), so a Merged Layers snapshot
//! (a full flattened copy) makes room by dropping the oldest states rather than taking memory
//! beyond the budget unseen (#4530). Edit › Purge keeps them.

use std::sync::Arc;

use photocraft_doc::{Document, Layer, LayerContent};
use photocraft_ops::LayerTarget;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, int};
use crate::image_cmds::reidentify_copied_layers;
use crate::{EngineError, Result, Session};

/// A History panel snapshot: the document as it was when taken, and the layers it targeted.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct Snapshot {
    pub id: u64,
    pub name: String,
    pub doc: Arc<Document>,
    pub layers: LayerTarget,
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// The `state` param as an index into the active document's history entries, defaulting to the
/// current state.
fn state_index(s: &Session, cmd: &str, p: &Value) -> Result<(usize, usize)> {
    state_index_upto(s, cmd, p, false)
}

/// [`state_index`], also accepting the later (dimmed, redo) states with `later`.
fn state_index_upto(s: &Session, cmd: &str, p: &Value, later: bool) -> Result<(usize, usize)> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let current = st.history.past_len();
    let last = if later { current.saturating_add(st.history.redo_labels().count()) } else { current };
    let i = match p.get("state") {
        None | Some(Value::Null) => current,
        Some(_) => {
            let v = int(p, "state").ok_or_else(|| bad(cmd, "`state` must be a number"))?;
            usize::try_from(v).ok().filter(|i| *i <= last).ok_or_else(|| bad(cmd, format!("`state` = {v} is not a state (0..={last})")))?
        }
    };
    Ok((i, current))
}

/// History panel › Delete: drop the state and every state after it, as Photoshop does in linear
/// history (in non-linear history only that state, also a later one:
/// `history_options_cmds::delete_state`). The document returns to the state before it, and the
/// deleted steps can't be redone. The oldest state (the document as opened) can't be deleted.
fn delete_state(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "history.deleteState";
    // History Options › Allow Non-Linear History: only that state goes, a later (dimmed) one too.
    let non_linear = s.active().is_some_and(|st| st.history.non_linear);
    let (i, current) = state_index_upto(s, CMD, p, non_linear)?;
    if i == 0 {
        return Err(bad(CMD, "the oldest state can't be deleted"));
    }
    let rows = crate::actions_cmds::history_rows(s);
    if non_linear {
        crate::history_options_cmds::delete_state(s, i, current)?;
    } else {
        // Step back to the state before `i`; the steps from `i` on are then redo states.
        for _ in i..=current {
            if !s.undo() {
                return Err(EngineError::Other("the history can't step back right now".into()));
            }
        }
        s.active_mut().ok_or(EngineError::NoDocument)?.history.clear_redo();
    }
    crate::actions_cmds::reconcile_history_removal(s, &rows);
    let entries = s.active().ok_or(EngineError::NoDocument)?.history.entries();
    Ok(json!({ "states": entries.len(), "current": entries.last() }))
}

/// History panel › New Document: a new untitled document holding the document as it was at a
/// state (the current one by default), named after that state, with a history of its own.
fn new_document(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "history.newDocument";
    let (i, _) = state_index(s, CMD, p)?;
    copy_row(s, i, p.get("name").and_then(Value::as_str))
}

/// Opens a retained History panel state as a new untitled document, without moving the source cursor.
/// The editor resolves the row from its stable identity after the user confirms the copy.
pub fn copy_row(s: &mut Session, row: usize, name: Option<&str>) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let src = st.history.row_doc(row, &st.doc).ok_or_else(|| bad("history.newDocument", format!("state {row} is not held")))?;
    let past = st.history.past_len();
    let label =
        if row <= past { st.history.entries().get(row).cloned() } else { st.history.redo_labels().nth(row - past - 1).map(str::to_owned) }.unwrap_or_default();
    let mut doc = (*src).clone();
    doc.id = photocraft_doc::DocId::fresh();
    // The artboard canvas options are not history: the copy starts with the source's current ones, not those the
    // retained state happened to hold (#30865).
    doc.artboard_auto_size_canvas = st.doc.artboard_auto_size_canvas;
    doc.artboard_shrinkwrap_on_save = st.doc.artboard_shrinkwrap_on_save;
    doc.name = match name {
        Some(n) if !n.trim().is_empty() => n.to_string(),
        _ if !label.trim().is_empty() => label,
        _ => format!("{} copy", doc.name),
    };
    reidentify_copied_layers(&mut doc);
    let name = doc.name.clone();
    let index = s.add_unsaved_document(doc);
    // The copy's first state is "Duplicate State", as in Photoshop (#30371); its snapshot keeps the name.
    // With Automatically Create First Snapshot off the state stays "Open": that case isn't measured.
    if s.prefs().history_options.automatically_create_first_snapshot
        && let Some(st) = s.active_mut()
    {
        st.history.set_current_label("Duplicate State");
    }
    Ok(json!({ "document": index, "name": name }))
}

/// The `snapshot` param: the index of the active document's snapshot with that id.
fn snapshot_index(s: &Session, cmd: &str, p: &Value) -> Result<usize> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let id = p.get("snapshot").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`snapshot` must be a snapshot id"))?;
    st.snapshots().iter().position(|snap| snap.id == id).ok_or_else(|| bad(cmd, format!("no snapshot {id}")))
}

/// The name `history.newSnapshot` gives a snapshot without one: "Snapshot N" (the New Snapshot
/// dialog suggests it too).
pub fn next_snapshot_name(st: &crate::DocState) -> String {
    format!("Snapshot {}", st.next_snapshot)
}

/// A non-blank `name` param, trimmed; `None` when absent.
fn name_param(cmd: &str, p: &Value) -> Result<Option<String>> {
    match p.get("name") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(n)) if !n.trim().is_empty() => Ok(Some(n.trim().to_string())),
        Some(_) => Err(bad(cmd, "`name` must be a non-empty string")),
    }
}

/// History panel › Create new snapshot (the camera button): a named copy of the document,
/// "Snapshot N" by default. `from` is the New Snapshot dialog's From: the full document (default),
/// its layers merged into one, or only the active layer. Not a history state.
fn new_snapshot(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "history.newSnapshot";
    let name = name_param(CMD, p)?;
    let from = match p.get("from") {
        None | Some(Value::Null) => "fullDocument",
        Some(Value::String(f)) if matches!(f.as_str(), "fullDocument" | "mergedLayers" | "currentLayer") => f.as_str(),
        Some(_) => return Err(bad(CMD, "`from` must be \"fullDocument\", \"mergedLayers\" or \"currentLayer\"")),
    };
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let one_layer = |doc: &Document, layer: Layer| {
        let mut doc = doc.clone();
        let id = layer.id;
        doc.layers = vec![layer].into();
        (Arc::new(doc), LayerTarget { active: Some(id), selected: vec![id] })
    };
    let (doc, layers) = match from {
        "mergedLayers" => {
            let fmt = st.doc.pixel_format();
            let mut merged = Layer::new("Merged Layers", LayerContent::Raster(crate::file_cmds::flattened(&st.doc, fmt)));
            // The Index layer of a conversion with a transparent entry (#28573, #29076) is found by
            // `background()` too, but it is no real Background: it stays an ordinary layer.
            let index_layer = st.doc.mode == photocraft_color::ColorMode::Indexed;
            if st.doc.background().is_some_and(|bg| bg.visible && !(index_layer && bg.locks.artboard)) {
                merged.name = "Background".into();
                merged.locks.transparency = true;
                merged.locks.position = true;
            }
            one_layer(&st.doc, merged)
        }
        "currentLayer" => {
            let layer = st.active_layer.and_then(|id| st.doc.layer(id)).ok_or_else(|| bad(CMD, "no active layer"))?;
            one_layer(&st.doc, layer.clone())
        }
        _ => (st.doc.clone(), st.layer_target()),
    };
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let name = name.unwrap_or_else(|| next_snapshot_name(st));
    let id = st.next_snapshot;
    st.next_snapshot = id.saturating_add(1);
    // An action's New Snapshot with "replace existing": a snapshot of that name gives way.
    if p.get("replaceExisting").and_then(Value::as_bool) == Some(true) {
        st.snapshots_mut().retain(|snap| snap.name != name);
        snapshots_removed(st);
    }
    st.snapshots_mut().push(Snapshot { id, name: name.clone(), doc, layers });
    Ok(json!({ "snapshot": id, "name": name }))
}

/// Tells the history which snapshots are left after some were taken off the list: the states that stood on one that
/// is gone stand on none any more ([`photocraft_ops::History::keep_snapshots`]).
fn snapshots_removed(st: &mut crate::DocState) {
    let kept: Vec<u64> = st.snapshots().iter().map(|snap| snap.id).collect();
    st.history.keep_snapshots(&kept);
}

/// The snapshot the state with id `id` stands on: a click on that snapshot made the state (#30337), and the snapshot
/// is there. Such a state is no row of the History panel: the snapshot's row stands for it. Read from the snapshot
/// list too, so the state the panel shows as current always has a row, its own or its snapshot's.
pub fn stands_on(st: &crate::DocState, id: u64) -> Option<u64> {
    st.history.snapshot_of(id).filter(|snapshot| st.snapshots().iter().any(|snap| snap.id == *snapshot))
}

/// The snapshot the document stands on, which the History panel shows as its current row (#30337): a click on it made
/// the current state, or an Undo or Redo returned to that state.
pub fn current_snapshot(st: &crate::DocState) -> Option<u64> {
    stands_on(st, st.history.current_id())
}

/// Which history states the History panel lists (#30337), in the order of [`photocraft_ops::History::row_ids`]. A
/// state that stands on a snapshot is no row ([`stands_on`]). In linear history a step made from a state that a click
/// on a snapshot made, other than a click on another snapshot, starts the list anew: from that step on, that state
/// and the states before it are no rows, but for a state set as the History Brush's source, which the history never
/// lets fall off either. They stay in the history, so Undo reaches them as before, and they are rows again once the
/// document is back on that state or before it. With Allow Non-Linear History they stay rows.
/// `held`: the newest states, up to the current one, that the panel leaves out, showing the state before them as the
/// current one (a Type Mask being typed, #13097).
pub fn listed_rows(st: &crate::DocState, held: usize) -> Vec<bool> {
    let history = &st.history;
    let ids: Vec<u64> = history.row_ids().collect();
    let shown = history.past_len().saturating_sub(held);
    // The clicks on snapshots that end in the state shown as current: no step follows them yet.
    let clicks = ids.iter().take(shown + 1).rev().take_while(|id| history.from_snapshot(**id)).count();
    // The newest click before those: the step after it started the list anew.
    let start = if history.non_linear { None } else { ids.iter().take(shown + 1 - clicks).rposition(|id| history.from_snapshot(*id)) };
    let after_start = |row: usize, id: u64| start.is_none_or(|start| row > start) || history.is_set_source(id);
    ids.iter().enumerate().map(|(row, id)| stands_on(st, *id).is_none() && after_start(row, *id)).collect()
}

/// Clicking a snapshot: the document returns to it as one new, undoable state named after it. That state stands on
/// the snapshot and is no row of the History panel ([`current_snapshot`], [`listed_rows`], #30337).
fn select_snapshot(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "history.selectSnapshot";
    let i = snapshot_index(s, CMD, p)?;
    // A background job is computing from the current state: it must not move under it.
    if s.active_job().is_some() {
        return Err(EngineError::Other("the document is busy with a background job".into()));
    }
    let snap = s.active().and_then(|st| st.snapshots().get(i).cloned()).ok_or(EngineError::NoDocument)?;
    // An action played as one history state takes the history it starts from before the note below is in it.
    s.begin_unrecorded_action_edit();
    // The state this step makes is no row of the History panel, so the step pushes no state off the list at the
    // History States limit.
    let from = s.active_mut().map(|st| {
        st.history.expect_snapshot_step(true);
        st.history.current_id()
    });
    let edited = s.edit(&snap.name, |doc, active| {
        // Keep the identity (colour state, views and caches are keyed by it), the tab name, what
        // the document's file holds (#28449), and the non-history artboard canvas options (#30865).
        let (id, name, merged, auto_size, shrinkwrap) =
            (doc.id, doc.name.clone(), doc.file_encoding.psd_merged_image, doc.artboard_auto_size_canvas, doc.artboard_shrinkwrap_on_save);
        *doc = (*snap.doc).clone();
        doc.id = id;
        doc.name = name;
        doc.file_encoding.psd_merged_image = merged;
        doc.artboard_auto_size_canvas = auto_size;
        doc.artboard_shrinkwrap_on_save = shrinkwrap;
        *active = snap.layers.active.filter(|l| doc.layer(*l).is_some()).or_else(|| doc.top_layer());
        Ok(())
    });
    if let Some(st) = s.active_mut() {
        st.history.expect_snapshot_step(false);
    }
    edited?;
    // Its Gradient Fill layers are the snapshot's: the presets noted for them before say nothing about these.
    crate::presets::gradients::note_document_replaced(s);
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    // A step that a `coalesce` key joined to the state before it made no state of its own to mark.
    if Some(st.history.current_id()) != from {
        st.history.set_current_snapshot(snap.id);
    }
    if st.active_layer == snap.layers.active {
        st.selection_mut().clone_from(&snap.layers.selected);
        crate::fix_selection(st);
    }
    crate::symmetry_cmds::follow_restored_document(st);
    Ok(json!({ "snapshot": snap.id, "name": snap.name }))
}

/// Renaming a snapshot (double-click its name).
fn rename_snapshot(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "history.renameSnapshot";
    let i = snapshot_index(s, CMD, p)?;
    let name = name_param(CMD, p)?.ok_or_else(|| bad(CMD, "`name` is required"))?;
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let snap = st.snapshots_mut().get_mut(i).ok_or_else(|| bad(CMD, "no such snapshot"))?;
    snap.name.clone_from(&name);
    Ok(json!({ "snapshot": snap.id, "name": name }))
}

/// The snapshot a `history.deleteSnapshot` with `selected` returns the document to before it removes snapshot `id`:
/// the one above it. `None`, so the delete only takes `id` off the list, for the topmost snapshot, and while Clear
/// History can still be undone, a later state can be stepped to or legacy ⌘Z holds a state. A click on a snapshot
/// records a step, which leaves none of those, so the History panel has a selected snapshot beside one of them only
/// once an Undo or Redo is back on the state that click made (#30337), and the return's step would forget it. A
/// floating selection is dropped as a step before the delete runs, which forgets it anyway.
pub fn delete_returns_to(st: &crate::DocState, id: u64) -> Option<u64> {
    let history = &st.history;
    if crate::float_cmds::floating(st).is_none() && (history.is_cleared() || history.can_redo() || history.held_label().is_some()) {
        return None;
    }
    let i = st.snapshots().iter().position(|snap| snap.id == id)?;
    st.snapshots().get(i.checked_sub(1)?).map(|snap| snap.id)
}

/// The `selected` of a `history.deleteSnapshot`: false when omitted or null. Dispatch checks it with
/// the params too, so a value that is no bool is refused before a floating selection drops.
pub(crate) fn selected_param(p: &Value) -> Result<bool> {
    match p.get("selected") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad("history.deleteSnapshot", "`selected` must be true or false")),
    }
}

/// Deleting a snapshot. With `selected` (it is the History panel's selected snapshot) the snapshot
/// above it becomes current and the document returns to it, as a click on that row does (#30344).
/// Otherwise, and where [`delete_returns_to`] names none, the document and its history are unchanged.
/// The return answers to the session's authorization gate as `history.selectSnapshot`, before anything
/// changes. It is a step as a click is: under the normal memory limit, so it can drop the oldest states,
/// and with no place of its own in History States (#30337). It is recorded before `id` is taken off the
/// list, so `id`'s pixels still count against the memory budget then. A state that stood on `id` stands
/// on no snapshot any more ([`stands_on`]): where the History panel lists it, it is a row under `id`'s name.
fn delete_snapshot(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "history.deleteSnapshot";
    let i = snapshot_index(s, CMD, p)?;
    let selected = selected_param(p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let id = st.snapshots().get(i).map(|snap| snap.id).ok_or_else(|| bad(CMD, "no such snapshot"))?;
    let above = if selected { delete_returns_to(st, id) } else { None };
    // The return comes first: when it can't happen (a background job), nothing is deleted.
    if let Some(above) = above {
        // The return is a command of its own: a session that may delete but not restore gets neither effect.
        let restore = json!({ "snapshot": above });
        if let Some(gate) = s.authorize {
            gate("history.selectSnapshot", &restore)?;
        }
        select_snapshot(s, &restore)?;
    }
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let i = st.snapshots().iter().position(|snap| snap.id == id).ok_or_else(|| bad(CMD, format!("no snapshot {id}")))?;
    let snap = st.snapshots_mut().remove(i);
    snapshots_removed(st);
    Ok(json!({ "snapshot": snap.id, "snapshots": st.snapshots().len(), "selected": above }))
}

/// The `history.selectSnapshot` request a `history.deleteSnapshot` with `selected` makes first, when it makes one.
/// Dispatch asks the authorization gate about it with the delete itself, so a refusal comes before anything the
/// delete's own admission commits (a floating selection). A request `delete_snapshot` refuses itself gives `None`.
pub(crate) fn return_before_delete(s: &Session, id: &str, p: &Value) -> Option<Value> {
    if id != "history.deleteSnapshot" || p.get("selected").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let above = delete_returns_to(s.active()?, p.get("snapshot").and_then(Value::as_u64)?)?;
    Some(json!({ "snapshot": above }))
}

/// A state other than the oldest exists to delete: a past or the current one, and with Allow
/// Non-Linear History a later (dimmed) one too, also while the oldest state is current.
fn can_delete(s: &Session) -> std::result::Result<(), String> {
    s.active()
        .filter(|d| d.history.past_len() > 0 || (d.history.non_linear && d.history.can_redo()))
        .map(|_| ())
        .ok_or_else(|| "the oldest state can't be deleted".into())
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

/// `history.undo` / `history.redo` enable predicates, matching `edit.undo` / `edit.redo`.
fn can_undo(s: &Session) -> std::result::Result<(), String> {
    s.active().filter(|d| d.history.can_undo()).map(|_| ()).ok_or_else(|| "nothing to undo".into())
}

fn can_redo(s: &Session) -> std::result::Result<(), String> {
    s.active().filter(|d| d.history.can_redo()).map(|_| ()).ok_or_else(|| "nothing to redo".into())
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        // `history.*` aliases of Edit › Undo / Redo, so a client reaching for the History namespace
        // finds them (`edit.undo` / `edit.redo` remain the menu items and own the shortcuts, #3675).
        CommandSpec {
            id: "history.undo",
            label: "Undo",
            menu: &[],
            shortcut: None,
            params: "{} (steps the document history, as `edit.undo` does; in the desktop app an open transform, crop or dropped-patch box takes `edit.undo` for its own step, `history.undo` does not, and it discards that box's uncommitted change)",
            enabled: can_undo,
            run: |s, _| Ok(json!(s.undo())),
            journal: false,
        },
        CommandSpec {
            id: "history.redo",
            label: "Redo",
            menu: &[],
            shortcut: None,
            params: "{} (steps the document history, as `edit.redo` does; in the desktop app an open transform, crop or dropped-patch box takes `edit.redo` for its own step, `history.redo` does not bring back a box that history.undo discarded)",
            enabled: can_redo,
            run: |s, _| Ok(json!(s.redo())),
            journal: false,
        },
        CommandSpec {
            id: "history.deleteState",
            label: "Delete State",
            menu: &[],
            shortcut: None,
            params: r##"{"state":index?} (History entry, 0 = oldest; default the current state) → {states,current}: removes the state and every later one (with Allow Non-Linear History only that state, a later dimmed one too)"##,
            enabled: can_delete,
            run: delete_state,
            journal: true,
        },
        CommandSpec {
            id: "history.newDocument",
            label: "New Document from State",
            menu: &[],
            shortcut: None,
            params: r##"{"state":index?,"name":str?} (History entry, 0 = oldest; default the current state) → {document,name}"##,
            enabled: has_doc,
            run: new_document,
            journal: true,
        },
        CommandSpec {
            id: "history.newSnapshot",
            label: "New Snapshot",
            menu: &[],
            shortcut: None,
            params: r##"{"name":str?="Snapshot N","from":"fullDocument"|"mergedLayers"|"currentLayer"="fullDocument","replaceExisting":bool=false (drop snapshots of the same name first)} → {snapshot,name}: a named copy of the document for the session (not a history state)"##,
            enabled: has_doc,
            run: new_snapshot,
            journal: true,
        },
        CommandSpec {
            id: "history.selectSnapshot",
            label: "Select Snapshot",
            menu: &[],
            shortcut: None,
            params: r##"{"snapshot":id} → {snapshot,name}: the document returns to the snapshot as a new history state named after it; the History panel shows the snapshot as its current row and does not list that state"##,
            enabled: has_doc,
            run: select_snapshot,
            journal: true,
        },
        CommandSpec {
            id: "history.renameSnapshot",
            label: "Rename Snapshot",
            menu: &[],
            shortcut: None,
            params: r##"{"snapshot":id,"name":str} → {snapshot,name}"##,
            enabled: has_doc,
            run: rename_snapshot,
            journal: true,
        },
        CommandSpec {
            id: "history.deleteSnapshot",
            label: "Delete Snapshot",
            menu: &[],
            shortcut: None,
            params: r##"{"snapshot":id,"selected":bool=false (it is the History panel's selected snapshot)} → {snapshot,snapshots,selected}: with `selected` the snapshot above it becomes current (`selected` = its id) and the document returns to it as one state named after it, as clicking it does (under the normal memory limit, so the oldest states can drop off); otherwise (and for the topmost snapshot, or while a later state can be stepped to or Clear History or a legacy ⌘Z can still be taken back) the document and its history are unchanged"##,
            enabled: has_doc,
            run: delete_snapshot,
            journal: true,
        },
    ]
}

#[cfg(test)]
#[path = "../history_delete_snapshot_tests.rs"]
mod history_delete_snapshot_tests;
#[cfg(test)]
#[path = "history_merged_snapshot_tests.rs"]
mod history_merged_snapshot_tests;
#[cfg(test)]
#[path = "../history_snapshot_select_tests.rs"]
mod history_snapshot_select_tests;

#[cfg(test)]
#[path = "history_new_document_name_tests.rs"]
mod history_new_document_name_tests;
