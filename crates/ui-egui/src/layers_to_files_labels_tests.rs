//! #13971: the Layers to Files dialog is titled "Export Layers To Files", labels its fields
//! Destination, File Name Prefix, Visible Layers Only and File Type, confirms with Run (Cancel
//! stays) and shows the reference's help text at the bottom. Its command and params, and the
//! other export dialogs, are unchanged.
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const EXPORT: &str = "file.export.layersToFiles";
const HELP: &str = "Please specify the format and location for saving each layer as a file.";
type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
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

fn open(h: &mut H, id: &str) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    let wanted = reply["dialog"].as_str().unwrap();
    let dialog = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == wanted).unwrap();
    h.run_steps(4);
    dialog
}

#[test]
fn the_title_labels_and_help_text_are_the_references() {
    let mut h = harness();
    open(&mut h, EXPORT);
    assert!(h.query_all_by_label("Export Layers To Files").next().is_some(), "the title");
    h.get_by_label(HELP);
    h.get_by_label("File Type");
    h.get_by_role_and_label(Role::TextInput, "Destination");
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "File Name Prefix").value().as_deref(), Some("l2f-test"));
    h.get_by_role_and_label(Role::CheckBox, "Visible Layers Only");
    for old in ["Dir", "Prefix", "Visible only", "Format"] {
        assert!(h.query_by_label(old).is_none(), "{old} is still shown");
    }
}

#[test]
fn run_confirms_and_cancel_stays() {
    let mut h = harness();
    let dialog = open(&mut h, EXPORT);
    h.get_by_role_and_label(Role::Button, "Run");
    h.get_by_role_and_label(Role::Button, "Cancel");
    assert!(h.query_by_role_and_label(Role::Button, "OK").is_none());
    // Run is the default button: the unsaved document's empty Destination is refused, and the
    // dialog stays open (#13969).
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog).is_some());
    // A destination that doesn't exist is refused the same way, with the values kept; no folder is made.
    let parent = tempfile::tempdir().unwrap();
    let missing = parent.path().join("nosuchdir");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "dir", json!(missing)).unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "prefix", json!("trial")).unwrap();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.run_steps(4);
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog).expect("the dialog stays open").fields();
    assert_eq!(crate::filter_dialog::command_params(EXPORT, fields)["prefix"], "trial");
    assert!(!missing.exists());
}

#[test]
fn the_command_and_params_are_unchanged() {
    let mut h = harness();
    let dialog = open(&mut h, EXPORT);
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog).unwrap().fields();
    let params = crate::filter_dialog::command_params(EXPORT, fields);
    let mut keys: Vec<&String> = params.as_object().unwrap().keys().collect();
    keys.sort();
    assert!(["dir", "format", "prefix", "visibleOnly"].iter().all(|k| keys.iter().any(|key| key == k)), "{keys:?}");
    assert_eq!(params["dir"], Value::from(""), "an unsaved document starts without a destination");
}

#[test]
fn the_other_export_dialogs_are_unchanged() {
    let mut h = harness();
    for (id, title_is) in [("file.export.layerCompsToFiles", "Layer Comps to Files"), ("file.export.artboardsToFiles", "Artboards to Files")] {
        let dialog = open(&mut h, id);
        assert!(h.query_all_by_label(title_is).next().is_some(), "{id}: {title_is}");
        assert!(h.query_by_label(HELP).is_none(), "{id}");
        h.get_by_role_and_label(Role::Button, "OK");
        let ctx = h.ctx.clone();
        crate::dialogs::cancel(h.state_mut(), &ctx, dialog).unwrap();
        h.run_steps(3);
    }
}
