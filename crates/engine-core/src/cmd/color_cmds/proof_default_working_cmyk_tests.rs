//! #30841: a document without a proof setup of its own is proofed with the working CMYK of Color Settings.

use super::*;
use crate::prefs::SavedPrefsExt;

const FOGRA39: &str = "coated-fogra39";

fn new_document(s: &mut Session) -> DocId {
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "#0000ff"})).unwrap();
    s.active().unwrap().doc.id
}

fn set_working_cmyk(s: &mut Session, spec: &str) {
    s.execute("edit.colorSettings", json!({"workingCmyk": spec})).unwrap();
}

fn reported(s: &mut Session, command: &str) -> Value {
    // The simulated proofs take no parameters and are always switched on.
    let params = if command.starts_with("view.proofSetup.") { json!({}) } else { json!({"on": true}) };
    s.execute(command, params).unwrap()["profile"].clone()
}

fn description(profile: Builtin) -> Value {
    json!(profile.profile().description)
}

#[test]
fn a_document_without_a_setup_is_proofed_with_the_working_cmyk() {
    for command in ["view.gamutWarning", "view.proofColors"] {
        let mut s = crate::session();
        set_working_cmyk(&mut s, FOGRA39);
        let id = new_document(&mut s);
        let before = s.color().proof(id).setup;
        assert_eq!(before.profile.description, Builtin::CoatedFogra39.profile().description, "read before any command");
        assert_eq!((before.intent, before.bpc), (Intent::RelativeColorimetric, true));
        assert_eq!(reported(&mut s, command), description(Builtin::CoatedFogra39), "{command}");
    }
}

#[test]
fn the_default_settings_keep_the_built_in_profile() {
    let mut s = crate::session();
    let id = new_document(&mut s);
    assert_eq!(s.color().proof(id).setup, ProofSetup::default());
    assert_eq!(reported(&mut s, "view.gamutWarning"), description(Builtin::CoatedCmyk));
}

/// The UI reads the state on every frame: the profile is shared, not made again.
#[test]
fn reading_the_state_again_shares_the_profile() {
    let mut s = crate::session();
    set_working_cmyk(&mut s, FOGRA39);
    let id = new_document(&mut s);
    assert!(Arc::ptr_eq(&s.color().proof(id).setup.profile, &s.color().proof(id).setup.profile));
}

/// Open documents keep their proof profile when the working CMYK changes, also one that was never proofed.
#[test]
fn an_open_document_keeps_its_profile_when_color_settings_change() {
    let mut s = crate::session();
    new_document(&mut s);
    s.execute("view.proofSetup", json!({"profile": "coated-cmyk"})).unwrap();
    new_document(&mut s);
    s.execute("view.proofColors", json!({"on": true})).unwrap();
    new_document(&mut s);
    set_working_cmyk(&mut s, FOGRA39);
    for document in 0..3 {
        s.set_active(document);
        assert_eq!(reported(&mut s, "view.proofColors"), description(Builtin::CoatedCmyk), "document {document}");
    }
    new_document(&mut s);
    assert_eq!(reported(&mut s, "view.proofColors"), description(Builtin::CoatedFogra39));
    s.execute("prefs.reset", json!({"path": "colorSettings"})).unwrap();
    assert_eq!(reported(&mut s, "view.proofColors"), description(Builtin::CoatedFogra39), "a reset is a change too");
}

/// Automation that changes the setting reads no file, and an open document keeps the file's profile it was shown with.
#[test]
fn an_open_document_keeps_a_file_profile_when_automation_changes_the_setting() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("working.icc");
    std::fs::write(&file, Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
    let mut s = crate::session();
    s.color_mut().settings.working_cmyk = file.to_string_lossy().into_owned();
    let id = new_document(&mut s);
    let shown = s.color().proof(id).setup.profile;
    s.authorize = Some(|_, _| Ok(()));
    set_working_cmyk(&mut s, "coated-cmyk");
    assert_eq!(s.color().proof(id).setup.profile.description, shown.description);
}

/// A file that is no CMYK profile is not read again on every frame, and a usable one in its place is noticed.
#[test]
fn an_unusable_working_file_is_read_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("working.icc");
    std::fs::write(&file, Builtin::Srgb.profile().to_bytes().as_slice()).unwrap();
    let mut s = crate::session();
    s.color_mut().settings.working_cmyk = file.to_string_lossy().into_owned();
    let id = new_document(&mut s);
    assert_eq!(s.color().proof(id).setup.profile.description, Builtin::CoatedCmyk.profile().description);
    assert!(s.color().working_cmyk.lock().unwrap().is_some(), "the profile that stands in is kept");
    std::fs::write(&file, Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
    assert_eq!(s.color().proof(id).setup.profile.description, Builtin::CoatedFogra39.profile().description);
}

/// Choosing a built-in profile needs no working space at all.
#[test]
fn a_chosen_profile_does_not_read_the_working_file_in_automation() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("working.icc");
    std::fs::write(&file, Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
    let mut s = crate::session();
    s.color_mut().settings.working_cmyk = file.to_string_lossy().into_owned();
    new_document(&mut s);
    s.authorize = Some(|_, _| Ok(()));
    s.execute("view.proofSetup", json!({"profile": "coated-cmyk"})).unwrap();
    assert!(s.color().working_cmyk.lock().unwrap().is_none());
}

#[test]
fn a_chosen_profile_does_not_read_the_working_file_outside_automation() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("working.icc");
    std::fs::write(&file, Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
    let mut s = crate::session();
    s.color_mut().settings.working_cmyk = file.to_string_lossy().into_owned();
    new_document(&mut s);
    s.execute("view.proofSetup", json!({"profile": "coated-cmyk"})).unwrap();
    assert!(s.color().working_cmyk.lock().unwrap().is_none());
}

/// A built-in's alias may hold a path separator: it is still the built-in, and nothing on disk is asked about it.
#[test]
fn an_alias_with_a_separator_is_not_a_file() {
    let alias = "coated/fogra39";
    assert!(!spec_is_path(alias));
    let mut s = crate::session();
    s.color_mut().settings.working_cmyk = alias.into();
    new_document(&mut s);
    s.authorize = Some(|_, _| Ok(()));
    assert_eq!(reported(&mut s, "view.proofColors"), description(Builtin::CoatedFogra39));
}

/// A native file keeps its document id: closed and opened again, it starts with the working CMYK of now.
#[test]
fn a_reopened_document_starts_with_the_new_working_cmyk() {
    let mut s = crate::session();
    let id = new_document(&mut s);
    let file = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    set_working_cmyk(&mut s, FOGRA39);
    s.close(0);
    s.add_document(photocraft_format::load_from_bytes(&file).unwrap(), None);
    assert_eq!(s.active().unwrap().doc.id, id, "the file holds its id");
    assert_eq!(reported(&mut s, "view.proofColors"), description(Builtin::CoatedFogra39));
}

/// The settings store merges another window's save into this one: an untouched open document keeps its profile.
#[test]
fn an_open_document_keeps_its_profile_when_merged_settings_arrive() {
    let mut s = crate::session();
    let id = new_document(&mut s);
    let mut merged = s.saved_prefs();
    merged.color_settings.working_cmyk = FOGRA39.into();
    s.set_saved_prefs(merged);
    assert_eq!(s.color().proof(id).setup, ProofSetup::default());
    let later = new_document(&mut s);
    assert_eq!(s.color().proof(later).setup.profile.description, Builtin::CoatedFogra39.profile().description);
}

/// A file that can't be read for a moment is tried again, though its stamp stays the same.
#[test]
fn a_working_file_that_could_not_be_read_is_tried_again() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("working.icc");
    // A folder has a stamp too, and reading it fails.
    std::fs::create_dir(&file).unwrap();
    let mut s = crate::session();
    s.color_mut().settings.working_cmyk = file.to_string_lossy().into_owned();
    let id = new_document(&mut s);
    assert_eq!(s.color().proof(id).setup.profile.description, Builtin::CoatedCmyk.profile().description);
    assert!(s.color().working_cmyk.lock().unwrap().is_none(), "nothing is kept");
}

/// Automation holds directory capabilities, which do not cover a working space stored as a file.
#[test]
fn automation_does_not_read_a_working_cmyk_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("working.icc");
    std::fs::write(&file, Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
    for (automated, expected) in [(false, Builtin::CoatedFogra39), (true, Builtin::CoatedCmyk)] {
        for command in ["view.gamutWarning", "view.proofColors", "view.proofSetup.colorBlindnessProtanopia", "view.proofSetup.workingCyanPlate"] {
            let mut s = crate::session();
            s.color_mut().settings.working_cmyk = file.to_string_lossy().into_owned();
            new_document(&mut s);
            if automated {
                s.authorize = Some(|_, _| Ok(()));
            }
            // Color Range asks for the same proof, without making a state of its own.
            s.execute("select.colorRange", json!({"select": "outOfGamut"})).unwrap();
            assert_eq!(reported(&mut s, command), description(expected), "{command}, automated: {automated}");
            assert_eq!(s.color().working_cmyk.lock().unwrap().is_none(), automated, "{command}: the file is read, automated: {automated}");
        }
    }
}
