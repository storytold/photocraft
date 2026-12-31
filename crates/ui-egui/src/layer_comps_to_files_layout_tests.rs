//! #13951: the Layer Comps to Files dialog says Selected Layer Comps Only, has the reference's help line and Run / Cancel with Run the default; Destination starts empty for an unsaved
//! document. Artboards to Files keeps its own labels.
use craft::ui::dialog::{DialogId, HostedAlert, StackDialog};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const EXPORT: &str = "file.export.layerCompsToFiles";
const HELP: &str = "Please specify the format and location for saving each layer comp as a file.";
type H = Harness<'static, Box<PhotocraftApp>>;

/// The dialogs of an app with an unsaved document `lcomps-test` holding one comp.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16, "name": "lcomps-test"})).unwrap();
    app.run("layerComp.new", json!({"name": "Comp A"})).unwrap();
    app.sync_views();
    let h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn open(h: &mut H, command: &str) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    let wanted = reply["dialog"].as_str().unwrap();
    let id = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == wanted).unwrap();
    h.run_steps(4);
    id
}

fn field(h: &H, id: DialogId, key: &str) -> Value {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    serde_json::to_value(dialog.fields()).unwrap().get(key).cloned().unwrap_or(Value::Null)
}

/// Every label and value in the accessibility tree.
fn texts(h: &H) -> Vec<String> {
    h.get_all_by(|n| n.label().is_some() || n.value().is_some()).flat_map(|n| [n.accesskit_node().label(), n.accesskit_node().value()]).flatten().collect()
}

#[test]
fn the_dialog_has_the_reference_labels_and_help_line() {
    let mut h = harness();
    open(&mut h, EXPORT);
    let texts = texts(&h);
    assert!(texts.iter().any(|t| t.contains(HELP)), "the help line is missing from {texts:?}");
    h.get_by_role_and_label(Role::CheckBox, "Selected Layer Comps Only");
    // The form draws the caption colon itself; the accessible names are the plain labels.
    h.get_by_role_and_label(Role::TextInput, "Destination");
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "File Name Prefix").accesskit_node().value().as_deref(), Some("lcomps-test"));
}

#[test]
fn run_and_cancel_with_run_the_default() {
    let mut h = harness();
    let dialog = open(&mut h, EXPORT);
    h.get_by_role_and_label(Role::Button, "Run");
    h.get_by_role_and_label(Role::Button, "Cancel");
    assert!(h.query_by_role_and_label(Role::Button, "OK").is_none());
    // Enter is Run: with the empty destination the run asks for one (#13953) and the dialog stays.
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let alert = h.state().framework.dialogs.get::<HostedAlert>().and_then(|a| a.json_fields()).map(|f| f.to_string()).unwrap_or_default();
    assert!(alert.contains("Please specify destination."), "{alert}");
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog).is_some(), "the dialog is still open");
}

#[test]
fn destination_starts_empty_for_an_unsaved_document_only() {
    let mut h = harness();
    let dialog = open(&mut h, EXPORT);
    assert_eq!(field(&h, dialog, "dir"), json!(""));
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(4);
    // A saved document keeps today's folder: its own.
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("lcomps-test.psd").to_string_lossy().into_owned();
    h.state_mut().session.active_mut().unwrap().path = Some(path);
    let dialog = open(&mut h, EXPORT);
    assert_eq!(field(&h, dialog, "dir"), json!(folder.path().to_string_lossy()));
}

#[test]
fn artboards_to_files_keeps_its_labels() {
    let mut h = harness();
    open(&mut h, "file.export.artboardsToFiles");
    let texts = texts(&h);
    assert!(!texts.iter().any(|t| t.contains(HELP)), "{texts:?}");
    h.get_by_role_and_label(Role::TextInput, "Destination");
    h.get_by_role_and_label(Role::Button, "OK");
}
