//! The History panel's own items at the top of its panel menu (☰, #2966), in Photoshop's order:
//! Step Forward, Step Backward, New Snapshot…, Delete, Clear History, New Document, History
//! Options…. Every item is an engine command; the dock adds its own rows (Close, Close Tab Group …)
//! after them.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The menu's items: a command id, or `None` for a separator.
pub const ITEMS: &[Option<&str>] = &[
    Some("history.stepForward"),
    Some("history.stepBackward"),
    None,
    // Takes a Full Document snapshot at once; switches to the New Snapshot dialog when that
    // lands (#3567).
    Some("history.newSnapshot"),
    Some("history.deleteState"),
    Some("history.clear"),
    Some("history.newDocument"),
    None,
    // Without params `history.options` opens the History Options dialog (#3535).
    Some("history.options"),
];

/// The command and params an item runs: with a snapshot selected in the panel, Delete removes
/// that snapshot, as the panel's trash does (#5324), and the snapshot above it becomes current (#30344);
/// otherwise it removes the current state.
fn resolve<'a>(app: &PhotocraftApp, cmd: &'a str, snapshot: Option<u64>) -> (&'a str, Value) {
    match snapshot {
        Some(id) if cmd == "history.deleteState" => ("history.deleteSnapshot", crate::panels::history::delete_snapshot_params(app, id, true)),
        _ => (cmd, json!({})),
    }
}

fn command_state(app: &PhotocraftApp, cmd: &str, params: &Value) -> bool {
    // An open Free Transform owns the history (see `panels::history`), and a drawn crop frame
    // holds its jumps back (`crop_ui::holds_history`), as waiting Remove strokes do (`retouch_ui::wait`). A Pen path being drawn steps back anchor
    // by anchor (`vector_ui::pen_history_enabled`).
    if let Some(on) = crate::vector_ui::pen_history_enabled(app, cmd) {
        return on;
    }
    // Deleting the selected snapshot moves the document, so it waits as a click on the snapshot above does (#30344).
    let waits_as = crate::panels::history::waits_as(app, cmd, params);
    app.ui.transform.is_none()
        && !crate::crop_ui::holds_history(app, waits_as)
        && !crate::retouch_ui::wait::blocks(app, waits_as)
        && app.session.is_enabled(cmd)
}

/// The History items of the panel menu, as command rows: their labels and chords come from the menu
/// catalogue, their state from [`command_states`].
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    ITEMS.iter().map(|item| item.map_or(PanelRow::Separator, |id| PanelRow::Command(CommandRef::new(id)))).collect()
}

/// Whether each item can run now.
pub(crate) fn command_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    let snapshot = crate::panels::selected_snapshot(app);
    ITEMS
        .iter()
        .flatten()
        .map(|&id| {
            let (cmd, params) = resolve(app, id, snapshot);
            (CommandRef::new(id), CommandState::new().enabled(command_state(app, cmd, &params)))
        })
        .collect()
}

/// What [`command_states`] reads: the rules (the Pen and Crop histories and an open Free Transform among them) and the
/// snapshot selected in the panel.
#[derive(craft::ui::contract::MemoProps)]
struct StatesFacts<'a> {
    rules: crate::menus::facts::RuleFacts<'a>,
    #[memo_props(hash = "a plain model id, a snapshot id and the history spot: plain values")]
    snapshot: &'a Option<(photocraft_doc::DocId, u64, crate::panels::history::HistorySpot)>,
}

/// [`command_states`], derived from [`StatesFacts`].
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let facts = StatesFacts { rules: crate::menus::facts::RuleFacts::of(app), snapshot: &app.ui.history_snapshot };
    crate::app::framework::derived_states(app, name, &facts, || command_states(app))
}

/// Runs the item `command` and reports whether it is one of this menu's. History Options… opens its
/// dialog, as the menu bar's command does. Step Backward/Forward over a Pen path step it as Edit ›
/// Undo/Redo do (`vector_ui::pen_history_step`).
// PLAN: the sheet's `run_fired(app, cmd)` has no context, but the registry's `PanelEntry::run` and
// `CommandSource::run` (pn.PC1, cx.P1) take one, so this follows pn.PC12 and ignores it.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    if !ITEMS.iter().flatten().any(|&id| id == command.id) {
        return false;
    }
    // New Document is the footer button's action: both choose the state in the picker (outside a recording).
    if command.id == "history.newDocument" {
        crate::panels::history::apply(app, craft::ui::patterns::panels::HistoryEvent::NewDocument);
        return true;
    }
    let snapshot = crate::panels::selected_snapshot(app);
    let (cmd, params) = resolve(app, &command.id, snapshot);
    // Waiting Remove strokes hold Delete of the selected snapshot, as its greyed item says (#30344); a crop frame holds it
    // in `app.run`.
    if crate::retouch_ui::wait::blocks(app, crate::panels::history::waits_as(app, cmd, &params)) {
        return true;
    }
    let result = crate::history_options_ui::menu(app, cmd, &params)
        .or_else(|| crate::vector_ui::pen_history_step(app, cmd).map(|r| r.map(|_| Value::Null)))
        .unwrap_or_else(|| app.run(cmd, params));
    match result {
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        Ok(out) if cmd == "history.deleteSnapshot" => crate::panels::history::after_delete_snapshot(app, &out),
        Ok(_) => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("edit.fill", json!({"color": "#00ff00"})).unwrap();
        app
    }

    fn on(app: &PhotocraftApp, id: &str) -> bool {
        let states = command_states(app);
        let (_, state) = states.iter().find(|(command, _)| command.id == id).unwrap_or_else(|| panic!("{id} has a state"));
        *state == CommandState::new().enabled(true)
    }

    fn fire(app: &mut PhotocraftApp, id: &str) {
        let app_ctx = app.ctx().clone();
        assert!(run_fired(app, &app_ctx, &CommandRef::new(id)), "{id} is an item of the menu");
    }

    fn states(app: &PhotocraftApp) -> (usize, usize) {
        let st = app.session.active().unwrap();
        (st.history.entries().len(), st.history.redo_labels().count())
    }

    #[test]
    fn items_wait_for_an_open_transform() {
        let mut app = app();
        app.run("select.rect", json!({"x": 4, "y": 4, "width": 20, "height": 20})).unwrap();
        for id in ["history.stepBackward", "history.newSnapshot", "history.deleteState", "history.clear", "history.newDocument"] {
            assert!(on(&app, id), "{id} before the transform");
        }
        let app_ctx = app.ctx().clone();
        crate::transform_tool::begin(&mut app, &app_ctx).unwrap();
        for id in ["history.stepBackward", "history.newSnapshot", "history.deleteState", "history.clear", "history.newDocument"] {
            assert!(!on(&app, id), "{id}");
        }
    }

    /// Step Backward over a finished Pen path takes its closing click back: the open path stays in the Work Path,
    /// and Step Forward closes it again (#12890, as Edit › Undo and Redo do).
    #[test]
    fn steps_over_a_finished_pen_path_step_the_clicks() {
        use crate::canvas::testing::click;
        let mut app = app();
        app.ui.tool = crate::state::Tool::Pen;
        for at in [[10.0, 10.0], [50.0, 10.0], [50.0, 40.0], [10.0, 10.0]] {
            click(&mut app, at, egui::Modifiers::NONE);
        }
        assert!(app.ui.pen.is_none(), "the path is closed");
        let work = |app: &crate::PhotocraftApp| {
            let sub = app.session.active().unwrap().doc.work_path.as_ref().unwrap().subpaths[0].clone();
            (sub.closed, sub.knots.len())
        };
        assert_eq!(work(&app), (true, 3));
        fire(&mut app, "history.stepBackward");
        assert_eq!(work(&app), (false, 3), "the closing click is taken back, the anchors stay");
        assert_eq!(app.ui.pen.as_ref().map(|p| p.draft.knots.len()), Some(3), "the open path is back on the Pen (#6619)");
        fire(&mut app, "history.stepForward");
        assert!(app.ui.pen.is_none(), "Step Forward finishes it again");
        assert_eq!(work(&app), (true, 3), "Step Forward closes it again");
    }

    /// A drawn crop frame greys the items that move the document under it (#9285).
    #[test]
    fn jumps_wait_for_a_drawn_crop_frame() {
        let mut app = app();
        app.ui.tool = crate::state::Tool::Crop;
        app.session.execute("history.stepBackward", json!({})).unwrap();
        assert!(on(&app, "history.stepBackward"), "no frame is drawn");
        // A pass first: the tool makes its default frame for the document, then the frame is set.
        crate::canvas::testing::frame(&mut app);
        let frame = craft::behavior::geometry::CropBox::new(craft::behavior::kurbo::Rect::new(4.0, 4.0, 40.0, 30.0), 0.0);
        app.canvas_tools.crop.tool.crop_to(frame);
        assert!(crate::crop_ui::pending(&app), "the Crop tool holds a drawn frame");
        for id in ["history.stepBackward", "history.stepForward", "history.deleteState"] {
            assert!(!on(&app, id), "{id}");
        }
        assert!(on(&app, "history.newSnapshot"), "a snapshot leaves the document as it is");
    }

    /// With a snapshot selected in the panel, Delete removes the snapshot and keeps the states,
    /// as the panel's trash does (#5324); the snapshot above it becomes the selected one (#30344).
    /// Without one selected it removes the current state.
    #[test]
    fn delete_removes_the_selected_snapshot() {
        use craft::ui::patterns::panels::{HistoryEvent, HistoryKey};
        let mut app = app();
        app.run("history.newSnapshot", json!({})).unwrap();
        let snaps = |app: &PhotocraftApp| app.session.active().unwrap().snapshots().len();
        let before = snaps(&app);
        let id = app.session.active().unwrap().snapshots().last().unwrap().id;
        let above = app.session.active().unwrap().snapshots().first().unwrap().id;
        crate::panels::select_snapshot(&mut app, id);
        let steps = states(&app);
        fire(&mut app, "history.deleteState");
        assert!(!app.ui.status_error, "{}", app.ui.status);
        assert_eq!(snaps(&app), before - 1, "Delete removed the selected snapshot");
        // The states stay; the return to the snapshot above adds one, as a click on it does.
        assert_eq!(states(&app), (steps.0 + 1, steps.1), "and kept the states");
        assert_eq!(crate::panels::selected_snapshot(&app), Some(above), "the snapshot above is selected");
        // A click on the current state deselects the snapshot.
        let current = app.session.active().unwrap().history.current_id();
        crate::panels::history::apply(&mut app, HistoryEvent::Select(HistoryKey::State(current)));
        assert_eq!(crate::panels::selected_snapshot(&app), None);
        let steps = states(&app);
        fire(&mut app, "history.deleteState");
        assert_eq!(snaps(&app), before - 1, "no snapshot selected now: the snapshots are kept");
        assert_eq!(states(&app).0, steps.0 - 1, "the current state is deleted");
    }

    /// #30343: Delete from the panel menu is undone by Edit › Undo, for a state and for the selected snapshot.
    #[test]
    fn undo_brings_back_what_delete_removed() {
        let mut app = app();
        let before = states(&app);
        fire(&mut app, "history.deleteState");
        assert_eq!(states(&app).0, before.0 - 1);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(states(&app), before);

        app.run("history.newSnapshot", json!({})).unwrap();
        let snaps = |app: &PhotocraftApp| app.session.active().unwrap().snapshots().len();
        let count = snaps(&app);
        let id = app.session.active().unwrap().snapshots().last().unwrap().id;
        crate::panels::select_snapshot(&mut app, id);
        let steps = states(&app);
        fire(&mut app, "history.deleteState");
        assert_eq!(snaps(&app), count - 1);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(snaps(&app), count);
        // The return to the snapshot above is a state of its own, which Undo of the deletion leaves.
        assert_eq!(states(&app), (steps.0 + 1, steps.1), "the states are as the return to the snapshot above left them");
    }

    #[test]
    fn without_a_document_only_history_options_are_enabled() {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        for id in ITEMS.iter().flatten() {
            // History Options are preferences, not part of a document.
            assert_eq!(on(&app, id), *id == "history.options", "{id}");
        }
    }
}
