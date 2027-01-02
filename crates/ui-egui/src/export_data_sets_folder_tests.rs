//! #13764: a synthetic two-pixel document must not export into an implicit folder.

use std::path::PathBuf;
use std::sync::Arc;

use craft::host::{PickKind, Picked, ScriptedFiles};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use craft::ui::runtime::env::RootEnv;
use craft::ui::runtime::frame::{FrameInput, set_input};
use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

const COMMAND: &str = "file.export.dataSetsAsFiles";
const TITLE: &str = "Export Data Sets as Files";
type H = Harness<'static, Box<PhotocraftApp>>;

fn opened(saved: Option<PathBuf>) -> (H, DialogId, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    app.background_jobs = false;
    app.run("file.new", json!({"width": 2, "height": 1})).unwrap();
    let layer = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    app.run("image.variables.define", json!({"defs": [{"name": "show", "layer": layer, "type": "visibility"}]})).unwrap();
    app.run("image.variables.dataSets", json!({"dataSets": [{"name": "Example", "values": []}]})).unwrap();
    app.session.active_mut().unwrap().path = saved.as_ref().map(|path| path.to_string_lossy().into_owned());
    app.sync_views();
    let host = Arc::clone(app.framework.host());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1400.0, 900.0)).with_max_steps(64).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::dialogs::run(app, ui);
            app.poll_file_dialog();
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    // The folder row asks the host of the frame for its picker.
    set_input(&h.ctx, FrameInput::new(RootEnv::default()).host(host));
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    let id = h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.key.as_deref() == Some(COMMAND)).unwrap().id;
    h.run_steps(4);
    (h, id, files)
}

fn destination(h: &H, id: DialogId) -> String {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text("dir").unwrap_or_default().to_owned()
}

/// The document has a file, whose folder is what an implicit destination would be, and is the one that Layers to
/// Files does open on.
#[test]
fn first_open_has_no_destination_and_enter_cannot_export_a_saved_document() {
    let saved = tempfile::tempdir().unwrap();
    let (mut h, id, _) = opened(Some(saved.path().join("source.pcraft")));
    assert!(destination(&h, id).is_empty());
    let modal = h.get_by_role_and_label(Role::Dialog, TITLE);
    assert!(modal.get_by_role_and_label(Role::Button, "OK").accesskit_node().is_disabled());
    modal.get_by_role_and_label(Role::Button, "Select Folder…");
    modal.get_by_role_and_label(Role::TextInput, "Destination").click();
    let journal = h.state().session.journal.len();
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some());
    assert_eq!(h.state().session.journal.len(), journal, "Enter must not dispatch an export");
    assert!(std::fs::read_dir(saved.path()).unwrap().next().is_none());
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none());

    assert!(h.state_mut().session.execute(COMMAND, json!({})).is_err(), "the command itself needs a folder too");
    let ctx = h.ctx.clone();
    h.state_mut().run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "file.export.layersToFiles", json!({})).unwrap();
    h.run_steps(4);
    let modal = h.get_by_role(Role::Dialog);
    assert_eq!(modal.get_by_role_and_label(Role::TextInput, "Destination").accesskit_node().value().as_deref(), Some(saved.path().to_string_lossy().as_ref()));
    // Layers to Files confirms with Run (#13971).
    assert!(!modal.get_by_role_and_label(Role::Button, "Run").accesskit_node().is_disabled());
}

#[test]
fn select_folder_uses_the_platform_picker_shows_the_full_path_and_keeps_it_on_cancel() {
    let chosen = tempfile::tempdir().unwrap();
    let full_path = chosen.path().to_string_lossy().into_owned();
    let (mut h, id, files) = opened(None);
    assert!(destination(&h, id).is_empty(), "an unsaved document has no destination either");
    for answer in [Picked::Cancelled, Picked::Paths(vec![chosen.path().to_path_buf()]), Picked::Cancelled] {
        h.get_by_role_and_label(Role::Dialog, TITLE).get_by_role_and_label(Role::Button, "Select Folder…").click();
        h.run_steps(3);
        assert_eq!(files.requests().last().unwrap().kind, PickKind::Folder);
        files.answer(answer).unwrap();
        h.run_steps(4);
        let path = destination(&h, id);
        let modal = h.get_by_role_and_label(Role::Dialog, TITLE);
        assert_eq!(modal.get_by_role_and_label(Role::Button, "OK").accesskit_node().is_disabled(), path.is_empty());
        assert_eq!(modal.get_by_role_and_label(Role::TextInput, "Destination").accesskit_node().value().as_deref(), Some(path.as_str()));
    }
    assert_eq!(destination(&h, id), full_path);
    h.get_by_role_and_label(Role::Dialog, TITLE).get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none());
    assert!(std::fs::read_dir(chosen.path()).unwrap().next().is_some(), "the chosen folder receives the export");
}
