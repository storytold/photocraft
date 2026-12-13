//! #13907: canonical first-input handshake and isolated run-local RAW settings.
use super::*;
use photocraft_raw::testgen::{DngSpec, mosaic, scene};
use std::fs;
use std::path::{Path, PathBuf};

fn raw(path: &Path) {
    let (w, h) = (24, 16);
    let pixels = scene(w, h);
    fs::write(path, DngSpec::cfa(w, h, mosaic(&pixels, w, [0, 1, 1, 2], 0, 65535)).build()).unwrap();
}
fn session() -> Session {
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"askOnMismatch":false,"askOnMissing":false})).unwrap();
    s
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
fn files(reply: &Value) -> Vec<Vec<u8>> {
    reply["files"].as_array().unwrap().iter().map(|file| fs::read(file.as_str().unwrap()).unwrap()).collect()
}

fn pixels(path: &str) -> Vec<[f32; 4]> {
    let doc = photocraft_io::import(path, &fs::read(path).unwrap()).unwrap().document;
    photocraft_compose::render(&doc, photocraft_geom::Rect::new(0, 0, doc.size.width as i32, doc.size.height as i32)).px.clone()
}

#[test]
fn option_is_strictly_boolean_before_any_file_reads_or_writes() {
    let root = tempfile::tempdir().unwrap();
    let mut s = session();
    for wrong in [Value::Null, json!(1), json!("true"), json!([]), json!({})] {
        let result = s.execute(IMAGE_PROCESSOR, json!({"input":["missing.dng"],"output":root.path().join("out"),"openFirstImage":wrong}));
        assert!(matches!(result,Err(EngineError::BadParams{ref msg,..}) if msg.contains("openFirstImage")), "{result:?}");
    }
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
}

#[test]
fn first_raw_requests_settings_before_any_mutation_in_both_output_modes() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("a.dng");
    raw(&first);
    let mut s = session();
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
    raw(&first);
    let mut s = session();
    let baseline = s.execute(IMAGE_PROCESSOR, params(std::slice::from_ref(&first), &root.path().join("baseline"))).unwrap();
    let mut p = params(&[first], &root.path().join("off"));
    p["openFirstImage"] = json!(false);
    let off = s.execute(IMAGE_PROCESSOR, p).unwrap();
    assert_eq!(baseline["errors"], json!([]));
    assert_eq!(files(&baseline), files(&off));
    assert!(s.documents().is_empty());
}

#[test]
fn selected_settings_reach_every_raw_without_changing_defaults_or_a_later_run() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.dng");
    let b = root.path().join("b.dng");
    raw(&a);
    raw(&b);
    let mut s = session();
    let before = serde_json::to_value(s.prefs()).unwrap();
    let baseline = s.execute(IMAGE_PROCESSOR, params(&[a.clone(), b.clone()], &root.path().join("baseline"))).unwrap();
    let mut p = params(&[a.clone(), b.clone()], &root.path().join("chosen"));
    p["openFirstImage"] = json!(true);
    p["rawSettings"] = chosen(&s, &a);
    let selected = s.execute(IMAGE_PROCESSOR, p).unwrap();
    assert_eq!(selected["errors"], json!([]), "{selected}");
    let output = files(&selected);
    assert_eq!(output.len(), 2);
    assert_eq!(pixels(selected["files"][0].as_str().unwrap()), pixels(selected["files"][1].as_str().unwrap()));
    assert_ne!(pixels(selected["files"][0].as_str().unwrap()), pixels(baseline["files"][0].as_str().unwrap()));
    for file in selected["files"].as_array().unwrap() {
        let path = file.as_str().unwrap();
        let doc = photocraft_io::import(path, &fs::read(path).unwrap()).unwrap().document;
        assert!((doc.resolution_dpi - 301.0).abs() < 0.02, "PNG pixels/metre quantization: {}", doc.resolution_dpi);
        assert_eq!(doc.depth, photocraft_color::SampleType::U16);
    }
    assert_eq!(serde_json::to_value(s.prefs()).unwrap(), before);
    let later = s.execute(IMAGE_PROCESSOR, params(&[a, b], &root.path().join("later"))).unwrap();
    assert_eq!(files(&later), files(&baseline));
    assert!(s.batch_raw_open.is_none());
}

#[test]
fn non_raw_first_has_no_dialog_and_same_outputs_even_with_later_raw() {
    let root = tempfile::tempdir().unwrap();
    let ppm = root.path().join("first.ppm");
    fs::write(&ppm, b"P6\n2 1\n255\n\xff\0\0\0\xff\0").unwrap();
    let dng = root.path().join("second.dng");
    raw(&dng);
    let mut s = session();
    let off = s.execute(IMAGE_PROCESSOR, params(&[ppm.clone(), dng.clone()], &root.path().join("off"))).unwrap();
    let mut p = params(&[ppm, dng], &root.path().join("on"));
    p["openFirstImage"] = json!(true);
    let on = s.execute(IMAGE_PROCESSOR, p).unwrap();
    assert!(on.get("pending").is_none());
    assert_eq!(on["errors"], json!([]));
    assert_eq!(files(&off), files(&on));
}

#[test]
fn document_sources_ignore_the_option_and_preserve_open_work() {
    let root = tempfile::tempdir().unwrap();
    let mut s = session();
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
    raw(&a);
    raw(&b);
    let mut s = session();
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
    raw(&a);
    raw(&b);
    let mut s = session();
    let reply = s
        .execute(
            IMAGE_PROCESSOR,
            json!({"input":[a,b],"output":root.path().join("multi"),"openFirstImage":true,"rawSettings":chosen(&s,&a),"jpeg":{},"tiff":{}}),
        )
        .unwrap();
    assert_eq!(reply["errors"], json!([]), "{reply}");
    let paths = reply["files"].as_array().unwrap();
    assert_eq!(paths.len(), 4);
    for pair in paths.chunks_exact(2) {
        assert_eq!(pixels(pair[0].as_str().unwrap()), pixels(pair[1].as_str().unwrap()));
    }
    assert!(s.documents().is_empty());
    assert!(s.batch_raw_open.is_none());
}
