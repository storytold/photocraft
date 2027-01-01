use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_doc::DocId;
use serde_json::{Value, json};

use super::{alerts, params};
use crate::PhotocraftApp;

const KEY: &str = "editor.historyCopy";
const STATE: &str = "historyState";

pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// One pass of the dialog host. Injected input reaches every dialog, the picker's Cancel and Escape included, but it
/// does not change the picker's choice: only the person at the editor picks the row.
pub(super) fn run_host(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let chosen = if app.automation_input { choice(app) } else { None };
    let wheel = chosen.is_some() && ui.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::MouseWheel { .. })));
    app.framework.dialogs.run(ui);
    if wheel {
        // A wheel step over the focused select is a gesture that commits when the wheel stops, passes later and with no
        // injected input to undo it. Ending the running gesture here leaves nothing to commit.
        craft::ui::runtime::edit::cancel_all(ui.ctx(), craft::behavior::CancelReason::Dismissed);
    }
    if let Some((id, value)) = chosen
        && choice(app).is_some_and(|(_, now)| now != value)
    {
        // The picker is gone when the pass closed it; then there is nothing to restore.
        app.framework.dialogs.set_json_field(ui.ctx(), id, STATE, value).ok();
    }
}

/// The open picker and the state row it has chosen.
fn choice(app: &PhotocraftApp) -> Option<(DialogId, Value)> {
    let dialog = app.framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.key.as_deref().is_some_and(owns))?;
    let value = dialog.fields?.get(STATE)?.clone();
    Some((dialog.id, value))
}

pub(super) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document")?.as_u64().map(DocId)
}

/// Both the immediate copy and the picker require input from the person at the editor.
pub(crate) fn open(app: &mut PhotocraftApp) -> Result<(), Label> {
    if app.automation_input || app.programmatic_playback || app.session.authorize.is_some() {
        return Err(tl!("Open the history copy in the editor.").into());
    }
    if app.ui.transform.is_some() {
        return Err(tl!("Finish the pending editor operation before opening a copy.").into());
    }
    if !app.framework.dialogs.is_empty() {
        return Err(tl!("Close the open dialog before opening a history copy.").into());
    }
    let recording = app.session.recording.target.is_some();
    // Alt-click keeps access to every retained row, including later undone states. Recording keeps the portable
    // current-state command instead, with no document-local row or name.
    if !recording && app.ctx().input(|i| i.modifiers.alt) {
        return open_picker(app).map(|_| ());
    }
    let none = || Label::from(tl!("There is no history state to copy."));
    let st = app.session.active().ok_or_else(none)?;
    let floating = photocraft_engine::float_cmds::floating(st).is_some();
    let name = selected_name(app);
    let held = crate::type_tool::typing_mask_rows(app, st);
    // A recorded click that needs no settling and no name goes through dispatch, which records `{}`.
    let outcome = if held > 0 || floating || (recording && name.is_some()) {
        // Keep an unfinished edit in the source. The panel excludes the Type Mask's working rows. The name reaches the
        // copy before its first snapshot is made from it, which dispatch with `{}` could not do while recording.
        let row = st.history.past_len().checked_sub(held).ok_or_else(none)?;
        let outcome = copy_without_settling(app, row, name.as_deref());
        if recording && outcome.is_ok() {
            // Not dispatched, so not journaled: record the same step dispatch would, with no row or name.
            app.session.journal.push(("history.newDocument".into(), json!({})));
        }
        outcome
    } else {
        app.run("history.newDocument", name.map_or_else(|| json!({}), |name| json!({"name": name})))
    };
    finish(app, outcome);
    Ok(())
}

/// The latest name of the snapshot the History panel has selected. Selecting a snapshot already restored its contents,
/// and it may have been renamed since. A floating move adds no history state and so keeps the snapshot selected, but its
/// pixels are no longer the snapshot's: then the copy takes the row's name and there is none here.
fn selected_name(app: &PhotocraftApp) -> Option<String> {
    let st = app.session.active()?;
    if photocraft_engine::float_cmds::floating(st).is_some() {
        return None;
    }
    let id = crate::panels::history::selected_snapshot(app)?;
    st.snapshots().iter().find(|snap| snap.id == id).map(|snap| snap.name.clone())
}

fn copy_without_settling(app: &mut PhotocraftApp, row: usize, name: Option<&str>) -> Result<Value, String> {
    app.ensure_command_allowed("history.newDocument")
        .and_then(|()| photocraft_engine::history_cmds::copy_row(&mut app.session, row, name))
        .map_err(|e| e.to_string())
}

fn open_picker(app: &mut PhotocraftApp) -> Result<DialogId, Label> {
    let none = || Label::from(tl!("There is no history state to copy."));
    let st = app.session.active().ok_or_else(none)?;
    let history = &st.history;
    let past = history.past_len();
    // The History panel leaves out the states a Type Mask being typed holds and shows the state before them as current.
    let held = crate::type_tool::typing_mask_rows(app, st);
    let current = past.checked_sub(held).ok_or_else(none)?;
    let default = history.row_id(current).ok_or_else(none)?.to_string();
    let labels = history.entries().into_iter().chain(history.redo_labels().map(str::to_owned));
    let rows: Vec<_> = history
        .row_ids()
        .zip(labels)
        .enumerate()
        .filter(|(index, _)| !(*index <= past && index + held > past))
        .enumerate()
        .map(|(shown, (index, (id, name)))| {
            let position = (shown + 1).to_string();
            let name = crate::panels::history::step_text(&name);
            let label = crate::i18n::fmt(
                if index == current { tl!("{position}. {name} (Current)") } else { tl!("{position}. {name}") },
                &[("position", &position), ("name", &name)],
            );
            (id.to_string(), Label::from(label))
        })
        .collect();
    let captured = json!({
        "document": st.doc.id.0,
        "activeGeneration": app.session.active_generation(),
        "historyGeneration": history.generation(),
        "revision": st.revision,
    });
    Ok(params::open_param_unsaved(app, KEY, DialogFields::new(), captured, move |fields| {
        let state = Param::new(STATE, tl!("History state"), ParamKind::choice(rows.clone(), Some(default.clone())));
        ParamDialog::command(KEY, tl!("Open an Unsaved History Copy"), vec![state]).ok_label(Label::from(tl!("Open Copy"))).values(Bind::bound(fields))
    }))
}

fn selected_row(app: &PhotocraftApp, result: &ParamResult) -> Result<usize, Label> {
    if app.automation_input || app.programmatic_playback || app.session.authorize.is_some() {
        return Err(tl!("Confirm this history copy in the editor.").into());
    }
    if app.ui.transform.is_some() {
        return Err(tl!("Finish the pending editor operation before opening a copy.").into());
    }
    if app.session.recording.target.is_some() {
        return Err(tl!("Stop recording the action before opening a history copy.").into());
    }
    let captured = params::captured(app, KEY);
    let changed = || Label::from(tl!("The source document or its history changed. Cancel and open the history copy again."));
    let st = app.session.active().ok_or_else(changed)?;
    if document(&captured) != Some(st.doc.id)
        || captured["activeGeneration"].as_u64() != Some(app.session.active_generation())
        || captured["historyGeneration"].as_u64() != Some(st.history.generation())
        || captured["revision"].as_u64() != Some(st.revision)
    {
        return Err(changed());
    }
    let id = result.fields.text(STATE).and_then(|id| id.parse::<u64>().ok());
    id.and_then(|id| st.history.row_of(id)).ok_or_else(changed)
}

pub(super) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    selected_row(app, result).map(|_| ())
}

pub(super) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let outcome = selected_row(app, &result).map_err(|e| e.as_str().to_owned()).and_then(|row| {
        // While a Type Mask is typed the shown current row is the state before it, which the command would not copy.
        let held = app.session.active().map_or(0, |st| crate::type_tool::typing_mask_rows(app, st));
        if held == 0 && app.session.active().is_some_and(|st| row == st.history.past_len()) {
            // Dispatch settles any floating pixels before it resolves the current state.
            app.run("history.newDocument", json!({}))
        } else {
            // Settling would change the source history and could discard the chosen redo row.
            copy_without_settling(app, row, None)
        }
    });
    finish(app, outcome);
}

fn finish(app: &mut PhotocraftApp, outcome: Result<Value, String>) {
    if outcome.is_ok() {
        if let Some(copy) = app.session.active_mut() {
            copy.saved_revision = 0;
        }
        // The copy without settling skips the dispatch that clears an earlier error, as `report_command_result` does.
        if app.ui.status_error {
            app.ui.status.clear();
            app.ui.status_error = false;
        }
        app.sync_views();
    }
    alerts::report(app, outcome);
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft::ui::patterns::panels::HistoryEvent;
    use photocraft_engine::actions_cmds::{ActionStep, ActionsExt};

    fn app() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
        app.run("edit.undo", json!({})).unwrap();
        app
    }

    fn alt_click(app: &mut PhotocraftApp) {
        app.ctx().input_mut(|i| i.modifiers.alt = true);
        crate::panels::history::apply(app, HistoryEvent::NewDocument);
        app.ctx().input_mut(|i| i.modifiers.alt = false);
    }

    fn choose_redo(app: &mut PhotocraftApp) -> DialogId {
        let history = &app.session.active().unwrap().history;
        let row = history.row_id(history.past_len() + 1).unwrap();
        alt_click(app);
        let id = app.framework.dialogs.stack().top().unwrap();
        crate::new_layer_ui::testing::set(app, id, STATE, json!(row.to_string())).unwrap();
        id
    }

    fn pixel_of(doc: &photocraft_doc::Document) -> [f32; 4] {
        doc.layers.last().unwrap().surface().unwrap().rgba(1, 1)
    }

    fn pixel(st: &photocraft_engine::DocState) -> [f32; 4] {
        pixel_of(&st.doc)
    }

    /// The pixel of the redo row the helper `choose_redo` picks, as the source holds it before any copy.
    fn redo_pixel(app: &PhotocraftApp) -> [f32; 4] {
        let st = app.session.active().unwrap();
        pixel_of(&st.history.row_doc(st.history.past_len() + 1, &st.doc).unwrap())
    }

    #[test]
    fn cancel_and_automation_do_not_open_a_copy_but_editor_confirmation_does() {
        let mut app = app();
        let ctx = app.ctx().clone();
        let source = app.session.active().unwrap();
        let source_id = source.doc.id;
        let cursor = source.history.past_len();
        let source_generation = source.history.generation();
        let source_row_ids: Vec<_> = source.history.row_ids().collect();
        let source_pixel = pixel(source);
        let chosen_pixel = redo_pixel(&app);
        assert_ne!(chosen_pixel, source_pixel);
        let id = choose_redo(&mut app);
        crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
        assert_eq!(app.session.documents().len(), 1);
        app.automation_input = true;
        assert!(open(&mut app).is_err());
        app.automation_input = false;

        let id = choose_redo(&mut app);
        app.automation_input = true;
        assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err());
        assert_eq!(app.session.documents().len(), 1);
        app.automation_input = false;
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();

        assert_eq!(app.session.documents().len(), 2);
        let copy = app.session.active().unwrap();
        assert_ne!(copy.doc.id, source_id);
        assert!(copy.path.is_none());
        assert!(copy.is_dirty());
        assert_eq!(copy.history.past_len(), 0);
        assert_eq!(pixel(copy), chosen_pixel);
        app.run("edit.fill", json!({"color": "#00ff00"})).unwrap();
        assert_eq!(pixel(app.session.active().unwrap()), [0.0, 1.0, 0.0, 1.0]);
        assert_ne!(pixel(app.session.active().unwrap()), chosen_pixel);

        let original = &app.session.documents()[0];
        assert_eq!(original.doc.id, source_id);
        assert_eq!(original.history.past_len(), cursor);
        assert_eq!(original.history.generation(), source_generation);
        assert_eq!(original.history.row_ids().collect::<Vec<_>>(), source_row_ids);
        assert_eq!(pixel(original), source_pixel);
    }

    #[test]
    fn confirming_the_current_row_copies_the_shown_floating_move() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 80, "height": 60, "background": "transparent"})).unwrap();
        app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.float", json!({"dx": 30, "dy": 0})).unwrap();
        let ctx = app.ctx().clone();
        let source = app.session.active().unwrap();
        let cursor = source.history.past_len();
        let sample = |doc: &photocraft_doc::Document| {
            let image = doc.layers.last().unwrap().surface().unwrap();
            [image.rgba(12, 12), image.rgba(42, 12)]
        };
        let shown = photocraft_engine::float_cmds::displayed(source, (0, 0)).expect("the moved selection is floating");
        let shown_pixels = sample(&shown);
        let original_pixels = sample(&source.doc);
        assert_eq!(shown_pixels, [[0.0; 4], [1.0, 0.0, 0.0, 1.0]]);
        assert_eq!(original_pixels, [[1.0, 0.0, 0.0, 1.0], [0.0; 4]]);

        let open_current = |app: &mut PhotocraftApp| {
            alt_click(app);
            app.framework.dialogs.stack().top().unwrap()
        };
        let assert_pending = |app: &PhotocraftApp| {
            assert_eq!(app.session.documents().len(), 1);
            let source = app.session.active().unwrap();
            assert_eq!(source.history.past_len(), cursor);
            assert_eq!(sample(&source.doc), original_pixels);
            assert_eq!(photocraft_engine::float_cmds::floating(source).unwrap().offset, (30, 0));
        };

        let id = open_current(&mut app);
        crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
        assert_pending(&app);

        let id = open_current(&mut app);
        app.automation_input = true;
        assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err());
        app.automation_input = false;
        assert_pending(&app);
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();

        assert_eq!(app.session.documents().len(), 2);
        let copy = app.session.active().unwrap();
        assert_eq!(sample(&copy.doc), shown_pixels);
        assert!(copy.path.is_none() && copy.is_dirty());
        assert_eq!(copy.history.past_len(), 0);
        let source = &app.session.documents()[0];
        assert!(photocraft_engine::float_cmds::floating(source).is_none());
        assert_eq!(source.history.past_len(), cursor + 1);
        assert_eq!(sample(&source.doc), shown_pixels);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_control_client_cannot_change_or_approve_the_editors_choice() {
        use crate::control::{ControlRequest, Reply, handle};
        let mut app = app();
        let ctx = app.ctx().clone();
        let chosen_pixel = redo_pixel(&app);
        let id = choose_redo(&mut app);
        let first = app.session.active().unwrap().history.row_id(0).unwrap().to_string();
        for (method, params) in [
            ("ui.dialog.set", json!({"dialog": id.value().to_string(), "field": STATE, "value": first})),
            ("ui.dialog.confirm", json!({"dialog": id.value().to_string()})),
            ("ui.dialog.apply", json!({"dialog": id.value().to_string()})),
        ] {
            let (request, _receiver) = ControlRequest::new(method, params);
            let Reply::Done(reply) = handle(&mut app, &ctx, &request) else { panic!("expected an immediate refusal") };
            assert!(reply["error"].is_string(), "{reply}");
            assert_eq!(app.session.documents().len(), 1);
        }
        let (request, _receiver) = ControlRequest::new("ui.dialog.cancel", json!({"dialog": id.value().to_string()}));
        let Reply::Done(reply) = handle(&mut app, &ctx, &request) else { panic!("expected an immediate reply") };
        assert!(reply["error"].is_null(), "{reply}");
        assert!(app.framework.dialogs.is_empty());
        assert_eq!(app.session.documents().len(), 1);
        let id = choose_redo(&mut app);
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        assert_eq!(pixel(app.session.active().unwrap()), chosen_pixel);
    }

    #[test]
    fn an_injected_wheel_step_does_not_change_the_choice_when_its_gesture_ends() {
        use egui_kittest::kittest::Queryable;
        use std::{cell::Cell, rc::Rc};
        let mut app = app();
        alt_click(&mut app);
        let injected = Rc::new(Cell::new(false));
        let flag = injected.clone();
        let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
            move |ui, app: &mut Box<PhotocraftApp>| {
                app.automation_input = flag.get();
                crate::dialogs::run(app, ui);
            },
            app,
        );
        PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
        h.run_steps(4);
        let chosen = |h: &egui_kittest::Harness<'_, Box<PhotocraftApp>>| choice(h.state()).expect("the picker is open").1;
        let before = chosen(&h);
        let select = h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "History state");
        select.focus();
        let at = select.rect().center();
        h.run_steps(2);
        h.hover_at(at);
        h.run_steps(1);
        injected.set(true);
        h.event(egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Wheel,
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        });
        h.run_steps(1);
        injected.set(false);
        // Run past the wheel gesture's end (the harness steps 1/60 s).
        h.run_steps((craft::behavior::GESTURE_GAP * 60.0).ceil() as usize + 8);
        assert_eq!(chosen(&h), before, "only the person at the editor picks the row");
    }

    #[test]
    fn the_button_says_why_the_picker_stays_shut() {
        let mut app = app();
        app.automation_input = true;
        alt_click(&mut app);
        app.automation_input = false;
        assert!(app.framework.dialogs.is_empty());
        assert!(app.ui.status_error && !app.ui.status.is_empty());
    }

    #[test]
    fn recording_keeps_the_legacy_copy_and_guards_an_open_picker() {
        let mut app = app();
        let ctx = app.ctx().clone();
        let source_pixel = pixel(app.session.active().unwrap());
        let id = choose_redo(&mut app);
        app.run("actions.record", json!({"name": "Copy current history state"})).unwrap();
        let action = app.session.recording.target.unwrap().1;
        assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err());
        assert_eq!(app.session.documents().len(), 1);
        crate::dialogs::cancel(&mut app, &ctx, id).unwrap();

        crate::panels::history::apply(&mut app, HistoryEvent::NewDocument);
        assert!(app.framework.dialogs.is_empty());
        assert_eq!(app.session.documents().len(), 2);
        assert_eq!(pixel(app.session.active().unwrap()), source_pixel);
        app.run("actions.stop", json!({})).unwrap();
        let steps = &app.session.actions().list.action(action).unwrap().steps;
        assert_eq!(steps, &[ActionStep::new("history.newDocument", json!({}))]);
    }

    #[test]
    fn changed_source_history_refuses_an_old_confirmation() {
        let mut app = app();
        let ctx = app.ctx().clone();
        let id = choose_redo(&mut app);
        app.run("edit.redo", json!({})).unwrap();
        let changed = pixel(app.session.active().unwrap());
        assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err());
        assert_eq!(app.session.documents().len(), 1);
        assert_eq!(pixel(app.session.active().unwrap()), changed);
    }
}
