//! Duotone presets (#29015) from the engine side: the `.pcduo` file, the user preset list and the `duotone.presets.*`
//! commands the Duotone Options dialog, the CLI, the control channel and MCP run.

use serde_json::{Value, json};

use super::PresetsExt;
use super::duotone::{self, DuotonePreset, MAX_FILE_BYTES, from_bytes, to_bytes};

/// A tritone with a bent curve on the second ink, so an ink or a point lost between the file and the list shows up.
fn tritone_inks() -> Value {
    json!([
        {"name": "Black", "color": "#000000", "curve": [[0.0, 0.0], [100.0, 100.0]]},
        {"name": "Rust", "color": "#b04020", "curve": [[0.0, 0.0], [50.0, 30.0], [100.0, 80.0]]},
        {"name": "Sand", "color": "#e0c080", "curve": [[0.0, 10.0], [100.0, 60.0]]},
    ])
}

fn tritone() -> DuotonePreset {
    DuotonePreset { name: "Warm Tritone".into(), kind: "tritone".into(), inks: tritone_inks() }
}

/// A temp folder one test owns, named after the test and this process.
fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("photocraft-duotone-preset-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("temp folder");
    d
}

/// The file bytes of a preset file with `body` merged over a valid tritone file.
fn file_with(body: Value) -> Vec<u8> {
    let mut file = json!({"photoCraftDuotonePreset": 1, "name": "Warm Tritone", "type": "tritone", "inks": tritone_inks()});
    for (k, v) in body.as_object().expect("an object") {
        file[k] = v.clone();
    }
    serde_json::to_vec(&file).expect("json")
}

fn b64(bytes: &[u8]) -> String {
    photocraft_paint::tile::b64_encode(bytes)
}

#[test]
fn a_preset_round_trips_through_its_file_bytes() {
    let bytes = to_bytes(&tritone()).expect("bytes");
    let text = String::from_utf8(bytes.clone()).expect("utf-8");
    assert!(text.contains("\"photoCraftDuotonePreset\": 1"), "{text}");
    assert_eq!(from_bytes(&bytes).expect("reads back"), tritone());
}

#[test]
fn a_file_is_read_in_the_commands_own_form() {
    let inks = json!([
        {"name": " Black ", "color": "#FF8000", "curve": [[100, 100], [0, 0], [33.333, 40]]},
    ]);
    let preset = from_bytes(&file_with(json!({"type": "monotone", "inks": inks}))).expect("reads");
    assert_eq!(preset.inks, json!([{"name": "Black", "color": "#ff8000", "curve": [[0.0, 0.0], [33.3, 40.0], [100.0, 100.0]]}]));
}

#[test]
fn damaged_or_foreign_files_are_refused_with_a_reason() {
    let inks = tritone_inks();
    let mut one_missing = inks.clone();
    one_missing.as_array_mut().unwrap().pop();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", Vec::new()),
        ("not JSON", b"not a preset".to_vec()),
        ("truncated", file_with(json!({}))[..40].to_vec()),
        ("a curve preset", br#"{"photoCraftCurvePreset":1,"name":"x","curves":{"points":[[0,0],[255,255]]}}"#.to_vec()),
        ("another version", file_with(json!({"photoCraftDuotonePreset": 99}))),
        ("unknown type", file_with(json!({"type": "pentatone"}))),
        ("type not a string", file_with(json!({"type": 3}))),
        ("fewer inks than the type", file_with(json!({"inks": one_missing}))),
        ("more inks than the type", file_with(json!({"type": "duotone"}))),
        ("no inks", file_with(json!({"type": "monotone", "inks": []}))),
        ("five inks", file_with(json!({"type": "quadtone", "inks": [inks[0], inks[1], inks[2], inks[0], inks[1]]}))),
        ("inks not a list", file_with(json!({"inks": {"name": "Black"}}))),
        ("an ink without a name", file_with(json!({"type": "monotone", "inks": [{"color": "#000000", "curve": [[0, 0], [100, 100]]}]}))),
        ("a blank name", file_with(json!({"type": "monotone", "inks": [{"name": "  ", "color": "#000000", "curve": [[0, 0], [100, 100]]}]}))),
        ("an ink without a colour", file_with(json!({"type": "monotone", "inks": [{"name": "Black", "curve": [[0, 0], [100, 100]]}]}))),
        ("a colour not #rrggbb", file_with(json!({"type": "monotone", "inks": [{"name": "Black", "color": "black", "curve": [[0, 0], [100, 100]]}]}))),
        ("a short colour", file_with(json!({"type": "monotone", "inks": [{"name": "Black", "color": "#000", "curve": [[0, 0], [100, 100]]}]}))),
        ("an ink without a curve", file_with(json!({"type": "monotone", "inks": [{"name": "Black", "color": "#000000"}]}))),
        ("a one-point curve", file_with(json!({"type": "monotone", "inks": [{"name": "Black", "color": "#000000", "curve": [[0, 0]]}]}))),
        ("a point past 100", file_with(json!({"type": "monotone", "inks": [{"name": "Black", "color": "#000000", "curve": [[0, 0], [100, 120]]}]}))),
        ("a negative point", file_with(json!({"type": "monotone", "inks": [{"name": "Black", "color": "#000000", "curve": [[-1, 0], [100, 100]]}]}))),
        ("a huge number", br##"{"photoCraftDuotonePreset":1,"type":"monotone","inks":[{"name":"B","color":"#000000","curve":[[0,0],[1e39,100]]}]}"##.to_vec()),
        ("a point not a pair", file_with(json!({"type": "monotone", "inks": [{"name": "Black", "color": "#000000", "curve": [[0, 0], [50, 50, 50]]}]}))),
        ("a point of text", file_with(json!({"type": "monotone", "inks": [{"name": "Black", "color": "#000000", "curve": [[0, 0], ["a", "b"]]}]}))),
        ("too large", {
            let mut big = file_with(json!({}));
            big.resize(MAX_FILE_BYTES as usize + 1, b' ');
            big
        }),
    ];
    for (what, bytes) in cases {
        assert!(from_bytes(&bytes).is_err(), "{what} must be refused");
    }
}

#[test]
fn a_saved_list_keeps_its_good_entries_and_skips_the_bad_ones() {
    let saved = json!([
        {"name": "A", "type": "tritone", "inks": tritone_inks()},
        {"name": "Bad", "type": "duotone", "inks": tritone_inks()},
        {"name": "", "type": "tritone", "inks": tritone_inks()},
        "junk",
        {"name": "A", "type": "tritone", "inks": tritone_inks()},
    ]);
    let names: Vec<String> = duotone::from_json(&saved).into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["A", "A 2"]);
}

#[test]
fn save_adds_the_preset_and_it_survives_the_preferences_round_trip() {
    let mut s = crate::session();
    let out = s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": "Warm"})).expect("saves");
    assert_eq!(out["name"], "Warm");
    assert_eq!(out["current"], "Warm");
    assert!(out["data"].as_str().is_some(), "answers with the bytes when no path is given");
    let saved = s.presets().to_saved_json(&s);
    let mut t = crate::session();
    t.load_saved_presets_json(saved);
    let list = t.execute("duotone.presets.list", json!({})).expect("lists");
    assert_eq!(list["count"], 1);
    assert_eq!(list["presets"][0], json!({"name": "Warm", "type": "tritone", "inks": tritone_inks()}));
    assert_eq!(list["shipped"], json!([]));
    assert_eq!(list["default"]["type"], "monotone");
}

#[test]
fn save_without_recording_leaves_the_list_alone() {
    let mut s = crate::session();
    let out = s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": "Warm", "record": false})).expect("answers");
    assert!(out["data"].as_str().is_some());
    assert!(s.presets().duotone_presets.is_empty());
}

#[test]
fn save_to_a_path_writes_the_file_and_load_reads_it_back() {
    let d = dir("save-load");
    let path = d.join("Sepia.pcduo");
    let mut s = crate::session();
    let out = s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "path": path.to_string_lossy()})).expect("saves");
    assert_eq!(out["name"], "Sepia", "named after the file");
    let mut t = crate::session();
    let loaded = t.execute("duotone.presets.load", json!({"path": path.to_string_lossy()})).expect("loads");
    assert_eq!((loaded["name"].clone(), loaded["type"].clone(), loaded["inks"].clone()), (json!("Sepia"), json!("tritone"), tritone_inks()));
    assert_eq!(loaded["current"], "Sepia");
    let again = t.execute("duotone.presets.load", json!({"data": b64(&std::fs::read(&path).unwrap())})).expect("loads twice");
    assert_eq!(again["name"], "Sepia 2", "a taken name is made unique");
}

#[test]
fn a_save_that_cannot_write_leaves_no_preset() {
    let d = dir("unwritable");
    // A folder that is a file: nothing can be written under it.
    let blocker = d.join("a-file");
    std::fs::write(&blocker, b"x").unwrap();
    let path = blocker.join("x.pcduo");
    let mut s = crate::session();
    assert!(s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "path": path.to_string_lossy()})).is_err());
    assert!(s.presets().duotone_presets.is_empty());
}

#[test]
fn a_refused_load_changes_nothing() {
    let mut s = crate::session();
    s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": "Kept"})).unwrap();
    for data in [b64(b""), b64(b"{}"), b64(&file_with(json!({"type": "duotone"}))), "%%%".to_string()] {
        assert!(s.execute("duotone.presets.load", json!({"data": data})).is_err(), "{data}");
    }
    let list = s.execute("duotone.presets.list", json!({})).unwrap();
    assert_eq!((list["count"].clone(), list["current"].clone()), (json!(1), json!("Kept")));
}

#[test]
fn delete_drops_the_preset_and_clears_the_current_one() {
    let mut s = crate::session();
    s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": "A"})).unwrap();
    s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": "B"})).unwrap();
    let out = s.execute("duotone.presets.delete", json!({"name": "A"})).unwrap();
    assert_eq!((out["deleted"].clone(), out["current"].clone()), (json!("A"), json!("B")), "another preset stays current");
    let out = s.execute("duotone.presets.delete", json!({})).unwrap();
    assert_eq!((out["deleted"].clone(), out["count"].clone(), out["current"].clone()), (json!("B"), json!(0), Value::Null));
    let saved = s.presets().to_saved_json(&s);
    let mut t = crate::session();
    t.load_saved_presets_json(saved);
    assert_eq!(t.execute("duotone.presets.list", json!({})).unwrap()["count"], 0, "gone after a restart too");
}

#[test]
fn bad_params_are_errors_not_panics() {
    let mut s = crate::session();
    let inks = tritone_inks();
    for p in [
        json!({}),
        json!({"type": "tritone"}),
        json!({"inks": inks}),
        json!({"type": "tritone", "inks": inks, "name": 3}),
        json!({"type": "tritone", "inks": inks, "name": "  "}),
        json!({"type": "tritone", "inks": inks, "path": 7}),
        json!({"type": "tritone", "inks": inks, "record": "yes"}),
        json!({"type": "duotone", "inks": inks}),
        json!({"type": null, "inks": inks}),
    ] {
        assert!(s.execute("duotone.presets.save", p.clone()).is_err(), "save {p}");
    }
    for p in [json!({}), json!({"data": 5}), json!({"path": 5}), json!({"path": "/no/such/file.pcduo"})] {
        assert!(s.execute("duotone.presets.load", p.clone()).is_err(), "load {p}");
    }
    for p in [json!({}), json!({"name": 5}), json!({"name": "nobody"})] {
        assert!(s.execute("duotone.presets.delete", p.clone()).is_err(), "delete {p}");
    }
    assert!(s.presets().duotone_presets.is_empty());
}

#[test]
fn the_list_stops_at_its_cap() {
    let mut s = crate::session();
    let preset = tritone();
    s.presets_mut().duotone_presets = (0..duotone::MAX_PRESETS).map(|i| DuotonePreset { name: format!("P{i}"), ..preset.clone() }).collect();
    assert!(s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "record": false})).is_err());
    assert!(s.execute("duotone.presets.load", json!({"data": b64(&to_bytes(&preset).unwrap())})).is_err());
    assert_eq!(s.presets().duotone_presets.len(), duotone::MAX_PRESETS);
}

#[test]
fn a_preview_with_a_path_writes_no_file() {
    let path = dir("preview").join("x.pcduo");
    let mut s = crate::session();
    let out = s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "path": path.to_string_lossy(), "record": false})).unwrap();
    assert!(out["data"].as_str().is_some(), "answers with the bytes: {out}");
    assert!(!path.exists(), "no file written");
    assert!(s.presets().duotone_presets.is_empty());
}

#[test]
fn a_clipped_name_keeps_no_trailing_space_and_can_be_deleted_by_name() {
    let long = format!("{} b", "a".repeat(254));
    let mut s = crate::session();
    let out = s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": long})).unwrap();
    let name = out["name"].as_str().unwrap().to_string();
    assert_eq!(name, "a".repeat(254));
    s.execute("duotone.presets.delete", json!({"name": name})).unwrap();
    assert!(s.presets().duotone_presets.is_empty());
}
