//! Choosing a fixed View › Proof Setup entry with no document open sets the setup the next new
//! document starts with, with Proof Colors off (#32410).

use serde_json::json;

use crate::color_cmds::ColorExt;
use crate::proof_sim::ProofKind;

const FIXED_SIM_COMMANDS: [(&str, ProofKind); 8] = [
    ("view.proofSetup.workingCyanPlate", ProofKind::Plate(0)),
    ("view.proofSetup.workingMagentaPlate", ProofKind::Plate(1)),
    ("view.proofSetup.workingYellowPlate", ProofKind::Plate(2)),
    ("view.proofSetup.workingBlackPlate", ProofKind::Plate(3)),
    ("view.proofSetup.workingCmyPlate", ProofKind::CmyPlate),
    ("view.proofSetup.legacyMacintoshRgb", ProofKind::LegacyMacintoshRgb),
    ("view.proofSetup.colorBlindnessProtanopia", ProofKind::Protanopia),
    ("view.proofSetup.colorBlindnessDeuteranopia", ProofKind::Deuteranopia),
];

#[test]
fn fixed_proof_entries_work_without_document_and_apply_to_next_new_document() {
    for (cmd, expected_kind) in FIXED_SIM_COMMANDS {
        let mut s = crate::session();
        assert!(s.is_enabled(cmd), "{cmd} should be enabled with no document open");
        assert!(!s.is_enabled("view.proofColors"), "Proof Colors stays disabled without a document");
        assert!(!s.is_enabled("view.gamutWarning"), "Gamut Warning stays disabled without a document");
        assert!(s.execute("view.proofColors", json!({})).is_err());
        assert!(s.execute("view.gamutWarning", json!({})).is_err());

        let rev_before = s.color().proofs_revision();
        let reply = s.execute(cmd, json!({})).unwrap();
        assert_eq!(reply["proofColors"], false, "{cmd} must not claim a document's proof turned on");
        assert_eq!(reply["forNewDocuments"], true, "{cmd} should report it updated new-document default");
        assert_ne!(s.color().proofs_revision(), rev_before, "menu revision advances on no-doc proof change");
        assert_eq!(s.color().default_proof().kind, expected_kind);

        // Next new document starts with the chosen setup and Proof Colors off.
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let pv = s.color().proof(doc.id);
        assert_eq!(pv.setup.kind, expected_kind, "{cmd} setup carried into new document");
        assert!(!pv.enabled, "new document starts with Proof Colors off");

        // Ctrl+Y (view.proofColors) turns proofing on with the chosen setup.
        let toggle = s.execute("view.proofColors", json!({})).unwrap();
        assert_eq!(toggle["on"], true);
        let pv_on = s.color().proof(doc.id);
        assert!(pv_on.enabled);
        assert_eq!(pv_on.setup.kind, expected_kind);
        assert!(s.color().canvas_lut(&doc, 5).unwrap().is_some(), "{cmd} builds a display LUT when enabled");
    }
}

#[test]
fn profile_proof_presets_work_without_document_and_apply_to_next_new_document() {
    for profile in ["working-cmyk", "srgb"] {
        let mut s = crate::session();
        assert!(s.is_enabled("view.proofSetup"), "view.proofSetup should be enabled with no document open");
        // First pick a non-Profile kind so choosing working-cmyk or srgb visibly resets kind to Profile.
        s.execute("view.proofSetup.legacyMacintoshRgb", json!({})).unwrap();
        assert_eq!(s.color().default_proof().kind, ProofKind::LegacyMacintoshRgb);

        let reply = s.execute("view.proofSetup", json!({"profile": profile})).unwrap();
        assert_eq!(reply["proofColors"], false, "no-doc proofSetup must not claim Proof Colors turned on");
        assert_eq!(reply["forNewDocuments"], true);
        assert_eq!(s.color().default_proof().kind, ProofKind::Profile);
        assert_eq!(s.color().default_proof().name, profile);

        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let pv = s.color().proof(doc.id);
        assert_eq!(pv.setup.kind, ProofKind::Profile);
        assert_eq!(pv.setup.name, profile);
        assert!(!pv.enabled, "new document starts with Proof Colors off");

        let toggle = s.execute("view.proofColors", json!({})).unwrap();
        assert_eq!(toggle["on"], true);
        let pv_on = s.color().proof(doc.id);
        assert!(pv_on.enabled);
        assert_eq!(pv_on.setup.name, profile);
    }
}

#[test]
fn fixed_proof_entries_with_open_document_work_as_before_and_keep_default() {
    let mut s = crate::session();
    s.execute("view.proofSetup.colorBlindnessProtanopia", json!({})).unwrap();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let doc_id = s.active().unwrap().doc.id;

    // With a document open, choosing a fixed preset applies to the document and turns Proof Colors on.
    let reply = s.execute("view.proofSetup.workingCyanPlate", json!({})).unwrap();
    assert_eq!(reply["proofColors"], true);
    assert!(reply.get("forNewDocuments").is_none());
    let pv = s.color().proof(doc_id);
    assert!(pv.enabled);
    assert_eq!(pv.setup.kind, ProofKind::Plate(0));

    // Profile proof setup with a document open also works as before.
    let reply = s.execute("view.proofSetup", json!({"profile": "srgb"})).unwrap();
    assert_eq!(reply["proofColors"], true);
    assert!(reply.get("forNewDocuments").is_none());
    let pv = s.color().proof(doc_id);
    assert!(pv.enabled);
    assert_eq!(pv.setup.kind, ProofKind::Profile);
    assert_eq!(pv.setup.name, "srgb");

    // The no-document default was not overwritten by per-document changes.
    assert_eq!(s.color().default_proof().kind, ProofKind::Protanopia);
}

#[test]
fn a_setup_naming_the_working_cmyk_follows_color_settings_until_a_document_opens() {
    let fogra = craft_cms::Builtin::CoatedFogra39.profile().description.clone();
    let coated = craft_cms::Builtin::CoatedCmyk.profile().description.clone();
    assert_ne!(fogra, coated);

    for (cmd, params) in [("view.proofSetup.workingCyanPlate", json!({})), ("view.proofSetup", json!({"profile": "working-cmyk"}))] {
        let mut s = crate::session();
        s.execute(cmd, params).unwrap();
        assert_eq!(s.color().default_proof().profile.description, coated, "{cmd}");

        // Color Settings change after the choice: a document opened later is proofed with the new working CMYK.
        s.execute("edit.colorSettings", json!({"workingCmyk": "coated-fogra39"})).unwrap();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        let id = s.active().unwrap().doc.id;
        let setup = s.color().proof(id).setup;
        assert_eq!(setup.profile.description, fogra, "{cmd}");
        assert_eq!(setup.name, "working-cmyk");

        // The open document keeps its profile when the setting changes again, and a new one follows it back.
        s.execute("edit.colorSettings", json!({"workingCmyk": "coated-cmyk"})).unwrap();
        assert_eq!(s.color().proof(id).setup.profile.description, fogra, "{cmd}");
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        let id = s.active().unwrap().doc.id;
        assert_eq!(s.color().proof(id).setup.profile.description, coated, "{cmd}");
    }

    // A setup that names another profile keeps it.
    let mut s = crate::session();
    s.execute("view.proofSetup", json!({"profile": "coated-fogra39"})).unwrap();
    s.execute("edit.colorSettings", json!({"workingCmyk": "coated-cmyk"})).unwrap();
    assert_eq!(s.color().default_proof().profile.description, fogra);
}
