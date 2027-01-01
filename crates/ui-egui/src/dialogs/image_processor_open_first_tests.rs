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

type Fallible<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn raw(path: &Path) -> std::io::Result<()> {
    let (w, h) = (24, 16);
    fs::write(path, DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535)).build())
}
fn app() -> Fallible<Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"name":"keep this","width":12,"height":8,"background":"#608040"}))?;
    // Sidecars stay at their default: turning their writing off also stops them being read.
    app.run("prefs.set", json!({"values":{"rawDefaults.openInCameraRaw":false}}))?;
    Ok(app)
}
fn params(input: &[PathBuf], output: &Path) -> Value {
    json!({"input":input,"output":output,"format":"png","openFirstImage":true})
}
fn ui(app: &mut PhotocraftApp, request: Value) -> Fallible<Value> {
    let ctx = app.ctx().clone();
    let immediate = camera_raw_ui::menu(app, &ctx, "filter.cameraRaw", &json!({"ui":request})).ok_or("RAW control request was not handled")??;
    if app.raw.is_none() {
        return Ok(immediate);
    }
    for _ in 0..100 {
        crate::canvas::testing::frame(app);
        if let Some(reply) = app.raw_reply.take() {
            return Ok(reply?);
        }
        craft::ui::runtime::pending::finish_jobs(app.ctx(), std::time::Duration::from_secs(30));
    }
    Err("RAW finish request did not complete".into())
}

fn pixels(path: &str) -> Fallible<Vec<[f32; 4]>> {
    let doc = photocraft_io::import(path, &fs::read(path)?)?.document;
    Ok(photocraft_compose::render(&doc, photocraft_geom::Rect::new(0, 0, doc.size.width as i32, doc.size.height as i32)).px.clone())
}

#[test]
fn checkbox_defaults_off_and_only_folder_source_enables_it() {
    let mut app = app().unwrap();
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
    raw(&a).unwrap();
    raw(&b).unwrap();
    let mut app = app().unwrap();
    let original = app.session.active().unwrap().doc.clone();
    let history = app.session.active().unwrap().history.past_len();
    let defaults = serde_json::to_value(&app.session.prefs().raw_defaults).unwrap();
    let reply = app.run(COMMAND, params(&[a.clone(), b.clone()], &root.path().join("chosen"))).unwrap();
    assert_eq!(reply["pending"], true);
    assert!(app.raw.is_some(), "the explicit option opens RAW even with its normal-open preference off");
    assert_eq!(app.session.documents().len(), 2);
    let finished = ui(&mut app, json!({"set":{"exposure":1.25},"waitPreview":true,"commit":true})).unwrap();
    assert_eq!(finished["errors"], json!([]), "{finished}");
    let files = finished["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(pixels(files[0].as_str().unwrap()).unwrap(), pixels(files[1].as_str().unwrap()).unwrap());
    assert!(app.raw.is_none());
    assert!(app.raw_shelf.is_empty());
    assert_eq!(app.session.documents().len(), 1);
    assert_eq!(app.session.active().unwrap().doc.as_ref(), original.as_ref());
    assert_eq!(app.session.active().unwrap().history.past_len(), history);
    assert_eq!(serde_json::to_value(&app.session.prefs().raw_defaults).unwrap(), defaults);
    let later = app.run(COMMAND, params(&[a, b], &root.path().join("later"))).unwrap();
    assert_eq!(later["pending"], true);
    assert_eq!(camera_raw_ui::describe(&app)["params"]["exposure"], 0.0, "the previous run's settings did not leak");
    let later = ui(&mut app, json!({"commit":true})).unwrap();
    assert_ne!(
        pixels(files[0].as_str().unwrap()).unwrap(),
        pixels(later["files"][0].as_str().unwrap()).unwrap(),
        "the actual chosen exposure changes pixels at identical workflow settings"
    );
}

#[test]
fn cancel_removes_preview_writes_nothing_and_a_later_run_has_no_continuation() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    raw(&a).unwrap();
    let out = root.path().join("cancelled");
    let mut app = app().unwrap();
    let original = app.session.active().unwrap().doc.id;
    app.run(COMMAND, params(std::slice::from_ref(&a), &out)).unwrap();
    let reply = ui(&mut app, json!({"cancel":true})).unwrap();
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
    raw(&input.join("b.dng")).unwrap();
    let out = root.path().join("out");
    let mut app = app().unwrap();
    app.run(COMMAND, json!({"input":input,"output":out,"format":"png","openFirstImage":true})).unwrap();
    raw(&input.join("a.dng")).unwrap();
    let reply = ui(&mut app, json!({"commit":true})).unwrap();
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
    let mut app = app().unwrap();
    let id = app.session.active().unwrap().doc.id;
    let ctx = app.ctx().clone();
    camera_raw_ui::menu(&mut app, &ctx, "filter.cameraRaw", &json!({})).unwrap().unwrap();
    assert_eq!(ui(&mut app, json!({"cancel":true})).unwrap()["cancelled"], true);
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
    let mut app = app().unwrap();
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
fn human_confirmation_keeps_the_automation_gate_for_action_steps() {
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut app = app().unwrap();
    app.session.actions_mut().list.push(Action::new("Add layer", vec![ActionStep::new("layer.new.layer", json!({}))])).unwrap();
    app.services.automation_authorize = Some(|id, _| {
        if id == "layer.new.layer" {
            return Err(photocraft_engine::EngineError::Other("denied processor step".into()));
        }
        Ok(())
    });
    let mut request = params(&[first], &root.path().join("out"));
    request["action"] = json!("Add layer");
    app.automation_input = true;
    assert_eq!(app.run(COMMAND, request).unwrap()["pending"], true);
    app.automation_input = false;
    assert!(app.session.authorize.is_none());
    let result = ui(&mut app, json!({"commit":true})).unwrap();
    assert_eq!(result["files"], json!([]), "{result}");
    assert!(result["errors"][0]["error"].as_str().unwrap().contains("denied processor step"), "{result}");
    assert!(app.session.authorize.is_none());
}

#[test]
fn done_applies_the_chosen_settings_to_the_run_without_writing_a_sidecar() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut app = app().unwrap();
    app.run(COMMAND, params(std::slice::from_ref(&first), &root.path().join("out"))).unwrap();
    let result = ui(&mut app, json!({"set":{"exposure":1.25},"waitPreview":true,"done":true})).unwrap();
    assert_eq!(result["errors"], json!([]), "{result}");
    assert_eq!(result["files"].as_array().unwrap().len(), 1);
    assert!(!app.ui.status_error);
    assert!(!first.with_extension("xmp").exists());
    assert!(app.raw.is_none());
    app.run(COMMAND, params(&[first], &root.path().join("default"))).unwrap();
    let unchanged = ui(&mut app, json!({"commit":true})).unwrap();
    assert_ne!(pixels(result["files"][0].as_str().unwrap()).unwrap(), pixels(unchanged["files"][0].as_str().unwrap()).unwrap());
}

#[test]
fn gated_first_preview_resolves_embedded_settings_on_the_default_develop() {
    use photocraft_raw::testgen::Val;

    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("lens.dng");
    let (w, h) = (24, 16);
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535));
    let mut stored = photocraft_algo::camera_raw::CameraRaw::default();
    stored.exposure = 1.0;
    let crop = photocraft_io::camera_raw_xmp::Crop { top: 0.25, left: 0.25, bottom: 0.75, right: 0.75 };
    spec.ifd0_extra.push((700, Val::Byte(photocraft_io::camera_raw_xmp::save_with_crop(&stored, Some(crop)).into_bytes())));
    fs::write(&path, spec.build()).unwrap();
    stored.exposure = -1.0;
    fs::write(path.with_extension("xmp"), photocraft_io::camera_raw_xmp::save(&stored)).unwrap();

    let mut app = app().unwrap();
    app.automation_input = true;
    let response = app.run(COMMAND, params(&[path], &root.path().join("out"))).unwrap();
    assert_eq!(response["pending"], true);
    let size = app.session.active().unwrap().doc.size;
    assert_eq!((size.width, size.height), (w as u32, h as u32), "the preview keeps the whole sensor develop");
    let state = camera_raw_ui::describe(&app);
    assert_eq!(state["params"]["exposure"], 1.0, "the dialog loads the admitted DNG's settings");
    assert_eq!(app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().crop, Some(crop));
}

#[test]
fn gated_first_preview_does_not_read_implicit_sidecars_and_keeps_source_identity() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    raw(&a).unwrap();
    let mut from_sidecar = photocraft_algo::camera_raw::CameraRaw::default();
    from_sidecar.exposure = 2.0;
    let sidecar = photocraft_io::camera_raw_xmp::save(&from_sidecar);
    fs::write(a.with_extension("xmp"), &sidecar).unwrap();
    for gated in [false, true] {
        let mut app = app().unwrap();
        app.automation_input = gated;
        let before = serde_json::to_value(&app.session.prefs().raw_defaults).unwrap();
        app.run(COMMAND, params(std::slice::from_ref(&a), &root.path().join(if gated { "gated" } else { "interactive" }))).unwrap();
        let shown = camera_raw_ui::describe(&app);
        assert_eq!(app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().path.as_deref(), a.to_str(), "source path stays available to the existing workspace");
        assert_eq!(shown["params"]["exposure"], if gated { 0.0 } else { 2.0 }, "gated={gated}");
        assert_eq!(serde_json::to_value(&app.session.prefs().raw_defaults).unwrap(), before);
        assert_eq!(ui(&mut app, json!({"cancel":true})).unwrap()["cancelled"], true);
        assert_eq!(app.session.documents().len(), 1);
    }
    assert_eq!(fs::read_to_string(a.with_extension("xmp")).unwrap(), sidecar);
}

#[test]
fn another_run_cannot_export_the_temporary_first_preview_before_confirmation() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    raw(&a).unwrap();
    let mut app = app().unwrap();
    app.run(COMMAND, params(&[a], &root.path().join("first"))).unwrap();
    let owned = app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().document;
    let other = root.path().join("other");
    let reply = app.run(COMMAND, json!({"source":"open","output":other,"format":"png"}));
    assert!(reply.is_err(), "a second run reached export, including the temporary preview: {reply:?}");
    assert!(!other.exists());
    assert_eq!(app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().document, owned);
    assert_eq!(ui(&mut app, json!({"cancel":true})).unwrap()["cancelled"], true);
    assert_eq!(app.session.documents().len(), 1);
    let fresh = app.run(COMMAND, json!({"source":"open","output":root.path().join("fresh"),"format":"png"})).unwrap();
    assert_eq!(fresh["files"].as_array().unwrap().len(), 1, "the guard does not leak after cancel");
}

#[test]
fn first_raw_supported_crop_is_captured_before_preview_cleanup() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    let b = root.path().join("b.dng");
    raw(&a).unwrap();
    raw(&b).unwrap();
    let crop = photocraft_io::camera_raw_xmp::Crop { top: 0.25, left: 0.25, bottom: 0.75, right: 0.75 };
    let first_xmp = photocraft_io::camera_raw_xmp::save_with_crop(&Default::default(), Some(crop));
    let second_xmp = photocraft_io::camera_raw_xmp::save_with_crop(
        &Default::default(),
        Some(photocraft_io::camera_raw_xmp::Crop { top: 0.0, left: 0.0, bottom: 1.0, right: 0.25 }),
    );
    fs::write(a.with_extension("xmp"), &first_xmp).unwrap();
    fs::write(b.with_extension("xmp"), &second_xmp).unwrap();
    let mut app = app().unwrap();
    app.run(COMMAND, params(&[a.clone(), b.clone()], &root.path().join("cropped"))).unwrap();
    assert_eq!(app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().crop, Some(crop));
    let result = ui(&mut app, json!({"commit":true})).unwrap();
    assert_eq!(result["errors"], json!([]), "{result}");
    assert_eq!(result["files"].as_array().unwrap().len(), 2);
    for path in result["files"].as_array().unwrap() {
        let path = path.as_str().unwrap();
        let doc = photocraft_io::import(path, &fs::read(path).unwrap()).unwrap().document;
        assert_eq!((doc.size.width, doc.size.height), (12, 8));
    }
    assert_eq!(pixels(result["files"][0].as_str().unwrap()).unwrap(), pixels(result["files"][1].as_str().unwrap()).unwrap());
    assert!(app.raw.is_none());
    assert_eq!(app.session.documents().len(), 1);
    assert_eq!(fs::read_to_string(a.with_extension("xmp")).unwrap(), first_xmp);
    assert_eq!(fs::read_to_string(b.with_extension("xmp")).unwrap(), second_xmp);
}

fn processor_action(app: &mut PhotocraftApp, name: &str, request: Value) -> Fallible<()> {
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    app.session
        .actions_mut()
        .list
        .push(Action::new(name, vec![ActionStep::new(COMMAND, request), ActionStep::new("layer.new.layer", json!({"name":"After RAW"}))]))
        .map_err(|error| format!("{error:?}"))?;
    Ok(())
}

#[test]
fn action_step_cannot_export_an_owned_unconfirmed_preview() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut app = app().unwrap();
    app.run(COMMAND, params(&[first], &root.path().join("first"))).unwrap();
    let owned = app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().document;
    let before = app.session.active().unwrap().doc.clone();
    let out = root.path().join("other");
    processor_action(&mut app, "Export open", json!({"source":"open","output":out,"format":"png"})).unwrap();
    let result = crate::actions::play(&mut app, &json!({"action":"Export open"})).unwrap();
    assert_eq!(result["failed"]["step"], 0, "{result}");
    assert!(result["failed"]["error"].as_str().unwrap().contains("Finish the current RAW dialog"));
    assert!(!out.exists());
    assert_eq!(app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().document, owned);
    assert_eq!(app.session.active().unwrap().doc.as_ref(), before.as_ref());
}

#[test]
fn action_step_reports_unsupported_raw_request_and_does_not_run_later_steps() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut app = app().unwrap();
    let out = root.path().join("request");
    processor_action(&mut app, "Needs RAW", params(&[first], &out)).unwrap();
    let result = crate::actions::play(&mut app, &json!({"action":"Needs RAW"})).unwrap();
    assert_eq!(result["failed"]["step"], 0, "{result}");
    assert!(result["failed"]["error"].as_str().unwrap().contains("explicit RAW settings"));
    assert!(!out.exists());
    assert!(app.raw.is_none());
    assert_eq!(app.session.documents().len(), 1);
    assert!(!app.session.active().unwrap().doc.layers.iter().any(|layer| layer.name == "After RAW"));

    let mut ordinary = self::app().unwrap();
    let out = root.path().join("silent");
    let mut request = params(&[root.path().join("first.dng")], &out);
    request["openFirstImage"] = json!(false);
    processor_action(&mut ordinary, "Silent RAW", request).unwrap();
    let result = crate::actions::play(&mut ordinary, &json!({"action":"Silent RAW"})).unwrap();
    assert!(result.get("failed").is_none(), "{result}");
    assert_eq!(fs::read_dir(out).unwrap().count(), 1);
    assert!(ordinary.session.active().unwrap().doc.layers.iter().any(|layer| layer.name == "After RAW"));
    assert!(ordinary.raw.is_none());
}

#[test]
fn script_inside_action_cannot_export_pending_preview_and_cleanup_restores_scripts() {
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut app = app().unwrap();
    app.run(COMMAND, params(&[first], &root.path().join("first"))).unwrap();
    let owned = app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().document;
    let before = app.session.active().unwrap().doc.clone();
    let out = root.path().join("script-output");
    let script = json!({"steps":[
        [COMMAND,{"source":"open","output":out,"format":"png"}],
        ["layer.new.layer",{"name":"Inside script tail"}]
    ]});
    app.session
        .actions_mut()
        .list
        .push(Action::new(
            "Script calls processor",
            vec![ActionStep::new("file.scripts.browse", script.clone()), ActionStep::new("layer.new.layer", json!({"name":"After script"}))],
        ))
        .unwrap();
    let result = crate::actions::play(&mut app, &json!({"action":"Script calls processor"})).unwrap();
    assert_eq!(result["failed"]["step"], 0, "{result}");
    assert!(result["failed"]["error"].as_str().unwrap().contains("Finish the current RAW dialog"));
    assert!(!out.exists());
    assert_eq!(app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().document, owned);
    assert_eq!(app.session.active().unwrap().doc.as_ref(), before.as_ref());
    crate::dialogs::image_processor_ui::first_raw::cancel(&mut app);
    assert!(app.raw.is_none());
    let result = app.run("file.scripts.browse", script).unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(fs::read_dir(out).unwrap().count(), 1);
    assert_eq!(app.session.documents().len(), 1);
    assert!(app.session.active().unwrap().doc.layers.iter().any(|layer| layer.name == "Inside script tail"));
}

#[test]
fn closing_owned_preview_cannot_leave_a_stale_guard_on_unrelated_documents() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut app = app().unwrap();
    app.run(COMMAND, params(&[first], &root.path().join("first"))).unwrap();
    let owned = app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().document;
    let index = app.session.documents().iter().position(|state| state.doc.id == owned).unwrap();
    app.session.close(index).unwrap();
    let result = app.run(COMMAND, json!({"source":"open","output":root.path().join("after-close"),"format":"png"})).unwrap();
    assert_eq!(result["files"].as_array().unwrap().len(), 1, "{result}");
    assert_eq!(app.session.documents().len(), 1);
    crate::dialogs::image_processor_ui::first_raw::cancel(&mut app);
    assert!(app.raw.is_none());
    assert_eq!(app.session.documents().len(), 1);
}

#[test]
fn saved_preview_id_reopened_and_edited_survives_cancel_and_confirm() {
    for confirm in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first.dng");
        raw(&first).unwrap();
        let output = root.path().join("must-not-export");
        let mut app = app().unwrap();
        app.run(COMMAND, params(&[first], &output)).unwrap();
        let owned = app.session.active().unwrap().doc.id;
        let copy = root.path().join("preview.pcraft");
        app.session.execute("file.saveACopy", json!({"path":copy})).unwrap();
        let index = app.session.active_index().unwrap();
        app.session.close(index).unwrap();
        assert!(!app.session.owns_image_processor_raw_preview(owned));
        app.session.execute("file.openAs", json!({"path":copy})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.id, owned, "native copies retain their persisted identity");
        app.session.execute("layer.new.layer", json!({"name":"Unsaved reopened work"})).unwrap();
        let edited = app.session.active().unwrap().doc.clone();
        let history = app.session.active().unwrap().history.past_len();
        assert!(!crate::dialogs::image_processor_ui::first_raw::has_pending(&app));
        let reply = ui(&mut app, if confirm { json!({"commit":true}) } else { json!({"cancel":true}) }).unwrap();
        assert_eq!(reply[if confirm { "failed" } else { "cancelled" }], true, "{reply}");
        assert!(!output.exists());
        assert_eq!(app.session.documents().len(), 2);
        assert_eq!(app.session.active().unwrap().doc.as_ref(), edited.as_ref());
        assert_eq!(app.session.active().unwrap().history.past_len(), history);
        assert!(app.raw.is_none());
        assert!(camera_raw_ui::hosted(&app).is_none());
    }
}

#[test]
fn closing_preview_then_starting_another_raw_replaces_only_owned_workspace() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    let second = root.path().join("second.dng");
    raw(&first).unwrap();
    raw(&second).unwrap();
    let mut app = app().unwrap();
    app.run(COMMAND, params(&[first], &root.path().join("first"))).unwrap();
    let previous_source = app.raw.as_ref().unwrap().source.clone();
    let index = app.session.active_index().unwrap();
    app.session.close(index).unwrap();
    let reply = app.run(COMMAND, params(&[second], &root.path().join("second"))).unwrap();
    assert_eq!(reply["pending"], true, "{reply}");
    assert!(!std::sync::Arc::ptr_eq(&previous_source, &app.raw.as_ref().unwrap().source));
    assert!(camera_raw_ui::hosted(&app).is_some());
    assert!(crate::dialogs::image_processor_ui::first_raw::has_pending(&app));
    let reply = ui(&mut app, json!({"cancel":true})).unwrap();
    assert_eq!(reply["cancelled"], true);
    assert!(camera_raw_ui::hosted(&app).is_none());
    assert!(app.raw.is_none());
    assert_eq!(app.session.documents().len(), 1);
    assert!(!root.path().join("first").exists());
    assert!(!root.path().join("second").exists());
}

#[test]
fn stale_continuation_does_not_dismiss_a_different_raw_workspace() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut app = app().unwrap();
    app.run(COMMAND, params(&[first], &root.path().join("first"))).unwrap();
    let index = app.session.active_index().unwrap();
    app.session.close(index).unwrap();
    let ctx = app.ctx().clone();
    camera_raw_ui::dismiss(&mut app, &ctx);
    camera_raw_ui::open(&mut app, &ctx).unwrap();
    let source = app.raw.as_ref().unwrap().source.clone();
    let document = app.session.active().unwrap().doc.clone();
    crate::dialogs::image_processor_ui::first_raw::cancel(&mut app);
    assert!(std::sync::Arc::ptr_eq(&source, &app.raw.as_ref().unwrap().source));
    assert!(camera_raw_ui::hosted(&app).is_some());
    assert_eq!(app.session.active().unwrap().doc.as_ref(), document.as_ref());
    ui(&mut app, json!({"cancel":true})).unwrap();
    assert_eq!(app.session.documents().len(), 1);
}

#[test]
fn successful_first_raw_profile_fallback_reaches_visible_warning_and_reply() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut app = app().unwrap();
    let color_space = photocraft_engine::prefs::RawColorSpace::Installed(root.path().join("missing.icc").to_string_lossy().into_owned());
    app.run("prefs.set", json!({"path":"rawDefaults.colorSpace","value":color_space.name()})).unwrap();
    app.run(COMMAND, params(std::slice::from_ref(&first), &root.path().join("output"))).unwrap();
    app.ui.notices.clear();
    let reply = ui(&mut app, json!({"commit":true})).unwrap();
    assert_eq!(reply["errors"], json!([]), "{reply}");
    assert_eq!(reply["files"].as_array().unwrap().len(), 1);
    let warnings = reply["notices"][0]["warnings"].as_array().unwrap();
    assert!(!warnings.is_empty());
    let shown = crate::notices::shown(&app, app.ctx());
    for warning in warnings {
        let warning = warning.as_str().unwrap();
        assert_eq!(
            shown
                .iter()
                .filter(|(_, lines, tone)| *tone == crate::notices::Tone::Neutral
                    && lines.iter().any(|line| line.contains(warning) && line.contains(first.to_str().unwrap())))
                .count(),
            1,
            "each direct completion warning is posted once: {shown:?}"
        );
    }
    assert!(app.raw.is_none());
    assert_eq!(app.session.documents().len(), 1);
}

#[test]
fn successful_processor_without_fallback_does_not_post_warning() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut app = app().unwrap();
    let mut request = params(&[first], &root.path().join("output"));
    request["openFirstImage"] = json!(false);
    let before = app.ui.notices.clone();
    let reply = app.run(COMMAND, request).unwrap();
    assert_eq!(reply["errors"], json!([]), "{reply}");
    assert_eq!(reply["files"].as_array().unwrap().len(), 1);
    assert!(reply["notices"].as_array().is_none_or(Vec::is_empty), "{reply}");
    assert_eq!(app.ui.notices, before);
}

#[test]
fn actions_panel_play_reports_raw_profile_fallback_once_and_quiet_success_stays_quiet() {
    use craft::automation::ui::actions::ActionsEvent;
    use photocraft_engine::actions_cmds::ActionsExt;
    for fallback in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first.dng");
        raw(&first).unwrap();
        let mut app = app().unwrap();
        let mut defaults = app.session.prefs().raw_defaults.clone();
        defaults.apply_auto_tone = false;
        defaults.color_space = if fallback {
            photocraft_engine::prefs::RawColorSpace::Installed(root.path().join("missing.icc").to_string_lossy().into_owned())
        } else {
            photocraft_engine::prefs::RawColorSpace::DisplayP3
        };
        let mut request = params(std::slice::from_ref(&first), &root.path().join("played"));
        request["rawSettings"] = json!({"firstPath":first,"settings":photocraft_algo::camera_raw::CameraRaw::default(),"defaults":defaults});
        processor_action(&mut app, "Develop with explicit RAW settings", request).unwrap();
        let index = app.session.actions().list.actions().iter().position(|action| action.name == "Develop with explicit RAW settings").unwrap();
        // The actual panel's Play event uses ShellRunner, not the engine's headless actions.play.
        crate::actions::apply_actions_events(&mut app, vec![ActionsEvent::play(index, 0)]);
        assert_eq!(fs::read_dir(root.path().join("played")).unwrap().count(), 1);
        assert!(app.session.active().unwrap().doc.layers.iter().any(|layer| layer.name == "After RAW"), "warnings must not stop the following action step");
        assert!(app.raw.is_none(), "explicit settings must not open an interactive RAW dialog");
        let shown = crate::notices::shown(&app, app.ctx());
        let matching: Vec<_> = shown
            .iter()
            .filter(|(_, lines, tone)| *tone == crate::notices::Tone::Neutral && lines.iter().any(|line| line.contains(first.to_str().unwrap())))
            .collect();
        assert_eq!(matching.len(), usize::from(fallback), "fallback={fallback}: {shown:?}");
        assert_eq!(app.session.documents().len(), 1);
    }
}

#[test]
fn recording_across_a_first_raw_run_keeps_only_the_final_run_and_plays_back() {
    use photocraft_engine::actions_cmds::ActionsExt;
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut app = app().unwrap();
    app.run("actions.record", json!({"name":"Develop first"})).unwrap();
    assert_eq!(app.run(COMMAND, params(std::slice::from_ref(&first), &root.path().join("out"))).unwrap()["pending"], true);
    assert!(app.session.journal.iter().all(|(id, _)| id != COMMAND && id != "file.openAs"), "the handshake stays out of the journal");
    let result = ui(&mut app, json!({"commit":true})).unwrap();
    assert_eq!(result["errors"], json!([]), "{result}");
    app.run("actions.stop", json!({})).unwrap();
    let action = app.session.actions().list.actions().iter().find(|action| action.name == "Develop first").unwrap().clone();
    assert_eq!(action.steps.len(), 1, "{:?}", action.steps);
    assert_eq!(action.steps[0].command, COMMAND);
    assert!(action.steps[0].params.get("rawSettings").is_some());
    let played = crate::actions::play(&mut app, &json!({"action":"Develop first"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(app.session.documents().len(), 1);
}

#[test]
fn gated_preview_hides_the_sidecar_from_its_own_document_only() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    raw(&a).unwrap();
    let crop = photocraft_io::camera_raw_xmp::Crop { top: 0.25, left: 0.25, bottom: 0.75, right: 0.75 };
    let sidecar = photocraft_io::camera_raw_xmp::save_sidecar(&photocraft_algo::camera_raw::CameraRaw::default(), Some(crop), &Default::default());
    fs::write(a.with_extension("xmp"), &sidecar).unwrap();
    let mut app = app().unwrap();
    app.automation_input = true;
    app.run(COMMAND, params(std::slice::from_ref(&a), &root.path().join("out"))).unwrap();
    app.automation_input = false;
    let preview = app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().document;
    assert!(app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().crop.is_none(), "the gated preview skips the sidecar");
    // The user's own open of the same file is another document and keeps reading its sidecar.
    let other = app.session.execute("file.openAs", json!({"path":a})).unwrap();
    let other = app.session.documents()[other["document"].as_u64().unwrap() as usize].doc.id;
    assert_ne!(other, preview);
    let warnings = vec![photocraft_io::raw::DEVELOPED_NOTE.to_string()];
    camera_raw_ui::queue_open_dialog(&mut app, other, "a.dng", a.to_str(), None, &warnings).unwrap();
    let held = app.raw_shelf.iter().find(|held| held.raw.document == other).unwrap();
    assert!(held.raw.crop.is_some(), "another document of the file reads its sidecar");
    app.raw_shelf.retain(|held| held.raw.document != other);
    assert_eq!(ui(&mut app, json!({"cancel":true})).unwrap()["cancelled"], true);
    assert_eq!(fs::read_to_string(a.with_extension("xmp")).unwrap(), sidecar);
}
