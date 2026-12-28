//! RAW Defaults resolution units (#17774).

use photocraft_raw::testgen::{DngSpec, mosaic, scene};

use super::{Session, json, open_bytes_as};
use crate::prefs::{RawResolutionUnit, SavedPrefsExt};

fn raw() -> Vec<u8> {
    let (width, height) = (24, 16);
    DngSpec::cfa(width, height, mosaic(&scene(width, height), width, [0, 1, 1, 2], 0, 65535)).build()
}

fn set_resolution(session: &mut Session, resolution: u32, unit: &str) {
    session.execute("prefs.set", json!({"path":"rawDefaults.resolution","value":resolution})).unwrap();
    session.execute("prefs.set", json!({"path":"rawDefaults.resolutionUnit","value":unit})).unwrap();
}

#[test]
fn raw_resolution_unit_defaults_to_inches_and_saves_without_changing_the_number() {
    let mut session = crate::session();
    assert!(session.load_prefs_json(r#"{"rawDefaults":{"resolution":725}}"#).unwrap().is_empty());
    let defaults = &session.prefs().raw_defaults;
    assert_eq!((defaults.resolution, defaults.resolution_unit), (725, RawResolutionUnit::PixelsPerInch));

    let select = |s: &mut Session, unit| s.execute("prefs.set", json!({"path":"rawDefaults.resolutionUnit","value":unit}));
    select(&mut session, "cm").unwrap();
    let mut loaded = crate::session();
    assert!(loaded.load_prefs_json(&session.prefs_to_json()).unwrap().is_empty());
    let defaults = &loaded.prefs().raw_defaults;
    assert_eq!((defaults.resolution, defaults.resolution_unit), (725, RawResolutionUnit::PixelsPerCentimeter));

    assert!(select(&mut session, "pixels").is_err());
    for number in [0.0, 100.5, 1000.0] {
        assert!(session.execute("prefs.set", json!({"path":"rawDefaults.resolution","value":number})).is_err());
    }
    select(&mut session, "in").unwrap();
    let defaults = &session.prefs().raw_defaults;
    assert_eq!((defaults.resolution, defaults.resolution_unit), (725, RawResolutionUnit::PixelsPerInch));
}

#[test]
fn raw_open_converts_the_resolution_after_validating_the_number() {
    let raw = raw();
    let mut session = crate::session();
    for (resolution, unit, ppi) in [(100, "in", 100.0), (100, "cm", 254.0), (999, "cm", 2537.46)] {
        set_resolution(&mut session, resolution, unit);
        open_bytes_as(&mut session, "sample.dng", &raw, None, None).unwrap();
        assert!((session.active().unwrap().doc.resolution_dpi - ppi).abs() < 0.01, "{resolution} {unit}");
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.dng");
    std::fs::write(&path, raw).unwrap();
    let path = path.to_str().unwrap();
    set_resolution(&mut session, 100, "cm");
    if let crate::jobs::Started::Job(id) = session.start_open(path, crate::jobs::OpenSource::Path(path.into())).unwrap() {
        session.wait_job(id).unwrap();
    }
    assert_eq!(session.active().unwrap().doc.resolution_dpi, 254.0);
}

#[test]
fn batch_and_image_processor_keep_the_converted_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.dng");
    std::fs::write(&path, raw()).unwrap();
    let path = path.to_str().unwrap();
    let mut session = crate::session();
    set_resolution(&mut session, 999, "cm");
    let assert_output = |out| {
        let out = dir.path().join(out).join("sample.psd");
        let doc = photocraft_io::import("sample.psd", &std::fs::read(&out).unwrap()).unwrap().document;
        assert!((doc.resolution_dpi - 2537.46).abs() < 0.01, "{}: {}", out.display(), doc.resolution_dpi);
    };
    let output = |dir_name| dir.path().join(dir_name);

    let quiet = json!({"input":[path],"output":output("quiet"),"format":"psd","suppressWarnings":true,"steps":[]});
    let result = session.execute("file.automate.batch", quiet).unwrap();
    assert!(result["errors"].as_array().unwrap().is_empty(), "{result}");
    assert_output("quiet");

    let ordinary_nested = json!({"input":[path],"output":output("ordinary-outer"),"format":"psd",
        "steps":[["file.automate.batch",{"input":[path],"output":output("ordinary-nested"),"format":"psd","steps":[]}]]});
    let result = session.execute("file.automate.batch", ordinary_nested).unwrap();
    assert!(result["errors"].as_array().unwrap().is_empty(), "{result}");
    assert_output("ordinary-outer");
    assert_output("ordinary-nested");
    assert!(session.documents().is_empty(), "Batch inputs stay in their scratch sessions");

    let nested = json!({"input":[path],"output":output("outer"),"format":"psd","overrideOpen":true,
        "steps":[["file.openAs",{"path":"/recorded.dng"}],
            ["file.automate.batch",{"input":[path],"output":output("nested"),"format":"psd","overrideOpen":true,
                "steps":[["file.openAs",{"path":"/recorded.dng"}]]}]]});
    let result = session.execute("file.automate.batch", nested).unwrap();
    assert!(result["errors"].as_array().unwrap().is_empty(), "{result}");
    assert_output("outer");
    assert_output("nested");

    let processor = json!({"input":[path],"output":output("processor"),"format":"psd"});
    let result = session.execute("file.scripts.imageProcessor", processor).unwrap();
    assert!(result["errors"].as_array().unwrap().is_empty(), "{result}");
    assert_output("processor");
}
