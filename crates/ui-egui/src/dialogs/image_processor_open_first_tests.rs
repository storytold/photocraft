//! #13907: actual Image Processor -> RAW workspace -> isolated completion/cancel route.
use super::*;
use crate::dialogs::camera_raw_ui;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use egui::accesskit::{Role, Toggled};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_raw::testgen::{DngSpec, mosaic, scene};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn raw(path: &Path) {
    let (w, h) = (24, 16);
    fs::write(path, DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535)).build()).unwrap();
}
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"name":"keep this","width":12,"height":8,"background":"#608040"})).unwrap();
    app.run("prefs.set", json!({"values":{"rawDefaults.openInCameraRaw":false,"rawDefaults.writeXmpSidecars":false}})).unwrap();
    app
}
fn params(input: &[PathBuf], output: &Path) -> Value {
    json!({"input":input,"output":output,"format":"png","openFirstImage":true})
}
fn ui(app: &mut PhotocraftApp, request: Value) -> Value {
    let ctx = app.ctx().clone();
    let immediate = camera_raw_ui::menu(app, &ctx, "filter.cameraRaw", &json!({"ui":request})).unwrap().unwrap();
    if app.raw.is_none() {
        return immediate;
    }
    for _ in 0..100 {
        crate::canvas::testing::frame(app);
        if let Some(reply) = app.raw_reply.take() {
            return reply.unwrap();
        }
        craft::ui::runtime::pending::finish_jobs(app.ctx(), std::time::Duration::from_secs(30));
    }
    panic!("RAW finish request did not complete")
}

fn pixels(path: &str) -> Vec<[f32; 4]> {
    let doc = photocraft_io::import(path, &fs::read(path).unwrap()).unwrap().document;
    photocraft_compose::render(&doc, photocraft_geom::Rect::new(0, 0, doc.size.width as i32, doc.size.height as i32)).px.clone()
}

#[test]
fn checkbox_defaults_off_and_only_folder_source_enables_it() {
    let mut app = app();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    let id = app.framework.dialogs.stack().top().unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 1000.0))
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    for (source, enabled) in [("current", false), ("open", false), ("folder", true)] {
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "source", json!(source)).unwrap();
        h.run_steps(3);
        let checkbox = h.get_by_role_and_label(Role::CheckBox, "Open First Image to Apply Settings");
        let node = checkbox.accesskit_node();
        assert_eq!(!node.is_disabled(), enabled, "{source}");
        assert_eq!(node.toggled(), Some(Toggled::False));
        assert_eq!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().bool("openFirstImage"), Some(false));
    }
}

#[test]
fn raw_open_uses_chosen_settings_for_both_files_and_removes_only_its_preview() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    let b = root.path().join("b.dng");
    raw(&a);
    raw(&b);
    let mut app = app();
    let original = app.session.active().unwrap().doc.clone();
    let history = app.session.active().unwrap().history.past_len();
    let defaults = serde_json::to_value(&app.session.prefs().raw_defaults).unwrap();
    let reply = app.run(COMMAND, params(&[a.clone(), b.clone()], &root.path().join("chosen"))).unwrap();
    assert_eq!(reply["pending"], true);
    assert!(app.raw.is_some(), "the explicit option opens RAW even with its normal-open preference off");
    assert_eq!(app.session.documents().len(), 2);
    let finished = ui(&mut app, json!({"set":{"exposure":1.25},"waitPreview":true,"commit":true}));
    assert_eq!(finished["errors"], json!([]), "{finished}");
    let files = finished["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(pixels(files[0].as_str().unwrap()), pixels(files[1].as_str().unwrap()));
    assert!(app.raw.is_none());
    assert!(app.raw_shelf.is_empty());
    assert_eq!(app.session.documents().len(), 1);
    assert_eq!(app.session.active().unwrap().doc.as_ref(), original.as_ref());
    assert_eq!(app.session.active().unwrap().history.past_len(), history);
    assert_eq!(serde_json::to_value(&app.session.prefs().raw_defaults).unwrap(), defaults);
    let later = app.run(COMMAND, params(&[a, b], &root.path().join("later"))).unwrap();
    assert_eq!(later["pending"], true);
    assert_eq!(camera_raw_ui::describe(&app)["params"]["exposure"], 0.0, "the previous run's settings did not leak");
    let later = ui(&mut app, json!({"commit":true}));
    assert_ne!(
        pixels(files[0].as_str().unwrap()),
        pixels(later["files"][0].as_str().unwrap()),
        "the actual chosen exposure changes pixels at identical workflow settings"
    );
}

#[test]
fn cancel_removes_preview_writes_nothing_and_a_later_run_has_no_continuation() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    raw(&a);
    let out = root.path().join("cancelled");
    let mut app = app();
    let original = app.session.active().unwrap().doc.id;
    app.run(COMMAND, params(std::slice::from_ref(&a), &out)).unwrap();
    let reply = ui(&mut app, json!({"cancel":true}));
    assert_eq!(reply["cancelled"], true);
    assert!(!out.exists());
    assert!(app.raw.is_none());
    assert!(app.raw_shelf.is_empty());
    assert_eq!(app.session.documents().len(), 1);
    assert_eq!(app.session.active().unwrap().doc.id, original);
    let mut later = params(&[a], &root.path().join("later"));
    later["openFirstImage"] = json!(false);
    assert_eq!(app.run(COMMAND, later).unwrap()["files"].as_array().unwrap().len(), 1);
    assert!(app.raw.is_none());
}

#[test]
fn changed_folder_first_input_fails_before_outputs_without_leaking_preview() {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("input");
    fs::create_dir(&input).unwrap();
    raw(&input.join("b.dng"));
    let out = root.path().join("out");
    let mut app = app();
    app.run(COMMAND, json!({"input":input,"output":out,"format":"png","openFirstImage":true})).unwrap();
    raw(&input.join("a.dng"));
    let reply = ui(&mut app, json!({"commit":true}));
    assert_eq!(reply["failed"], true, "{reply}");
    assert!(reply["error"].as_str().unwrap().contains("first"));
    assert!(!out.exists());
    assert!(app.raw.is_none());
    assert!(app.raw_shelf.is_empty());
    assert_eq!(app.session.documents().len(), 1);
    assert!(app.ui.status_error);
}

#[test]
fn ordinary_raw_filter_cancel_keeps_the_existing_document() {
    let mut app = app();
    let id = app.session.active().unwrap().doc.id;
    let ctx = app.ctx().clone();
    camera_raw_ui::menu(&mut app, &ctx, "filter.cameraRaw", &json!({})).unwrap().unwrap();
    assert_eq!(ui(&mut app, json!({"cancel":true}))["cancelled"], true);
    assert_eq!(app.session.documents().len(), 1);
    assert_eq!(app.session.active().unwrap().doc.id, id);
}

#[test]
fn xml_open_mapping_roundtrips_on_off_and_preserves_absent_false() {
    for value in [false, true] {
        let mut fields = DialogFields::new();
        fields.set("openFirstImage", value);
        let encoded = settings::encode(&fields).unwrap();
        let decoded = settings::decode(&encoded).unwrap();
        assert_eq!(decoded.bool("openFirstImage"), Some(value));
    }
    let encoded = settings::encode(&DialogFields::new()).unwrap();
    assert_eq!(settings::decode(&encoded).unwrap().bool("openFirstImage"), Some(false));
    assert_eq!(settings::decode(b"<ImageProcessor><version>1</version></ImageProcessor>").unwrap().bool("openFirstImage"), None);
}

#[test]
fn open_document_sources_never_start_a_raw_prompt_even_with_the_option_on() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app();
    let id = app.session.active().unwrap().doc.id;
    let history = app.session.active().unwrap().history.past_len();
    for source in ["current", "open"] {
        let reply = app.run(COMMAND, json!({"source":source,"output":root.path().join(source),"format":"png","openFirstImage":true})).unwrap();
        assert_eq!(reply["files"].as_array().unwrap().len(), 1);
        assert!(app.raw.is_none());
        assert!(app.raw_shelf.is_empty());
        assert_eq!(app.session.documents().len(), 1);
        assert_eq!(app.session.active().unwrap().doc.id, id);
        assert_eq!(app.session.active().unwrap().history.past_len(), history);
    }
}

#[test]
fn gated_first_preview_does_not_read_implicit_sidecars_and_keeps_source_identity() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    raw(&a);
    let mut from_sidecar = photocraft_algo::camera_raw::CameraRaw::default();
    from_sidecar.exposure = 2.0;
    let sidecar = photocraft_io::camera_raw_xmp::save(&from_sidecar);
    fs::write(a.with_extension("xmp"), &sidecar).unwrap();
    for gated in [false, true] {
        let mut app = app();
        app.automation_input = gated;
        let before = serde_json::to_value(&app.session.prefs().raw_defaults).unwrap();
        app.run(COMMAND, params(std::slice::from_ref(&a), &root.path().join(if gated { "gated" } else { "interactive" }))).unwrap();
        let shown = camera_raw_ui::describe(&app);
        assert_eq!(app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().path.as_deref(), a.to_str(), "source path stays available to the existing workspace");
        assert_eq!(shown["params"]["exposure"], if gated { 0.0 } else { 2.0 }, "gated={gated}");
        assert_eq!(serde_json::to_value(&app.session.prefs().raw_defaults).unwrap(), before);
        assert_eq!(ui(&mut app, json!({"cancel":true}))["cancelled"], true);
        assert_eq!(app.session.documents().len(), 1);
    }
    assert_eq!(fs::read_to_string(a.with_extension("xmp")).unwrap(), sidecar);
}

#[test]
fn another_run_cannot_export_the_temporary_first_preview_before_confirmation() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    raw(&a);
    let mut app = app();
    app.run(COMMAND, params(&[a], &root.path().join("first"))).unwrap();
    let owned = app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().document;
    let other = root.path().join("other");
    let reply = app.run(COMMAND, json!({"source":"open","output":other,"format":"png"}));
    assert!(reply.is_err(), "a second run reached export, including the temporary preview: {reply:?}");
    assert!(!other.exists());
    assert_eq!(app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().document, owned);
    assert_eq!(ui(&mut app, json!({"cancel":true}))["cancelled"], true);
    assert_eq!(app.session.documents().len(), 1);
    let fresh = app.run(COMMAND, json!({"source":"open","output":root.path().join("fresh"),"format":"png"})).unwrap();
    assert_eq!(fresh["files"].as_array().unwrap().len(), 1, "the guard does not leak after cancel");
}
