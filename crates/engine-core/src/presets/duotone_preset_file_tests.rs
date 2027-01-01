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

/// A preset that would write a file `from_bytes` refuses is refused, a preview included, and no file is written.
#[test]
fn a_preset_too_large_to_load_is_refused_before_anything_is_written() {
    let path = dir("too-large").join("big.pcduo");
    let long = "x".repeat(MAX_FILE_BYTES as usize + 1);
    let inks = json!([{"name": long, "color": "#000000", "curve": [[0, 0], [100, 100]]}]);
    let mut s = crate::session();
    for record in [true, false] {
        let p = json!({"type": "monotone", "inks": inks, "path": path.to_string_lossy(), "record": record});
        let refused = s.execute("duotone.presets.save", p).expect_err("too large").to_string();
        assert!(refused.contains("larger than"), "record {record}: the size check refuses it: {refused}");
        assert!(s.execute("duotone.presets.save", json!({"type": "monotone", "inks": inks, "record": record})).is_err(), "record {record}, no path");
    }
    assert!(!path.exists(), "no file written");
    assert!(s.presets().duotone_presets.is_empty());
}

/// A unique name stays within the limit, so it reads the same after the list is read back; Default and Custom are the
/// list's own entries, and a user preset of that name is numbered.
#[test]
fn a_made_unique_name_fits_the_limit_and_survives_a_restart() {
    let long = "a".repeat(255);
    let mut s = crate::session();
    for name in [long.as_str(), long.as_str(), "Default", "Custom"] {
        s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": name})).unwrap();
    }
    let names: Vec<String> = s.presets().duotone_presets.iter().map(|p| p.name.clone()).collect();
    assert!(names.iter().all(|n| n.chars().count() <= 255), "{names:?}");
    assert!(names[2].starts_with("Default") && names[2] != "Default", "{names:?}");
    assert!(names[3].starts_with("Custom") && names[3] != "Custom", "{names:?}");
    let mut t = crate::session();
    t.load_saved_presets_json(s.presets().to_saved_json(&s));
    let again: Vec<String> = t.presets().duotone_presets.iter().map(|p| p.name.clone()).collect();
    assert_eq!(again, names, "the names are the same after a restart");
}

/// The file holds the name it was asked for; only the list entry is numbered.
#[test]
fn a_file_saved_under_a_listed_name_keeps_that_name() {
    let path = dir("listed-name").join("Warm.pcduo");
    let mut s = crate::session();
    s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": "Warm"})).unwrap();
    let out = s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "path": path.to_string_lossy()})).unwrap();
    assert_eq!(out["name"], "Warm 2", "the list entry is numbered");
    assert_eq!(from_bytes(&std::fs::read(&path).unwrap()).unwrap().name, "Warm", "the file says what the user named it");
}

/// A host that sends a file's bytes as `data` names a preset that has no name after the file.
#[test]
fn a_nameless_file_sent_as_data_takes_the_name_given() {
    let nameless = file_with(json!({"name": null}));
    let mut s = crate::session();
    let loaded = s.execute("duotone.presets.load", json!({"data": b64(&nameless), "name": "Sepia"})).unwrap();
    assert_eq!(loaded["name"], "Sepia");
    let other = s.execute("duotone.presets.load", json!({"data": b64(&file_with(json!({"name": "Own"}))), "name": "Sepia"})).unwrap();
    assert_eq!(other["name"], "Own", "a name in the file wins");
    let bad = s.execute("duotone.presets.load", json!({"data": b64(&file_with(json!({"name": "Own"}))), "name": 3}));
    assert!(bad.is_err(), "a `name` that is not text is refused whatever the file holds");
}

/// A damaged file is reported as a file problem, not as a parameter error of a command.
#[test]
fn a_damaged_file_is_worded_as_a_file_problem() {
    for bytes in [Vec::new(), b"not a preset".to_vec(), file_with(json!({"photoCraftDuotonePreset": 99})), file_with(json!({"type": "duotone"}))] {
        let message = from_bytes(&bytes).unwrap_err().to_string();
        assert!(message.contains("not a duotone preset file"), "{message}");
        assert!(!message.contains("invalid parameters"), "{message}");
    }
}

/// Entries that are skipped do not use up places of the cap.
#[test]
fn bad_entries_do_not_count_against_the_cap() {
    let good = json!({"name": "Good", "type": "tritone", "inks": tritone_inks()});
    let mut saved: Vec<Value> = (0..duotone::MAX_PRESETS).map(|_| json!("junk")).collect();
    saved.push(good);
    let list = duotone::from_json(&Value::Array(saved));
    assert_eq!(list.len(), 1);
}

/// A preview keeps nothing: no step in the action being recorded. The real save does.
#[test]
fn a_preview_is_not_a_step_of_the_recorded_action() {
    use crate::actions_cmds::ActionsExt;
    let mut s = crate::session();
    s.execute("actions.record", json!({"name": "Tone"})).unwrap();
    s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": "Preview", "record": false})).unwrap();
    s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": "Real"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let list = &s.actions().list;
    let tone = (0..64).find_map(|i| list.action(i).filter(|a| a.name == "Tone")).expect("recorded");
    let names: Vec<&str> = tone.steps.iter().filter_map(|step| step.params.get("name").and_then(Value::as_str)).collect();
    assert_eq!(names, ["Real"], "only the save that changed the list");
}

/// The preset commands touch no document: a floating piece stays floating, with no History step.
#[test]
fn the_preset_commands_leave_a_floating_piece_floating() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 2})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    s.execute("duotone.presets.list", json!({})).unwrap();
    s.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": "A"})).unwrap();
    assert!(s.execute("duotone.presets.save", json!({"type": "duotone", "inks": tritone_inks()})).is_err(), "a refused save");
    s.execute("duotone.presets.load", json!({"data": b64(&to_bytes(&tritone()).unwrap())})).unwrap();
    s.execute("duotone.presets.delete", json!({"name": "A"})).unwrap();
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert_eq!(st.history.past_len(), steps, "no History step");
}

/// A preset that loads from a compact file close to the limit can be saved again: the indented form would be over it.
#[test]
fn a_preset_that_loads_from_a_compact_file_can_be_saved_again() {
    let curve: Vec<Value> = (0..=200).map(|i| json!([f64::from(i) / 2.0, f64::from(i) / 2.0])).collect();
    let file =
        |name: &str| json!({"photoCraftDuotonePreset": 1, "name": "Big", "type": "monotone", "inks": [{"name": name, "color": "#000000", "curve": curve}]});
    let empty = serde_json::to_vec(&file("")).unwrap().len();
    let near = serde_json::to_vec(&file(&"x".repeat(MAX_FILE_BYTES as usize - empty - 200))).unwrap();
    assert!((near.len() as u64) < MAX_FILE_BYTES);
    let preset = from_bytes(&near).expect("a compact file under the limit loads");
    let indented = serde_json::to_vec_pretty(&serde_json::from_slice::<Value>(&near).unwrap()).unwrap();
    assert!(indented.len() as u64 > MAX_FILE_BYTES, "the indented form is over the limit");
    let written = to_bytes(&preset).expect("and is written again");
    assert!(written.len() as u64 <= MAX_FILE_BYTES);
    assert!(from_bytes(&written).is_ok(), "what is written loads");
}
