//! #26030: the Preset Manager's Contours › Load… and Save Set…, without the window. Load… appends a file's contours
//! with names already taken kept as copies; Save Set… writes only the contours it names, standard ones included, and
//! loading that file back adds exactly those; a damaged file is an error and changes nothing.

use serde_json::{Value, json};

use crate::Session;

const LOAD: &str = "layer.layerStyle.contours.load";
const SAVE: &str = "layer.layerStyle.contours.save";

fn with_user_contours(user: &[&str]) -> Session {
    let mut s = crate::session();
    for (at, name) in user.iter().enumerate() {
        // Each contour its own curve, so a contour saved under another name would show.
        let mid = 0.2 + 0.1 * at as f64;
        let contour = json!({"name": name, "points": [[0.0, 0.0], [0.5, mid], [1.0, 1.0]], "corners": [false, false, false]});
        s.execute("layer.layerStyle.contours.new", json!({"contour": contour, "name": name})).unwrap();
    }
    s
}

/// The user contours as the contour pickers list them: (name, curve object).
fn user_contours(s: &mut Session) -> Vec<(String, Value)> {
    let v = s.execute("layer.layerStyle.contours.list", json!({})).unwrap();
    v["contours"].as_array().unwrap().iter().map(|c| (c["name"].as_str().unwrap().to_string(), c["contour"]["points"].clone())).collect()
}

fn names(s: &mut Session) -> Vec<String> {
    user_contours(s).into_iter().map(|(name, _)| name).collect()
}

/// The base64 `.shc` file Save Set… writes for `selected`.
fn saved(s: &mut Session, selected: &[&str]) -> Value {
    s.execute(SAVE, json!({"names": selected})).unwrap()["data"].clone()
}

#[test]
fn load_appends_the_files_contours_and_keeps_taken_names_as_copies() {
    let mut source = with_user_contours(&["Hill", "Valley"]);
    let file = saved(&mut source, &["Hill", "Valley"]);
    let mut s = with_user_contours(&["Hill"]);
    s.execute(LOAD, json!({"data": file})).unwrap();
    let after = names(&mut s);
    assert_eq!(after.len(), 3, "both contours are added to the one there was: {after:?}");
    assert_eq!(after[0], "Hill", "the contours already there stay first");
    assert!(after[1].starts_with("Hill") && after[1] != "Hill", "the taken name is kept as a copy: {after:?}");
    assert_eq!(after[2], "Valley");
    // The manager's Contours list shows them after the standard contours.
    let listed: Vec<String> =
        serde_json::from_value(s.execute("edit.presets.presetManager", json!({"kind": "contours"})).unwrap()["contours"].clone()).unwrap();
    assert_eq!(listed[listed.len() - 3..], after[..]);
}

#[test]
fn save_set_writes_only_the_selected_contours_and_loading_it_adds_exactly_those() {
    let mut s = with_user_contours(&["Hill", "Valley", "Ridge"]);
    // Every contour as a file stores it (the file rounds the points), to compare the selected ones with.
    let everything = saved(&mut s, &["Hill", "Valley", "Ridge"]);
    let mut all = crate::session();
    all.execute(LOAD, json!({"data": everything})).unwrap();
    let all = user_contours(&mut all);
    let file = saved(&mut s, &["Hill", "Ridge"]);
    let mut fresh = crate::session();
    fresh.execute(LOAD, json!({"data": file})).unwrap();
    assert_eq!(user_contours(&mut fresh), vec![all[0].clone(), all[2].clone()], "the two selected contours, with their own curves");

    // A selected standard contour is written too.
    let file = saved(&mut s, &["Gaussian", "Valley"]);
    let mut fresh = crate::session();
    fresh.execute(LOAD, json!({"data": file})).unwrap();
    let loaded = names(&mut fresh);
    assert_eq!(loaded.len(), 2, "{loaded:?}");
    assert!(loaded[0].starts_with("Gaussian") && loaded[1] == "Valley", "{loaded:?}");

    // A name that is no contour is an error.
    assert!(s.execute(SAVE, json!({"names": ["Nowhere"]})).is_err());
}

#[test]
fn a_damaged_file_is_an_error_and_changes_nothing() {
    let mut source = with_user_contours(&["Hill", "Valley"]);
    let file = saved(&mut source, &["Hill", "Valley"]);
    let bytes = photocraft_paint::tile::b64_decode(file.as_str().unwrap()).unwrap();
    let mut s = with_user_contours(&["Mine"]);
    let before = user_contours(&mut s);
    for cut in [bytes.len() / 2, 3, 0] {
        let truncated = photocraft_paint::tile::b64_encode(&bytes[..cut]);
        assert!(s.execute(LOAD, json!({"data": truncated})).is_err(), "cut at {cut}");
    }
    assert!(s.execute(LOAD, json!({"data": photocraft_paint::tile::b64_encode(b"not a contour file at all")})).is_err());
    assert_eq!(user_contours(&mut s), before, "the library is as it was");
}
