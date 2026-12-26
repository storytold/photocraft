//! A repeated import of the same swatch or gradient file numbers the new group "<name> 2",
//! "<name> 3", as brushes do (#30940). Cases the issue marks "not measured" keep their numbering.

use crate::presets::PresetsExt;
use craft_psd::ase::{AseColor, AseEntry, AseFile, AseKind, AseSwatch};
use craft_psd::grd::{GrdColor, GrdGradient, GrdStop};
use photocraft_paint::tile::b64_encode;
use serde_json::{Value, json};

fn gpl() -> String {
    b64_encode(b"GIMP Palette\nName: e\n#\n255 0 0 Red\n0 0 255 Blue\n")
}

fn grd() -> String {
    let stop = |location: f32, color| GrdStop { location, midpoint: 0.5, color };
    let g =
        GrdGradient { name: "Sunset".into(), stops: vec![stop(0.0, GrdColor::Foreground), stop(1.0, GrdColor::Rgb([1.0, 0.0, 0.0]))], ..Default::default() };
    b64_encode(&craft_psd::grd::write(&[g]))
}

fn groups(s: &crate::Session) -> Vec<String> {
    s.presets().swatches.iter().map(|g| g.name.clone()).collect()
}

fn ase(names: &[&str]) -> String {
    let paper = AseSwatch { name: "Paper".into(), color: AseColor::Gray(1.0), kind: AseKind::Process };
    let entries = names.iter().map(|n| AseEntry::Group { name: (*n).into(), swatches: vec![paper.clone()] }).collect();
    b64_encode(&craft_psd::ase::write(&AseFile { entries }).unwrap())
}

fn names(r: &Value) -> Vec<String> {
    r["groups"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
}

#[test]
fn a_repeated_swatch_import_numbers_the_group_from_2() {
    let mut s = crate::session();
    let data = gpl();
    let before = groups(&s);
    for expected in ["e", "e 2", "e 3"] {
        let r = s.execute("swatches.import", json!({"data": data, "group": "e", "format": "gpl"})).unwrap();
        assert_eq!(names(&r), [expected]);
    }
    let after = groups(&s);
    assert_eq!(after[..before.len()], before[..], "groups that exist keep their names");
    assert_eq!(after[before.len()..], ["e", "e 2", "e 3"], "each new group goes to the end");
}

#[test]
fn a_taken_swatch_group_number_is_skipped() {
    let mut s = crate::session();
    for name in ["e", "e 2"] {
        s.execute("swatches.newGroup", json!({"name": name})).unwrap();
    }
    let r = s.execute("swatches.import", json!({"data": gpl(), "group": "e", "format": "gpl"})).unwrap();
    assert_eq!(names(&r), ["e 3"]);
}

#[test]
fn a_repeated_gradient_import_numbers_the_group_from_2() {
    let mut s = crate::session();
    let data = grd();
    let before: Vec<String> = s.presets().gradients.iter().map(|g| g.name.clone()).collect();
    for expected in ["g", "g 2", "g 3"] {
        let r = s.execute("gradient.presets.importGrd", json!({"data": data, "group": "g"})).unwrap();
        assert_eq!(r["group"], expected);
    }
    let after: Vec<String> = s.presets().gradients.iter().map(|g| g.name.clone()).collect();
    assert_eq!(after[..before.len()], before[..]);
    assert_eq!(after[before.len()..], ["g", "g 2", "g 3"]);
}

#[test]
fn a_taken_gradient_group_number_is_skipped() {
    let mut s = crate::session();
    let data = grd();
    for group in ["g", "g 2"] {
        s.execute("gradient.presets.importGrd", json!({"data": data, "group": group})).unwrap();
    }
    let r = s.execute("gradient.presets.importGrd", json!({"data": data, "group": "g"})).unwrap();
    assert_eq!(r["group"], "g 3");
}

/// Not measured: a file with several groups of one name. With no such group in the library the
/// numbering is the same before and after the fix.
#[test]
fn groups_repeated_inside_one_file_keep_their_numbering() {
    let mut s = crate::session();
    let r = s.execute("swatches.import", json!({"data": ase(&["Ink", "Ink", "Ink"])})).unwrap();
    assert_eq!(names(&r), ["Ink", "Ink 1", "Ink 2"]);
}

/// Not measured: New Group in the panel keeps its numbering ("Mine 1").
#[test]
fn new_group_in_the_panel_keeps_its_numbering() {
    let mut s = crate::session();
    s.execute("swatches.newGroup", json!({"name": "Mine"})).unwrap();
    let r = s.execute("swatches.newGroup", json!({"name": "Mine"})).unwrap();
    assert_eq!(r["group"], "Mine 1");
}

/// `replace` drops the same-named group, so the original name is free again.
#[test]
fn replace_keeps_the_original_name() {
    let mut s = crate::session();
    let data = grd();
    s.execute("gradient.presets.importGrd", json!({"data": data, "group": "g"})).unwrap();
    let r = s.execute("gradient.presets.importGrd", json!({"data": data, "group": "g", "replace": true})).unwrap();
    assert_eq!(r["group"], "g");
}
