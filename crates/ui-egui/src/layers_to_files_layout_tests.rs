//! #15884: Export Layers To Files puts Run (default) and Cancel at the top right beside
//! Destination and File Name Prefix, groups File Type and its options in a framed "File Type"
//! group box, and keeps the help text at the bottom. Layer Comps to Files and Artboards to Files
//! keep their own layouts.

use craft::ui::dialog::{DialogId, HostedAlert, StackDialog};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::Rect;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const EXPORT: &str = "file.export.layersToFiles";
const TITLE: &str = "Export Layers To Files";
const HELP: &str = "Please specify the format and location for saving each layer as a file.";

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32, "name": "l2f-layout"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    app.run("layerComp.new", json!({"name": "Comp A"})).unwrap();
    app.sync_views();
    let h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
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

/// Union rect of painted text galleys whose text contains `needle`.
fn painted_text_rect(h: &H, needle: &str) -> Option<Rect> {
    fn walk(shape: &egui::Shape, needle: &str, out: &mut Option<Rect>) {
        match shape {
            egui::Shape::Text(t) if t.galley.text().contains(needle) => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                *out = Some(match *out {
                    Some(prev) => prev.union(r),
                    None => r,
                });
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, needle, out)),
            _ => {}
        }
    }
    let mut out = None;
    h.output().shapes.iter().for_each(|c| walk(&c.shape, needle, &mut out));
    out
}

fn file_type_group(h: &H) -> Option<Rect> {
    h.query_all_by_role(Role::Group).find(|n| n.accesskit_node().label().as_deref() == Some("File Type")).map(|n| n.rect())
}

#[test]
fn run_and_cancel_stand_at_the_top_right_beside_destination_and_prefix() {
    let mut h = harness();
    let dialog = open(&mut h, EXPORT);
    let modal = h.get_by_role_and_label(Role::Dialog, TITLE);
    let destination = modal.get_by_role_and_label(Role::TextInput, "Destination").rect();
    let prefix = modal.get_by_role_and_label(Role::TextInput, "File Name Prefix").rect();
    let run = modal.get_by_role_and_label(Role::Button, "Run").rect();
    let cancel = modal.get_by_role_and_label(Role::Button, "Cancel").rect();

    assert!(
        run.left() >= destination.right() && cancel.left() >= destination.right(),
        "Run {run:?} and Cancel {cancel:?} stand right of Destination {destination:?}"
    );
    assert!(run.left() >= prefix.right() && cancel.left() >= prefix.right(), "Run {run:?} and Cancel {cancel:?} stand right of Prefix {prefix:?}");
    assert!(run.bottom() <= cancel.top(), "Run {run:?} stands above Cancel {cancel:?}");
    assert!(run.top() <= prefix.bottom(), "Run {run:?} stands beside Destination/Prefix, not along the bottom");

    // Run stays the default button: Enter triggers it and hits the empty-destination alert.
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let alert = h.state().framework.dialogs.get::<HostedAlert>().and_then(|a| a.json_fields()).map(|f| f.to_string()).unwrap_or_default();
    assert!(alert.contains("Please specify destination."), "{alert}");
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog).is_some(), "dialog stays open after alert");
}

#[test]
fn layers_to_files_preview_updates_before_a_destination_is_chosen() {
    let mut h = harness();
    h.state_mut().run("layer.setProps", json!({"visible": false})).unwrap();
    let dialog = open(&mut h, EXPORT);
    assert!(painted_text_rect(&h, "Skipped Top").is_some());
    let ctx = h.ctx.clone();
    for (key, value) in [("visibleOnly", json!(false)), ("prefix", json!("New set")), ("format", json!("tiff"))] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, key, value).unwrap();
    }
    h.run_steps(3);
    assert!(painted_text_rect(&h, "Skipped Top").is_none());
    assert!(painted_text_rect(&h, "New set_0000_Top.tif").is_some());
}

#[test]
fn layers_to_files_preview_pages_and_recovers_from_an_overlong_prefix() {
    let mut h = harness();
    for name in ["Second", "Third"] {
        h.state_mut().run("layer.new.layer", json!({"name": name})).unwrap();
    }
    let dialog = open(&mut h, EXPORT);
    assert!(painted_text_rect(&h, "_Third.png").is_some());
    h.get_by_role_and_label(Role::Button, "Next").click();
    h.run_steps(3);
    assert!(painted_text_rect(&h, "_Background.png").is_some());
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "prefix", json!("x".repeat(250))).unwrap();
    h.run_steps(3);
    assert!(painted_text_rect(&h, "shorten the layer").is_some());
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "prefix", json!("Fixed")).unwrap();
    h.run_steps(3);
    assert!(painted_text_rect(&h, "Fixed_0000_Third.png").is_some());
}

#[test]
fn layers_to_files_repeated_open_keeps_the_preview_and_destination() {
    let mut h = harness();
    let dialog = open(&mut h, EXPORT);
    let ctx = h.ctx.clone();
    let dir = tempfile::tempdir().unwrap();
    for (key, value) in [("dir", json!(dir.path())), ("prefix", json!("Draft"))] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, key, value).unwrap();
    }

    assert_eq!(open(&mut h, EXPORT), dialog);
    assert!(painted_text_rect(&h, "Draft_0000_Top.png").is_some());
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
    assert!(dir.path().join("Draft_0000_Top.png").is_file());
}

#[test]
fn layers_to_files_requires_a_fresh_preview_after_a_layer_rename() {
    let mut h = harness();
    let dialog = open(&mut h, EXPORT);
    let ctx = h.ctx.clone();
    let dir = tempfile::tempdir().unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "dir", json!(dir.path())).unwrap();
    assert!(painted_text_rect(&h, "_Top.png").is_some());
    h.state_mut().run("layer.setProps", json!({"name": "Renamed"})).unwrap();
    let error = crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap_err();
    assert!(error.contains("Reopen Layers to Files"), "{error}");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

    crate::dialogs::cancel(h.state_mut(), &ctx, dialog).unwrap();
    let reopened = open(&mut h, EXPORT);
    assert!(painted_text_rect(&h, "_Renamed.png").is_some());
    h.state_mut().framework.dialogs.set_json_field(&ctx, reopened, "dir", json!(dir.path())).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, reopened).unwrap();
    assert!(dir.path().join("l2f-layout_0000_Renamed.png").is_file());
}

#[test]
fn layers_to_files_does_not_redirect_an_accepted_run_to_another_document() {
    let mut h = harness();
    let dialog = open(&mut h, EXPORT);
    let ctx = h.ctx.clone();
    let dir = tempfile::tempdir().unwrap();
    let app = h.state_mut();
    app.framework.dialogs.set_json_field(&ctx, dialog, "dir", json!(dir.path())).unwrap();
    // Accept the held Run, then switch documents before the host consumes the queued result.
    assert!(!app.framework.dialogs.confirm_by_id(&ctx, dialog));
    crate::dialogs::params::take(app, &ctx);
    assert!(app.framework.dialogs.confirm_by_id(&ctx, dialog));
    app.run("file.new", json!({"width": 32, "height": 32, "name": "Other"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Other layer"})).unwrap();
    crate::dialogs::params::take(app, &ctx);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn file_type_and_its_options_sit_in_a_framed_group_above_the_help_text() {
    let mut h = harness();
    let dialog = open(&mut h, EXPORT);
    let modal = h.get_by_role_and_label(Role::Dialog, TITLE);
    let destination = modal.get_by_role_and_label(Role::TextInput, "Destination").rect();
    let prefix = modal.get_by_role_and_label(Role::TextInput, "File Name Prefix").rect();
    let visible = modal.get_by_role_and_label(Role::CheckBox, "Visible Layers Only").rect();
    let frame = file_type_group(&h).expect("a File Type group box");

    assert!(destination.bottom() <= prefix.top() && prefix.bottom() <= visible.top(), "top fields in order");
    assert!(visible.bottom() <= frame.top(), "Visible Layers Only {visible:?} sits above File Type group {frame:?}");

    let format = modal.get_by_role_and_label(Role::ComboBox, "File Type").rect();
    let icc = modal.get_by_role_and_label(Role::CheckBox, "Include ICC Profile").rect();
    let trim = modal.get_by_role_and_label(Role::CheckBox, "Trim Layers").rect();
    for (name, at) in [("File Type", format), ("Include ICC Profile", icc), ("Trim Layers", trim)] {
        assert!(frame.contains_rect(at), "{name} {at:?} sits inside the File Type group {frame:?}");
    }
    let quality = modal
        .query_all_by_role(Role::CheckBox)
        .chain(modal.query_all_by_role(Role::SpinButton))
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.contains("Quality") || l.contains("Custom")))
        .expect("Quality control")
        .rect();
    assert!(frame.contains_rect(quality), "Quality {quality:?} sits inside the File Type group {frame:?}");

    let help = painted_text_rect(&h, HELP).expect("help text is painted");
    assert!(help.top() >= frame.bottom(), "help text {help:?} sits below and outside the File Type group {frame:?}");

    // Running with a real destination still exports through file.export.layersToFiles unchanged.
    let dir = tempfile::tempdir().unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "dir", json!(dir.path())).unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "format", json!("jpg")).unwrap();
    h.run_steps(2);
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
    crate::dialogs::params::take(h.state_mut(), &ctx);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog).is_none());
    let exported = std::fs::read_dir(dir.path()).unwrap().count();
    assert!(exported >= 2, "expected exported layer files, got {exported}");
}

#[test]
fn layer_comps_and_artboards_to_files_keep_their_layout() {
    let mut h = harness();
    for (command, confirm_label) in [("file.export.layerCompsToFiles", "Run"), ("file.export.artboardsToFiles", "OK")] {
        let dialog = open(&mut h, command);
        assert!(file_type_group(&h).is_none(), "{command} must not gain a File Type group box");
        let confirm = h.get_by_role_and_label(Role::Button, confirm_label).rect();
        let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
        let destination = h.get_by_role_and_label(Role::TextInput, "Destination").rect();
        assert!(
            (confirm.center().y - cancel.center().y).abs() < confirm.height(),
            "{command}: {confirm_label} {confirm:?} and Cancel {cancel:?} stay in a bottom row"
        );
        assert!(confirm.top() > destination.bottom(), "{command}: buttons stay below the fields");
        let ctx = h.ctx.clone();
        crate::dialogs::cancel(h.state_mut(), &ctx, dialog).unwrap();
        h.run_steps(4);
    }
}
