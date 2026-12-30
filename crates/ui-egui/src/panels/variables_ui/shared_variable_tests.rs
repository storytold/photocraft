//! #26719: the Define page links a layer to a variable another layer has. The Name arrow lists the other variables of
//! the row's type, a typed name that exists is asked about (Use Variable / Cancel), a shared variable shows the other
//! layers after a link icon, and renaming it on one layer renames it on all.

use super::*;
use crate::{PhotocraftApp, Services};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;

type H = Harness<'static, VariablesState>;

fn def(name: &str, layer: u64, ty: &str) -> VarDef {
    VarDef { name: name.into(), layer, ty: ty.into(), method: fit(), align: center(), clip: false }
}

/// The Define page over `defs`, in a document with the layers Photo (1), Badge (2) and Inner (3).
fn page(defs: Vec<VarDef>) -> H {
    let ctx = egui::Context::default();
    PhotocraftApp::setup_context(&ctx, Default::default());
    let layers = [(1, "Photo".to_owned(), false), (2, "Badge".to_owned(), false), (3, "Inner".to_owned(), false)];
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1600.0, 600.0))
        .build_ui_state(move |ui, state| define_page(ui, &layers, state), VariablesState { defs, ..Default::default() });
    h.run_steps(3);
    h
}

/// The Name fields, top row first.
fn name_field(h: &H, row: usize) -> egui_kittest::Node<'_> {
    let mut fields: Vec<_> = h
        .query_all_by_role(Role::ComboBox)
        .chain(h.query_all_by_role(Role::TextInput))
        .filter(|node| node.accesskit_node().label().is_some_and(|text| text.trim_end_matches(':') == "Name"))
        .collect();
    fields.sort_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    fields.dedup_by(|a, b| a.rect().top() == b.rect().top());
    fields.into_iter().nth(row).unwrap_or_else(|| panic!("no Name field in row {row}"))
}

/// The names the open Name list offers.
fn offered(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::ListBoxOption).filter_map(|node| node.accesskit_node().label()).collect()
}

/// Focuses row `row`'s Name and opens its list with the keyboard, as the arrow does.
fn open_list(h: &mut H, row: usize) {
    name_field(h, row).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::ArrowDown);
    h.run_steps(3);
}

/// Replaces row `row`'s name with `text` and leaves the field with Tab. Returns what was announced on the way.
fn type_name(h: &mut H, row: usize, text: &str) -> Vec<String> {
    name_field(h, row).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    name_field(h, row).type_text(text);
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    let mut spoken = Vec::new();
    for _ in 0..3 {
        h.step();
        spoken.extend(craft::ui::runtime::frame::take_output(&h.ctx).announcements);
    }
    spoken
}

fn names(state: &VariablesState) -> Vec<&str> {
    state.defs.iter().map(|d| d.name.as_str()).collect()
}

#[test]
fn the_name_list_offers_the_other_variables_of_the_type_and_a_pick_links_without_asking() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("Line", 1, "textReplacement"), def("Hide", 2, "visibility"), def("var4", 3, "visibility")]);
    open_list(&mut h, 3);
    let list = offered(&h);
    assert!(list.contains(&"Show".to_owned()) && list.contains(&"Hide".to_owned()), "the other visibility variables: {list:?}");
    assert!(!list.contains(&"Line".to_owned()) && !list.contains(&"var4".to_owned()), "no other type, and not the row's own: {list:?}");
    h.get_by_role_and_label(Role::ListBoxOption, "Show").click();
    h.run_steps(3);
    assert_eq!(names(h.state()), ["Show", "Line", "Hide", "Show"], "the pick links the row's layer to the variable");
    assert_eq!(h.state().use_existing, None, "a pick is not asked about");
}

#[test]
fn the_name_list_has_nothing_to_open_without_another_variable_of_the_type() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // The only other visibility variable is on the row's own layer, and the text variable is another type.
    let mut h = page(vec![def("Show", 1, "visibility"), def("Line", 2, "textReplacement"), def("Also", 1, "visibility")]);
    open_list(&mut h, 0);
    assert_eq!(offered(&h), Vec::<String>::new());
}

#[test]
fn a_typed_name_another_layer_has_is_asked_about_and_changes_nothing_yet() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("var2", 2, "visibility")]);
    type_name(&mut h, 1, "Show");
    assert_eq!(names(h.state()), ["Show", "var2"], "the row keeps its name until the answer");
    let question = h.state().use_existing.clone().expect("the typed name is asked about");
    assert_eq!((question.row, question.layer, question.name.as_str()), (1, 2, "Show"));
}

#[test]
fn a_typed_name_of_another_type_or_a_new_one_is_not_asked_about() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Line", 1, "textReplacement"), def("var2", 2, "visibility")]);
    for name in ["Fresh", "Line"] {
        let spoken = type_name(&mut h, 1, name);
        assert_eq!(names(h.state()), ["Line", name]);
        assert_eq!(h.state().use_existing, None);
        assert!(!spoken.iter().any(|text| text.contains(name)), "no link announcement: {spoken:?}");
    }
}

#[test]
fn renaming_a_shared_variable_on_one_layer_renames_it_on_every_linked_layer() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("Show", 2, "visibility"), def("Show", 1, "textReplacement"), def("Other", 3, "visibility")]);
    let spoken = type_name(&mut h, 1, "PhotoVis");
    // The text variable of the old name is another variable, and so is the unlinked one.
    assert_eq!(names(h.state()), ["PhotoVis", "PhotoVis", "Show", "Other"]);
    assert_eq!(h.state().use_existing, None);
    // The first row changed away from the focus, so it is announced, once.
    assert_eq!(spoken.iter().filter(|text| text.contains("PhotoVis")).count(), 1, "{spoken:?}");
}

#[test]
fn a_shared_variable_names_its_other_layers_after_a_link_icon() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let h = page(vec![def("Show", 1, "visibility"), def("Show", 2, "visibility"), def("Show", 3, "visibility"), def("Alone", 1, "textReplacement")]);
    let labels: Vec<String> = h.query_all_by_role(Role::Label).filter_map(|node| node.accesskit_node().label()).collect();
    // Each row names the other layers, in the order they were linked.
    for others in ["Badge, Inner", "Photo, Inner", "Photo, Badge"] {
        assert!(labels.iter().any(|text| text == others), "{others:?} in {labels:?}");
    }
    let icons = h.query_all_by_label_contains("Also controls").count();
    assert_eq!(icons, 3, "a link icon on each shared row and none on the unshared one");
}

/// An app with the layers Photo and Badge and one visibility variable each, `Show` and `var2`, with the Variables
/// dialog open on Define.
fn app() -> (Box<PhotocraftApp>, craft::ui::dialog::DialogId, [u64; 2]) {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.session.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let photo = app.session.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let badge = app.session.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.session
        .execute(
            "image.variables.define",
            json!({"defs": [{"name": "Show", "layer": photo, "type": "visibility"}, {"name": "var2", "layer": badge, "type": "visibility"}]}),
        )
        .unwrap();
    app.sync_views();
    crate::menus::invoke(&mut app, &egui::Context::default(), "image.variables.define", json!({})).unwrap();
    let dialog = app.top_dialog().expect("the Variables dialog is open");
    (app, dialog, [photo, badge])
}

fn state(app: &mut PhotocraftApp) -> &mut VariablesState {
    &mut app.framework.dialogs.get_mut::<VariablesDialog>().expect("the Variables dialog").state
}

/// Types `Show` on the second row, as the page reports it, and lets the dialog ask. Returns the prompt.
fn ask(app: &mut PhotocraftApp) -> craft::ui::dialog::DialogId {
    let typed = state(app);
    typed.defs[1].name = "Show".into();
    typed.name_committed(1, "var2", true);
    let ctx = app.ctx().clone();
    take(app, &ctx);
    let prompt = app.framework.dialogs.get::<StandardPrompt>().expect("the question is asked in a prompt");
    assert!(prompt.tag_as::<UseExisting>().is_some());
    prompt.id()
}

fn doc_defs(app: &PhotocraftApp) -> Vec<(String, u64)> {
    app.session.active().unwrap().doc.variables.defs.iter().map(|d| (d.name.clone(), d.layer.0)).collect()
}

#[test]
fn use_variable_links_the_layer_and_ok_saves_one_variable_for_both_layers() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, dialog, [photo, badge]) = app();
    let prompt = ask(&mut app);
    crate::dialogs::testing::confirm(&mut app, prompt).unwrap();
    assert_eq!(names(state(&mut app)), ["Show", "Show"]);
    assert_eq!(state(&mut app).use_existing, None);
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    assert!(app.ui.status.is_empty(), "OK reports no error: {}", app.ui.status);
    assert_eq!(doc_defs(&app), [("Show".to_owned(), photo), ("Show".to_owned(), badge)]);
}

#[test]
fn cancel_changes_nothing_and_returns_to_the_name_field() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, dialog, [photo, badge]) = app();
    let prompt = ask(&mut app);
    crate::dialogs::testing::cancel(&mut app, prompt).unwrap();
    let ctx = app.ctx().clone();
    take(&mut app, &ctx);
    assert_eq!(names(state(&mut app)), ["Show", "var2"]);
    assert_eq!(state(&mut app).use_existing, None, "the question is over");
    assert_eq!(state(&mut app).focus_name, Some(1), "the row's Name field takes the focus back");
    assert!(app.framework.dialogs.get::<VariablesDialog>().is_some(), "the dialog stays open");
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    assert_eq!(doc_defs(&app), [("Show".to_owned(), photo), ("var2".to_owned(), badge)]);
}

#[test]
fn the_name_field_cancel_returns_to_is_focused() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("var2", 2, "visibility")]);
    assert!(!name_field(&h, 1).is_focused());
    h.state_mut().focus_name = Some(1);
    h.run_steps(3);
    assert!(name_field(&h, 1).is_focused());
    assert_eq!(h.state().focus_name, None, "asked for once");
}

fn set(name: &str, values: &[(&str, bool)]) -> DataSetRow {
    let values = values.iter().map(|(variable, on)| SetValue { variable: (*variable).into(), kind: "visibility".into(), value: Cell::Flag(*on) }).collect();
    DataSetRow { name: name.into(), values }
}

#[test]
fn a_variable_the_layer_already_has_is_neither_offered_nor_asked_about() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // Badge (2) already has `Show`, so its `Hide` row cannot become a second `Show`.
    let mut h = page(vec![def("Show", 1, "visibility"), def("Show", 2, "visibility"), def("Hide", 2, "visibility"), def("Other", 3, "visibility")]);
    open_list(&mut h, 2);
    let list = offered(&h);
    assert!(list.contains(&"Other".to_owned()) && !list.contains(&"Show".to_owned()), "{list:?}");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    type_name(&mut h, 2, "Show");
    assert_eq!(h.state().use_existing, None, "a duplicate on the layer is not a link to ask about");
}

#[test]
fn add_variable_names_the_new_row_apart_from_every_other_row() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // One row was removed, so the count of rows plus one is a name in use.
    let mut h = page(vec![def("var2", 2, "visibility")]);
    h.get_by_role_and_label(Role::Button, "Add Variable").click();
    h.run_steps(3);
    let rows = &h.state().defs;
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[1].name, rows[0].name, "the new row is its own variable");
    assert!(VariablesState::linked(rows, 1).next().is_none());
}

#[test]
fn renaming_a_variable_takes_its_data_set_values_along() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("Show", 2, "visibility"), def("Other", 3, "visibility")]);
    h.state_mut().data_sets = vec![set("A", &[("Show", false), ("Other", true)]), set("B", &[("Show", true), ("Other", false)])];
    type_name(&mut h, 1, "PhotoVis");
    let stored: Vec<Vec<(&str, &Cell)>> = h.state().data_sets.iter().map(|s| s.values.iter().map(|v| (v.variable.as_str(), &v.value)).collect()).collect();
    assert_eq!(
        stored,
        [[("PhotoVis", &Cell::Flag(false)), ("Other", &Cell::Flag(true))], [("PhotoVis", &Cell::Flag(true)), ("Other", &Cell::Flag(false))]],
        "each set keeps the value it had for the variable, under the new name"
    );
}

#[test]
fn replacing_definitions_invalidates_the_open_name_question() {
    let (mut app, dialog, [_, badge]) = app();
    let prompt = ask(&mut app);
    let ctx = app.ctx().clone();
    let defs = json!([def("Show", badge, "visibility"), def("Other", badge, "textReplacement")]);
    app.framework.dialogs.set_json_field(&ctx, dialog, "defs", defs).unwrap();
    crate::dialogs::testing::confirm(&mut app, prompt).unwrap();
    assert_eq!(names(state(&mut app)), ["Show", "Other"]);
}

#[test]
fn a_pick_says_which_layers_the_row_now_shares_the_variable_with() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("Show", 2, "visibility"), def("var3", 3, "visibility")]);
    open_list(&mut h, 2);
    craft::ui::runtime::frame::take_output(&h.ctx);
    h.get_by_role_and_label(Role::ListBoxOption, "Show").click();
    let mut spoken = Vec::new();
    for _ in 0..3 {
        h.step();
        spoken.extend(craft::ui::runtime::frame::take_output(&h.ctx).announcements);
    }
    assert_eq!(names(h.state()), ["Show", "Show", "Show"]);
    let said: Vec<_> = spoken.iter().filter(|text| text.contains("Show")).collect();
    assert_eq!(said.len(), 1, "the link is announced once: {spoken:?}");
    assert!(said[0].contains("Photo") && said[0].contains("Badge"), "{said:?}");
}

#[test]
fn use_variable_says_which_layers_the_row_now_shares_the_variable_with() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _dialog, _) = app();
    let prompt = ask(&mut app);
    craft::ui::runtime::frame::take_output(app.ctx());
    crate::dialogs::testing::confirm(&mut app, prompt).unwrap();
    let spoken = craft::ui::runtime::frame::take_output(app.ctx()).announcements;
    assert!(spoken.iter().any(|text| text.contains("Show")), "{spoken:?}");
}

#[test]
fn ok_from_automation_waits_for_the_answer_and_the_question_is_not_a_dialog_field() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, dialog, [photo, badge]) = app();
    let before = doc_defs(&app);
    let prompt = ask(&mut app);
    // What is listed can be set: the open question is not a field.
    let ctx = app.ctx().clone();
    let listed = app.framework.dialogs.get::<VariablesDialog>().unwrap().json_fields().unwrap();
    for (field, value) in listed.as_object().unwrap() {
        app.framework.dialogs.set_json_field(&ctx, dialog, field, value.clone()).unwrap_or_else(|e| panic!("{field}: {e}"));
    }
    assert!(app.framework.dialogs.get_mut::<VariablesDialog>().unwrap().confirm(&ctx).is_none(), "OK waits for the answer");
    let _ = crate::dialogs::testing::confirm(&mut app, dialog);
    assert!(app.framework.dialogs.get::<VariablesDialog>().is_some(), "OK does not go through while the question is open");
    assert_eq!(doc_defs(&app), before);

    crate::dialogs::testing::confirm(&mut app, prompt).unwrap();
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    assert_eq!(doc_defs(&app), [("Show".to_owned(), photo), ("Show".to_owned(), badge)]);
}

type AppH = Harness<'static, Box<PhotocraftApp>>;

/// The whole dialog on screen, as a frame runs it.
fn on_screen() -> AppH {
    let (app, ..) = app();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1600.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn second_name<'a>(h: &'a AppH) -> egui_kittest::Node<'a> {
    let mut fields: Vec<_> =
        h.query_all_by_role(Role::ComboBox).filter(|node| node.accesskit_node().label().is_some_and(|text| text.trim_end_matches(':') == "Name")).collect();
    fields.sort_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    fields.dedup_by(|a, b| a.rect().top() == b.rect().top());
    fields.into_iter().nth(1).expect("the second row's Name field")
}

#[test]
fn enter_after_typing_another_layers_name_asks_and_keeps_the_dialog() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = on_screen();
    second_name(&h).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    second_name(&h).type_text("Show");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let app = h.state_mut();
    assert!(app.framework.dialogs.get::<VariablesDialog>().is_some(), "Enter does not close the dialog as Cancel");
    assert_eq!(names(state(app)), ["Show", "var2"], "nothing changes before the answer");
    let prompt = app.framework.dialogs.get::<StandardPrompt>().expect("the question is asked");
    assert!(prompt.tag_as::<UseExisting>().is_some());
}

#[test]
fn enter_after_a_new_name_presses_ok() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = on_screen();
    second_name(&h).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    second_name(&h).type_text("Fresh");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let app = h.state_mut();
    assert!(app.framework.dialogs.get::<VariablesDialog>().is_none(), "Enter presses OK when there is nothing to ask");
    assert!(app.framework.dialogs.get::<StandardPrompt>().is_none());
    let saved: Vec<String> = doc_defs(app).into_iter().map(|(name, _)| name).collect();
    assert_eq!(saved, ["Show", "Fresh"]);
}
