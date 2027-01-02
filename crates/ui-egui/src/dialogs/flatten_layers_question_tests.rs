//! #30423: Image › Mode › Indexed Color, Multichannel and Bitmap ask before they flatten a layered document (OK, the
//! default, and Cancel). Cancel in the question, or in the Indexed Color or Bitmap dialog after it, leaves the layers and
//! the history as they were; the dialog shows the flattened document while it is open; OK is one history state named
//! after the entry, and one Undo brings the layers back. A lone Background and runs with params are not asked.

use craft::ui::dialog::{DialogId, StandardPrompt};
use photocraft_doc::ColorMode;
use serde_json::{Value, json};

use super::flatten_layers_question::question;
use crate::PhotocraftApp;

const INDEXED: &str = "image.mode.indexedColor";
const MULTICHANNEL: &str = "image.mode.multichannel";
const BITMAP: &str = "image.mode.bitmap";

/// A filled document (grayscale for Bitmap, which needs it); with `layers`, two pixel layers above the Background.
fn app(command: &str, layers: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mode = if command == BITMAP { "grayscale" } else { "rgb" };
    app.run("file.new", json!({"width": 40, "height": 30, "mode": mode})).unwrap();
    app.run("edit.fill", json!({"color": "#e03020"})).unwrap();
    if layers {
        for _ in 0..2 {
            app.run("layer.new.layer", json!({})).unwrap();
            app.run("edit.fill", json!({"color": "#2040c0"})).unwrap();
        }
    }
    app
}

fn menu(app: &mut PhotocraftApp, command: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, command, params).unwrap()
}

fn answer(app: &mut PhotocraftApp, id: DialogId, choice: &str) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    finish_jobs(app);
}

/// The open dialog on top, other than a prompt.
fn mode_dialog(app: &PhotocraftApp) -> Option<DialogId> {
    let prompt = app.framework.dialogs.get::<StandardPrompt>().map(craft::ui::dialog::StackDialog::id);
    app.framework.dialogs.stack().ids().filter(|id| Some(*id) != prompt).last()
}

fn finish_jobs(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..5000 {
        if !app.session.has_jobs() {
            break;
        }
        crate::jobs_ui::tick(app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(!app.session.has_jobs(), "the jobs ended");
}

fn mode(app: &PhotocraftApp) -> ColorMode {
    app.session.active().unwrap().doc.mode
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layer_count()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn label(app: &PhotocraftApp) -> String {
    app.session.active().unwrap().history.current_label().to_owned()
}

fn can_redo(app: &PhotocraftApp) -> bool {
    app.session.active().unwrap().history.can_redo()
}

#[test]
fn a_layered_document_is_asked_and_cancel_changes_nothing() {
    for command in [INDEXED, MULTICHANNEL, BITMAP] {
        let mut app = app(command, true);
        let (before, count, from, journal) = (steps(&app), layers(&app), mode(&app), app.session.journal.len());
        menu(&mut app, command, json!({}));
        let id = question(&app).unwrap_or_else(|| panic!("{command}: the flatten question"));
        assert_eq!(layers(&app), count, "{command}: nothing flattens before the answer");
        assert!(mode_dialog(&app).is_none(), "{command}: the mode's dialog waits for the answer");
        answer(&mut app, id, "cancel");
        assert!(question(&app).is_none());
        assert!(mode_dialog(&app).is_none(), "{command}: Cancel ends the command");
        assert_eq!((layers(&app), mode(&app), steps(&app)), (count, from, before), "{command}");
        assert_eq!(app.session.journal.len(), journal, "{command}: nothing recorded");
    }
}

#[test]
fn ok_opens_the_dialog_on_the_flattened_document_and_its_cancel_brings_the_layers_back() {
    for command in [INDEXED, BITMAP] {
        let mut app = app(command, true);
        let (before, count, from, journal) = (steps(&app), layers(&app), mode(&app), app.session.journal.len());
        menu(&mut app, command, json!({}));
        let id = question(&app).unwrap();
        answer(&mut app, id, "proceed");
        let dialog = mode_dialog(&app).unwrap_or_else(|| panic!("{command}: its dialog follows OK"));
        assert_eq!(layers(&app), 1, "{command}: the Layers panel shows only the Background while the dialog is open");
        assert!(app.session.active().unwrap().doc.background().is_some(), "{command}");
        assert_eq!(mode(&app), from, "{command}: nothing converts before the dialog's OK");
        let ctx = app.ctx().clone();
        crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
        assert!(mode_dialog(&app).is_none());
        assert_eq!((layers(&app), mode(&app), steps(&app)), (count, from, before), "{command}: Cancel brings the layers back");
        assert!(!can_redo(&app), "{command}: Cancel leaves nothing to redo");
        assert_eq!(app.session.journal.len(), journal, "{command}: nothing recorded");
    }
}

#[test]
fn ok_in_the_dialog_converts_in_one_history_state_named_after_the_entry() {
    for (command, to, name) in [(INDEXED, ColorMode::Indexed, "Indexed Color"), (BITMAP, ColorMode::Bitmap, "Bitmap")] {
        let mut app = app(command, true);
        let (before, count, from) = (steps(&app), layers(&app), mode(&app));
        menu(&mut app, command, json!({}));
        let id = question(&app).unwrap();
        answer(&mut app, id, "proceed");
        let dialog = mode_dialog(&app).unwrap();
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
        finish_jobs(&mut app);
        assert_eq!((mode(&app), layers(&app)), (to, 1), "{command}");
        assert_eq!(steps(&app), before + 1, "{command}: one history state, no separate flatten state");
        assert!(label(&app).starts_with(name), "{command}: {}", label(&app));
        assert!(app.session.undo());
        assert_eq!((mode(&app), layers(&app)), (from, count), "{command}: one Undo brings the layers back");
    }
}

#[test]
fn multichannel_ok_converts_in_one_history_state() {
    let mut app = app(MULTICHANNEL, true);
    let (before, count) = (steps(&app), layers(&app));
    menu(&mut app, MULTICHANNEL, json!({}));
    let id = question(&app).unwrap();
    answer(&mut app, id, "proceed");
    assert!(mode_dialog(&app).is_none());
    assert_eq!((mode(&app), layers(&app)), (ColorMode::Multichannel, 1));
    assert_eq!(steps(&app), before + 1);
    assert!(label(&app).starts_with("Multichannel"), "{}", label(&app));
    assert!(app.session.undo());
    assert_eq!((mode(&app), layers(&app)), (ColorMode::Rgb, count));
}

#[test]
fn a_lone_background_is_not_asked() {
    for command in [INDEXED, BITMAP] {
        let mut app = app(command, false);
        menu(&mut app, command, json!({}));
        assert!(question(&app).is_none(), "{command}");
        assert!(mode_dialog(&app).is_some(), "{command}: its dialog opens at once");
    }
    let mut app = app(MULTICHANNEL, false);
    menu(&mut app, MULTICHANNEL, json!({}));
    assert!(question(&app).is_none());
    assert_eq!(mode(&app), ColorMode::Multichannel);
}

#[test]
fn a_run_with_params_is_not_asked() {
    for (command, params, to) in [
        (INDEXED, json!({"palette": "exact", "forced": "none", "dither": "none"}), ColorMode::Indexed),
        (BITMAP, json!({"method": "threshold"}), ColorMode::Bitmap),
    ] {
        let mut app = app(command, true);
        menu(&mut app, command, params);
        finish_jobs(&mut app);
        assert!(question(&app).is_none(), "{command}");
        assert_eq!((mode(&app), layers(&app)), (to, 1), "{command}");
    }
}

#[test]
fn a_document_without_a_background_opens_the_dialog_on_its_layers() {
    let mut app = app(INDEXED, true);
    let background = app.session.active().unwrap().doc.layers[0].id;
    app.run("layer.delete", json!({"layer": background})).unwrap();
    let count = layers(&app);
    assert!(count > 1);
    menu(&mut app, INDEXED, json!({}));
    let id = question(&app).unwrap();
    answer(&mut app, id, "proceed");
    let dialog = mode_dialog(&app).expect("the dialog follows OK");
    assert_eq!(layers(&app), count, "Flatten Image would fill the transparent pixels, so nothing flattens to be shown");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    assert_eq!(layers(&app), count);
}

/// With an undone edit to redo, the flatten to show the dialog would end that redo for good, since Cancel takes the
/// flatten back without an Undo. The dialog then opens on the layers, and Cancel leaves the edit to redo.
#[test]
fn with_an_edit_to_redo_cancel_in_the_dialog_keeps_it() {
    for command in [INDEXED, BITMAP] {
        let mut app = app(command, true);
        app.run("layer.new.layer", json!({})).unwrap();
        assert!(app.session.undo());
        let (before, count, from) = (steps(&app), layers(&app), mode(&app));
        assert!(can_redo(&app));
        menu(&mut app, command, json!({}));
        let id = question(&app).unwrap();
        answer(&mut app, id, "proceed");
        let dialog = mode_dialog(&app).unwrap_or_else(|| panic!("{command}: its dialog follows OK"));
        assert_eq!(layers(&app), count, "{command}: nothing flattens to be shown");
        let ctx = app.ctx().clone();
        crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
        assert_eq!((layers(&app), mode(&app), steps(&app)), (count, from, before), "{command}");
        assert!(can_redo(&app), "{command}: the undone edit can still be redone");
        assert!(app.session.redo());
        assert_eq!(layers(&app), count + 1, "{command}: Redo brings the undone layer back");
    }
}
