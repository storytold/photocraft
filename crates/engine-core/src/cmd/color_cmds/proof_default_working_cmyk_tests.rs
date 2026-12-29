//! #30841: a document without a proof setup of its own is proofed with the working CMYK of Color Settings.

use super::*;

const FOGRA39: &str = "coated-fogra39";

fn new_document(s: &mut Session) -> DocId {
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "#0000ff"})).unwrap();
    s.active().unwrap().doc.id
}

fn set_working_cmyk(s: &mut Session, spec: &str) {
    s.execute("edit.colorSettings", json!({"workingCmyk": spec})).unwrap();
}

fn reported(s: &mut Session, command: &str) -> Value {
    s.execute(command, json!({"on": true})).unwrap()["profile"].clone()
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

#[test]
fn a_document_with_a_proof_state_keeps_it_when_color_settings_change() {
    let mut s = crate::session();
    let chosen = new_document(&mut s);
    s.execute("view.proofSetup", json!({"profile": "coated-cmyk"})).unwrap();
    let shown = new_document(&mut s);
    s.execute("view.proofColors", json!({"on": true})).unwrap();
    set_working_cmyk(&mut s, FOGRA39);
    for id in [chosen, shown] {
        assert_eq!(s.color().proof(id).setup.profile.description, Builtin::CoatedCmyk.profile().description);
    }
}

/// Automation holds directory capabilities, which do not cover a working space stored as a file.
#[test]
fn automation_does_not_read_a_working_cmyk_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("working.icc");
    std::fs::write(&file, Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
    for (automated, expected) in [(false, Builtin::CoatedFogra39), (true, Builtin::CoatedCmyk)] {
        for command in ["view.gamutWarning", "view.proofColors"] {
            let mut s = crate::session();
            s.color_mut().settings.working_cmyk = file.to_string_lossy().into_owned();
            new_document(&mut s);
            if automated {
                s.authorize = Some(|_, _| Ok(()));
            }
            assert_eq!(reported(&mut s, command), description(expected), "{command}, automated: {automated}");
        }
    }
}
