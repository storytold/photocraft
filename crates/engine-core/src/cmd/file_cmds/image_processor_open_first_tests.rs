//! #13907: canonical first-input handshake and isolated run-local RAW settings.
use super::*;
use photocraft_raw::testgen::{DngSpec, mosaic, scene};
use std::fs;
use std::path::{Path, PathBuf};

type Fallible<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn raw(path: &Path) -> std::io::Result<()> {
    let (w, h) = (24, 16);
    let pixels = scene(w, h);
    fs::write(path, DngSpec::cfa(w, h, mosaic(&pixels, w, [0, 1, 1, 2], 0, 65535)).build())
}
fn session() -> Result<Session> {
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"askOnMismatch":false,"askOnMissing":false}))?;
    Ok(s)
}
fn params(input: &[PathBuf], out: &Path) -> Value {
    json!({"input":input,"output":out,"format":"png"})
}
fn chosen(s: &Session, first: &Path) -> Value {
    let mut settings = photocraft_algo::camera_raw::CameraRaw::default();
    settings.exposure = 1.0;
    let mut defaults = s.prefs().raw_defaults.clone();
    defaults.apply_auto_tone = false;
    defaults.color_space = crate::prefs::RawColorSpace::ProPhoto;
    defaults.bit_depth = crate::prefs::RawDepth::Sixteen;
    defaults.resolution = 301;
    json!({"firstPath":first,"settings":settings,"defaults":defaults})
}
fn files(reply: &Value) -> Fallible<Vec<Vec<u8>>> {
    let paths: Vec<PathBuf> = serde_json::from_value(reply["files"].clone())?;
    Ok(paths.into_iter().map(fs::read).collect::<std::io::Result<Vec<_>>>()?)
}

fn pixels(path: &str) -> Fallible<Vec<[f32; 4]>> {
    let doc = photocraft_io::import(path, &fs::read(path)?)?.document;
    Ok(photocraft_compose::render(&doc, photocraft_geom::Rect::new(0, 0, doc.size.width as i32, doc.size.height as i32)).px.clone())
}

#[test]
fn option_is_strictly_boolean_before_any_file_reads_or_writes() {
    let root = tempfile::tempdir().unwrap();
    let mut s = session().unwrap();
    for wrong in [Value::Null, json!(1), json!("true"), json!([]), json!({})] {
        let result = s.execute(IMAGE_PROCESSOR, json!({"input":["missing.dng"],"output":root.path().join("out"),"openFirstImage":wrong}));
        assert!(matches!(result,Err(EngineError::BadParams{ref msg,..}) if msg.contains("openFirstImage")), "{result:?}");
    }
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
}

#[test]
fn unreadable_first_input_stops_before_later_raw_exports() {
    let root = tempfile::tempdir().unwrap();
    let later = root.path().join("later.dng");
    raw(&later).unwrap();
    let output = root.path().join("out");
    let mut p = params(&[root.path().join("missing.dng"), later], &output);
    p["openFirstImage"] = json!(true);
    let error = session().unwrap().execute(IMAGE_PROCESSOR, p).unwrap_err();
    assert!(error.to_string().contains("missing.dng"), "{error}");
    assert!(!output.exists());
}

#[test]
fn first_raw_requests_settings_before_any_mutation_in_both_output_modes() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("a.dng");
    raw(&first).unwrap();
    let mut s = session().unwrap();
    let before = serde_json::to_value(s.prefs()).unwrap();
    for multi in [false, true] {
        let out = root.path().join(if multi { "multi" } else { "single" });
        let mut p = params(std::slice::from_ref(&first), &out);
        p["openFirstImage"] = json!(true);
        if multi {
            p.as_object_mut().unwrap().remove("format");
            p["jpeg"] = json!({});
            p["tiff"] = json!({});
        }
        let reply = s.execute(IMAGE_PROCESSOR, p).unwrap();
        assert_eq!(reply["pending"], true);
        assert_eq!(reply["rawSettingsRequired"]["path"], json!(first));
        assert!(!out.exists());
        assert!(s.documents().is_empty());
        assert_eq!(serde_json::to_value(s.prefs()).unwrap(), before);
    }
}

#[test]
fn omitted_and_false_keep_silent_raw_processing_identical() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("a.dng");
    raw(&first).unwrap();
    let mut s = session().unwrap();
    let baseline = s.execute(IMAGE_PROCESSOR, params(std::slice::from_ref(&first), &root.path().join("baseline"))).unwrap();
    let mut p = params(&[first], &root.path().join("off"));
    p["openFirstImage"] = json!(false);
    let off = s.execute(IMAGE_PROCESSOR, p).unwrap();
    assert_eq!(baseline["errors"], json!([]));
    assert_eq!(files(&baseline).unwrap(), files(&off).unwrap());
    assert!(s.documents().is_empty());
}

#[test]
fn selected_settings_reach_every_raw_without_changing_defaults_or_a_later_run() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    let b = root.path().join("b.dng");
    raw(&a).unwrap();
    raw(&b).unwrap();
    let mut s = session().unwrap();
    let before = serde_json::to_value(s.prefs()).unwrap();
    let baseline = s.execute(IMAGE_PROCESSOR, params(&[a.clone(), b.clone()], &root.path().join("baseline"))).unwrap();
    let mut p = params(&[a.clone(), b.clone()], &root.path().join("chosen"));
    p["openFirstImage"] = json!(true);
    p["rawSettings"] = chosen(&s, &a);
    let selected = s.execute(IMAGE_PROCESSOR, p).unwrap();
    assert_eq!(selected["errors"], json!([]), "{selected}");
    let output = files(&selected).unwrap();
    assert_eq!(output.len(), 2);
    assert_eq!(pixels(selected["files"][0].as_str().unwrap()).unwrap(), pixels(selected["files"][1].as_str().unwrap()).unwrap());
    assert_ne!(pixels(selected["files"][0].as_str().unwrap()).unwrap(), pixels(baseline["files"][0].as_str().unwrap()).unwrap());
    for file in selected["files"].as_array().unwrap() {
        let path = file.as_str().unwrap();
        let doc = photocraft_io::import(path, &fs::read(path).unwrap()).unwrap().document;
        assert!((doc.resolution_dpi - 301.0).abs() < 0.02, "PNG pixels/metre quantization: {}", doc.resolution_dpi);
        assert_eq!(doc.depth, photocraft_color::SampleType::U16);
    }
    assert_eq!(serde_json::to_value(s.prefs()).unwrap(), before);
    let later = s.execute(IMAGE_PROCESSOR, params(&[a, b], &root.path().join("later"))).unwrap();
    assert_eq!(files(&later).unwrap(), files(&baseline).unwrap());
    assert!(s.batch_raw_open.is_none());
}

#[test]
fn non_raw_first_has_no_dialog_and_same_outputs_even_with_later_raw() {
    let root = tempfile::tempdir().unwrap();
    let ppm = root.path().join("first.ppm");
    fs::write(&ppm, b"P6\n2 1\n255\n\xff\0\0\0\xff\0").unwrap();
    let dng = root.path().join("second.dng");
    raw(&dng).unwrap();
    let mut s = session().unwrap();
    let off = s.execute(IMAGE_PROCESSOR, params(&[ppm.clone(), dng.clone()], &root.path().join("off"))).unwrap();
    let mut p = params(&[ppm, dng], &root.path().join("on"));
    p["openFirstImage"] = json!(true);
    let on = s.execute(IMAGE_PROCESSOR, p).unwrap();
    assert!(on.get("pending").is_none());
    assert_eq!(on["errors"], json!([]));
    assert_eq!(files(&off).unwrap(), files(&on).unwrap());
}

#[test]
fn document_sources_ignore_the_option_and_preserve_open_work() {
    let root = tempfile::tempdir().unwrap();
    let mut s = session().unwrap();
    s.execute("file.new", json!({"width":8,"height":6,"background":"#806040"})).unwrap();
    let id = s.active().unwrap().doc.id;
    let history = s.active().unwrap().history.past_len();
    let doc = s.active().unwrap().doc.clone();
    for source in ["current", "open"] {
        let reply = s.execute(IMAGE_PROCESSOR, json!({"source":source,"output":root.path().join(source),"format":"png","openFirstImage":true})).unwrap();
        assert_eq!(reply["files"].as_array().unwrap().len(), 1);
        assert_eq!(reply["errors"], json!([]));
        assert!(reply.get("pending").is_none());
        assert_eq!(s.documents().len(), 1);
        assert_eq!(s.active().unwrap().doc.id, id);
        assert_eq!(s.active().unwrap().history.past_len(), history);
        assert_eq!(s.active().unwrap().doc.as_ref(), doc.as_ref());
    }
}

#[test]
fn changed_first_input_or_invalid_settings_write_nothing() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    let b = root.path().join("b.dng");
    raw(&a).unwrap();
    raw(&b).unwrap();
    let mut s = session().unwrap();
    let out = root.path().join("out");
    let mut p = params(std::slice::from_ref(&b), &out);
    p["openFirstImage"] = json!(true);
    p["rawSettings"] = chosen(&s, &a);
    assert!(s.execute(IMAGE_PROCESSOR, p.clone()).is_err());
    assert!(!out.exists());
    p["rawSettings"] = json!("bad");
    assert!(s.execute(IMAGE_PROCESSOR, p).is_err());
    assert!(!out.exists());
}

#[test]
fn selected_settings_are_used_for_every_enabled_output_format() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    let b = root.path().join("b.dng");
    raw(&a).unwrap();
    raw(&b).unwrap();
    let mut s = session().unwrap();
    let reply = s
        .execute(
            IMAGE_PROCESSOR,
            json!({"input":[a,b],"output":root.path().join("multi"),"openFirstImage":true,"rawSettings":chosen(&s,&a),"jpeg":{},"tiff":{}}),
        )
        .unwrap();
    assert_eq!(reply["errors"], json!([]), "{reply}");
    let paths = reply["files"].as_array().unwrap();
    assert_eq!(paths.len(), 4);
    for pair in paths.as_chunks::<2>().0 {
        assert_eq!(pixels(pair[0].as_str().unwrap()).unwrap(), pixels(pair[1].as_str().unwrap()).unwrap());
    }
    assert!(s.documents().is_empty());
    assert!(s.batch_raw_open.is_none());
}

#[test]
fn unavailable_profile_exports_with_fallback_notice_in_both_output_modes() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut s = session().unwrap();
    let before = serde_json::to_value(s.prefs()).unwrap();
    for multi in [false, true] {
        let mut p = params(std::slice::from_ref(&first), &root.path().join(if multi { "multi" } else { "single" }));
        p["openFirstImage"] = json!(true);
        let mut selected = chosen(&s, &first);
        let mut defaults = s.prefs().raw_defaults.clone();
        defaults.apply_auto_tone = false;
        defaults.color_space = crate::prefs::RawColorSpace::Installed(root.path().join("missing.icc").to_string_lossy().into_owned());
        selected["defaults"] = serde_json::to_value(&defaults).unwrap();
        p["rawSettings"] = selected;
        if multi {
            p.as_object_mut().unwrap().remove("format");
            p["jpeg"] = json!({});
            p["tiff"] = json!({});
        }
        let result = s.execute(IMAGE_PROCESSOR, p.clone()).unwrap();
        assert_eq!(result["errors"], json!([]), "{result}");
        assert_eq!(result["files"].as_array().unwrap().len(), if multi { 2 } else { 1 });
        // Other notices may be specific to an encoder. The source fallback is shared.
        let notices: Vec<_> = result["notices"].as_array().unwrap().iter().filter(|notice| notice["file"] == json!(first)).collect();
        assert_eq!(notices.len(), 1, "{result}");
        assert_eq!(notices[0]["warnings"], json!([super::super::raw_open::RAW_PROFILE_FALLBACK]));
        defaults.color_space = crate::prefs::RawColorSpace::DisplayP3;
        p["rawSettings"]["defaults"] = serde_json::to_value(defaults).unwrap();
        p["output"] = json!(root.path().join(if multi { "factory-multi" } else { "factory-single" }));
        let factory = s.execute(IMAGE_PROCESSOR, p).unwrap();
        assert_eq!(pixels(result["files"][0].as_str().unwrap()).unwrap(), pixels(factory["files"][0].as_str().unwrap()).unwrap());
    }
    assert!(s.documents().is_empty());
    assert_eq!(serde_json::to_value(s.prefs()).unwrap(), before);
}

#[test]
fn captured_crop_reaches_each_raw_instead_of_reading_each_sidecar() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("a.dng");
    let second = root.path().join("b.dng");
    raw(&first).unwrap();
    raw(&second).unwrap();
    let sidecar = photocraft_io::camera_raw_xmp::save_with_crop(
        &Default::default(),
        Some(photocraft_io::camera_raw_xmp::Crop { top: 0.0, left: 0.0, bottom: 1.0, right: 0.25 }),
    );
    fs::write(second.with_extension("xmp"), &sidecar).unwrap();
    let mut s = session().unwrap();
    let mut p = params(&[first.clone(), second.clone()], &root.path().join("cropped"));
    p["openFirstImage"] = json!(true);
    p["rawSettings"] = chosen(&s, &first);
    p["rawSettings"]["crop"] = json!({"top":0.25,"left":0.25,"bottom":0.75,"right":0.75});
    let result = s.execute(IMAGE_PROCESSOR, p.clone()).unwrap();
    assert_eq!(result["errors"], json!([]), "{result}");
    assert_eq!(result["files"].as_array().unwrap().len(), 2);
    for path in result["files"].as_array().unwrap() {
        let path = path.as_str().unwrap();
        let doc = photocraft_io::import(path, &fs::read(path).unwrap()).unwrap().document;
        assert_eq!((doc.size.width, doc.size.height), (12, 8));
    }
    assert_eq!(pixels(result["files"][0].as_str().unwrap()).unwrap(), pixels(result["files"][1].as_str().unwrap()).unwrap());
    assert_eq!(fs::read_to_string(second.with_extension("xmp")).unwrap(), sidecar);
    p["output"] = json!(root.path().join("rotated"));
    p["rawSettings"]["geometry"] = json!({"turns": 3, "flipVertical": true});
    let rotated = s.execute(IMAGE_PROCESSOR, p.clone()).unwrap();
    assert_eq!(rotated["files"].as_array().unwrap().len(), 2);
    for path in rotated["files"].as_array().unwrap() {
        let path = path.as_str().unwrap();
        let doc = photocraft_io::import(path, &fs::read(path).unwrap()).unwrap().document;
        assert_eq!((doc.size.width, doc.size.height), (8, 12));
    }
    p["rawSettings"]["geometry"] = json!({});
    p["rawSettings"]["crop"] = Value::Null;
    p["output"] = json!(root.path().join("uncropped"));
    let uncropped = s.execute(IMAGE_PROCESSOR, p).unwrap();
    for path in uncropped["files"].as_array().unwrap() {
        let path = path.as_str().unwrap();
        let doc = photocraft_io::import(path, &fs::read(path).unwrap()).unwrap().document;
        assert_eq!((doc.size.width, doc.size.height), (24, 16));
    }
}

#[test]
fn invalid_explicit_crops_are_rejected_before_io() {
    let root = tempfile::tempdir().unwrap();
    let mut s = session().unwrap();
    for crop in [
        json!({"top":0.5,"left":0.0,"bottom":0.5,"right":1.0}),
        json!({"top":-0.1,"left":0.0,"bottom":1.0,"right":1.0}),
        json!({"top":0.0,"left":0.9,"bottom":1.0,"right":0.1}),
        json!({"top":0.0,"left":0.0,"bottom":1.0,"right":1.1}),
        json!({"top":0.0,"left":0.0,"bottom":1.0,"right":1.0,"unknown":true}),
    ] {
        let missing = root.path().join("missing.dng");
        let mut p = params(std::slice::from_ref(&missing), &root.path().join("out"));
        p["openFirstImage"] = json!(true);
        p["rawSettings"] = chosen(&s, &missing);
        p["rawSettings"]["crop"] = crop;
        assert!(matches!(s.execute(IMAGE_PROCESSOR, p), Err(EngineError::BadParams { .. })));
    }
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
}

#[test]
fn action_playback_stops_at_a_raw_request_but_accepts_explicit_settings() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut s = session().unwrap();
    s.execute("file.new", json!({"width":4,"height":4})).unwrap();
    let mut request = params(std::slice::from_ref(&first), &root.path().join("request"));
    request["openFirstImage"] = json!(true);
    for explicit in [false, true] {
        let name = if explicit { "Chosen RAW" } else { "Needs RAW" };
        let mut p = request.clone();
        if explicit {
            p["rawSettings"] = chosen(&s, &first);
        }
        s.actions_mut()
            .list
            .push(Action::new(name, vec![ActionStep::new(IMAGE_PROCESSOR, p), ActionStep::new("layer.new.layer", json!({"name":"After RAW"}))]))
            .unwrap();
        let result = s.execute("actions.play", json!({"action":name})).unwrap();
        if explicit {
            assert!(result.get("failed").is_none(), "{result}");
            assert!(s.active().unwrap().doc.layers.iter().any(|layer| layer.name == "After RAW"));
        } else {
            assert_eq!(result["failed"]["step"], 0, "{result}");
            assert!(result["failed"]["error"].as_str().unwrap().contains("explicit RAW settings"));
            assert!(!root.path().join("request").exists());
            assert!(!s.active().unwrap().doc.layers.iter().any(|layer| layer.name == "After RAW"));
        }
    }
}

#[test]
fn processor_run_action_also_stops_at_a_nested_raw_request() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.dng");
    raw(&first).unwrap();
    let mut s = session().unwrap();
    s.execute("file.new", json!({"width":4,"height":4})).unwrap();
    let original = s.active().unwrap().doc.clone();
    let mut request = params(std::slice::from_ref(&first), &root.path().join("inner"));
    request["openFirstImage"] = json!(true);
    s.actions_mut()
        .list
        .push(Action::new("Nested RAW", vec![ActionStep::new(IMAGE_PROCESSOR, request), ActionStep::new("layer.new.layer", json!({"name":"After RAW"}))]))
        .unwrap();
    let result = s.execute(IMAGE_PROCESSOR, json!({"source":"current","output":root.path().join("outer"),"format":"png","action":"Nested RAW"})).unwrap();
    assert_eq!(result["files"], json!([]), "{result}");
    assert_eq!(result["errors"].as_array().unwrap().len(), 1);
    assert!(result["errors"][0]["error"].as_str().unwrap().contains("explicit RAW settings"));
    assert!(!root.path().join("inner").exists());
    assert_eq!(s.active().unwrap().doc.as_ref(), original.as_ref());
}

#[test]
fn preview_ownership_is_session_local_and_liveness_checked_after_close() {
    let root = tempfile::tempdir().unwrap();
    let mut s = session().unwrap();
    s.execute("file.new", json!({"width":4,"height":4})).unwrap();
    let owned = s.active().unwrap().doc.id;
    s.hold_image_processor_raw_preview(owned);
    assert!(s.owns_image_processor_raw_preview(owned));
    let before = s.active().unwrap().doc.clone();
    let blocked = root.path().join("blocked");
    let reply = s.execute(IMAGE_PROCESSOR, json!({"source":"open","output":blocked,"format":"png"}));
    assert!(matches!(reply,Err(EngineError::Other(ref error)) if error.contains("Finish the current RAW dialog")), "{reply:?}");
    assert!(!blocked.exists());
    assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref());
    let mut other = session().unwrap();
    other.execute("file.new", json!({"width":4,"height":4})).unwrap();
    let reply = other.execute(IMAGE_PROCESSOR, json!({"source":"current","output":root.path().join("other-session"),"format":"png"})).unwrap();
    assert_eq!(reply["files"].as_array().unwrap().len(), 1);
    s.execute("file.new", json!({"width":6,"height":5})).unwrap();
    s.close(0).unwrap();
    assert!(s.image_processor_raw_preview.is_none(), "the ordinary close path releases the owned identity");
    assert!(!s.owns_image_processor_raw_preview(owned));
    assert!(!s.release_image_processor_raw_preview(owned), "closed ownership cannot authorize cleanup");
    // Even a stale host notification naming a now-closed document cannot block a later run.
    s.hold_image_processor_raw_preview(owned);
    let reply = s.execute(IMAGE_PROCESSOR, json!({"source":"open","output":root.path().join("after-close"),"format":"png"})).unwrap();
    assert_eq!(reply["files"].as_array().unwrap().len(), 1);
    assert!(!s.release_image_processor_raw_preview(owned));
    let live = s.active().unwrap().doc.id;
    s.hold_image_processor_raw_preview(live);
    assert!(!s.release_image_processor_raw_preview(owned), "a stale release must not clear another preview");
    assert!(s.owns_image_processor_raw_preview(live));
    assert!(s.release_image_processor_raw_preview(live));
    assert!(!s.release_image_processor_raw_preview(live), "ownership can only be taken once");
}

#[test]
fn raw_settings_null_is_unset_and_only_a_raw_first_folder_input_accepts_them() {
    let root = tempfile::tempdir().unwrap();
    let ppm = root.path().join("first.ppm");
    fs::write(&ppm, b"P6\n2 1\n255\n\xff\0\0\0\xff\0").unwrap();
    let dng = root.path().join("second.dng");
    raw(&dng).unwrap();
    let mut s = session().unwrap();
    // A null key is omitted, so a RAW first input still asks for its settings.
    let mut p = params(std::slice::from_ref(&dng), &root.path().join("null"));
    p["openFirstImage"] = json!(true);
    p["rawSettings"] = Value::Null;
    assert_eq!(s.execute(IMAGE_PROCESSOR, p).unwrap()["pending"], true);
    // Settings for a non-RAW first input would still reach every later RAW, so they are refused.
    let out = root.path().join("non-raw");
    let mut p = params(&[ppm.clone(), dng], &out);
    p["openFirstImage"] = json!(true);
    p["rawSettings"] = chosen(&s, &ppm);
    assert!(s.execute(IMAGE_PROCESSOR, p.clone()).is_err());
    p.as_object_mut().unwrap().remove("format");
    p["jpeg"] = json!({});
    assert!(s.execute(IMAGE_PROCESSOR, p).is_err());
    assert!(!out.exists());
    // The document sources never read the settings, so they refuse them rather than ignore them.
    s.execute("file.new", json!({"width":8,"height":6,"background":"#806040"})).unwrap();
    for source in ["current", "open"] {
        let out = root.path().join(source);
        let mut p = json!({"source":source,"output":out,"format":"png","openFirstImage":true});
        p["rawSettings"] = chosen(&s, &ppm);
        let error = s.execute(IMAGE_PROCESSOR, p.clone()).unwrap_err();
        assert!(error.to_string().contains("folder source"), "{error}");
        p.as_object_mut().unwrap().remove("format");
        p["jpeg"] = json!({});
        assert!(s.execute(IMAGE_PROCESSOR, p).is_err());
        assert!(!out.exists());
    }
}
