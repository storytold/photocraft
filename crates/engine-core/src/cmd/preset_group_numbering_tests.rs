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

/// Not measured: a file with several groups of one name keeps today's numbering, also when the
/// name clashes with a library group too (the numbers start at 1 for such a file).
#[test]
fn repeated_names_in_one_file_keep_their_numbering_beside_a_library_clash() {
    let mut s = crate::session();
    for name in ["Brand", "Brand 2"] {
        s.execute("swatches.newGroup", json!({"name": name})).unwrap();
    }
    let r = s.execute("swatches.import", json!({"data": ase(&["Brand", "Brand", "Brand", "Brand 1"])})).unwrap();
    assert_eq!(names(&r), ["Brand 1", "Brand 3", "Brand 4", "Brand 1 1"]);
}

/// A file whose group names are all distinct numbers a clash with the library from 2.
#[test]
fn distinct_names_in_one_file_number_a_library_clash_from_2() {
    let mut s = crate::session();
    s.execute("swatches.newGroup", json!({"name": "Brand"})).unwrap();
    let r = s.execute("swatches.import", json!({"data": ase(&["Brand", "Paper"])})).unwrap();
    assert_eq!(names(&r), ["Brand 2", "Paper"]);
}

/// Review of #33772: a file's own "Brand 2" keeps its name when its "Brand" clashes with the
/// library; that one takes the next number free in both.
#[test]
fn a_files_own_numbered_group_keeps_its_name() {
    let mut s = crate::session();
    s.execute("swatches.newGroup", json!({"name": "Brand"})).unwrap();
    let r = s.execute("swatches.import", json!({"data": ase(&["Brand", "Brand 2"])})).unwrap();
    assert_eq!(names(&r), ["Brand 3", "Brand 2"]);
}

/// The numbered name stays within the name limit, so `swatches.renameGroup` and
/// `swatches.deleteGroup` can address it.
#[test]
fn a_numbered_group_name_stays_within_the_name_limit() {
    let mut s = crate::session();
    let base = "b".repeat(253);
    s.execute("swatches.newGroup", json!({"name": base})).unwrap();
    for i in 2..=9 {
        s.execute("swatches.newGroup", json!({"name": format!("{base} {i}")})).unwrap();
    }
    let r = s.execute("swatches.import", json!({"data": ase(&[&base])})).unwrap();
    let got = names(&r);
    assert_eq!(got.len(), 1);
    assert!(got[0].chars().count() <= crate::swatch_cmds::MAX_NAME, "{} characters", got[0].chars().count());
    assert!(got[0].ends_with(" 10") && !groups(&s)[..groups(&s).len() - 1].contains(&got[0]));
    s.execute("swatches.deleteGroup", json!({"group": got[0]})).unwrap();
}
