//! The controls of Image > Variables > Data Sets (#26702): the Data Set field with its list, the wrapping
//! arrows, the Name list, the value editor of each variable type and the button column.

use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_ui_egui::PhotocraftApp;
use photocraft_ui_egui::control::{ControlRequest, Reply};
use serde_json::{Value, json};

type H = Harness<'static, Box<PhotocraftApp>>;

/// An app with one document, the scripted file picker, and the layer the variables bind.
fn harness() -> (H, Arc<ScriptedFiles>, u64) {
    crate::longer_scratch_wait();
    #[cfg(not(target_arch = "wasm32"))]
    photocraft_raster::spill::use_test_volume_space();
    let files = Arc::new(ScriptedFiles::held());
    let services = photocraft_ui_egui::Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    // The labels the tests look for are English; don't follow the system locale.
    app.session.prefs.edit(|p| p.interface.language = "en".into());
    // Alt with a letter is a shortcut off macOS only: the tests that press it run the same on every host.
    craft::ui::testing::windows::set_os(app.ctx(), craft::host::target::Os::Linux);
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            photocraft_ui_egui::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(3);
    (h, files, layer)
}

fn control(h: &mut H, method: &str, params: Value) -> Value {
    let (request, _) = ControlRequest::new(method, params);
    let ctx = h.ctx.clone();
    match photocraft_ui_egui::control::handle(h.state_mut(), &ctx, &request) {
        Reply::Done(value) => value,
        _ => panic!("{method} did not answer at once"),
    }
}

/// Opens the Data Sets page and returns the dialog's id.
fn open(h: &mut H) -> String {
    let ctx = h.ctx.clone();
    let reply = photocraft_ui_egui::menus::invoke(h.state_mut(), &ctx, "image.variables.dataSets", json!({})).unwrap();
    h.run_steps(3);
    reply["dialog"].as_str().expect("the menu opens a dialog").to_string()
}

fn set(h: &mut H, id: &str, field: &str, value: Value) {
    let reply = control(h, "ui.dialog.set", json!({"dialog": id, "field": field, "value": value}));
    assert_eq!(reply["ok"], true, "{field}: {reply}");
    h.run_steps(3);
}

/// The open dialog's fields, as `ui.inspect` lists them.
fn inspect(h: &mut H, id: &str) -> Value {
    let listed = control(h, "ui.inspect", json!({}));
    listed["result"]["dialogs"].as_array().into_iter().flatten().find(|d| d["id"] == json!(id)).map(|d| d["fields"].clone()).expect("the dialog is listed")
}

/// The three variables of the measured document, defined in an order that is not alphabetical.
fn defs(layer: u64) -> Value {
    json!([
        {"name": "Title", "layer": layer, "type": "textReplacement"},
        {"name": "Badge", "layer": layer, "type": "visibility"},
        {"name": "Photo", "layer": layer, "type": "pixelReplacement"},
    ])
}

fn row(name: &str) -> Value {
    json!({"name": name, "values": []})
}

/// The Data Sets page with the three variables and the sets named `names`.
fn page(names: &[&str]) -> (H, Arc<ScriptedFiles>, String) {
    let (mut h, files, layer) = harness();
    let id = open(&mut h);
    set(&mut h, &id, "defs", defs(layer));
    set(&mut h, &id, "dataSets", Value::Array(names.iter().map(|name| row(name)).collect()));
    (h, files, id)
}

fn click(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

fn disabled(h: &H, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

/// The value the current set holds for `variable`.
fn value(h: &mut H, id: &str, variable: &str) -> Value {
    let fields = inspect(h, id);
    let cur = fields["cur"].as_u64().unwrap() as usize;
    let values = fields["dataSets"][cur]["values"].as_array().cloned().unwrap_or_default();
    values.into_iter().find(|v| v["variable"] == json!(variable)).map(|v| v["value"].clone()).expect("the set has a value for the variable")
}

/// Previous on the first set shows the last and Next on the last shows the first; the sets keep the order they were
/// made in, however they are named.
#[test]
fn data_set_arrows_wrap_around_in_document_order() {
    let (mut h, _files, id) = page(&["Zed", "Alpha", "Mid"]);
    assert_eq!(inspect(&mut h, &id)["cur"], 0, "the page opens on the first set");
    click(&mut h, "Previous Data Set");
    assert_eq!(inspect(&mut h, &id)["cur"], 2, "Previous on the first set goes to the last");
    click(&mut h, "Next Data Set");
    assert_eq!(inspect(&mut h, &id)["cur"], 0, "Next on the last set goes to the first");
    click(&mut h, "Next Data Set");
    let fields = inspect(&mut h, &id);
    assert_eq!(fields["dataSets"][fields["cur"].as_u64().unwrap() as usize]["name"], "Alpha", "the second set made is the second shown");
}

/// The Name list is alphabetical whatever the order of the definitions, opens on its first name, and its arrows
/// go round: Badge, Photo, Title, Badge.
#[test]
fn variable_arrows_wrap_around_in_alphabetical_order() {
    let (mut h, _files, id) = page(&["One"]);
    assert!(h.query_by_role_and_label(Role::RadioButton, "Visible").is_some(), "the page opens on Badge, the first name alphabetically");
    let mut seen = Vec::new();
    for _ in 0..3 {
        click(&mut h, "Next Variable");
        seen.push(inspect(&mut h, &id)["variable"].as_str().unwrap().to_string());
    }
    assert_eq!(seen, ["Photo", "Title", "Badge"]);
    click(&mut h, "Previous Variable");
    assert_eq!(inspect(&mut h, &id)["variable"], "Title", "Previous on the first name goes to the last");
}

/// Each variable type has its own editor, and only the chosen variable's editor shows.
#[test]
fn the_value_editor_follows_the_type_of_the_chosen_variable() {
    let (mut h, _files, id) = page(&["One"]);
    assert!(
        h.query_by_role_and_label(Role::RadioButton, "Visible").is_some() && h.query_by_role_and_label(Role::RadioButton, "Invisible").is_some(),
        "Visibility: two radio buttons"
    );
    assert!(h.query_by_label("Do Not Replace").is_none());
    click(&mut h, "Invisible");
    assert_eq!(value(&mut h, &id, "Badge"), json!(false));

    set(&mut h, &id, "variable", json!("Photo"));
    assert!(h.query_by_label("Select File…").is_some() && h.query_by_label("Do Not Replace").is_some(), "Pixel Replacement: file or Do Not Replace");
    assert!(h.query_by_role_and_label(Role::RadioButton, "Visible").is_none());

    set(&mut h, &id, "variable", json!("Title"));
    assert!(h.query_by_role_and_label(Role::MultilineTextInput, "Title").is_some(), "Text Replacement: a multi-line text box");
    assert!(h.query_by_label("Do Not Replace").is_none());
}

/// Without variables nothing can be made, imported or applied; with variables and no set, a set can be made or
/// imported, and there is nothing to apply, delete or step through.
#[test]
fn controls_are_greyed_by_what_the_document_has() {
    let (mut h, _files, layer) = harness();
    let id = open(&mut h);
    for label in ["New Data Set", "Delete Data Set", "Import…", "Apply", "Previous Data Set", "Next Data Set", "Previous Variable", "Next Variable"] {
        assert!(disabled(&h, label), "no variables: {label} is greyed");
    }

    set(&mut h, &id, "defs", defs(layer));
    for label in ["New Data Set", "Import…"] {
        assert!(!disabled(&h, label), "variables, no sets: {label} is enabled");
    }
    for label in ["Delete Data Set", "Apply", "Previous Data Set", "Next Data Set", "Previous Variable", "Next Variable"] {
        assert!(disabled(&h, label), "variables, no sets: {label} is greyed");
    }

    click(&mut h, "New Data Set");
    for label in ["New Data Set", "Delete Data Set", "Import…", "Apply", "Previous Data Set", "Next Data Set", "Previous Variable", "Next Variable"] {
        assert!(!disabled(&h, label), "a set: {label} is enabled");
    }
    click(&mut h, "Delete Data Set");
    assert_eq!(inspect(&mut h, &id)["dataSets"], json!([]), "Delete removes the set at once");
}

/// Alt turns Cancel into Reset: hold Alt and press the Reset button, as a user does.
fn reset(h: &mut H) {
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
    h.run_steps(2);
    let at = h.get_by_label("Reset").rect().center();
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::ALT };
    for event in [egui::Event::PointerMoved(at), button(true), button(false)] {
        h.event(event);
        h.run_steps(1);
    }
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(3);
}

/// The set names in row order.
fn names(h: &mut H, id: &str) -> Vec<String> {
    inspect(h, id)["dataSets"].as_array().into_iter().flatten().map(|set| set["name"].as_str().unwrap_or_default().to_string()).collect()
}

/// Typing renames the set the page shows, also while the text so far is the name of another set: "Data Set 2"
/// becomes "Data Set 10" by way of "Data Set 1", next to a set of that name.
#[test]
fn typing_through_the_name_of_another_set_renames_only_the_current_set() {
    let (mut h, _files, id) = page(&["Data Set 1", "Data Set 2"]);
    set(&mut h, &id, "cur", json!(1));
    h.get_by_label("Data Set").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Backspace);
    h.run_steps(2);
    // The list is open on the matching names by now and has the field's label too: type into the focused field.
    h.event(egui::Event::Text("1".into()));
    h.run_steps(2);
    h.event(egui::Event::Text("0".into()));
    h.run_steps(3);
    assert_eq!(inspect(&mut h, &id)["cur"], 1, "the page stays on the set being renamed");
    assert_eq!(names(&mut h, &id), ["Data Set 1", "Data Set 10"]);
}

/// Leaving the field on a name another set has shows that set, and the set that was being renamed keeps the name
/// it had: no set is left with the half-typed text.
#[test]
fn ending_the_edit_on_the_name_of_another_set_shows_that_set() {
    let (mut h, _files, id) = page(&["One", "On"]);
    set(&mut h, &id, "cur", json!(1));
    h.get_by_label("Data Set").focus();
    h.run_steps(2);
    h.get_by_label("Data Set").type_text("e");
    h.run_steps(2);
    assert_eq!(inspect(&mut h, &id)["cur"], 1, "typing alone does not leave the set");
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(inspect(&mut h, &id)["cur"], 0, "the page shows the set of that name");
    assert_eq!(names(&mut h, &id), ["One", "On"]);
}

/// Removing every variable keeps the sets: the Variables group and Apply are greyed, and the sets can still be
/// stepped through and deleted.
#[test]
fn sets_without_variables_grey_the_variables_group_and_apply() {
    let (mut h, _files, id) = page(&["One", "Two"]);
    set(&mut h, &id, "defs", json!([]));
    for label in ["Previous Variable", "Next Variable", "Apply", "New Data Set", "Import…"] {
        assert!(disabled(&h, label), "sets, no variables: {label} is greyed");
    }
    for label in ["Previous Data Set", "Next Data Set", "Delete Data Set"] {
        assert!(!disabled(&h, label), "sets, no variables: {label} is enabled");
    }
}

/// The text box keeps its height however many lines its text has: it scrolls instead of growing the dialog.
#[test]
fn the_text_box_keeps_its_height_with_many_lines() {
    let (mut h, _files, id) = page(&["One"]);
    set(&mut h, &id, "variable", json!("Title"));
    let height = |h: &H| h.get_by_role_and_label(Role::MultilineTextInput, "Title").rect().height();
    let empty = height(&h);
    let long = (0..12).map(|line| format!("line {line}")).collect::<Vec<_>>().join("\r");
    set(&mut h, &id, "dataSets", json!([{"name": "One", "values": [{"variable": "Title", "kind": "text", "value": long}]}]));
    assert_eq!(value(&mut h, &id, "Title"), json!(long), "the set holds the twelve lines");
    assert!(height(&h) <= empty + 1.0, "twelve lines are no taller than none: {} > {empty}", height(&h));
}

/// A picker's answer belongs to the set it was asked for: when the rows are other rows by the time it comes, no
/// set takes the path.
#[test]
fn a_late_file_answer_for_a_replaced_row_is_dropped() {
    let (mut h, files, id) = page(&["One", "Two"]);
    set(&mut h, &id, "variable", json!("Photo"));
    click(&mut h, "Select File…");
    assert!(h.state().file_dialog_open());
    set(&mut h, &id, "dataSets", json!([row("Two")]));
    let dir = tempfile::tempdir().unwrap();
    files.answer(Picked::Paths(vec![dir.path().join("img-a.png")])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    assert_eq!(value(&mut h, &id, "Photo"), json!(""), "the row that took the place of the asked one keeps its value");
}

/// Enter in the text box breaks the line and leaves the dialog open; the set keeps the break as one CR.
#[test]
fn enter_in_the_text_box_adds_a_line_kept_as_cr() {
    let (mut h, _files, id) = page(&["One"]);
    set(&mut h, &id, "variable", json!("Title"));
    let field = h.get_by_role_and_label(Role::MultilineTextInput, "Title");
    field.focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::MultilineTextInput, "Title").type_text("Alpha");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    h.get_by_role_and_label(Role::MultilineTextInput, "Title").type_text("Line2");
    h.run_steps(3);
    assert!(h.state().dialog_open(), "Enter in the text box is not OK");
    assert_eq!(value(&mut h, &id, "Title"), json!("Alpha\rLine2"));
}

/// Enter in the single-line Data Set field is OK: the typed name is saved with the set.
#[test]
fn enter_in_the_data_set_field_is_ok() {
    let (mut h, _files, _id) = page(&["One"]);
    let field = h.get_by_label("Data Set");
    field.focus();
    h.run_steps(2);
    h.get_by_label("Data Set").type_text("X");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(!h.state().dialog_open(), "Enter closes the dialog as OK");
    let names: Vec<String> = h.state().session.active().unwrap().doc.variables.data_sets.iter().map(|set| set.name.clone()).collect();
    assert_eq!(names.len(), 1);
    assert!(names[0].contains('X') && names[0] != "One", "typing in the field renames the current set: {names:?}");
}

/// Select File… asks the platform's open-file picker; the chosen path is the set's value and shows on the page.
/// Do Not Replace forgets it.
#[test]
fn select_file_stores_the_path_and_do_not_replace_forgets_it() {
    let (mut h, files, id) = page(&["One"]);
    set(&mut h, &id, "variable", json!("Photo"));
    assert_eq!(value(&mut h, &id, "Photo"), json!(""), "a new set starts on Do Not Replace");
    assert!(h.query_by_label("No file has been selected").is_some());

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("img-a.png");
    click(&mut h, "Select File…");
    assert!(h.state().file_dialog_open(), "Select File… opens the file picker");
    files.answer(Picked::Paths(vec![path.clone()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    assert_eq!(value(&mut h, &id, "Photo"), json!(path.to_str().unwrap()));
    assert!(h.query_by_label("No file has been selected").is_none(), "the page shows the path now");

    click(&mut h, "Do Not Replace");
    assert_eq!(value(&mut h, &id, "Photo"), json!(""), "Do Not Replace stores an empty value");
    assert!(h.query_by_label("No file has been selected").is_some());

    // A cancelled picker leaves the value as it was.
    click(&mut h, "Select File…");
    files.answer(Picked::Cancelled).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    assert_eq!(value(&mut h, &id, "Photo"), json!(""));
}

/// The page's own choices are fields of the dialog: the control channel sets them, and OK saves the sets it edited.
#[test]
fn the_control_channel_drives_the_page() {
    let (mut h, _files, id) = page(&["One", "Two"]);
    let before = inspect(&mut h, &id);
    assert_eq!(before["preview"], false);
    set(&mut h, &id, "preview", json!(true));
    set(&mut h, &id, "variable", json!("Title"));
    set(&mut h, &id, "cur", json!(1));
    let fields = inspect(&mut h, &id);
    assert_eq!((&fields["preview"], &fields["variable"], &fields["cur"]), (&json!(true), &json!("Title"), &json!(1)));
    for key in ["defs", "dataSets", "page", "cur"] {
        assert!(fields.get(key).is_some(), "the dialog keeps its `{key}` field");
    }
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(3);
    assert_eq!(h.state().session.active().unwrap().doc.variables.data_sets.len(), 2);
}

/// Import… opens the Import Data Set dialog for this document, also with no set; the sets it imports show on the
/// page, and OK keeps them.
#[test]
fn import_opens_the_import_dialog_and_the_page_shows_its_sets() {
    let (mut h, _files, layer) = harness();
    let id = open(&mut h);
    set(&mut h, &id, "defs", json!([{"name": "Flag", "layer": layer, "type": "visibility"}]));
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("sets.csv");
    std::fs::write(&csv, "Flag\ntrue\nfalse\n").unwrap();

    click(&mut h, "Import…");
    let listed = control(&mut h, "ui.inspect", json!({}));
    let others: Vec<String> =
        listed["result"]["dialogs"].as_array().into_iter().flatten().filter_map(|d| d["id"].as_str()).filter(|other| *other != id).map(str::to_owned).collect();
    let [import] = others.as_slice() else { panic!("Import… opens one dialog over the page: {others:?}") };
    let import = import.clone();
    assert!(h.query_by_role_and_label(Role::Dialog, "Import Data Set").is_some(), "it is the Import Data Set dialog");
    set(&mut h, &import, "path", json!(csv.to_str().unwrap()));
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": import}));
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(4);

    let imported = h.state().session.active().unwrap().doc.variables.data_sets.len();
    assert!(imported > 0, "the import made data sets");
    assert_eq!(inspect(&mut h, &id)["dataSets"].as_array().map(Vec::len), Some(imported), "the page shows the imported sets");
    // Reset goes back to what the document holds now, not to the sets from before the import.
    reset(&mut h);
    assert_eq!(inspect(&mut h, &id)["dataSets"].as_array().map(Vec::len), Some(imported), "Reset keeps the imported sets");
    click(&mut h, "OK");
    assert!(!h.state().dialog_open());
    assert_eq!(h.state().session.active().unwrap().doc.variables.data_sets.len(), imported, "OK keeps the imported sets");
}

/// Import… saves only what was edited: a set the page gave its missing values to is not an edit, so opening the
/// import dialog adds no history state.
#[test]
fn import_without_an_edit_adds_no_history_state() {
    let (mut h, _files, layer) = harness();
    let params = json!({"defs": [{"name": "Flag", "layer": layer, "type": "visibility"}], "dataSets": [{"name": "One", "values": []}]});
    h.state_mut().run("image.variables.define", params).unwrap();
    let states = |h: &H| h.state().session.active().unwrap().history.past_len();
    let before = states(&h);
    open(&mut h);
    click(&mut h, "Import…");
    assert!(h.query_by_role_and_label(Role::Dialog, "Import Data Set").is_some(), "the import dialog opened");
    assert_eq!(states(&h), before, "nothing was edited, so nothing was saved");
}

/// Two sets may share a name. Stepping the Data Set field to that name shows the other set of the two, not the
/// one the page is on.
#[test]
fn a_name_two_sets_share_reaches_the_other_set() {
    let (mut h, _files, id) = page(&["Same", "Same"]);
    h.get_by_label("Data Set").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(inspect(&mut h, &id)["cur"], 1, "the second set of the name is shown");
    assert_eq!(names(&mut h, &id), ["Same", "Same"]);
}

/// OK while the Data Set field still holds a half-typed name another set has: the set being renamed is saved with
/// the name it had, so the document gets no two sets of one name.
#[test]
fn ok_during_a_rename_onto_the_name_of_another_set_keeps_the_names_apart() {
    let (mut h, _files, id) = page(&["One", "On"]);
    set(&mut h, &id, "cur", json!(1));
    h.get_by_label("Data Set").focus();
    h.run_steps(2);
    h.get_by_label("Data Set").type_text("e");
    h.run_steps(2);
    assert_eq!(names(&mut h, &id), ["One", "One"], "the field holds the name of the other set, the edit not ended");
    // A field that leaves the rows as they are leaves the rename too.
    set(&mut h, &id, "preview", json!(true));
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(3);
    let saved: Vec<String> = h.state().session.active().unwrap().doc.variables.data_sets.iter().map(|set| set.name.clone()).collect();
    assert_eq!(saved, ["One", "On"]);
}

/// Renaming the chosen variable on the Define page keeps it chosen: the Data Sets page does not fall back to the
/// first name alphabetically.
#[test]
fn renaming_the_chosen_variable_keeps_it_chosen() {
    let (mut h, _files, id) = page(&["One"]);
    set(&mut h, &id, "variable", json!("Photo"));
    set(&mut h, &id, "page", json!("define"));
    // The rows are in definition order: Title, Badge, Photo.
    let field = h.get_all_by_label("Name").nth(2).expect("the Define page has a Name field per variable");
    field.focus();
    h.run_steps(2);
    h.get_all_by_label("Name").nth(2).expect("the Name field of Photo").type_text("2");
    h.run_steps(3);
    let fields = inspect(&mut h, &id);
    assert_ne!(fields["defs"][2]["name"], "Photo", "typing renames the variable");
    assert_eq!(fields["variable"], fields["defs"][2]["name"], "the renamed variable stays the chosen one");
    set(&mut h, &id, "page", json!("dataSets"));
    assert!(h.query_by_label("Do Not Replace").is_some(), "the Data Sets page shows the renamed variable's editor");
}

/// Rows set while a picker is open are other rows, also when one has the asked row's place and name: the answer
/// is dropped.
#[test]
fn a_late_file_answer_after_the_rows_were_set_again_is_dropped() {
    let (mut h, files, id) = page(&["One", "Two"]);
    set(&mut h, &id, "variable", json!("Photo"));
    click(&mut h, "Select File…");
    assert!(h.state().file_dialog_open());
    set(&mut h, &id, "dataSets", json!([row("One"), row("Two")]));
    let dir = tempfile::tempdir().unwrap();
    files.answer(Picked::Paths(vec![dir.path().join("img-a.png")])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    assert_eq!(value(&mut h, &id, "Photo"), json!(""), "the new row of the same name keeps its value");
}

/// Deleting a set while a picker is open drops the answer: the set that moved into the asked row does not take
/// the path.
#[test]
fn a_late_file_answer_after_a_delete_is_dropped() {
    let (mut h, files, id) = page(&["One", "One"]);
    set(&mut h, &id, "variable", json!("Photo"));
    click(&mut h, "Select File…");
    assert!(h.state().file_dialog_open());
    click(&mut h, "Delete Data Set");
    let dir = tempfile::tempdir().unwrap();
    files.answer(Picked::Paths(vec![dir.path().join("img-a.png")])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    assert_eq!(value(&mut h, &id, "Photo"), json!(""), "the set that moved up keeps its value");
}

/// An import while a picker is open puts other rows in the document: the imported set that has the asked row's
/// place and name does not take the picker's late answer.
#[test]
fn a_late_file_answer_after_an_import_is_dropped() {
    let (mut h, files, id) = page(&["Data Set 1"]);
    set(&mut h, &id, "variable", json!("Photo"));
    click(&mut h, "Select File…");
    assert!(h.state().file_dialog_open());
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("sets.csv");
    std::fs::write(&csv, "Title,Badge,Photo\nHello,true,img-b.png\n").unwrap();

    click(&mut h, "Import…");
    let listed = control(&mut h, "ui.inspect", json!({}));
    let import = listed["result"]["dialogs"].as_array().into_iter().flatten().filter_map(|d| d["id"].as_str()).find(|other| *other != id).map(str::to_owned);
    let import = import.expect("Import… opens a dialog over the page");
    set(&mut h, &import, "path", json!(csv.to_str().unwrap()));
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": import}));
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(4);
    assert_eq!(names(&mut h, &id), ["Data Set 1"], "the imported set has the place and the name of the asked one");
    let imported = value(&mut h, &id, "Photo");
    assert_ne!(imported, json!(""), "the import gave the set a file");

    files.answer(Picked::Paths(vec![dir.path().join("img-a.png")])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    assert_eq!(value(&mut h, &id, "Photo"), imported, "the imported set keeps its value");
}

/// The Data Set field names a set, not a row: of three sets with one name, stepping the field twice reaches the
/// third instead of going back to the first.
#[test]
fn a_name_three_sets_share_reaches_each_of_them() {
    let (mut h, _files, id) = page(&["Same", "Same", "Same"]);
    h.get_by_label("Data Set").focus();
    h.run_steps(2);
    for _ in 0..2 {
        h.key_press(egui::Key::ArrowDown);
        h.run_steps(3);
    }
    assert_eq!(inspect(&mut h, &id)["cur"], 2, "the third set of the name is shown");
}

/// Opens Import… over the page while a file picker waits, and returns the import dialog's id.
fn import_over_a_picker(h: &mut H, id: &str) -> String {
    set(h, id, "variable", json!("Photo"));
    click(h, "Select File…");
    assert!(h.state().file_dialog_open());
    click(h, "Import…");
    let listed = control(h, "ui.inspect", json!({}));
    let import = listed["result"]["dialogs"].as_array().into_iter().flatten().filter_map(|d| d["id"].as_str()).find(|other| *other != id).map(str::to_owned);
    import.expect("Import… opens a dialog over the page")
}

fn cancel(h: &mut H, dialog: &str) {
    let reply = control(h, "ui.dialog.cancel", json!({"dialog": dialog}));
    assert_eq!(reply["ok"], true, "{reply}");
}

/// A cancelled import leaves the document as it was, so the page keeps the file a picker gave while the import
/// dialog was open.
#[test]
fn a_file_chosen_during_a_cancelled_import_is_kept() {
    let (mut h, files, id) = page(&["One"]);
    let import = import_over_a_picker(&mut h, &id);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("img-a.png");
    files.answer(Picked::Paths(vec![path.clone()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(2);
    cancel(&mut h, &import);
    h.run_steps(4);
    assert_eq!(value(&mut h, &id, "Photo"), json!(path.to_str().unwrap()));
}

/// Confirms the open Import Data Set dialog `import` on the file `csv`.
fn import_file(h: &mut H, import: &str, csv: &std::path::Path) {
    set(h, import, "path", json!(csv.to_str().unwrap()));
    let reply = control(h, "ui.dialog.confirm", json!({"dialog": import}));
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(4);
}

/// An import that brings the rows the document already has is an import all the same: the page shows the imported
/// value, not the file a picker gave while the import dialog was open, and OK saves the imported value.
#[test]
fn importing_the_same_rows_again_shows_them_over_a_file_chosen_meanwhile() {
    let (mut h, files, id) = page(&["Data Set 1"]);
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("sets.csv");
    std::fs::write(&csv, "Title,Badge,Photo\nHello,true,img-b.png\n").unwrap();
    click(&mut h, "Import…");
    let listed = control(&mut h, "ui.inspect", json!({}));
    let first = listed["result"]["dialogs"].as_array().into_iter().flatten().filter_map(|d| d["id"].as_str()).find(|other| *other != id).map(str::to_owned);
    import_file(&mut h, &first.expect("Import… opens a dialog over the page"), &csv);
    set(&mut h, &id, "variable", json!("Photo"));
    let imported = value(&mut h, &id, "Photo");
    assert_ne!(imported, json!(""), "the import gave the set a file");

    let import = import_over_a_picker(&mut h, &id);
    let other = dir.path().join("img-a.png");
    files.answer(Picked::Paths(vec![other.clone()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(2);
    assert_eq!(value(&mut h, &id, "Photo"), json!(other.to_str().unwrap()), "the picker's file shows while the import dialog is open");
    import_file(&mut h, &import, &csv);
    assert_eq!(value(&mut h, &id, "Photo"), imported, "the page shows the imported value again");
    click(&mut h, "OK");
    assert!(!h.state().dialog_open());
    let saved = serde_json::to_value(&h.state().session.active().unwrap().doc.variables.data_sets[0]).unwrap();
    let photo = saved["values"].as_array().unwrap().iter().find(|v| v["variable"] == json!("Photo")).map(|v| v["value"].clone());
    assert_eq!(photo, Some(imported), "OK saves the imported value, not the file the picker gave meanwhile");
}

/// The letters the page underlines on its own controls work with Alt: D goes to the Data Set field, M to the Name
/// list, and S presses Select File….
#[test]
fn alt_with_the_page_letters_reaches_its_controls() {
    let (mut h, _files, id) = page(&["One"]);
    set(&mut h, &id, "variable", json!("Photo"));
    h.get_by_label("Do Not Replace").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::D);
    h.run_steps(3);
    assert!(h.get_by_label("Data Set").is_focused(), "Alt+D focuses the Data Set field");
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::M);
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::ComboBox, "Name").is_focused(), "Alt+M focuses the Name list");
    assert!(!h.state().file_dialog_open());
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::S);
    h.run_steps(3);
    assert!(h.state().file_dialog_open(), "Alt+S opens the file picker");
}

/// A rename that has not ended when Import… runs is dropped with the rows the import replaces: a later edit of an
/// imported set that ends on a name another set has gives it back the name the import gave it, not the name the
/// page's set had before the typing.
#[test]
fn a_rename_waiting_during_an_import_is_dropped_with_the_replaced_rows() {
    let (mut h, _files, id) = page(&["One", "Two"]);
    set(&mut h, &id, "cur", json!(1));
    h.get_by_label("Data Set").focus();
    h.run_steps(2);
    h.event(egui::Event::Text("x".into()));
    h.run_steps(3);
    assert_eq!(names(&mut h, &id), ["One", "Twox"], "the typing renames the set, and no edit has ended");
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::I);
    h.run_steps(3);
    let listed = control(&mut h, "ui.inspect", json!({}));
    let import = listed["result"]["dialogs"].as_array().into_iter().flatten().filter_map(|d| d["id"].as_str()).find(|other| *other != id).map(str::to_owned);
    let import = import.expect("Alt+I opens the Import Data Set dialog");
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("sets.csv");
    std::fs::write(&csv, "Title,Badge,Photo\na,true,x.png\nb,false,y.png\n").unwrap();
    import_file(&mut h, &import, &csv);
    assert_eq!(names(&mut h, &id), ["Data Set 1", "Data Set 2"], "the page shows the imported sets");
    assert_eq!(inspect(&mut h, &id)["cur"], 1);
    h.get_by_label("Data Set").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Backspace);
    h.run_steps(2);
    h.event(egui::Event::Text("1".into()));
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(names(&mut h, &id), ["Data Set 1", "Data Set 2"], "the set gets back the name the import gave it");
    assert_eq!(inspect(&mut h, &id)["cur"], 0, "the set of the name is shown");
}

/// On the Define page, a variable typed through the name of the chosen one and on does not take the choice with
/// it: the Data Sets page still shows the variable that was chosen.
#[test]
fn typing_another_variable_through_the_chosen_name_leaves_the_choice() {
    let (mut h, _files, layer) = harness();
    let id = open(&mut h);
    set(&mut h, &id, "defs", json!([{"name": "P", "layer": layer, "type": "textReplacement"}, {"name": "Ph", "layer": layer, "type": "visibility"}]));
    set(&mut h, &id, "dataSets", json!([row("One")]));
    set(&mut h, &id, "variable", json!("Ph"));
    set(&mut h, &id, "page", json!("define"));
    h.get_all_by_label("Name").next().expect("the Define page has a Name field per variable").focus();
    h.run_steps(2);
    for letter in ["h", "o"] {
        h.event(egui::Event::Text(letter.into()));
        h.run_steps(3);
    }
    let fields = inspect(&mut h, &id);
    assert_eq!(fields["defs"][0]["name"], "Pho", "the first variable was typed through the name of the second");
    assert_eq!(fields["variable"], "Ph", "the second variable stays the chosen one");
}

/// The Define page's Name field of the variable at `at`, focused.
fn focus_name(h: &mut H, at: usize) {
    h.get_all_by_label("Name").nth(at).expect("the Define page has a Name field per variable").focus();
    h.run_steps(2);
}

/// Typing into the chosen variable's Name field while another variable has the name it passes through keeps the
/// choice on the chosen variable, and so does clearing the name and typing another.
#[test]
fn renaming_the_chosen_variable_through_another_name_keeps_it_chosen() {
    let (mut h, _files, layer) = harness();
    let id = open(&mut h);
    set(&mut h, &id, "defs", json!([{"name": "P", "layer": layer, "type": "textReplacement"}, {"name": "Ph", "layer": layer, "type": "visibility"}]));
    set(&mut h, &id, "dataSets", json!([row("One")]));
    set(&mut h, &id, "variable", json!("P"));
    set(&mut h, &id, "page", json!("define"));
    focus_name(&mut h, 0);
    for letter in ["h", "o"] {
        h.event(egui::Event::Text(letter.into()));
        h.run_steps(3);
    }
    let fields = inspect(&mut h, &id);
    assert_eq!(fields["defs"][0]["name"], "Pho");
    assert_eq!(fields["variable"], "Pho", "the chosen variable stays chosen after passing through the name of the other one");

    // Clear the name and type another one.
    for _ in 0..3 {
        h.key_press(egui::Key::Backspace);
        h.run_steps(3);
    }
    assert_eq!(inspect(&mut h, &id)["defs"][0]["name"], "", "the name is cleared");
    h.event(egui::Event::Text("Q".into()));
    h.run_steps(3);
    let fields = inspect(&mut h, &id);
    assert_eq!(fields["defs"][0]["name"], "Q");
    assert_eq!(fields["variable"], "Q", "the chosen variable stays chosen after its name was cleared");
    set(&mut h, &id, "page", json!("dataSets"));
    assert!(h.query_by_role_and_label(Role::MultilineTextInput, "Q").is_some(), "the Data Sets page shows the chosen variable's editor");
}
