//! #26717: the Variables dialog checks names as the reference does. OK with a name it refuses keeps
//! the dialog open and shows the reference's alert (titled "Variables", with one OK button); the
//! document's variables are unchanged. Valid names go through.

use super::*;
use photocraft_engine::variables_cmds::{EMPTY_NAME, INVALID_NAME, different_type};

fn def(name: &str, layer: u64, ty: &str) -> VarDef {
    VarDef { name: name.into(), layer, ty: ty.into(), method: fit(), align: center(), clip: false }
}

/// An app with one pixel layer and the Variables dialog open on its Define page.
fn app_with_dialog() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    let layer = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    menu(&mut app, "image.variables.define", &json!({})).unwrap().unwrap();
    assert!(app.framework.dialogs.get::<VariablesDialog>().is_some(), "the dialog is open");
    (app, layer)
}

/// The messages of the open framework alerts. (Their "Variables" title is the window's name, which only a
/// rendered frame shows.)
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    app.framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter(|d| d.key.as_deref() == Some("alert"))
        .filter_map(|d| d.fields?.get("message")?.as_str().map(String::from))
        .collect()
}

fn press_ok(app: &mut PhotocraftApp, defs: Vec<VarDef>) -> bool {
    let ctx = egui::Context::default();
    let dialog = app.framework.dialogs.get_mut::<VariablesDialog>().unwrap();
    dialog.state.defs = defs;
    let answered = dialog.confirm(&ctx).is_some();
    take(app, &ctx);
    answered
}

#[test]
fn a_refused_name_keeps_the_dialog_open_with_the_reference_alert() {
    for (name, message) in [("1abc", INVALID_NAME), ("a b", INVALID_NAME), ("", EMPTY_NAME)] {
        let (mut app, layer) = app_with_dialog();
        assert!(!press_ok(&mut app, vec![def(name, layer, "visibility")]), "{name:?}: OK is refused");
        assert_eq!(alerts(&app), [message], "{name:?}");
        assert!(app.framework.dialogs.get::<VariablesDialog>().is_some(), "{name:?}: the dialog stays open");
        assert!(app.session.active().unwrap().doc.variables.defs.is_empty(), "{name:?}: nothing is defined");
    }
}

#[test]
fn a_name_used_by_another_type_is_refused_in_the_dialog() {
    let (mut app, layer) = app_with_dialog();
    let defs = vec![def("PixelVariable1", layer, "pixelReplacement"), def("PixelVariable1", layer, "visibility")];
    assert!(!press_ok(&mut app, defs));
    assert_eq!(alerts(&app), [different_type("PixelVariable1")]);
}

#[test]
fn valid_names_pass_the_check() {
    let state = VariablesState {
        defs: vec![def("_x", 1, "visibility"), def(":x", 2, "visibility"), def("a.b-c_d:e", 3, "textReplacement"), def("Ä", 4, "visibility")],
        ..Default::default()
    };
    assert_eq!(state.name_problem(), None);
    let (mut app, layer) = app_with_dialog();
    assert!(press_ok(&mut app, vec![def("headline", layer, "visibility")]), "OK goes through");
    assert!(alerts(&app).is_empty());
}
