//! #26697: Image › Variables › Data Sets › New starts from the document. The first set takes each layer's current
//! visibility and text (line breaks kept) with pixels empty; a later set copies the current set at the end; a
//! variable added while sets exist gets the document's value in every set. Values the reference application doesn't
//! show (a Text variable on a pixel layer, a Pixel Replacement) keep their fixed defaults.

use super::*;
use crate::{PhotocraftApp, Services};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;

type H = Harness<'static, Box<PhotocraftApp>>;

/// 300x200 document: pixel layers `photo` and `badge`, point text `title`. Returns the app and the three ids.
fn app(text: &str, badge_visible: bool) -> (Box<PhotocraftApp>, [u64; 3]) {
    let mut s = Session::new();
    s.prefs.edit(|p| p.interface.language = "en".into());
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

/// Opens the dialog through menu item `menu`: on the Data Sets page, or on Define so that page is never shown.
fn open_on(app: Box<PhotocraftApp>, menu: &str) -> H {
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, menu, json!({})).unwrap();
    h.run_steps(4);
    h
}

fn state(h: &mut H) -> &mut VariablesState {
    &mut h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().expect("the Variables dialog is open").state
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
    // Edit both sets apart, go back to the first and make a third from it: the current set is copied, not the last.
    for (i, title) in ["First", "Second"].into_iter().enumerate() {
        for v in &mut state(&mut h).data_sets[i].values {
            match v.variable.as_str() {
                "Title" => v.value = text(title),
                "Badge" => v.value = flag(i == 1),
                _ => v.value = text("a.png"),
            }
        }
    }
    h.get_by_label("Previous Data Set").click();
    h.run_steps(4);
    assert_eq!(state(&mut h).cur, 0);
    let first = values(&mut h, 0);
    let second = values(&mut h, 1);
    assert_ne!(first, second);
    click_new(&mut h);
    assert_eq!(state(&mut h).data_sets.len(), 3);
    assert_eq!(state(&mut h).cur, 2);
    assert_eq!(state(&mut h).data_sets[2].name, "Data Set 3");
    assert_eq!(values(&mut h, 2), first);
    assert_eq!(values(&mut h, 0), first);
    assert_eq!(values(&mut h, 1), second);
    assert_eq!(first, [("Title".into(), text("First")), ("Badge".into(), flag(false)), ("Photo".into(), text("a.png"))]);
}

#[test]
fn a_variable_added_while_sets_exist_gets_the_documents_value_in_every_set() {
    let (mut app, [_, badge, title]) = app("Alpha\nLine2", false);
    define(&mut app, vec![def("Badge", badge, "visibility")]);
    let mut h = open(app);
    click_new(&mut h);
    click_new(&mut h);
    edit_defs(&mut h, |defs| defs.push(new_def("Title", title, "textReplacement")));
    h.run_steps(3);
    for i in 0..2 {
        let got = values(&mut h, i);
        assert_eq!(got.iter().find(|(n, _)| n == "Title").map(|(_, v)| v.clone()), Some(text("Alpha\nLine2")), "set {i}");
    }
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

#[test]
fn ok_without_visiting_data_sets_saves_the_documents_value_for_an_added_variable() {
    let (mut app, [_, badge, title]) = app("Alpha\nLine2", false);
    define(&mut app, vec![def("Badge", badge, "visibility")]);
    app.session
        .execute("image.variables.dataSets", json!({"dataSets": [{"name": "One", "values": [{"variable": "Badge", "kind": "visibility", "value": true}]}]}))
        .unwrap();
    let mut h = open(app);
    // Add the variable on the Define page and press OK without showing the Data Sets page again.
    write_field(&mut h, "page", json!(Page::Define));
    state(&mut h).defs.push(VarDef { name: "Title".into(), layer: title, ty: "textReplacement".into(), method: fit(), align: center(), clip: false });
    h.run_steps(2);
    let dialog = h.state().top_dialog().expect("the Variables dialog is open");
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    let got: Vec<_> = doc.variables.data_sets[0].values.iter().map(|v| (v.variable.as_str(), v.value.clone())).collect();
    use photocraft_doc::variables::Value as V;
    assert_eq!(got, [("Badge", V::Visibility(true)), ("Title", V::Text("Alpha\nLine2".into()))]);
}

#[test]
fn layer_states_lists_visibility_and_text() {
    let (app, [photo, badge, title]) = app("Hi\nthere", false);
    let now = layer_states(&app.session.active().unwrap().doc);
    assert_eq!(now[&badge], LayerNow { visible: false, text: String::new() });
    assert_eq!(now[&photo], LayerNow { visible: true, text: String::new() });
    assert_eq!(now[&title], LayerNow { visible: true, text: "Hi\nthere".into() });
}

/// The engine helper automation calls gives, for each variable, the value the dialog's first New shows.
#[test]
fn the_engine_helper_gives_the_values_the_first_new_shows() {
    use photocraft_doc::variables::Value as V;
    use photocraft_engine::variables_cmds::current_value;
    let (mut app, [photo, badge, title]) = app("Alpha\nLine2", false);
    define(&mut app, vec![def("Title", title, "textReplacement"), def("Badge", badge, "visibility"), def("Photo", photo, "pixelReplacement")]);
    let doc = app.session.active().unwrap().doc.clone();
    let from_engine: Vec<_> = doc
        .variables
        .defs
        .iter()
        .map(|d| match current_value(&doc, d.layer, &d.kind) {
            V::Visibility(on) => (d.name.clone(), flag(on)),
            V::Text(t) | V::Pixels(t) => (d.name.clone(), text(&t)),
        })
        .collect();
    assert_eq!(from_engine, [("Title".into(), text("Alpha\nLine2")), ("Badge".into(), flag(false)), ("Photo".into(), text(""))]);
    let mut h = open(app);
    click_new(&mut h);
    assert_eq!(values(&mut h, 0), from_engine);
}

/// A variable whose type changed after the current set got its value: New gives the new set a value of the type
/// the variable has now, from the document, instead of copying the old kind.
#[test]
fn new_after_a_type_change_starts_the_changed_variable_from_the_document() {
    let (mut app, [_, badge, title]) = app("Hello", true);
    define(&mut app, vec![def("Title", title, "visibility"), def("Badge", badge, "visibility")]);
    let mut h = open(app);
    click_new(&mut h);
    for v in &mut state(&mut h).data_sets[0].values {
        v.value = flag(false);
    }
    edit_defs(&mut h, |defs| defs[0].ty = "textReplacement".into());
    h.run_steps(2);
    let first = values(&mut h, 0);
    click_new(&mut h);
    let made = &state(&mut h).data_sets[1].values;
    let title_value = made.iter().find(|v| v.variable == "Title").expect("the new set has a Title value");
    assert_eq!((title_value.kind.as_str(), &title_value.value), ("text", &text("Hello")));
    // The unchanged variable is still a copy, and the source set is untouched.
    assert_eq!(made.iter().find(|v| v.variable == "Badge").map(|v| v.value.clone()), Some(flag(false)));
    assert_eq!(values(&mut h, 0), first);
}

/// Apply changes the layers; a variable added afterwards starts from what they are now, not from when the dialog opened.
#[test]
fn a_variable_added_after_apply_starts_from_the_applied_document() {
    let (mut app, [_, badge, title]) = app("Hello", true);
    define(&mut app, vec![def("Title", title, "textReplacement")]);
    let mut h = open(app);
    click_new(&mut h);
    state(&mut h).data_sets[0].values[0].value = text("Applied");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Apply").click();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    take(h.state_mut(), &ctx);
    h.run_steps(2);
    edit_defs(&mut h, |defs| {
        defs.push(new_def("Again", title, "textReplacement"));
        defs.push(new_def("Badge", badge, "visibility"));
    });
    h.run_steps(3);
    let got = values(&mut h, 0);
    assert_eq!(got.iter().find(|(n, _)| n == "Again").map(|(_, v)| v.clone()), Some(text("Applied")));
}

/// One saved set, `name`, holding `values`.
fn one_set(app: &mut PhotocraftApp, values: Value) {
    app.session.execute("image.variables.dataSets", json!({"dataSets": [{"name": "One", "values": values}]})).unwrap();
}

fn edit_defs(h: &mut H, edit: impl FnOnce(&mut Vec<VarDef>)) {
    let mut defs = state(h).defs.clone();
    edit(&mut defs);
    write_field(h, "defs", json!(defs));
}

fn show_page(h: &mut H, page: Page) {
    write_field(h, "page", json!(page));
    h.run_steps(3);
}

/// Presses OK and gives the saved values of the first set.
fn ok(h: &mut H) -> Vec<(String, photocraft_doc::variables::Value)> {
    let dialog = h.state().top_dialog().expect("the Variables dialog is open");
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    doc.variables.data_sets[0].values.iter().map(|v| (v.variable.clone(), v.value.clone())).collect()
}

fn new_def(name: &str, layer: u64, ty: &str) -> VarDef {
    VarDef { name: name.into(), layer, ty: ty.into(), method: fit(), align: center(), clip: false }
}

/// A Pixel Replacement added on Define gets no value at OK: an empty path would make Apply refuse every saved set.
#[test]
fn ok_after_adding_a_pixel_replacement_leaves_the_saved_sets_applying() {
    use photocraft_doc::variables::Value as V;
    let (mut app, [photo, badge, _]) = app("Hello", true);
    define(&mut app, vec![def("Badge", badge, "visibility")]);
    one_set(&mut app, json!([{"variable": "Badge", "kind": "visibility", "value": false}]));
    let mut h = open(app);
    show_page(&mut h, Page::Define);
    state(&mut h).defs.push(new_def("Photo", photo, "pixelReplacement"));
    h.run_steps(2);
    assert_eq!(ok(&mut h), [("Badge".to_string(), V::Visibility(false))]);
    let session = &mut h.state_mut().session;
    session.execute("image.applyDataSet", json!({"index": 0})).expect("the saved set still applies");
    assert!(!session.active().unwrap().doc.layer(photocraft_doc::LayerId(badge)).unwrap().visible);
}

/// A variable added in the dialog and then bound to another layer starts from that layer, not from the first one.
#[test]
fn an_added_variable_moved_to_another_layer_starts_from_that_layer() {
    use egui::accesskit::Role;
    use photocraft_doc::variables::Value as V;
    let (mut app, [photo, badge, _]) = app("Hello", false);
    define(&mut app, vec![def("Keep", photo, "visibility")]);
    one_set(&mut app, json!([{"variable": "Keep", "kind": "visibility", "value": true}]));
    let badge_name = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(badge)).unwrap().name.clone();
    let mut h = open(app);
    show_page(&mut h, Page::Define);
    h.get_by_label("Add Variable").click();
    h.run_steps(3);
    let added = state(&mut h).defs[1].name.clone();
    assert_ne!(state(&mut h).defs[1].layer, badge);
    // The Data Sets page gives the set the first layer's value: that layer shows.
    show_page(&mut h, Page::DataSets);
    assert_eq!(values(&mut h, 0).last(), Some(&(added.clone(), flag(true))));
    show_page(&mut h, Page::Define);
    h.query_all_by_role(Role::ComboBox).filter(|n| n.accesskit_node().label().as_deref() == Some("Layer")).nth(1).expect("the added variable's Layer").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, badge_name.as_str()).click();
    h.run_steps(3);
    assert_eq!(state(&mut h).defs[1].layer, badge);
    assert_eq!(ok(&mut h).last(), Some(&(added, V::Visibility(false))));
}

/// Remove Variable takes the variable's values with it, so one added under its name starts from the document.
#[test]
fn a_variable_added_under_a_removed_name_starts_from_the_document() {
    use photocraft_doc::variables::Value as V;
    let (mut app, [_, badge, _]) = app("Hello", true);
    define(&mut app, vec![def("var1", badge, "visibility")]);
    one_set(&mut app, json!([{"variable": "var1", "kind": "visibility", "value": false}]));
    let mut h = open(app);
    show_page(&mut h, Page::Define);
    h.get_by_label("Remove Variable").click();
    h.run_steps(3);
    assert!(values(&mut h, 0).is_empty());
    h.get_by_label("Add Variable").click();
    h.run_steps(3);
    assert_eq!(state(&mut h).defs[0].name, "var1");
    // Every layer shows, so the new variable is Visible whichever layer it is bound to.
    assert_eq!(ok(&mut h), [("var1".to_string(), V::Visibility(true))]);
}

/// A value left from before its variable's type changed is replaced in the existing sets, on the page and at OK.
#[test]
fn a_type_change_replaces_the_old_kind_in_the_existing_sets() {
    use photocraft_doc::variables::Value as V;
    for visit in [true, false] {
        let (mut app, [_, _, title]) = app("Hello", true);
        define(&mut app, vec![def("Title", title, "visibility")]);
        one_set(&mut app, json!([{"variable": "Title", "kind": "visibility", "value": false}]));
        let mut h = open(app);
        show_page(&mut h, Page::Define);
        state(&mut h).defs[0].ty = "textReplacement".into();
        h.run_steps(2);
        if visit {
            show_page(&mut h, Page::DataSets);
            let shown = &state(&mut h).data_sets[0].values;
            assert_eq!(shown.iter().map(|v| (v.kind.as_str(), &v.value)).collect::<Vec<_>>(), [("text", &text("Hello"))]);
        }
        assert_eq!(ok(&mut h), [("Title".to_string(), V::Text("Hello".into()))], "visit: {visit}");
    }
}

/// A set's value starts as the layer's whole text: an edit in its field keeps what lies past the field's usual limit.
#[test]
fn editing_a_long_text_value_keeps_all_of_it() {
    use egui::accesskit::Role;
    let long = "long text ".repeat(150);
    let (mut app, [_, _, title]) = app(&long, true);
    define(&mut app, vec![def("Title", title, "textReplacement")]);
    let mut h = open(app);
    click_new(&mut h);
    assert_eq!(values(&mut h, 0), [("Title".into(), text(&long))]);
    h.query_all_by_role(Role::TextInput).find(|n| n.accesskit_node().label().as_deref() == Some("Title")).expect("the Title value").click();
    h.run_steps(2);
    h.key_press(egui::Key::End);
    h.event(egui::Event::Text("!".into()));
    h.run_steps(3);
    let Some((_, Cell::Text(edited))) = values(&mut h, 0).pop() else { panic!("a text value") };
    assert_eq!(edited.chars().count(), long.chars().count() + 1, "characters left after the edit");
    assert_eq!(edited, format!("{long}!"));
}

/// Apply saves a variable added in the dialog, so its value is the user's from then on: binding it to another layer
/// keeps the value, though it equals what Apply just wrote into the first layer.
#[test]
fn a_value_applied_before_its_variable_moves_to_another_layer_is_kept() {
    use egui::accesskit::Role;
    use photocraft_doc::variables::Value as V;
    let (mut app, [photo, badge, _]) = app("Hello", true);
    define(&mut app, vec![def("Keep", photo, "visibility")]);
    one_set(&mut app, json!([{"variable": "Keep", "kind": "visibility", "value": true}]));
    let badge_name = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(badge)).unwrap().name.clone();
    let mut h = open(app);
    show_page(&mut h, Page::Define);
    h.get_by_label("Add Variable").click();
    h.run_steps(3);
    let added = state(&mut h).defs[1].name.clone();
    let first = state(&mut h).defs[1].layer;
    assert_ne!(first, badge);
    show_page(&mut h, Page::DataSets);
    // Hide the first layer through the set and apply it.
    state(&mut h).data_sets[0].values.iter_mut().find(|v| v.variable == added).expect("the added variable's value").value = flag(false);
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    take(h.state_mut(), &ctx);
    h.run_steps(2);
    assert!(!h.state().session.active().unwrap().doc.layer(photocraft_doc::LayerId(first)).unwrap().visible, "Apply hid the first layer");
    show_page(&mut h, Page::Define);
    h.query_all_by_role(Role::ComboBox).filter(|n| n.accesskit_node().label().as_deref() == Some("Layer")).nth(1).expect("the added variable's Layer").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, badge_name.as_str()).click();
    h.run_steps(3);
    assert_eq!(state(&mut h).defs[1].layer, badge);
    // The badge shows, so a value started again from it would be Visible.
    assert_eq!(ok(&mut h).last(), Some(&(added, V::Visibility(false))));
}

/// A set Apply refuses is still saved with its variables first: a variable added before that Apply keeps its value
/// when its Layer changes, as after an Apply that went through.
#[test]
fn a_value_saved_by_a_refused_apply_is_kept_when_its_variable_moves() {
    use egui::accesskit::Role;
    use photocraft_doc::variables::Value as V;
    let (mut app, [photo, badge, _]) = app("Hello", false);
    define(&mut app, vec![def("Keep", photo, "visibility")]);
    one_set(&mut app, json!([{"variable": "Keep", "kind": "visibility", "value": true}]));
    let badge_name = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(badge)).unwrap().name.clone();
    let mut h = open(app);
    show_page(&mut h, Page::Define);
    h.get_by_label("Add Variable").click();
    h.run_steps(3);
    let added = state(&mut h).defs[1].name.clone();
    assert_ne!(state(&mut h).defs[1].layer, badge);
    // Apply refuses a set whose replacement file is missing. The other Pixel Replacement gets no path from the user.
    state(&mut h).defs.push(new_def("Photo", photo, "pixelReplacement"));
    state(&mut h).defs.push(new_def("Unchosen", photo, "pixelReplacement"));
    show_page(&mut h, Page::DataSets);
    let _dir = choose_missing_file(&mut h);
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    take(h.state_mut(), &ctx);
    h.run_steps(2);
    dismiss_missing_file(&mut h);
    let doc = &h.state().session.active().unwrap().doc;
    assert!(doc.variables.defs.iter().any(|d| d.name == added), "the refused Apply saved the added variable");
    show_page(&mut h, Page::Define);
    h.query_all_by_role(Role::ComboBox).filter(|n| n.accesskit_node().label().as_deref() == Some("Layer")).nth(1).expect("the added variable's Layer").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, badge_name.as_str()).click();
    h.run_steps(3);
    assert_eq!(state(&mut h).defs[1].layer, badge);
    // The badge is hidden, so a value started again from it would be hidden.
    let saved = ok(&mut h);
    assert!(!saved.iter().any(|(n, _)| n == "Unchosen"), "a path nobody chose stays unsaved after the refusal: {saved:?}");
    assert_eq!(saved.into_iter().find(|(n, _)| *n == added), Some((added, V::Visibility(true))));
}

/// Gives the variable `Photo` of the first set a file that does not exist.
fn choose_missing_file(h: &mut H) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing.png");
    state(h).data_sets[0].values.iter_mut().find(|v| v.variable == "Photo").expect("the Photo value").value = Cell::Text(path.to_string_lossy().into_owned());
    dir
}

fn dismiss_missing_file(h: &mut H) {
    let alert = h.state().framework.dialogs.open_dialogs().into_iter().find(|d| {
        d.fields.as_ref().is_some_and(|f| f["message"].as_str() == Some(photocraft_engine::DATA_SET_FILE_MISSING))
    }).expect("the missing-file alert");
    crate::dialogs::testing::confirm(h.state_mut(), alert.id).unwrap();
    h.run_steps(2);
}

/// A set that holds a value of the variable's kind and, beside it, one of another kind (Apply skips that one) keeps
/// the first as it is: the other is not turned into a second value that Apply would use instead.
#[test]
fn a_value_of_the_right_kind_is_kept_beside_one_of_another_kind() {
    use photocraft_doc::variables::Value as V;
    for visit in [true, false] {
        let (mut app, [_, badge, _]) = app("Hello", true);
        define(&mut app, vec![def("Badge", badge, "visibility")]);
        one_set(&mut app, json!([{"variable": "Badge", "kind": "visibility", "value": false}, {"variable": "Badge", "kind": "text", "value": "ignored"}]));
        let mut h = open_on(app, if visit { "image.variables.dataSets" } else { "image.variables.define" });
        assert_eq!(ok(&mut h), [("Badge".to_string(), V::Visibility(false))], "visit: {visit}");
    }
}

/// A set that holds two entries of other kinds for a variable, and none of its own, gets one value at an OK that
/// never showed the Data Sets page: both leftovers go.
#[test]
fn ok_replaces_every_entry_of_another_kind() {
    use photocraft_doc::variables::Value as V;
    let (mut app, [_, badge, _]) = app("Hello", false);
    define(&mut app, vec![def("Badge", badge, "visibility")]);
    one_set(&mut app, json!([{"variable": "Badge", "kind": "text", "value": "old"}, {"variable": "Badge", "kind": "pixels", "value": "old.png"}]));
    let mut h = open_on(app, "image.variables.define");
    assert_eq!(ok(&mut h), [("Badge".to_string(), V::Visibility(false))]);
}

/// Add Variable can give a name a saved variable has. While two definitions share it, the saved value under that
/// name stays as it is, so removing the added definition leaves the set as it was saved.
#[test]
fn a_saved_value_is_kept_while_an_added_variable_shares_its_name() {
    use photocraft_doc::variables::Value as V;
    let (mut app, [_, _, title]) = app("Document text", true);
    define(&mut app, vec![def("var2", title, "textReplacement")]);
    one_set(&mut app, json!([{"variable": "var2", "kind": "text", "value": "Saved custom text"}]));
    let mut h = open(app);
    show_page(&mut h, Page::Define);
    h.get_by_label("Add Variable").click();
    h.run_steps(3);
    let defs = state(&mut h).defs.clone();
    assert_eq!(defs[1].name, defs[0].name);
    assert_ne!(defs[1].ty, defs[0].ty);
    show_page(&mut h, Page::DataSets);
    show_page(&mut h, Page::Define);
    h.query_all_by_label("Remove Variable").nth(1).expect("the added variable's Remove").click();
    h.run_steps(3);
    assert_eq!(state(&mut h).defs.len(), 1);
    assert_eq!(ok(&mut h), [("var2".to_string(), V::Text("Saved custom text".into()))]);
}

/// A starting value a client reads and writes back unchanged is still a starting value: it starts again when its
/// variable moves to another layer.
#[test]
fn a_starting_value_written_back_unchanged_still_starts_again_on_a_layer_change() {
    use photocraft_doc::variables::Value as V;
    let (mut app, [photo, badge, _]) = app("Hello", false);
    define(&mut app, vec![def("Keep", photo, "visibility")]);
    one_set(&mut app, json!([{"variable": "Keep", "kind": "visibility", "value": true}]));
    let badge_name = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(badge)).unwrap().name.clone();
    let mut h = open(app);
    show_page(&mut h, Page::Define);
    h.get_by_label("Add Variable").click();
    h.run_steps(3);
    let added = state(&mut h).defs[1].name.clone();
    show_page(&mut h, Page::DataSets);
    assert_eq!(values(&mut h, 0).last(), Some(&(added.clone(), flag(true))));
    let listed = listed_sets(&mut h);
    write_field(&mut h, "dataSets", listed);
    show_page(&mut h, Page::Define);
    pick_layer(&mut h, 1, &badge_name);
    // The badge is hidden, and the value was never chosen.
    assert_eq!(ok(&mut h).into_iter().find(|(n, _)| *n == added), Some((added, V::Visibility(false))));
}

/// Opens the Layer list of the variable in row `row` of the Define page and picks `layer`.
fn pick_layer(h: &mut H, row: usize, layer: &str) {
    use egui::accesskit::Role;
    h.query_all_by_role(Role::ComboBox).filter(|n| n.accesskit_node().label().as_deref() == Some("Layer")).nth(row).expect("the variable's Layer").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, layer).click();
    h.run_steps(3);
}

/// A value the user chose stays through every Layer change, also when it equals what a layer the variable was bound
/// to in between would have started it with. Only a starting value nobody touched starts again.
#[test]
fn a_chosen_value_is_kept_when_it_equals_a_passed_layers_start() {
    use egui::accesskit::Role;
    use photocraft_doc::variables::Value as V;
    let (mut app, [photo, badge, title]) = app("Hello", false);
    define(&mut app, vec![def("Keep", photo, "visibility")]);
    one_set(&mut app, json!([{"variable": "Keep", "kind": "visibility", "value": true}]));
    let name = |app: &PhotocraftApp, id: u64| app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().name.clone();
    let (badge_name, title_name) = (name(&app, badge), name(&app, title));
    let mut h = open(app);
    show_page(&mut h, Page::Define);
    h.get_by_label("Add Variable").click();
    h.run_steps(3);
    let added = state(&mut h).defs[1].name.clone();
    // The first layer shows, so the value starts Visible; the user unticks it.
    show_page(&mut h, Page::DataSets);
    assert_eq!(values(&mut h, 0).last(), Some(&(added.clone(), flag(true))));
    h.get_by_role_and_label(Role::ListItem, &format!("{added}, Visibility")).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::CheckBox, "Visible").click();
    h.run_steps(3);
    assert_eq!(values(&mut h, 0).last(), Some(&(added.clone(), flag(false))));
    // The badge is hidden, as the chosen value is; the title shows.
    show_page(&mut h, Page::Define);
    pick_layer(&mut h, 1, &badge_name);
    pick_layer(&mut h, 1, &title_name);
    assert_eq!(state(&mut h).defs[1].layer, title);
    assert_eq!(ok(&mut h).last(), Some(&(added, V::Visibility(false))));
}

/// A variable whose Type went from Pixel Replacement to Visibility keeps the fit method in the dialog, which the
/// document does not save. A refused Apply still notes the variables as saved, so the value stays on a Layer change.
#[test]
fn a_refused_apply_notes_a_variable_with_a_leftover_method_as_saved() {
    use egui::accesskit::Role;
    use photocraft_doc::variables::Value as V;
    let (mut app, [photo, badge, _]) = app("Hello", false);
    define(&mut app, vec![def("Keep", photo, "visibility")]);
    one_set(&mut app, json!([{"variable": "Keep", "kind": "visibility", "value": true}]));
    let badge_name = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(badge)).unwrap().name.clone();
    let mut h = open(app);
    show_page(&mut h, Page::Define);
    h.get_by_label("Add Variable").click();
    h.run_steps(3);
    let added = state(&mut h).defs[1].name.clone();
    let other = METHODS.iter().map(|m| m.0).find(|m| *m != fit()).expect("a method besides the default");
    state(&mut h).defs[1].method = other.into();
    state(&mut h).defs.push(new_def("Photo", photo, "pixelReplacement"));
    show_page(&mut h, Page::DataSets);
    let _dir = choose_missing_file(&mut h);
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    take(h.state_mut(), &ctx);
    h.run_steps(2);
    dismiss_missing_file(&mut h);
    let doc = &h.state().session.active().unwrap().doc;
    assert!(doc.variables.defs.iter().any(|d| d.name == added), "the refused Apply saved the added variable");
    show_page(&mut h, Page::Define);
    pick_layer(&mut h, 1, &badge_name);
    assert_eq!(state(&mut h).defs[1].layer, badge);
    // The badge is hidden, so a value started again from it would be hidden.
    assert_eq!(ok(&mut h).into_iter().find(|(n, _)| *n == added), Some((added, V::Visibility(true))));
}

/// The data sets as a client reads them from the open dialog.
fn listed_sets(h: &mut H) -> Value {
    let dialog = h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().expect("the Variables dialog is open");
    dialog.json_fields().expect("the dialog lists its fields")["dataSets"].clone()
}

/// Writes a field of the open dialog as a client does.
fn write_field(h: &mut H, field: &str, value: Value) {
    let ctx = h.ctx.clone();
    let dialog = h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().expect("the Variables dialog is open");
    dialog.set_json_field(&ctx, field, value).unwrap();
}

/// The Data Sets page shows an empty path for a Pixel Replacement that has no value: after a Type change, and again
/// once a save left it out. Neither OK nor Apply saves that path, so the saved set still applies.
#[test]
fn a_pixel_path_nobody_chose_is_not_saved() {
    use egui::accesskit::Role;
    use photocraft_doc::variables::Value as V;
    for apply_first in [false, true] {
        let (mut app, [photo, badge, _]) = app("Hello", true);
        define(&mut app, vec![def("Badge", badge, "visibility"), def("Photo", photo, "visibility")]);
        one_set(&mut app, json!([{"variable": "Badge", "kind": "visibility", "value": false}, {"variable": "Photo", "kind": "visibility", "value": true}]));
        let mut h = open(app);
        show_page(&mut h, Page::Define);
        state(&mut h).defs[1].ty = "pixelReplacement".into();
        h.run_steps(2);
        show_page(&mut h, Page::DataSets);
        assert_eq!(values(&mut h, 0), [("Badge".into(), flag(false)), ("Photo".into(), text(""))]);
        if apply_first {
            h.get_by_role_and_label(Role::Button, "Apply").click();
            h.run_steps(4);
            let ctx = h.ctx.clone();
            take(h.state_mut(), &ctx);
            h.run_steps(2);
            assert!(!h.state().session.active().unwrap().doc.layer(photocraft_doc::LayerId(badge)).unwrap().visible, "Apply applied the set");
            assert_eq!(values(&mut h, 0), [("Badge".into(), flag(false)), ("Photo".into(), text(""))], "the field still shows");
        }
        assert_eq!(ok(&mut h), [("Badge".to_string(), V::Visibility(false))], "apply first: {apply_first}");
        h.state_mut().session.execute("image.applyDataSet", json!({"index": 0})).expect("the saved set still applies");
    }
}

/// `ui.dialog.set` takes the short type names the define command takes: the saved values of those types stay.
#[test]
fn a_client_writing_the_short_type_names_keeps_the_saved_values() {
    use photocraft_doc::variables::Value as V;
    let (mut app, [photo, _, title]) = app("Hello", true);
    define(&mut app, vec![def("Photo", photo, "pixelReplacement"), def("Title", title, "textReplacement")]);
    one_set(&mut app, json!([{"variable": "Photo", "kind": "pixels", "value": "a.png"}, {"variable": "Title", "kind": "text", "value": "Saved"}]));
    let mut h = open_on(app, "image.variables.define");
    write_field(&mut h, "defs", json!([def("Photo", photo, "pixel"), def("Title", title, "text")]));
    h.run_steps(2);
    assert_eq!(ok(&mut h), [("Photo".to_string(), V::Pixels("a.png".into())), ("Title".to_string(), V::Text("Saved".into()))]);
}

/// A saved variable's value read from its layer after a Type change starts again from the new layer, moved through
/// the Layer control or by a client writing the definitions.
#[test]
fn a_saved_variable_whose_type_and_layer_change_starts_from_the_new_layer() {
    use photocraft_doc::variables::Value as V;
    for client in [false, true] {
        let (mut app, [_, _, title]) = app("Hello", true);
        let world = app.session.execute("type.create", json!({"x": 10, "y": 150, "text": "World"})).unwrap()["layer"].as_u64().unwrap();
        let world_name = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(world)).unwrap().name.clone();
        define(&mut app, vec![def("T", title, "visibility")]);
        one_set(&mut app, json!([{"variable": "T", "kind": "visibility", "value": true}]));
        let mut h = open(app);
        show_page(&mut h, Page::Define);
        state(&mut h).defs[0].ty = "textReplacement".into();
        h.run_steps(2);
        show_page(&mut h, Page::DataSets);
        assert_eq!(values(&mut h, 0), [("T".into(), text("Hello"))]);
        show_page(&mut h, Page::Define);
        if client {
            write_field(&mut h, "defs", json!([def("T", world, "textReplacement")]));
            h.run_steps(2);
        } else {
            pick_layer(&mut h, 0, &world_name);
        }
        assert_eq!(ok(&mut h), [("T".to_string(), V::Text("World".into()))], "client: {client}");
    }
}

/// The fixed default a sparse saved set shows was not read from a layer, so a Layer change leaves it.
#[test]
fn a_sparse_sets_default_stays_when_its_variable_moves() {
    use photocraft_doc::variables::Value as V;
    let (mut app, [photo, badge, _]) = app("Hello", false);
    let badge_name = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(badge)).unwrap().name.clone();
    define(&mut app, vec![def("Keep", photo, "visibility")]);
    one_set(&mut app, json!([]));
    let mut h = open(app);
    show_page(&mut h, Page::Define);
    pick_layer(&mut h, 0, &badge_name);
    assert_eq!(ok(&mut h), [("Keep".to_string(), V::Visibility(true))]);
}

/// A client that removes a set does not turn another set's chosen value into a starting one.
#[test]
fn a_chosen_value_stays_chosen_when_a_client_removes_an_earlier_set() {
    use photocraft_doc::variables::Value as V;
    let (mut app, [photo, badge, _]) = app("Hello", false);
    define(&mut app, vec![def("Keep", photo, "visibility")]);
    app.session.execute("image.variables.dataSets", json!({"dataSets": [{"name": "One"}, {"name": "Two"}]})).unwrap();
    let badge_name = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(badge)).unwrap().name.clone();
    let mut h = open(app);
    show_page(&mut h, Page::Define);
    h.get_by_label("Add Variable").click();
    h.run_steps(3);
    let added = state(&mut h).defs[1].name.clone();
    show_page(&mut h, Page::DataSets);
    // The second set's value is the user's own; it equals the start the first set holds.
    state(&mut h).data_sets[1].values.iter_mut().find(|v| v.variable == added).expect("the added variable's value").untouched = false;
    let mut listed = listed_sets(&mut h);
    listed.as_array_mut().expect("a list of sets").remove(0);
    write_field(&mut h, "dataSets", listed);
    show_page(&mut h, Page::Define);
    pick_layer(&mut h, 1, &badge_name);
    assert_eq!(ok(&mut h).into_iter().find(|(n, _)| *n == added), Some((added, V::Visibility(true))));
}

/// New skips a name two variables share. Once one is removed, the set New made reads the document for it, where a
/// sparse saved set would get the fixed default.
#[test]
fn a_set_made_while_a_name_was_shared_starts_from_the_document() {
    use photocraft_doc::variables::Value as V;
    for visit in [true, false] {
        let (mut app, [_, badge, _]) = app("Hello", false);
        define(&mut app, vec![def("var2", badge, "visibility")]);
        let mut h = open_on(app, "image.variables.define");
        h.get_by_label("Add Variable").click();
        h.run_steps(3);
        assert_eq!(state(&mut h).defs[1].name, "var2");
        show_page(&mut h, Page::DataSets);
        click_new(&mut h);
        show_page(&mut h, Page::Define);
        h.query_all_by_label("Remove Variable").nth(1).expect("the added variable's Remove").click();
        h.run_steps(3);
        if visit {
            show_page(&mut h, Page::DataSets);
        }
        assert_eq!(ok(&mut h), [("var2".to_string(), V::Visibility(false))], "visit: {visit}");
    }
}

#[test]
fn new_and_both_ok_paths_leave_the_layers_and_active_set_unchanged() {
    for button in [false, true] {
        let (mut app, [photo, badge, title]) = app("Original\ntext", false);
        define(&mut app, vec![def("Show", badge, "visibility"), def("Title", title, "text"), def("Photo", photo, "pixel")]);
        one_set(&mut app, json!([
            {"variable": "Show", "kind": "visibility", "value": true},
            {"variable": "Title", "kind": "text", "value": "Replacement"},
            {"variable": "Photo", "kind": "pixels", "value": "not-opened.png"}
        ]));
        let st = app.session.active().unwrap();
        let layers = layer_states(&st.doc);
        let vars = st.doc.variables.clone();
        let history = st.history.entries();
        let mut h = open(app);
        click_new(&mut h);
        let st = h.state().session.active().unwrap();
        assert_eq!(st.doc.variables, vars);
        assert_eq!(layer_states(&st.doc), layers);
        assert_eq!(st.history.entries(), history);
        if button {
            h.get_by_role_and_label(egui::accesskit::Role::Button, "OK").click();
            h.run_steps(3);
        } else {
            ok(&mut h);
        }
        let st = h.state().session.active().unwrap();
        assert_eq!(st.doc.variables.data_sets.len(), 2);
        assert_eq!(st.doc.variables.active, vars.active);
        assert_eq!(layer_states(&st.doc), layers);
        assert_eq!(st.history.entries()[history.len()..], ["Edit Variables"]);
    }
}

#[test]
fn identical_duplicate_values_keep_their_own_edit_marks() {
    let v = json!({"variable": "Title", "kind": "text", "value": "Hello"});
    let mut old: Vec<DataSetRow> = serde_json::from_value(json!([{"name": "One", "values": [v, v]}])).unwrap();
    old[0].values[0].untouched = true;
    let mut listed = serde_json::from_value::<Vec<DataSetRow>>(json!(old)).unwrap();
    keep_marks(&old, &mut listed);
    assert_eq!(listed, old);
    listed[0].values.remove(0);
    keep_marks(&old, &mut listed);
    assert!(!listed[0].values[0].untouched);
}
