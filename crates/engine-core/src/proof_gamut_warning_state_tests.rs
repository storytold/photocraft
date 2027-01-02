//! View › Gamut Warning with the RGB entries of View › Proof Setup (#30838).

use serde_json::{Value, json};

use crate::Session;
use crate::color_cmds::ColorExt;

const WARNING: &str = "view.gamutWarning";
/// The entries that switch the warning off, as the menu runs them.
const RGB_ENTRIES: [(&str, &str); 3] = [
    ("view.proofSetup.legacyMacintoshRgb", ""),
    ("view.proofSetup", r#"{"profile":"srgb","entry":"internetStandardRgb"}"#),
    ("view.proofSetup", r#"{"profile":"srgb","entry":"monitorRgb"}"#),
];
/// Working CMYK, the plates and the colour blindness views.
const OTHERS: [&str; 8] = [
    "view.proofSetup",
    "view.proofSetup.workingCyanPlate",
    "view.proofSetup.workingMagentaPlate",
    "view.proofSetup.workingYellowPlate",
    "view.proofSetup.workingBlackPlate",
    "view.proofSetup.workingCmyPlate",
    "view.proofSetup.colorBlindnessProtanopia",
    "view.proofSetup.colorBlindnessDeuteranopia",
];

/// A document with the gamut warning on.
fn warned() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    s.execute(WARNING, json!({"on": true})).unwrap();
    s
}

fn choose(s: &mut Session, (id, params): (&str, &str)) {
    s.execute(id, serde_json::from_str(params).unwrap_or(json!({}))).unwrap();
}

/// Whether the command is enabled and whether the warning is on.
fn state(s: &Session) -> (bool, bool) {
    (s.is_enabled(WARNING), s.color().proof(s.active().unwrap().doc.id).gamut_warning)
}

#[test]
fn an_rgb_entry_switches_the_warning_off_and_refuses_it() {
    for entry in RGB_ENTRIES {
        let mut s = warned();
        choose(&mut s, entry);
        assert_eq!(state(&s), (false, false), "{entry:?}");
        let refused = s.execute(WARNING, json!({"on": true})).unwrap_err().to_string();
        assert!(refused.contains("RGB proof"), "{entry:?}: {refused}");
        // Proof Colors off changes nothing.
        s.execute("view.proofColors", json!({"on": false})).unwrap();
        assert_eq!(state(&s), (false, false), "{entry:?} with Proof Colors off");
    }
}

#[test]
fn another_proof_enables_the_warning_again_but_leaves_it_off() {
    for entry in RGB_ENTRIES {
        for next in OTHERS {
            let mut s = warned();
            choose(&mut s, entry);
            choose(&mut s, (next, ""));
            assert_eq!(state(&s), (true, false), "{entry:?}, then {next}");
            s.execute(WARNING, json!({"on": true})).unwrap();
            assert_eq!(state(&s), (true, true), "{entry:?}, then {next}");
        }
    }
}

#[test]
fn cmyk_proofs_plates_and_colour_blindness_views_keep_the_warning() {
    let mut s = warned();
    for next in OTHERS {
        choose(&mut s, (next, ""));
        assert_eq!(state(&s), (true, true), "{next}");
    }
}

#[test]
fn an_rgb_profile_from_custom_keeps_the_warning() {
    let mut s = warned();
    for profile in ["srgb", "display-p3"] {
        s.execute("view.proofSetup", json!({"profile": profile})).unwrap();
        assert_eq!(state(&s), (true, true), "{profile}");
    }
}

#[test]
fn the_other_document_keeps_its_warning() {
    let mut s = warned();
    let first = s.active().unwrap().doc.id;
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    choose(&mut s, RGB_ENTRIES[1]);
    assert!(s.color().proof(first).gamut_warning);
}

#[test]
fn an_unknown_entry_is_refused_and_changes_nothing() {
    let mut s = warned();
    let params: Value = json!({"profile": "srgb", "entry": "nope"});
    assert!(s.execute("view.proofSetup", params).is_err());
    let proof = s.color().proof(s.active().unwrap().doc.id);
    assert_eq!((proof.setup.name.as_str(), proof.gamut_warning), ("working-cmyk", true));
}
