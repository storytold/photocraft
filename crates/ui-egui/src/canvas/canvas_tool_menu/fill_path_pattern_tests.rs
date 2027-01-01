//! #29287: Fill Path's Contents has Pattern, with the pattern picker and the Script check box and list of Edit › Fill
//! in an Options section. OK fills the path with the pattern; with Script on it opens the script's own dialog, whose
//! OK fills inside the path. The pattern and the Script choice are remembered.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::pen_dialogs::{self, FILL_CONTENTS};
use crate::PhotocraftApp;
use crate::smart_filter_dialog::tests::{cancel, confirm, newest, open_count, pass, set};

type H = Harness<'static, Box<PhotocraftApp>>;

/// An empty 120 x 90 layer with a Work Path from 20,20 to 100,70.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 120, "height": 90, "background": "transparent"})).unwrap();
    let knots = json!([[20, 20], [100, 20], [100, 70], [20, 70]]);
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    app
}

/// Opens Fill Path for the Work Path and shows it once, so its fields hold the remembered values.
fn open(app: &mut PhotocraftApp) -> craft::ui::dialog::DialogId {
    pen_dialogs::open(app, "path.fill", "work");
    pass(app);
    newest(app)
}

fn harness(app: Box<PhotocraftApp>) -> H {
    let ctx = app.ctx().clone();
    let draw = |ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui);
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 900.0)).with_context(ctx).build_ui_state(draw, app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn field(app: &PhotocraftApp, key: &str) -> Option<Value> {
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(newest(app))?.fields();
    fields.text(key).map(|t| json!(t)).or_else(|| fields.bool(key).map(|b| json!(b)))
}

fn alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// The last command the app ran, with its params.
fn last_run(app: &PhotocraftApp) -> (String, Value) {
    app.session.journal.last().cloned().unwrap()
}

fn shows(h: &H, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// Whether the Script list is greyed, or `None` without one.
fn list_greyed(h: &H) -> Option<bool> {
    h.query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Script"))
        .map(|n| n.accesskit_node().is_disabled())
}

#[test]
fn pattern_is_the_second_entry_of_the_second_group_labelled_as_in_edit_fill() {
    let keys: Vec<&str> = FILL_CONTENTS.iter().map(|(key, _)| *key).collect();
    assert_eq!(keys, ["foreground", "background", "color", "contentAware", "pattern", "history", "black", "gray", "white"]);
    assert_eq!(FILL_CONTENTS[..], crate::dialogs::fill_ui::CONTENTS[..], "the entries and labels of Edit › Fill");
}

#[test]
fn choosing_pattern_shows_the_picker_and_the_script_rows_and_other_entries_hide_them() {
    let mut app = app();
    let id = open(&mut app);
    let mut h = harness(app);
    for label in ["Options", "Custom Pattern", "Script"] {
        assert!(!shows(&h, label), "{label} with Foreground Color");
    }
    set(h.state_mut(), id, "contents", json!("pattern"));
    h.run_steps(4);
    for label in ["Options", "Custom Pattern", "Script"] {
        assert!(shows(&h, label), "{label} with Pattern");
    }
    assert!(!shows(&h, "Color Adaptation"));
    let rows = ["Contents", "Options", "Custom Pattern", "Blending", "Opacity"];
    let tops = rows.map(|label| h.get_all_by_label(label).next().unwrap().rect().top());
    assert!(tops.is_sorted(), "Options stands between Contents and Blending: {tops:?}");
    assert_eq!(field(h.state(), "script"), Some(json!(false)), "Script starts off");
    assert_eq!(field(h.state(), "scriptName"), Some(json!("brickFill")), "and its list shows Brick Fill");
    assert_eq!(list_greyed(&h), Some(true), "the list is greyed until Script is on");
    set(h.state_mut(), id, "script", json!(true));
    h.run_steps(4);
    assert_eq!(list_greyed(&h), Some(false));
    for contents in ["black", "history", "white", "gray", "background"] {
        set(h.state_mut(), id, "contents", json!(contents));
        h.run_steps(4);
        assert!(!shows(&h, "Options") && !shows(&h, "Custom Pattern") && list_greyed(&h).is_none(), "{contents}");
    }
}

#[test]
fn ok_fills_the_path_with_the_pattern_and_remembers_the_choice() {
    let mut app = app();
    let before = past(&app);
    let id = open(&mut app);
    set(&mut app, id, "contents", json!("pattern"));
    let pattern = field(&app, "pattern").expect("a pattern is chosen");
    confirm(&mut app, id);
    assert_eq!(open_count(&app), 0);
    let (command, params) = last_run(&app);
    assert_eq!((command.as_str(), &params["contents"], &params["pattern"]), ("path.fill", &json!("pattern"), &pattern));
    assert!(params.get("script").is_none(), "{params}");
    assert_eq!(past(&app), before + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Fill Path"));
    assert!(alpha(&app, 60, 45) > 0.99, "inside the path");
    assert_eq!(alpha(&app, 10, 10), 0.0, "outside the path");
    open(&mut app);
    assert_eq!((field(&app, "contents"), field(&app, "pattern"), field(&app, "script")), (Some(json!("pattern")), Some(pattern), Some(json!(false))));
}

#[test]
fn with_script_on_ok_opens_the_script_dialog_and_its_ok_fills_inside_the_path() {
    let mut app = app();
    let before = past(&app);
    let id = open(&mut app);
    set(&mut app, id, "contents", json!("pattern"));
    set(&mut app, id, "script", json!(true));
    set(&mut app, id, "feather", json!(5));
    confirm(&mut app, id);
    pass(&mut app);
    assert_eq!(open_count(&app), 1, "Fill Path closed, the script dialog is open");
    let key = app.framework.dialogs.open_dialogs().pop().and_then(|d| d.key);
    assert_eq!(key.as_deref(), Some("edit.fill.script.brickFill"), "the dialog Edit › Fill opens");
    assert_eq!(past(&app), before, "nothing filled yet");
    let h = harness(app);
    assert!(h.query_all_by_role(Role::Dialog).any(|n| n.accesskit_node().label().as_deref() == Some("Brick Fill")), "titled with the script's name");
    let mut app = h.into_state();
    let top = newest(&app);
    confirm(&mut app, top);
    assert_eq!(open_count(&app), 0);
    let (command, params) = last_run(&app);
    assert_eq!(command, "path.fill");
    assert_eq!(
        (&params["contents"], &params["script"], &params["name"], &params["feather"]),
        (&json!("pattern"), &json!("brickFill"), &json!("work"), &json!(5.0))
    );
    assert!(params["offsetBetweenRows"].is_number(), "the script's values ride along: {params}");
    assert_eq!(past(&app), before + 1, "one history state");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Fill Path"));
    assert!(alpha(&app, 60, 45) > 0.99, "inside the path");
    let edge = alpha(&app, 18, 45);
    assert!(edge > 0.0 && edge < 1.0, "the feather softens the edge: {edge}");
    assert_eq!(alpha(&app, 60, 88), 0.0, "outside the path");
    open(&mut app);
    assert_eq!(
        (field(&app, "contents"), field(&app, "script"), field(&app, "scriptName")),
        (Some(json!("pattern")), Some(json!(true)), Some(json!("brickFill")))
    );
}

#[test]
fn cancel_in_the_script_dialog_fills_nothing() {
    let mut app = app();
    let before = past(&app);
    let id = open(&mut app);
    set(&mut app, id, "contents", json!("pattern"));
    set(&mut app, id, "script", json!(true));
    confirm(&mut app, id);
    pass(&mut app);
    let top = newest(&app);
    cancel(&mut app, top);
    assert_eq!(open_count(&app), 0);
    assert_eq!(past(&app), before);
    assert_eq!(alpha(&app, 60, 45), 0.0);
}
