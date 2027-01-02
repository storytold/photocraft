//! The Hue/Saturation dialog's gear menu (#14756) from the engine side: the
//! `hueSaturation.presets.*` commands the dialog, the CLI, the control channel and MCP run.

use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use crate::adjust_params;

/// Values away from every default: a master shift, a hidden Colorize set and an edited range, so
/// a value lost between the dialog and the file shows up.
fn values() -> Value {
    json!({
        "colorize": false,
        "masterValues": {"hue": -35, "saturation": 40, "lightness": 10},
        "colorizeValues": {"hue": 200, "saturation": 60, "lightness": -15},
        "greens": {"hue": 12, "saturation": -30, "lightness": 20, "range": [65, 95, 135, 165]},
    })
}

/// `values` as the command parses them.
fn parsed(values: &Value) -> photocraft_doc::Adjustment {
    adjust_params::from_params("hueSaturation", values, None, photocraft_doc::ColorMode::Rgb).expect("the values parse")
}

/// A temp folder one test owns, named after the test and this process.
fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("photocraft-ahu-preset-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("temp folder");
    d
}

#[test]
fn a_saved_file_loads_back_and_applies_through_the_hue_saturation_command() {
    let mut s = crate::session();
    let path = dir("round-trip").join("Tint.ahu");
    let path = path.to_string_lossy().to_string();
    let saved = s.execute("hueSaturation.presets.save", json!({"hueSaturation": values(), "path": path})).expect("a save works");
    assert_eq!(std::fs::metadata(&path).expect("the file was written").len(), 100, "the file is the 100-byte layout");
    assert_eq!(saved["path"], path);

    let loaded = s.execute("hueSaturation.presets.load", json!({"path": path})).expect("the file loads");
    assert_eq!(loaded["name"], "Tint", "the preset is named after the file");
    assert_eq!(parsed(&loaded["hueSaturation"]), parsed(&values()), "every value comes back");

    s.execute("file.new", json!({"width": 8, "height": 8})).expect("a document");
    s.execute("layer.newAdjustmentLayer.hueSaturation", loaded["hueSaturation"].clone()).expect("the loaded values make a Hue/Saturation layer");
    let state = s.active().expect("the document");
    let id = state.active_layer.expect("the new layer");
    let LayerContent::Adjustment(adj) = &state.doc.layer(id).expect("the layer").content else { panic!("the layer holds an adjustment") };
    assert_eq!(*adj, parsed(&values()), "the preset reaches the document");
}

#[test]
fn a_save_without_a_path_returns_the_bytes() {
    let mut s = crate::session();
    let r = s.execute("hueSaturation.presets.save", json!({"hueSaturation": values()})).expect("a save works");
    assert!(r.get("path").is_none(), "no file was asked for");
    let loaded = s.execute("hueSaturation.presets.load", json!({"data": r["data"]})).expect("the bytes load");
    assert_eq!(parsed(&loaded["hueSaturation"]), parsed(&values()));
}

#[test]
fn bad_params_and_files_are_errors_not_crashes() {
    let mut s = crate::session();
    let blocker = dir("save-blocked").join("blocker");
    std::fs::write(&blocker, b"not a folder").expect("the test can write");
    let under_a_file = format!("{}/Tint.ahu", blocker.to_string_lossy());
    for p in [
        json!({}),
        json!({"hueSaturation": null}),
        json!({"hueSaturation": "tint"}),
        json!({"hueSaturation": {"colorize": "yes"}}),
        json!({"hueSaturation": values(), "path": ""}),
        json!({"hueSaturation": values(), "path": 5}),
        json!({"hueSaturation": values(), "path": under_a_file}),
    ] {
        assert!(s.execute("hueSaturation.presets.save", p.clone()).is_err(), "save {p}");
    }
    let too_long = photocraft_paint::tile::b64_encode(&[0u8; 101]);
    let short = photocraft_paint::tile::b64_encode(&[0u8; 99]);
    for p in [
        json!({}),
        json!({"path": "/no/such/file.ahu"}),
        json!({"data": "!!not base64!!"}),
        json!({"data": 3}),
        json!({"data": too_long}),
        json!({"data": short}),
    ] {
        assert!(s.execute("hueSaturation.presets.load", p.clone()).is_err(), "load {p}");
    }
}
