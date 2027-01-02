//! #26697: Image › Variables › Data Sets › New starts from the document. The first set takes each layer's current
//! visibility and text (line breaks kept) with pixels empty; a later set copies the current set at the end; a
//! variable added while sets exist gets the document's value in every set. Values the reference application doesn't
//! show (a Text variable on a pixel layer, a Pixel Replacement) keep their fixed defaults.

use super::*;
use crate::{PhotocraftApp, Services};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::Session;

type H = Harness<'static, Box<PhotocraftApp>>;

/// 300x200 document: pixel layers `photo` and `badge`, point text `title`. Returns the app and the three ids.
fn app(text: &str, badge_visible: bool) -> (Box<PhotocraftApp>, [u64; 3]) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    let photo = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let badge = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let title = s.execute("type.create", json!({"x": 10, "y": 100, "text": text})).unwrap()["layer"].as_u64().unwrap();
    if !badge_visible {
        s.execute("layer.hideLayers", json!({"layer": badge})).unwrap();
    }
    (PhotocraftApp::new(s, Services::default()), [photo, badge, title])
}

fn def(name: &str, layer: u64, ty: &str) -> Value {
    json!({"name": name, "layer": layer, "type": ty})
}

fn open(app: Box<PhotocraftApp>) -> H {
    open_on(app, "image.variables.dataSets")
}

fn open_on(app: Box<PhotocraftApp>, command: &str) -> H {
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(4);
    h
}

fn state(h: &mut H) -> &mut VariablesState {
    &mut h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().expect("the Variables dialog is open").state
}

/// Adds a variable the way `ui.dialog.set` does: the Data Sets page fills missing values only when its inputs change.
fn add_def(h: &mut H, def: VarDef) {
    let ctx = h.ctx.clone();
    let dialog = h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().expect("the Variables dialog is open");
    let mut defs = dialog.state.defs.clone();
    defs.push(def);
    dialog.set_json_field(&ctx, "defs", json!(defs)).unwrap();
}

fn click_new(h: &mut H) {
    h.get_by_role_and_label(egui::accesskit::Role::Button, "New").click();
    h.run_steps(4);
}

/// The values of set `i` as (variable, value).
fn values(h: &mut H, i: usize) -> Vec<(String, Cell)> {
    state(h).data_sets[i].values.iter().map(|v| (v.variable.clone(), v.value.clone())).collect()
}

fn flag(b: bool) -> Cell {
    Cell::Flag(b)
}
fn text(t: &str) -> Cell {
    Cell::Text(t.into())
}

fn define(app: &mut PhotocraftApp, defs: Vec<Value>) {
    app.session.execute("image.variables.define", json!({"defs": defs})).unwrap();
}

#[test]
fn first_new_takes_visibility_and_text_from_the_document() {
    let (mut app, [photo, badge, title]) = app("Alpha\nLine2", false);
    define(&mut app, vec![def("Title", title, "textReplacement"), def("Badge", badge, "visibility"), def("Photo", photo, "pixelReplacement")]);
    let mut h = open(app);
    click_new(&mut h);
    assert_eq!(state(&mut h).data_sets.len(), 1);
    assert_eq!(state(&mut h).data_sets[0].name, "Data Set 1");
    assert_eq!(values(&mut h, 0), [("Title".into(), text("Alpha\nLine2")), ("Badge".into(), flag(false)), ("Photo".into(), text(""))]);
}

#[test]
fn first_new_keeps_a_visible_layer_visible() {
    let (mut app, [_, badge, title]) = app("Hello", true);
    define(&mut app, vec![def("Title", title, "textReplacement"), def("Badge", badge, "visibility")]);
    let mut h = open(app);
    click_new(&mut h);
    assert_eq!(values(&mut h, 0), [("Title".into(), text("Hello")), ("Badge".into(), flag(true))]);
}

#[test]
fn later_new_copies_the_current_set_at_the_end_and_leaves_the_others() {
    let (mut app, [photo, badge, title]) = app("Hello", true);
    define(&mut app, vec![def("Title", title, "textReplacement"), def("Badge", badge, "visibility"), def("Photo", photo, "pixelReplacement")]);
    let mut h = open(app);
    click_new(&mut h);
    click_new(&mut h);
    // Edit the second (current) set, then make a third from it.
    for v in &mut state(&mut h).data_sets[1].values {
        match v.variable.as_str() {
            "Title" => v.value = text("Second"),
            "Badge" => v.value = flag(false),
            _ => v.value = text("a.png"),
        }
    }
    let first = values(&mut h, 0);
    let second = values(&mut h, 1);
    click_new(&mut h);
    assert_eq!(state(&mut h).data_sets.len(), 3);
    assert_eq!(state(&mut h).cur, 2);
    assert_eq!(state(&mut h).data_sets[2].name, "Data Set 3");
    assert_eq!(values(&mut h, 2), second);
    assert_eq!(values(&mut h, 0), first);
    assert_eq!(values(&mut h, 1), second);
    assert_eq!(second, [("Title".into(), text("Second")), ("Badge".into(), flag(false)), ("Photo".into(), text("a.png"))]);
}

#[test]
fn a_variable_added_while_sets_exist_gets_the_documents_value_in_every_set() {
    let (mut app, [_, badge, title]) = app("Alpha\nLine2", false);
    define(&mut app, vec![def("Badge", badge, "visibility")]);
    let mut h = open(app);
    click_new(&mut h);
    click_new(&mut h);
    add_def(&mut h, VarDef { name: "Title".into(), layer: title, ty: "textReplacement".into(), method: fit(), align: center(), clip: false });
    h.run_steps(3);
    for i in 0..2 {
        let got = values(&mut h, i);
        assert_eq!(got.iter().find(|(n, _)| n == "Title").map(|(_, v)| v.clone()), Some(text("Alpha\nLine2")), "set {i}");
    }
}

/// Review of #34224: a variable whose type changed while sets exist gets a value of its new kind in a later set
/// (from the document), not the current set's value of the old kind. The current set keeps its value.
#[test]
fn later_new_after_a_type_change_starts_the_variable_from_the_document() {
    let (mut app, [_, _, title]) = app("Hello", true);
    define(&mut app, vec![def("V", title, "visibility")]);
    let mut h = open(app);
    click_new(&mut h);
    assert_eq!(values(&mut h, 0), [("V".into(), flag(true))]);
    state(&mut h).defs[0].ty = "textReplacement".into();
    h.run_steps(2);
    click_new(&mut h);
    assert_eq!(values(&mut h, 1), [("V".into(), text("Hello"))], "a text cell with the layer's text");
    assert_eq!(values(&mut h, 0), [("V".into(), flag(true))], "the current set is unchanged");
}

/// A set may hold two cells for one variable (a loaded or scripted set); the first is the one in effect. After a type
/// change New judges that one: a later cell of the new kind isn't carried over in its place.
#[test]
fn later_new_judges_the_first_of_duplicate_cells() {
    let (mut app, [_, _, title]) = app("Hello", true);
    define(&mut app, vec![def("V", title, "visibility")]);
    let mut h = open(app);
    click_new(&mut h);
    state(&mut h).data_sets[0].values = vec![
        SetValue { variable: "V".into(), kind: kind_of("visibility").into(), value: flag(false) },
        SetValue { variable: "V".into(), kind: kind_of("textReplacement").into(), value: text("Shadow") },
    ];
    state(&mut h).defs[0].ty = "textReplacement".into();
    h.run_steps(2);
    click_new(&mut h);
    assert_eq!(values(&mut h, 1), [("V".into(), text("Hello"))], "the layer's text, not the inactive duplicate");
}

// Not measured: these keep today's fixed defaults, on the old and the new code.

#[test]
fn a_text_variable_on_a_pixel_layer_starts_empty() {
    let (mut app, [photo, ..]) = app("Hello", true);
    define(&mut app, vec![def("T", photo, "textReplacement")]);
    let mut h = open(app);
    click_new(&mut h);
    assert_eq!(values(&mut h, 0), [("T".into(), text(""))]);
}

#[test]
fn a_pixel_replacement_starts_with_no_file() {
    let (mut app, [photo, ..]) = app("Hello", true);
    define(&mut app, vec![def("P", photo, "pixelReplacement")]);
    let mut h = open(app);
    click_new(&mut h);
    assert_eq!(values(&mut h, 0), [("P".into(), text(""))]);
}

#[test]
fn new_appends_and_selects_a_set_named_by_count() {
    let (mut app, [_, badge, _]) = app("Hello", true);
    define(&mut app, vec![def("Badge", badge, "visibility")]);
    let mut h = open(app);
    click_new(&mut h);
    click_new(&mut h);
    let names: Vec<_> = state(&mut h).data_sets.iter().map(|s| s.name.clone()).collect();
    assert_eq!(names, ["Data Set 1", "Data Set 2"]);
    assert_eq!(state(&mut h).cur, 1);
}

#[test]
fn a_sparse_saved_set_keeps_the_fixed_default_for_a_saved_variable() {
    let (mut app, [_, badge, _]) = app("Hello", false);
    define(&mut app, vec![def("Badge", badge, "visibility")]);
    app.session.execute("image.variables.dataSets", json!({"dataSets": [{"name": "Sparse", "values": []}]})).unwrap();
    let mut h = open(app);
    assert_eq!(values(&mut h, 0), [("Badge".into(), flag(true))]);
}

/// Review of #34224: the exemption is for the variable the document had (same name, layer and type), so a variable
/// re-bound to another layer on the Define page starts from the document when OK fills it (the dialog opened on Define).
#[test]
fn a_saved_name_rebound_to_a_hidden_layer_starts_from_the_document_on_ok() {
    let (mut app, [photo, badge, _]) = app("Hello", false);
    define(&mut app, vec![def("Badge", photo, "visibility")]);
    app.session.execute("image.variables.dataSets", json!({"dataSets": [{"name": "Sparse", "values": []}]})).unwrap();
    let mut h = open_on(app, "image.variables.define");
    let ctx = h.ctx.clone();
    let rebound = json!([def("Badge", badge, "visibility")]);
    h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().set_json_field(&ctx, "defs", rebound).unwrap();
    h.run_steps(3);
    let dialog = h.state().top_dialog().expect("the Variables dialog is open");
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    let got: Vec<_> = doc.variables.data_sets[0].values.iter().map(|v| (v.variable.as_str(), v.value.clone())).collect();
    use photocraft_doc::variables::Value as V;
    assert_eq!(got, [("Badge", V::Visibility(false))]);
}

/// Review of #34224: after an Apply the variables Apply saved count as the document's: a set that lacks one gets the
/// fixed default, not the layer's current state.
#[test]
fn a_variable_applied_in_the_dialog_is_a_saved_one_afterwards() {
    let (mut app, [photo, badge, _]) = app("Hello", false);
    define(&mut app, vec![def("Photo", photo, "visibility")]);
    app.session
        .execute("image.variables.dataSets", json!({"dataSets": [{"name": "One", "values": [{"variable": "Photo", "kind": "visibility", "value": true}]}]}))
        .unwrap();
    let mut h = open(app);
    add_def(&mut h, VarDef { name: "Badge".into(), layer: badge, ty: "visibility".into(), method: fit(), align: center(), clip: false });
    h.run_steps(2);
    h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().expect("the Variables dialog is open").apply = Some(0);
    let ctx = h.ctx.clone();
    take(h.state_mut(), &ctx);
    h.run_steps(2);
    let sparse = json!([{"name": "One", "values": [{"variable": "Photo", "kind": "visibility", "value": true}]}]);
    h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().set_json_field(&ctx, "dataSets", sparse).unwrap();
    h.run_steps(3);
    let got = values(&mut h, 0);
    assert_eq!(got.iter().find(|(n, _)| n == "Badge").map(|(_, v)| v.clone()), Some(flag(true)), "the fixed default, though the layer is hidden");
}

#[test]
fn ok_without_visiting_data_sets_saves_the_documents_value_for_an_added_variable() {
    let (mut app, [_, badge, title]) = app("Alpha\nLine2", false);
    define(&mut app, vec![def("Badge", badge, "visibility")]);
    app.session
        .execute("image.variables.dataSets", json!({"dataSets": [{"name": "One", "values": [{"variable": "Badge", "kind": "visibility", "value": true}]}]}))
        .unwrap();
    let mut h = open(app);
    // Add the variable on the Define page and press OK without showing the Data Sets page again.
    state(&mut h).page = Page::Define;
    state(&mut h).defs.push(VarDef { name: "Title".into(), layer: title, ty: "textReplacement".into(), method: fit(), align: center(), clip: false });
    h.run_steps(2);
    let dialog = h.state().top_dialog().expect("the Variables dialog is open");
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    let got: Vec<_> = doc.variables.data_sets[0].values.iter().map(|v| (v.variable.as_str(), v.value.clone())).collect();
    use photocraft_doc::variables::Value as V;
    assert_eq!(got, [("Badge", V::Visibility(true)), ("Title", V::Text("Alpha\nLine2".into()))]);
}

/// Review of #34224: the OK button (the dialog's accepted branch), not only `confirm`, fills an added variable.
#[test]
fn the_ok_button_saves_the_documents_value_for_an_added_variable() {
    let (mut app, [_, badge, title]) = app("Alpha", false);
    define(&mut app, vec![def("Badge", badge, "visibility")]);
    app.session
        .execute("image.variables.dataSets", json!({"dataSets": [{"name": "One", "values": [{"variable": "Badge", "kind": "visibility", "value": true}]}]}))
        .unwrap();
    let mut h = open(app);
    state(&mut h).page = Page::Define;
    state(&mut h).defs.push(VarDef { name: "Title".into(), layer: title, ty: "textReplacement".into(), method: fit(), align: center(), clip: false });
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "OK").click();
    h.run_steps(4);
    let doc = &h.state().session.active().unwrap().doc;
    let got: Vec<_> = doc.variables.data_sets[0].values.iter().map(|v| (v.variable.as_str(), v.value.clone())).collect();
    use photocraft_doc::variables::Value as V;
    assert_eq!(got, [("Badge", V::Visibility(true)), ("Title", V::Text("Alpha".into()))]);
}

#[test]
fn layer_states_lists_visibility_and_text() {
    let (app, [photo, badge, title]) = app("Hi\nthere", false);
    let now = layer_states(&app.session.active().unwrap().doc);
    assert_eq!(now[&badge], LayerNow { visible: false, text: None });
    assert_eq!(now[&photo], LayerNow { visible: true, text: None });
    assert_eq!(now[&title], LayerNow { visible: true, text: Some("Hi\nthere".into()) });
}

/// Review of #34224: Apply changes the document while the dialog stays open, so a variable added after an Apply
/// starts from the document as Apply left it (here: the layer Apply hid), not as it was when the dialog opened.
#[test]
fn a_variable_added_after_apply_starts_from_the_applied_document() {
    let (mut app, [_, badge, _]) = app("Hello", true);
    define(&mut app, vec![def("Badge", badge, "visibility")]);
    app.session
        .execute("image.variables.dataSets", json!({"dataSets": [{"name": "Hide", "values": [{"variable": "Badge", "kind": "visibility", "value": false}]}]}))
        .unwrap();
    let mut h = open(app);
    h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().expect("the Variables dialog is open").apply = Some(0);
    let ctx = h.ctx.clone();
    take(h.state_mut(), &ctx);
    h.run_steps(2);
    assert!(!layer_states(&h.state().session.active().unwrap().doc)[&badge].visible, "Apply hid the layer");
    add_def(&mut h, VarDef { name: "Shown".into(), layer: badge, ty: "visibility".into(), method: fit(), align: center(), clip: false });
    h.run_steps(3);
    let got = values(&mut h, 0);
    assert_eq!(got.iter().find(|(n, _)| n == "Shown").map(|(_, v)| v.clone()), Some(flag(false)));
}
