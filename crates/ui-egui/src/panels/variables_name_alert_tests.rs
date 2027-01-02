//! #26717: the Variables dialog checks names by the rules `image.variables.define` applies. OK with a
//! refused name keeps the dialog open and shows an alert (titled "Variables", with one OK button) whose
//! English text is the engine's refusal; the document's variables are unchanged. Valid names go through.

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
fn a_refused_name_keeps_the_dialog_open_with_its_alert() {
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

/// The alerts go through the translation system with the English text as the key; the other-type alert keeps
/// the name in its placeholder.
#[test]
fn the_name_alerts_are_translated() {
    let catalog: &'static str = format!(
        "\t{EMPTY_NAME}\tNom vide\n\t{INVALID_NAME}\tNom refusé\n\tAnother variable of a different type is already called \u{201c}{{name}}\u{201d}.\tAutre type : {{name}}\n"
    )
    .leak();
    let french = crate::i18n::fixture_lang("fr", catalog);
    let problem = |defs: Vec<VarDef>| crate::i18n::with_language(french, || VariablesState { defs, ..Default::default() }.name_problem());
    assert_eq!(problem(vec![def("", 1, "visibility")]).as_deref(), Some("Nom vide"));
    assert_eq!(problem(vec![def("a b", 1, "visibility")]).as_deref(), Some("Nom refusé"));
    let clash = problem(vec![def("v", 1, "pixelReplacement"), def("v", 2, "visibility")]);
    assert_eq!(clash.as_deref(), Some("Autre type : v"));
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

type H = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// The app rendered through the dialog host, the Variables dialog holding `defs`.
fn rendered(defs: impl FnOnce(u64) -> Vec<VarDef>) -> H {
    let (mut app, layer) = app_with_dialog();
    app.framework.dialogs.get_mut::<VariablesDialog>().unwrap().state.defs = defs(layer);
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_step_dt(1.0 / 60.0)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

/// A rendered OK press with valid names closes the dialog and saves them.
#[test]
fn ok_with_valid_names_closes_and_saves() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    let mut h = rendered(|layer| vec![def("headline", layer, "visibility")]);
    h.get_by_role(Role::Dialog).get_by_label("OK").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get::<VariablesDialog>().is_none(), "the dialog closed");
    let names: Vec<_> = h.state().session.active().unwrap().doc.variables.defs.iter().map(|d| d.name.clone()).collect();
    assert_eq!(names, ["headline"]);
}

/// A rendered OK press with a refused name: the alert shows, and once it is dismissed the Variables window is still
/// on screen with nothing saved, so the name can be corrected.
#[test]
fn ok_with_a_refused_name_keeps_the_window_on_screen() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    let mut h = rendered(|layer| vec![def("1abc", layer, "visibility")]);
    h.get_by_role(Role::Dialog).get_by_label("OK").click();
    h.run_steps(4);
    assert_eq!(alerts(h.state()), [INVALID_NAME]);
    h.get_by_role(Role::AlertDialog).get_by_label("OK").click();
    h.run_steps(4);
    assert!(alerts(h.state()).is_empty(), "the alert is dismissed");
    assert!(h.state().framework.dialogs.get::<VariablesDialog>().is_some(), "the dialog is still open");
    assert!(h.query_by_role(Role::Dialog).is_some(), "and its window is on screen");
    assert!(h.state().session.active().unwrap().doc.variables.defs.is_empty(), "nothing is saved");
}

/// A name longer than the engine keeps is cut in the data sets' values as in the definition, so OK saves values that
/// still find their variable.
#[test]
fn a_long_name_is_cut_in_the_data_sets_too() {
    let (mut app, layer) = app_with_dialog();
    let long: String = std::iter::repeat_n('v', 300).collect();
    let state = VariablesState {
        defs: vec![def(&long, layer, "visibility")],
        data_sets: vec![DataSetRow {
            name: "One".into(),
            values: vec![SetValue { variable: long.clone(), kind: "visibility".into(), value: Cell::Flag(false) }],
        }],
        ..Default::default()
    };
    save(&mut app, &state, None, None).unwrap();
    let vars = &app.session.active().unwrap().doc.variables;
    assert_eq!(vars.defs[0].name.chars().count(), 255);
    assert_eq!(vars.data_sets[0].values[0].variable, vars.defs[0].name, "the value names the stored variable");
}

/// Names are checked as typed, before the cut: a refused character past the 255th still refuses the
/// name, and nothing is saved.
#[test]
fn a_refused_character_past_the_cut_is_still_refused() {
    let (mut app, layer) = app_with_dialog();
    let name: String = std::iter::repeat_n('v', 255).chain([' ', 'x']).collect();
    let state = VariablesState { defs: vec![def(&name, layer, "visibility")], ..Default::default() };
    assert_eq!(save(&mut app, &state, None, None), Err(INVALID_NAME.to_string()));
    assert!(app.session.active().unwrap().doc.variables.defs.is_empty());
}

/// A value left over for a name no variable has is dropped, so it can't take the place of the current variable's
/// value when both names cut to the same 255 characters.
#[test]
fn a_stale_value_does_not_shadow_the_current_one_after_the_cut() {
    let (mut app, layer) = app_with_dialog();
    let current: String = std::iter::repeat_n('v', 300).collect();
    let stale: String = std::iter::repeat_n('v', 280).collect();
    let value = |variable: &str, on: bool| SetValue { variable: variable.into(), kind: "visibility".into(), value: Cell::Flag(on) };
    let state = VariablesState {
        defs: vec![def(&current, layer, "visibility")],
        data_sets: vec![DataSetRow { name: "One".into(), values: vec![value(&stale, true), value(&current, false)] }],
        ..Default::default()
    };
    save(&mut app, &state, None, None).unwrap();
    let set = &app.session.active().unwrap().doc.variables.data_sets[0];
    assert_eq!(set.values.len(), 1, "{:?}", set.values);
    assert_eq!(set.values[0].value, photocraft_doc::variables::Value::Visibility(false), "the current variable's value is kept");
}

/// A value for a name no variable has right now (removed for the moment, say) is kept, so defining the name again
/// finds it; only a value that would stand in for a current variable after the cut is dropped.
#[test]
fn a_value_for_an_undefined_name_is_kept() {
    let (mut app, layer) = app_with_dialog();
    let value = |variable: &str| SetValue { variable: variable.into(), kind: "visibility".into(), value: Cell::Flag(false) };
    let state = VariablesState {
        defs: vec![def("headline", layer, "visibility")],
        data_sets: vec![DataSetRow { name: "One".into(), values: vec![value("headline"), value("later")] }],
        ..Default::default()
    };
    save(&mut app, &state, None, None).unwrap();
    let set = &app.session.active().unwrap().doc.variables.data_sets[0];
    let names: Vec<_> = set.values.iter().map(|v| v.variable.as_str()).collect();
    assert_eq!(names, ["headline", "later"]);
}

/// Two undefined names with the same first 255 characters stay two keys: neither merges into the other, and neither
/// matches a variable defined later under the cut name.
#[test]
fn undefined_long_names_keep_their_own_keys() {
    let (mut app, layer) = app_with_dialog();
    let stem: String = std::iter::repeat_n('v', 255).collect();
    let (a, b) = (format!("{stem}a"), format!("{stem}b"));
    let value = |variable: &str, on: bool| SetValue { variable: variable.into(), kind: "visibility".into(), value: Cell::Flag(on) };
    let state = VariablesState {
        defs: vec![def("headline", layer, "visibility")],
        data_sets: vec![DataSetRow { name: "One".into(), values: vec![value(&a, false), value(&b, true)] }],
        ..Default::default()
    };
    save(&mut app, &state, None, None).unwrap();
    let set = &app.session.active().unwrap().doc.variables.data_sets[0];
    let names: Vec<_> = set.values.iter().map(|v| v.variable.as_str()).collect();
    assert_eq!(names, [a.as_str(), b.as_str()]);
}

/// Apply with a refused name raises the name alert, as OK does, and saves nothing.
#[test]
fn apply_with_a_refused_name_raises_the_alert() {
    let (mut app, layer) = app_with_dialog();
    let ctx = egui::Context::default();
    let dialog = app.framework.dialogs.get_mut::<VariablesDialog>().unwrap();
    dialog.state.defs = vec![def("a b", layer, "visibility")];
    dialog.apply = Some(0);
    take(&mut app, &ctx);
    assert_eq!(alerts(&app), [INVALID_NAME]);
    assert!(app.session.active().unwrap().doc.variables.defs.is_empty());
}

/// A document saved before the name rules can still hold a refused name. Apply with no edit sends no definition, so
/// it applies the data set with no alert; an Apply after an edit defines the variables and is refused.
#[test]
fn an_unedited_apply_works_for_a_document_with_an_older_name() {
    let (mut app, layer) = app_with_dialog();
    app.run("image.variables.define", json!({"defs": [{"name": "headline", "layer": layer, "type": "visibility"}]})).unwrap();
    app.run("image.variables.dataSets", json!({"dataSets": [{"name": "One", "values": [{"variable": "headline", "kind": "visibility", "value": false}]}]}))
        .unwrap();
    app.session
        .edit("older file", |doc, _| {
            doc.variables.defs[0].name = "a b".into();
            doc.variables.data_sets[0].values[0].variable = "a b".into();
            Ok(())
        })
        .unwrap();
    let ctx = egui::Context::default();
    menu(&mut app, "image.variables.dataSets", &json!({})).unwrap().unwrap();
    // The new dialog replaced the open one: take that one's Cancel first, as the app's next frame does.
    take(&mut app, &ctx);
    app.framework.dialogs.get_mut::<VariablesDialog>().unwrap().apply = Some(0);
    take(&mut app, &ctx);
    assert!(alerts(&app).is_empty(), "no name alert: {:?}", alerts(&app));
    assert!(app.ui.status.is_empty(), "{}", app.ui.status);
    assert_eq!(app.session.active().unwrap().doc.variables.active, Some(0), "the data set is applied");

    let dialog = app.framework.dialogs.get_mut::<VariablesDialog>().unwrap();
    dialog.state.defs[0].clip = true;
    dialog.apply = Some(0);
    take(&mut app, &ctx);
    assert_eq!(alerts(&app), [INVALID_NAME], "an edited Apply defines the variables and is refused");
}

/// Two same-type names that are equal once cut to 255 characters would be refused by the engine as a duplicate after
/// the dialog had closed: OK is refused here instead, the dialog stays open and nothing is saved. The same name twice
/// is refused alike.
#[test]
fn same_type_names_that_cut_to_one_name_are_refused_in_the_dialog() {
    let stem: String = std::iter::repeat_n('v', 255).collect();
    for (first, second) in [(format!("{stem}a"), format!("{stem}b")), ("v".to_string(), "v".to_string())] {
        let (mut app, layer) = app_with_dialog();
        let defs = vec![def(&first, layer, "visibility"), def(&second, layer, "visibility")];
        assert!(!press_ok(&mut app, defs), "OK is refused");
        let stored: String = first.chars().take(255).collect();
        assert_eq!(alerts(&app), [format!("Another variable is already called \u{201c}{stored}\u{201d}.")]);
        assert!(app.framework.dialogs.get::<VariablesDialog>().is_some(), "the dialog stays open");
        assert!(app.session.active().unwrap().doc.variables.defs.is_empty(), "nothing is saved");
    }
}
