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
fn a_pointer_pick_after_typing_links_without_asking() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("var2", 2, "visibility")]);
    name_field(&h, 1).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    name_field(&h, 1).type_text("Sh");
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Show").click();
    h.run_steps(3);
    assert_eq!(names(h.state()), ["Show", "Show"], "the pick links the row's layer to the variable");
    assert_eq!(h.state().use_existing, None, "a pick is not asked about, typed before or not");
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

/// A data set that holds a value of the name `A` of a visibility variable no definition has any more, beside the
/// text `Hello` of the shared text variable `A` that took the name.
fn stale_then_live() -> DataSetRow {
    DataSetRow {
        name: "One".into(),
        values: vec![
            SetValue { variable: "A".into(), kind: "visibility".into(), value: Cell::Flag(false) },
            SetValue { variable: "A".into(), kind: "text".into(), value: Cell::Text("Hello".into()) },
        ],
    }
}

#[test]
fn a_value_of_another_kind_under_the_name_is_not_the_variables_value() {
    let defs = vec![def("A", 1, "textReplacement"), def("A", 2, "textReplacement")];

    // A set with only the obsolete cell gets the variable's own beside it.
    let mut state = VariablesState { defs: defs.clone(), data_sets: vec![set("One", &[("A", false)])], ..Default::default() };
    state.fill_values();
    let kinds: Vec<&str> = state.data_sets[0].values.iter().map(|v| v.kind.as_str()).collect();
    assert_eq!(kinds, ["visibility", "text"]);

    // The Data Sets table shows and edits the cell the engine reads, whichever comes first.
    let layers = [(1, "Photo".to_owned(), false), (2, "Badge".to_owned(), false)];
    let state = VariablesState { defs, data_sets: vec![stale_then_live()], page: Page::DataSets, ..Default::default() };
    let ctx = egui::Context::default();
    PhotocraftApp::setup_context(&ctx, Default::default());
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1200.0, 600.0)).build_ui_state(
        move |ui, (state, table): &mut (VariablesState, ValueTable)| {
            let _ = data_sets_page(ui, state, &layers, table);
        },
        (state, ValueTable::default()),
    );
    h.run_steps(4);
    assert!(h.query_all_by_role(Role::Cell).any(|n| n.accesskit_node().label().as_deref() == Some("Hello")), "the text value is the row's");
    assert!(h.query_by_role(Role::CheckBox).is_none(), "the obsolete visibility cell is not editable");
    let field = h.get_by_role_and_label(Role::TextInput, "A");
    assert_eq!(field.accesskit_node().value().as_deref(), Some("Hello"));
    assert_eq!(h.state().0.data_sets[0].values.len(), 2, "the obsolete cell is kept as it was");
}

#[test]
fn clicking_elsewhere_after_typing_a_name_another_layer_has_asks() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("var2", 2, "visibility")]);
    name_field(&h, 1).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    name_field(&h, 1).type_text("Show");
    h.run_steps(3);
    // An empty spot of the page, away from the list.
    let pos = egui::pos2(1500.0, 550.0);
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(2);
    }
    assert_eq!(names(h.state())[..2], ["Show", "var2"], "the row keeps its name until the answer");
    assert!(h.state().use_existing.is_some(), "a click away from the field is a typed commit");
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

/// What `take_output` says was announced over the next `passes` passes.
fn announced(h: &mut H, passes: usize) -> Vec<String> {
    let mut spoken = Vec::new();
    for _ in 0..passes {
        h.step();
        spoken.extend(craft::ui::runtime::frame::take_output(&h.ctx).announcements);
    }
    spoken
}

fn layers_of(state: &VariablesState) -> Vec<u64> {
    state.defs.iter().map(|d| d.layer).collect()
}

fn values(state: &VariablesState) -> Vec<Vec<(&str, &Cell)>> {
    state.data_sets.iter().map(|s| s.values.iter().map(|v| (v.variable.as_str(), &v.value)).collect()).collect()
}

#[test]
fn a_pick_and_use_variable_retire_the_old_names_values_so_a_rename_keeps_the_shared_ones() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // A = false in the first set and true in the second; B the other way round.
    let sets = || vec![set("One", &[("A", false), ("B", true)]), set("Two", &[("A", true), ("B", false)])];
    let expected = [[("B", &Cell::Flag(false))], [("B", &Cell::Flag(true))]];

    // Picked from the list: layer 2 joins A, then the shared variable is renamed B.
    let mut h = page(vec![def("A", 1, "visibility"), def("B", 2, "visibility")]);
    h.state_mut().data_sets = sets();
    open_list(&mut h, 1);
    h.get_by_role_and_label(Role::ListBoxOption, "A").click();
    h.run_steps(3);
    assert_eq!(names(h.state()), ["A", "A"]);
    assert_eq!(values(h.state()), [[("A", &Cell::Flag(false))], [("A", &Cell::Flag(true))]], "B's values went with its last definition");
    type_name(&mut h, 0, "B");
    assert_eq!(names(h.state()), ["B", "B"]);
    assert_eq!(values(h.state()), expected, "the shared variable keeps the values it had");

    // Answered Use Variable: the same.
    let (mut app, _dialog, _) = app();
    state(&mut app).data_sets = sets();
    let prompt = ask_with(&mut app, "Show", "var2");
    state(&mut app).data_sets = vec![set("One", &[("Show", false), ("var2", true)]), set("Two", &[("Show", true), ("var2", false)])];
    crate::dialogs::testing::confirm(&mut app, prompt).unwrap();
    assert_eq!(names(state(&mut app)), ["Show", "Show"]);
    assert_eq!(values(state(&mut app)), [[("Show", &Cell::Flag(false))], [("Show", &Cell::Flag(true))]]);
    let typed = state(&mut app);
    typed.defs[0].name = "var2".into();
    typed.name_committed(0, "Show", true);
    assert_eq!(names(typed), ["var2", "var2"]);
    assert_eq!(values(typed), [[("var2", &Cell::Flag(false))], [("var2", &Cell::Flag(true))]]);
}

#[test]
fn a_rename_prefers_the_variables_values_to_a_value_no_definition_reads() {
    let mut state = VariablesState {
        defs: vec![def("B", 1, "visibility"), def("B", 2, "visibility")],
        data_sets: vec![set("One", &[("B", false), ("A", true)]), set("Two", &[("B", true)])],
        ..Default::default()
    };
    state.defs[0].name = "A".into();
    state.name_committed(0, "B", true);
    assert_eq!(names(&state), ["A", "A"]);
    assert_eq!(values(&state), [[("A", &Cell::Flag(false))], [("A", &Cell::Flag(true))]], "the orphan A of the first set gave way; a set without one took B's");
}

/// Types `Show` on the second row and asks, in an app whose dialog has `second` on its second row.
fn ask_with(app: &mut PhotocraftApp, name: &str, second: &str) -> craft::ui::dialog::DialogId {
    let typed = state(app);
    typed.defs[1].name = name.into();
    typed.name_committed(1, second, true);
    let ctx = app.ctx().clone();
    take(app, &ctx);
    app.framework.dialogs.get::<StandardPrompt>().expect("the question is asked in a prompt").id()
}

#[test]
fn a_layer_that_joins_a_variable_is_listed_after_the_layers_already_on_it() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // Photo (1) has A; Badge (2) and Inner (3) already share B. Photo joins B from the list.
    let mut h = page(vec![def("A", 1, "visibility"), def("B", 2, "visibility"), def("B", 3, "visibility")]);
    open_list(&mut h, 0);
    h.get_by_role_and_label(Role::ListBoxOption, "B").click();
    h.run_steps(3);
    assert_eq!(names(h.state()), ["B", "B", "B"]);
    assert_eq!(layers_of(h.state()), [2, 3, 1], "Photo joined last, in the saved order too");
    let labels: Vec<String> = h.query_all_by_role(Role::Label).filter_map(|node| node.accesskit_node().label()).collect();
    assert!(labels.iter().any(|text| text == "Inner, Photo"), "Badge's other layers are listed in join order: {labels:?}");
    assert!(labels.iter().any(|text| text == "Badge, Inner"), "{labels:?}");
    // The focus went with the row that moved.
    assert!(name_field(&h, 2).is_focused());

    // Use Variable joins last as well: both paths run the same operation.
    let mut joined = VariablesState { defs: vec![def("A", 1, "visibility"), def("B", 2, "visibility"), def("B", 3, "visibility")], ..Default::default() };
    joined.defs[0].name = "B".into();
    assert_eq!(joined.link(0, "A"), 2);
    assert_eq!(layers_of(&joined), [2, 3, 1]);
}

#[test]
fn a_name_still_being_typed_changes_neither_the_list_nor_the_link_labels() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("Hide", 2, "visibility"), def("var3", 3, "visibility")]);
    name_field(&h, 2).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    name_field(&h, 2).type_text("Show");
    h.run_steps(3);
    assert_eq!(h.state().editing, Some((2, "var3".to_owned())), "the row is being edited from its committed name");
    assert_eq!(h.state().committed_defs()[2].name, "var3");
    assert_eq!(h.query_all_by_label_contains("Also controls").count(), 0, "nothing is linked before the edit ends");
    // The other rows' lists still offer what the committed rows offer.
    open_list(&mut h, 1);
    assert_eq!(offered(&h).iter().filter(|name| *name == "Show").count(), 1, "{:?}", offered(&h));
}

#[test]
fn keyboard_navigation_in_the_name_list_leaves_the_list_and_the_links_alone() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("Hide", 2, "visibility"), def("Fade", 2, "textReplacement"), def("var4", 3, "visibility")]);
    open_list(&mut h, 3);
    let before = offered(&h);
    assert_eq!(before, ["Show", "Hide"]);
    for _ in 0..3 {
        h.key_press(egui::Key::ArrowDown);
        h.run_steps(2);
        assert_eq!(offered(&h), before, "the highlighted name stays in the list");
        assert_eq!(h.query_all_by_label_contains("Also controls").count(), 0, "a highlighted name links nothing");
        assert_eq!(h.state().use_existing, None);
    }
}

#[test]
fn a_name_still_being_typed_ends_with_the_page_change_or_ok_and_asks_its_question() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for by_page in [true, false] {
        let (mut app, dialog, [_, badge]) = app();
        // As the field leaves it: the draft in the row, the committed name kept aside.
        state(&mut app).defs[1].name = "Show".into();
        state(&mut app).editing = Some((1, "var2".to_owned()));
        let ctx = app.ctx().clone();
        let listed = app.framework.dialogs.get::<VariablesDialog>().unwrap().json_fields().unwrap();
        assert_eq!(listed["defs"][1]["name"], "var2", "the listing shows the committed name");
        if by_page {
            app.framework.dialogs.set_json_field(&ctx, dialog, "page", json!("dataSets")).unwrap();
        } else {
            assert!(app.framework.dialogs.get_mut::<VariablesDialog>().unwrap().confirm(&ctx).is_none(), "OK waits for the answer");
        }
        let question = state(&mut app).use_existing.clone().expect("the typed name is asked about");
        assert_eq!((question.row, question.layer, question.name.as_str()), (1, badge, "Show"));
        assert_eq!(names(state(&mut app)), ["Show", "var2"], "the row keeps its name until the answer");
        assert_eq!(state(&mut app).editing, None);
    }
    // A new name is committed at once.
    let (mut app, dialog, _) = app();
    state(&mut app).defs[1].name = "Fresh".into();
    state(&mut app).editing = Some((1, "var2".to_owned()));
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, dialog, "page", json!("dataSets")).unwrap();
    assert_eq!(names(state(&mut app)), ["Show", "Fresh"]);
    assert_eq!(state(&mut app).use_existing, None);
}

#[test]
fn after_cancel_typing_replaces_the_restored_name() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("var2", 2, "visibility")]);
    h.state_mut().focus_name = Some(1);
    h.run_steps(6);
    assert!(name_field(&h, 1).is_focused());
    name_field(&h, 1).type_text("Fresh");
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(names(h.state()), ["Show", "Fresh"], "the typed text replaced the name without Select All");
}

#[test]
fn a_type_or_layer_change_that_the_variable_cannot_follow_gives_the_row_a_free_name() {
    let mut state =
        VariablesState { defs: vec![def("Show", 1, "visibility"), def("Show", 2, "visibility"), def("var3", 3, "visibility")], ..Default::default() };
    // Another type under the name.
    state.defs[1].ty = "textReplacement".into();
    assert_eq!(state.leave_clashing_variable(1, false), Some("Show".to_owned()));
    assert_eq!(names(&state), ["Show", "var4", "var3"]);
    assert!(!(0..3).any(|at| VariablesState::clashes(&state.defs, at)));
    // The other row's layer: a second `Show` on one layer.
    let mut state = VariablesState { defs: vec![def("Show", 1, "visibility"), def("Show", 2, "visibility")], ..Default::default() };
    state.defs[1].layer = 1;
    assert_eq!(state.leave_clashing_variable(1, false), Some("Show".to_owned()));
    // A row that did not clash before and does not now, or one that clashed already, keeps its name.
    let mut state = VariablesState { defs: vec![def("Show", 1, "visibility"), def("Show", 2, "visibility")], ..Default::default() };
    assert_eq!(state.leave_clashing_variable(1, false), None);
    state.defs[1].layer = 1;
    assert_eq!(state.leave_clashing_variable(1, true), None);
    assert_eq!(names(&state), ["Show", "Show"]);
}

#[test]
fn changing_the_type_of_a_linked_row_leaves_the_variable_and_ok_still_saves() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("Show", 2, "visibility")]);
    craft::ui::runtime::frame::take_output(&h.ctx);
    let mut types: Vec<_> =
        h.query_all_by_role(Role::ComboBox).filter(|node| node.accesskit_node().label().is_some_and(|text| text.trim_end_matches(':') == "Type")).collect();
    types.sort_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    types.remove(1).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Text Replacement").click();
    let spoken = announced(&mut h, 3);
    assert_eq!(h.state().defs[1].ty, "textReplacement");
    assert_ne!(h.state().defs[1].name, "Show", "the row left the variable: {:?}", names(h.state()));
    assert_eq!(h.state().defs[0].name, "Show");
    assert!(!VariablesState::clashes(&h.state().defs, 1) && !VariablesState::clashes(&h.state().defs, 0));
    assert!(spoken.iter().any(|text| text.contains(&h.state().defs[1].name)), "the change away from the focus is announced: {spoken:?}");
}

#[test]
fn removing_a_linked_row_says_what_the_other_layers_keep() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("Show", 2, "visibility"), def("Show", 3, "visibility"), def("Alone", 1, "textReplacement")]);
    let remove = |h: &mut H, row: usize| {
        let mut buttons: Vec<_> = h.query_all_by_label("Remove Variable").collect();
        buttons.sort_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
        buttons.remove(row).click();
    };
    craft::ui::runtime::frame::take_output(&h.ctx);
    remove(&mut h, 2);
    let spoken = announced(&mut h, 3);
    assert_eq!(layers_of(h.state()), [1, 2, 1]);
    let said: Vec<_> = spoken.iter().filter(|text| text.contains("Show")).collect();
    assert_eq!(said.len(), 1, "{spoken:?}");
    assert!(said[0].contains("Photo") && said[0].contains("Badge") && said[0].contains("still"), "{said:?}");

    remove(&mut h, 1);
    let spoken = announced(&mut h, 3);
    assert_eq!(layers_of(h.state()), [1, 1]);
    let said: Vec<_> = spoken.iter().filter(|text| text.contains("Show")).collect();
    assert_eq!(said.len(), 1, "{spoken:?}");
    assert!(said[0].contains("no longer shared") && said[0].contains("Photo"), "{said:?}");

    // An unshared row changes nothing away from the focus.
    remove(&mut h, 1);
    let spoken = announced(&mut h, 3);
    assert!(!spoken.iter().any(|text| text.contains("Alone")), "{spoken:?}");
}

#[test]
fn a_name_picked_with_the_keys_after_moving_the_highlight_links_without_asking() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = page(vec![def("Show", 1, "visibility"), def("var2", 2, "visibility")]);
    open_list(&mut h, 1);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(names(h.state()), ["Show", "Show"], "the highlighted name was picked");
    assert_eq!(h.state().use_existing, None, "a pick is not asked about");
}
