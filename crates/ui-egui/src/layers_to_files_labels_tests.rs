//! #13971: the Layers to Files dialog is titled "Export Layers To Files", labels its fields
//! Destination, File Name Prefix, Visible Layers Only and File Type, confirms with Run (Cancel
//! stays) and shows the reference's help text at the bottom. The other export dialogs keep theirs.
use craft::ui::dialog::{DialogId, HostedAlert, StackDialog};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

const EXPORT: &str = "file.export.layersToFiles";
const TITLE: &str = "Export Layers To Files";
const HELP: &str = "Please specify the format and location for saving each layer as a file.";
type H = Harness<'static, Box<PhotocraftApp>>;

/// The dialogs of an app with an unsaved two-layer document `l2f-test` holding one comp.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16, "name": "l2f-test"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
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

/// Every label and value in the accessibility tree.
fn texts(h: &H) -> Vec<String> {
    h.get_all_by(|n| n.label().is_some() || n.value().is_some()).flat_map(|n| [n.accesskit_node().label(), n.accesskit_node().value()]).flatten().collect()
}

#[test]
fn the_title_labels_and_help_text_are_the_references() {
    let mut h = harness();
    open(&mut h, EXPORT);
    let texts = texts(&h);
    assert!(texts.iter().any(|t| t.contains(HELP)), "the help line is missing from {texts:?}");
    let modal = h.get_by_role_and_label(Role::Dialog, TITLE);
    modal.get_by_role_and_label(Role::TextInput, "Destination");
    assert_eq!(modal.get_by_role_and_label(Role::TextInput, "File Name Prefix").accesskit_node().value().as_deref(), Some("l2f-test"));
    modal.get_by_role_and_label(Role::CheckBox, "Visible Layers Only");
}

#[test]
fn run_confirms_and_cancel_stays() {
    let mut h = harness();
    let dialog = open(&mut h, EXPORT);
    h.get_by_role_and_label(Role::Button, "Run");
    h.get_by_role_and_label(Role::Button, "Cancel");
    assert!(h.query_by_role_and_label(Role::Button, "OK").is_none());
    // Run is the default button: Enter runs it, and the unsaved document's empty Destination asks for one (#13969).
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let alert = h.state().framework.dialogs.get::<HostedAlert>().and_then(|a| a.json_fields()).map(|f| f.to_string()).unwrap_or_default();
    assert!(alert.contains("Please specify destination."), "{alert}");
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog).is_some(), "the dialog is still open");
}

#[test]
fn the_other_export_dialogs_keep_their_titles() {
    let mut h = harness();
    for (command, title) in [("file.export.layerCompsToFiles", "Layer Comps to Files"), ("file.export.artboardsToFiles", "Artboards to Files")] {
        let dialog = open(&mut h, command);
        h.get_by_role_and_label(Role::Dialog, title);
        assert!(!texts(&h).iter().any(|t| t.contains(HELP)), "{command}");
        let ctx = h.ctx.clone();
        crate::dialogs::cancel(h.state_mut(), &ctx, dialog).unwrap();
        h.run_steps(4);
    }
}
