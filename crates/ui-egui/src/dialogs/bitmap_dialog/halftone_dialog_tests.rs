//! #28996: Halftone Screen… asks for Frequency, Angle and Shape in a dialog of its own after the Bitmap dialog's OK.
use craft::automation::actions::ActionList;
use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_color::ColorMode;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt as _};
use serde_json::{Value, json};

use super::COMMAND;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The second dialog's key.
const HALFTONE: &str = "image.mode.bitmap.halftoneScreen";

/// A grey 40 × 20 Grayscale document at 72 ppi, so every method leaves both black and white dots.
fn new_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 40, "height": 20, "mode": "grayscale", "resolution": 72})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#808080"})).unwrap();
    app.sync_views();
}

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    new_document(&mut app);
    app
}

fn frames(app: &mut PhotocraftApp) {
    for _ in 0..3 {
        crate::canvas::testing::frame(app);
    }
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let id = crate::filter_dialog::open(app, COMMAND).expect("the Bitmap dialog opens");
    frames(app);
    id
}

fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap_or_else(|error| panic!("{field}: {error}"));
}

fn confirm(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    frames(app);
}

/// The open Halftone Screen dialog and its fields.
fn halftone(app: &PhotocraftApp) -> Option<(DialogId, Value)> {
    let open = app.framework.dialogs.open_dialogs().into_iter().find(|open| open.key.as_deref() == Some(HALFTONE))?;
    Some((open.id, open.fields.unwrap_or(Value::Null)))
}

/// Opens the Bitmap dialog, chooses Halftone Screen… with `output` as the Output resolution and confirms it.
fn to_halftone(app: &mut PhotocraftApp, output: f64) -> DialogId {
    let id = open(app);
    set(app, id, "method", json!("halftone"));
    set(app, id, "resolution", json!(output));
    confirm(app, id);
    assert!(app.framework.dialogs.get_dyn(id).is_none(), "the Bitmap dialog closed at its OK");
    halftone(app).expect("the Halftone Screen dialog opened").0
}

/// The document's dots, row by row.
fn dots(app: &PhotocraftApp) -> Vec<bool> {
    let doc = &app.session.active().unwrap().doc;
    let surface = doc.layers[0].surface().unwrap();
    (0..doc.size.height as i32).flat_map(|y| (0..doc.size.width as i32).map(move |x| (x, y))).map(|(x, y)| surface.pixel(x, y)[0] > 0.5).collect()
}

/// The dots `image.mode.bitmap` makes of the same document with `params`.
fn dots_of(params: Value) -> Vec<bool> {
    let mut app = app();
    app.run(COMMAND, params).unwrap();
    dots(&app)
}

fn harness(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn dialog_size(h: &H, title: &str) -> egui::Vec2 {
    h.get_by_role_and_label(Role::Dialog, title).rect().size()
}

fn labels(h: &H, label: &str) -> usize {
    h.query_all_by_label_contains(label).count()
}

/// How many parts of the window show `text` as their value, as a menu shows its choice.
fn values(h: &H, text: &str) -> usize {
    h.query_all(egui_kittest::kittest::By::new().predicate(|n| n.value().is_some_and(|value| value.contains(text)))).count()
}

#[test]
fn the_use_menu_reads_halftone_screen_with_dots_and_the_size_stays() {
    let entry = super::METHODS.iter().find(|(id, _)| *id == "halftone").expect("the method");
    assert_eq!(entry.1, "Halftone Screen…");
    assert_eq!(super::METHODS.map(|(id, _)| id), ["threshold", "pattern", "diffusion", "halftone", "customPattern"]);

    let mut app = app();
    let id = open(&mut app);
    set(&mut app, id, "method", json!("diffusion"));
    let mut h = harness(app);
    let before = dialog_size(&h, "Bitmap");
    set(h.state_mut(), id, "method", json!("halftone"));
    h.run_steps(4);
    assert_eq!(dialog_size(&h, "Bitmap"), before, "choosing Halftone Screen… does not change the dialog's size");
    assert!(values(&h, "Halftone Screen…") > 0, "the Use menu shows the method with its dots");
    for row in ["Frequency", "Angle", "Shape"] {
        assert_eq!(labels(&h, row), 0, "{row}: not a row of the Bitmap dialog");
    }
    // The rows are gone for automation as well: the settings are set in the second dialog.
    let ctx = h.ctx.clone();
    for field in ["frequency", "angle", "shape"] {
        assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, json!(10)).is_err(), "{field}");
    }
}

#[test]
fn ok_with_halftone_opens_the_halftone_screen_dialog_with_the_last_values() {
    let mut app = app();
    let history = app.session.active().unwrap().history.past_len();
    let second = to_halftone(&mut app, 72.0);
    let (_, fields) = halftone(&app).unwrap();
    assert_eq!((fields["frequency"].as_f64(), fields["angle"].as_f64(), fields["shape"].as_str()), (Some(53.0), Some(45.0), Some("round")), "{fields}");
    let current = app.session.active().unwrap();
    assert_eq!((current.doc.mode, current.history.past_len()), (ColorMode::Grayscale, history), "nothing is converted before the second OK");

    // Confirmed values are the next opening's, in another document as well.
    set(&mut app, second, "frequency", json!(60));
    set(&mut app, second, "frequency.unit", json!("lpcm"));
    set(&mut app, second, "angle", json!(30));
    set(&mut app, second, "shape", json!("line"));
    confirm(&mut app, second);
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Bitmap);
    new_document(&mut app);
    to_halftone(&mut app, 72.0);
    let (_, fields) = halftone(&app).unwrap();
    let last = (fields["frequency"].as_f64(), fields["frequency.unit"].as_str(), fields["angle"].as_f64(), fields["shape"].as_str());
    assert_eq!(last, (Some(60.0), Some("lpcm"), Some(30.0), Some("line")), "{fields}");

    // The dialog as drawn: its title, the three rows with the unit menu, OK and Cancel, and the keyboard in Frequency.
    let mut h = harness(app);
    h.get_by_role_and_label(Role::Dialog, "Halftone Screen");
    assert_eq!(h.query_all_by_role_and_label(Role::Dialog, "Bitmap").count(), 0, "the Bitmap dialog is closed");
    for row in ["Frequency", "Angle", "Shape"] {
        assert!(labels(&h, row) > 0, "{row}");
    }
    assert!(values(&h, "Lines/Centimeter") > 0, "the unit menu shows the unit of the last OK");
    assert!(values(&h, "Line") > 0, "the Shape menu");
    h.get_by_role_and_label(Role::Button, "OK");
    h.get_by_role_and_label(Role::Button, "Cancel");
    let focused: Vec<String> = h.query_all(egui_kittest::kittest::By::new().predicate(|n| n.is_focused())).filter_map(|n| n.accesskit_node().label()).collect();
    assert!(focused.iter().any(|label| label.contains("Frequency")), "Frequency has the keyboard, got {focused:?}");
    // Its text is selected: typing replaces the number instead of adding to it.
    h.event(egui::Event::Text("85".into()));
    h.run_steps(2);
    // Enter is OK, the default button: it takes the typed number and converts.
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(halftone(h.state()).is_none(), "Enter confirmed the dialog");
    assert_eq!(h.state().session.active().unwrap().doc.mode, ColorMode::Bitmap);
    // 85 lines/centimeter over the selected text, not 6085 or the 60 lines/inch the field opened with.
    let app = h.state_mut();
    new_document(app);
    to_halftone(app, 72.0);
    let (_, fields) = halftone(app).unwrap();
    assert_eq!(fields["frequency.unit"].as_str(), Some("lpcm"));
    let typed = fields["frequency"].as_f64().unwrap() / super::CM;
    assert!((typed - 85.0).abs() < 1e-6, "typed 85 lines/centimeter over the selected text, the field held {typed}");
}

#[test]
fn ok_in_the_second_dialog_converts_in_one_bitmap_state() {
    let mut app = app();
    let history = app.session.active().unwrap().history.past_len();
    let second = to_halftone(&mut app, 144.0);
    set(&mut app, second, "frequency", json!(20));
    set(&mut app, second, "angle", json!(0));
    set(&mut app, second, "shape", json!("line"));
    confirm(&mut app, second);
    assert!(!app.dialog_open(), "both dialogs are closed");
    let current = app.session.active().unwrap();
    let doc = &current.doc;
    assert_eq!((doc.size.width, doc.size.height, doc.resolution_dpi, doc.mode), (80, 40, 144.0, ColorMode::Bitmap), "the first dialog's Output");
    assert_eq!((current.history.past_len(), current.history.undo_label()), (history + 1, Some("Bitmap")), "one history state");
    // The screen is the one set in the second dialog, not the one the dialogs opened with.
    let expected = dots_of(json!({"method": "halftone", "resolution": 144, "frequency": 20, "angle": 0, "shape": "line"}));
    assert_eq!(dots(&app), expected);
    assert_ne!(expected, dots_of(json!({"method": "halftone", "resolution": 144})), "the settings differ from the defaults");
    assert!(app.session.undo());
    let current = app.session.active().unwrap();
    assert_eq!((current.doc.mode, current.doc.size.width, current.history.past_len()), (ColorMode::Grayscale, 40, history), "one Undo takes it back");
}

#[test]
fn cancel_or_escape_in_the_second_dialog_changes_nothing() {
    for escape in [false, true] {
        let mut app = app();
        let (before, history) = app.session.active().map(|st| (st.doc.clone(), st.history.past_len())).unwrap();
        let second = to_halftone(&mut app, 144.0);
        set(&mut app, second, "frequency", json!(20));
        let mut h = harness(app);
        if escape {
            h.key_press(egui::Key::Escape);
        } else {
            h.get_by_role_and_label(Role::Button, "Cancel").click();
        }
        h.run_steps(4);
        let app = h.state_mut();
        assert!(!app.dialog_open(), "escape {escape}: the Bitmap dialog does not come back");
        assert!(app.filter_preview.is_none(), "escape {escape}: no preview is left on the canvas");
        let current = app.session.active().unwrap();
        assert_eq!(current.doc, before, "escape {escape}");
        assert_eq!(current.history.past_len(), history, "escape {escape}");
        // A cancelled screen is not remembered, and neither is the first dialog's Output.
        let first = open(app);
        let fields = app.framework.dialogs.open_dialogs().into_iter().find(|open| open.id == first).and_then(|open| open.fields).unwrap();
        assert_eq!(fields["resolution"].as_f64(), Some(72.0), "escape {escape}: {fields}");
        set(app, first, "method", json!("halftone"));
        confirm(app, first);
        let (_, fields) = halftone(app).expect("the Halftone Screen dialog opens again");
        assert_eq!(fields["frequency"].as_f64(), Some(53.0), "escape {escape}: {fields}");
    }
}

#[test]
fn the_other_methods_convert_on_the_first_ok() {
    for method in ["threshold", "pattern", "diffusion", "customPattern"] {
        let mut app = app();
        let history = app.session.active().unwrap().history.past_len();
        let id = open(&mut app);
        set(&mut app, id, "method", json!(method));
        confirm(&mut app, id);
        assert!(!app.dialog_open(), "{method}: no second dialog");
        let current = app.session.active().unwrap();
        assert_eq!((current.doc.mode, current.history.past_len()), (ColorMode::Bitmap, history + 1), "{method}");
    }
}

#[test]
fn the_command_still_takes_every_halftone_param_without_a_dialog() {
    let mut app = app();
    let history = app.session.active().unwrap().history.past_len();
    app.run(COMMAND, json!({"method": "halftone", "frequency": 60, "angle": 30, "shape": "line", "resolution": 72})).unwrap();
    frames(&mut app);
    assert!(!app.dialog_open(), "the command asks nothing");
    let current = app.session.active().unwrap();
    assert_eq!((current.doc.mode, current.history.past_len()), (ColorMode::Bitmap, history + 1));
    let spec = photocraft_engine::commands::find(COMMAND).expect("the command").params;
    for param in
        ["\"method\"", "\"resolution\"", "\"frequency\":1..999=53", "\"angle\":-180..180=45", "\"shape\":\"round|ellipse|line|square|diamond|cross\"=\"round\""]
    {
        assert!(spec.contains(param), "{param} in {spec}");
    }
}

#[test]
fn the_first_dialogs_preview_shows_the_last_used_screen() {
    let mut app = app();
    let second = to_halftone(&mut app, 72.0);
    set(&mut app, second, "frequency", json!(20));
    set(&mut app, second, "angle", json!(0));
    set(&mut app, second, "shape", json!("line"));
    confirm(&mut app, second);
    new_document(&mut app);
    let id = open(&mut app);
    set(&mut app, id, "method", json!("halftone"));
    let fields = app.framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(id).unwrap().fields().clone();
    let params = crate::filter_dialog::command_params(COMMAND, &fields);
    assert_eq!((params["frequency"].as_f64(), params["angle"].as_f64(), params["shape"].as_str()), (Some(20.0), Some(0.0), Some("line")), "{params}");
}

/// An action whose one step is `image.mode.bitmap` with `params`, and its Record Again editor.
fn record_again(app: &mut PhotocraftApp, params: Value) -> DialogId {
    app.session.actions_mut().list.push(Action::new("A", vec![ActionStep::new(COMMAND, params)])).unwrap();
    app.sync_views();
    let reply = crate::actions::record_again::open(app, 0, 0).expect("the editor opens");
    frames(app);
    let id = app.framework.dialogs.stack().top().expect("the editor");
    assert_eq!(reply["dialog"], json!(id.value()));
    id
}

fn step(app: &PhotocraftApp) -> Value {
    app.session.actions().list.action(0).unwrap().steps[0].params.clone()
}

#[test]
fn record_again_of_a_halftone_step_asks_for_the_screen_too() {
    let recorded = json!({"method": "halftone", "frequency": 60, "angle": 30, "shape": "line"});
    // Cancel in the second dialog keeps the step and the document.
    let mut app = app();
    let first = record_again(&mut app, recorded.clone());
    confirm(&mut app, first);
    let (second, fields) = halftone(&app).expect("the Halftone Screen dialog opens on the step's screen");
    assert_eq!((fields["frequency"].as_f64(), fields["angle"].as_f64(), fields["shape"].as_str()), (Some(60.0), Some(30.0), Some("line")), "{fields}");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, second).unwrap();
    frames(&mut app);
    assert!(!app.dialog_open());
    assert_eq!(step(&app), recorded);
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Grayscale);
    assert!(app.held_record_again.is_none(), "the cancelled editor holds no step");

    // OK records the step again with the screen set there.
    let mut app = self::app();
    let first = record_again(&mut app, recorded);
    confirm(&mut app, first);
    let (second, _) = halftone(&app).expect("the Halftone Screen dialog");
    set(&mut app, second, "frequency", json!(70));
    confirm(&mut app, second);
    assert!(!app.dialog_open());
    let step = step(&app);
    assert_eq!(
        (step["method"].as_str(), step["frequency"].as_f64(), step["angle"].as_f64(), step["shape"].as_str()),
        (Some("halftone"), Some(70.0), Some(30.0), Some("line")),
        "{step}"
    );
}

/// Plays an action of a Halftone Screen step with its dialog toggle on, followed by Select › All, up to the Bitmap dialog.
fn play_to_the_bitmap_dialog(app: &mut PhotocraftApp) -> DialogId {
    let recorded = json!({"method": "halftone", "frequency": 60, "angle": 30, "shape": "line"});
    let mut action = Action::new("Screen", vec![ActionStep::new(COMMAND, recorded), ActionStep::new("select.all", json!({}))]);
    action.dialogs.insert(0);
    app.session.actions_mut().list.push(action).unwrap();
    app.run("actions.play", json!({"action": "Screen"})).unwrap();
    frames(app);
    app.framework.dialogs.stack().top().expect("the step's Bitmap dialog")
}

#[test]
fn a_playing_actions_halftone_step_asks_for_the_screen_and_goes_on_after_ok() {
    // OK in the second dialog converts with the screen set there, and the action plays its next step.
    let mut app = app();
    let history = app.session.active().unwrap().history.past_len();
    let first = play_to_the_bitmap_dialog(&mut app);
    confirm(&mut app, first);
    let (second, fields) = halftone(&app).expect("the Halftone Screen dialog opens on the step's screen");
    assert_eq!((fields["frequency"].as_f64(), fields["angle"].as_f64(), fields["shape"].as_str()), (Some(60.0), Some(30.0), Some("line")), "{fields}");
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Grayscale, "nothing is converted before the second OK");
    set(&mut app, second, "angle", json!(0));
    confirm(&mut app, second);
    assert!(!app.dialog_open());
    let current = app.session.active().unwrap();
    assert_eq!(current.doc.mode, ColorMode::Bitmap);
    assert!(current.doc.selection.is_some(), "the action went on to Select All");
    assert!(current.history.past_len() > history);
    assert_eq!(dots(&app), dots_of(json!({"method": "halftone", "frequency": 60, "angle": 0, "shape": "line"})));

    // Cancel there stops the action at the step: nothing is converted and the next step does not play.
    let mut app = self::app();
    let (before, history) = app.session.active().map(|st| (st.doc.clone(), st.history.past_len())).unwrap();
    let first = play_to_the_bitmap_dialog(&mut app);
    confirm(&mut app, first);
    let (second, _) = halftone(&app).expect("the Halftone Screen dialog");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, second).unwrap();
    frames(&mut app);
    assert!(!app.dialog_open());
    let current = app.session.active().unwrap();
    assert_eq!(current.doc, before);
    assert_eq!(current.history.past_len(), history);
    assert!(current.doc.selection.is_none(), "Select All did not play");
    assert_eq!(app.ui.status, "Action playback stopped");
}

#[test]
fn a_second_bitmap_dialog_confirmed_meanwhile_converts_once_with_its_own_output() {
    let mut app = app();
    let history = app.session.active().unwrap().history.past_len();
    to_halftone(&mut app, 144.0);
    // A script opens and confirms the Bitmap dialog again while the Halftone Screen dialog waits.
    let second = to_halftone(&mut app, 72.0);
    assert_eq!(app.framework.dialogs.open_dialogs().iter().filter(|open| open.key.as_deref() == Some(HALFTONE)).count(), 1);
    confirm(&mut app, second);
    assert!(!app.dialog_open());
    let current = app.session.active().unwrap();
    assert_eq!((current.doc.mode, current.doc.size.width, current.history.past_len()), (ColorMode::Bitmap, 40, history + 1), "the later dialog's Output, once");
}

/// The refusals the command gives at the second OK are given at the first, before the screen is asked for.
#[test]
fn a_document_the_command_refuses_is_refused_at_the_first_ok() {
    let mut app = app();
    let id = open(&mut app);
    set(&mut app, id, "method", json!("halftone"));
    // The document became a Bitmap one while the dialog was open: there is nothing left to convert.
    app.run(COMMAND, json!({"method": "threshold"})).unwrap();
    let before = app.session.active().unwrap().history.past_len();
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::confirm(&mut app, &ctx, id);
    frames(&mut app);
    assert!(halftone(&app).is_none(), "the screen is not asked for");
    assert_eq!(app.session.active().unwrap().history.past_len(), before, "nothing ran");
    assert!(app.ui.status_error, "the refusal is said: {}", app.ui.status);
    assert!(app.filter_preview.is_none(), "the refused dialog leaves no preview on the canvas");

    // Through the control channel the refusal is the reply's error, not a success.
    use crate::control::{ControlRequest, Reply, handle};
    let mut app = self::app();
    let id = open(&mut app);
    set(&mut app, id, "method", json!("halftone"));
    app.run(COMMAND, json!({"method": "threshold"})).unwrap();
    let ctx = app.ctx().clone();
    let (request, _answer) = ControlRequest::new("ui.dialog.confirm", json!({"dialog": id.value().to_string()}));
    let Reply::Done(reply) = handle(&mut app, &ctx, &request) else { panic!("replies at once") };
    assert_eq!(reply["ok"], json!(false), "the refusal is the reply's error: {reply}");
}

/// The Halftone Screen dialog confirmed by `ui.dialog.confirm` names itself in the reply: nothing is converted yet.
#[test]
fn the_control_reply_of_the_first_ok_names_the_screen_dialog() {
    use crate::control::{ControlRequest, Reply, handle};
    let mut app = app();
    let id = open(&mut app);
    set(&mut app, id, "method", json!("halftone"));
    let ctx = app.ctx().clone();
    let (request, _answer) = ControlRequest::new("ui.dialog.confirm", json!({"dialog": id.value().to_string()}));
    let Reply::Done(reply) = handle(&mut app, &ctx, &request) else { panic!("replies at once") };
    let (second, _) = halftone(&app).expect("the Halftone Screen dialog is open");
    assert_eq!(reply["result"]["dialog"], json!(second.value().to_string()), "the reply names the second dialog: {reply}");
}

/// While the Halftone Screen dialog waits for a Record Again, another Record Again is refused and the first keeps its step.
#[test]
fn a_second_record_again_is_refused_while_the_screen_waits() {
    let recorded = json!({"method": "halftone", "frequency": 60, "angle": 30, "shape": "line"});
    let mut app = app();
    let first = record_again(&mut app, recorded.clone());
    confirm(&mut app, first);
    let (second, _) = halftone(&app).expect("the Halftone Screen dialog");
    assert!(crate::actions::record_again::open(&mut app, 0, 0).is_err(), "refused while the screen is asked for");
    // The answer still records the step it was opened for.
    set(&mut app, second, "frequency", json!(70));
    confirm(&mut app, second);
    assert_eq!(step(&app)["frequency"].as_f64(), Some(70.0));
    assert!(app.held_record_again.is_none());
}

/// A Bitmap dialog the command refuses ends nothing: the conversion waiting for its screen goes on. And no Record Again
/// starts while a screen waits, whichever conversion it is for.
#[test]
fn a_refused_later_dialog_leaves_the_waiting_conversion_alone() {
    let mut app = app();
    let first = play_to_the_bitmap_dialog(&mut app);
    confirm(&mut app, first);
    let (screen, _) = halftone(&app).expect("the Halftone Screen dialog");
    assert!(crate::actions::record_again::open(&mut app, 0, 0).is_err(), "no Record Again while the screen waits");
    let later = open(&mut app);
    set(&mut app, later, "method", json!("threshold"));
    app.run(COMMAND, json!({"method": "threshold"})).unwrap();
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::confirm(&mut app, &ctx, later);
    frames(&mut app);
    assert!(app.ui.status_error, "the refusal is said: {}", app.ui.status);
    assert_eq!(halftone(&app).map(|(id, _)| id), Some(screen), "the screen dialog still waits");
}

/// A Bitmap dialog confirmed while a screen is still asked for, with any method, ends the waiting conversion first: a
/// playing action stops at its step and a Record Again keeps its step, and the later dialog converts once on its own.
#[test]
fn a_later_bitmap_dialog_of_any_method_ends_the_waiting_conversion() {
    for method in ["threshold", "halftone"] {
        // A playing action waits.
        let mut app = app();
        let first = play_to_the_bitmap_dialog(&mut app);
        confirm(&mut app, first);
        assert!(halftone(&app).is_some());
        let history = app.session.active().unwrap().history.past_len();
        let later = open(&mut app);
        set(&mut app, later, "method", json!(method));
        confirm(&mut app, later);
        if method == "halftone" {
            let (second, _) = halftone(&app).expect("the later dialog asks for its own screen");
            confirm(&mut app, second);
        }
        assert!(!app.dialog_open(), "{method}: no dialog is left open");
        let current = app.session.active().unwrap();
        assert_eq!((current.doc.mode, current.history.past_len()), (ColorMode::Bitmap, history + 1), "{method}: converted once");
        assert!(current.doc.selection.is_none(), "{method}: the stopped action did not go on to Select All");

        // A Record Again waits.
        let recorded = json!({"method": "halftone", "frequency": 60, "angle": 30, "shape": "line"});
        let mut app = self::app();
        let first = record_again(&mut app, recorded.clone());
        confirm(&mut app, first);
        assert!(halftone(&app).is_some());
        let later = open(&mut app);
        set(&mut app, later, "method", json!(method));
        confirm(&mut app, later);
        if method == "halftone" {
            let (second, _) = halftone(&app).expect("the later dialog asks for its own screen");
            confirm(&mut app, second);
        }
        assert!(!app.dialog_open(), "{method}: no dialog is left open");
        assert!(app.held_record_again.is_none(), "{method}: the editor holds nothing");
        assert_eq!(step(&app), recorded, "{method}: the recorded step is as it was");
        assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Bitmap, "{method}: the later dialog converted the document");
    }
}

/// The screen is kept once the conversion ran, also when the playing action cannot go on afterwards (it was edited while
/// the screen was asked for).
#[test]
fn the_screen_is_remembered_when_the_action_cannot_resume() {
    let mut app = app();
    let first = play_to_the_bitmap_dialog(&mut app);
    confirm(&mut app, first);
    let (second, _) = halftone(&app).expect("the Halftone Screen dialog");
    let mut file = app.session.actions().list.to_file();
    file.actions[0].steps[1].params = json!({"edited": true});
    app.session.actions_mut().list.replace(ActionList::from_file(file));
    set(&mut app, second, "frequency", json!(20));
    set(&mut app, second, "angle", json!(0));
    set(&mut app, second, "shape", json!("square"));
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::confirm(&mut app, &ctx, second);
    frames(&mut app);
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Bitmap, "the document was converted");
    new_document(&mut app);
    to_halftone(&mut app, 72.0);
    let (_, fields) = halftone(&app).unwrap();
    assert_eq!((fields["frequency"].as_f64(), fields["angle"].as_f64(), fields["shape"].as_str()), (Some(20.0), Some(0.0), Some("square")), "{fields}");
}
