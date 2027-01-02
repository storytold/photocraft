//! #27959: View › Proof Setup always marks the active setup (including Working CMYK,
//! Internet Standard RGB, Monitor RGB and Custom…), keeps the mark when Proof Colors is
//! toggled off, follows document switches, and keeps all 12 entries as unchecked check items
//! when no document is open.

use serde_json::{Value, json};

use super::invoke::invoke;
use super::items::{menu_rows, model, row};
use crate::PhotocraftApp;

const ALL_ENTRIES: [&str; 12] = [
    "view.proofSetup.custom",
    "view.proofSetup.workingCmyk",
    "view.proofSetup.workingCyanPlate",
    "view.proofSetup.workingMagentaPlate",
    "view.proofSetup.workingYellowPlate",
    "view.proofSetup.workingBlackPlate",
    "view.proofSetup.workingCmyPlate",
    "view.proofSetup.legacyMacintoshRgb",
    "view.proofSetup.internetStandardRgb",
    "view.proofSetup.monitorRgb",
    "view.proofSetup.colorBlindnessProtanopia",
    "view.proofSetup.colorBlindnessDeuteranopia",
];

const FIXED_ENTRIES: [&str; 11] = [
    "view.proofSetup.workingCmyk",
    "view.proofSetup.workingCyanPlate",
    "view.proofSetup.workingMagentaPlate",
    "view.proofSetup.workingYellowPlate",
    "view.proofSetup.workingBlackPlate",
    "view.proofSetup.workingCmyPlate",
    "view.proofSetup.legacyMacintoshRgb",
    "view.proofSetup.internetStandardRgb",
    "view.proofSetup.monitorRgb",
    "view.proofSetup.colorBlindnessProtanopia",
    "view.proofSetup.colorBlindnessDeuteranopia",
];

fn new_app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

fn assert_only_checked(app: &PhotocraftApp, expected: Option<&str>, context: &str) {
    let rows = menu_rows(app);
    let mut checked = Vec::new();
    for id in ALL_ENTRIES {
        let entry = row(&rows, id).unwrap_or_else(|| panic!("{context}: missing row {id}"));
        let state = entry.kind.checked().unwrap_or_else(|| panic!("{context}: {id} must be a check item"));
        if state {
            checked.push(id);
        }
    }
    let want: Vec<&str> = expected.into_iter().collect();
    assert_eq!(checked, want, "{context}: checked entries mismatch");
}

#[test]
fn proof_setup_entries_are_unchecked_check_items_without_a_document() {
    let app = new_app();
    assert_only_checked(&app, None, "no document open");
}

#[test]
fn proof_setup_marks_fresh_document_and_every_fixed_entry_and_survives_proof_colors_toggle() {
    let mut app = new_app();
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();

    // Fresh document: Working CMYK is checked while Proof Colors is off.
    assert_only_checked(&app, Some("view.proofSetup.workingCmyk"), "fresh document");
    let rows = menu_rows(&app);
    assert_eq!(row(&rows, "view.proofColors").unwrap().kind.checked(), Some(false));

    // Choosing any of the 11 fixed entries moves the check to that entry alone.
    for id in FIXED_ENTRIES {
        invoke(&mut app, &ctx, id, Value::Null).unwrap_or_else(|e| panic!("invoke {id}: {e}"));
        assert_only_checked(&app, Some(id), id);
        let rows = menu_rows(&app);
        assert_eq!(row(&rows, "view.proofColors").unwrap().kind.checked(), Some(true), "{id}: Proof Colors on");
    }

    // Internet Standard RGB and Monitor RGB are distinguished from each other and keep their mark
    // when Proof Colors is toggled off and back on.
    for id in ["view.proofSetup.workingCmyk", "view.proofSetup.workingCyanPlate", "view.proofSetup.internetStandardRgb", "view.proofSetup.monitorRgb"] {
        invoke(&mut app, &ctx, id, Value::Null).unwrap();
        assert_only_checked(&app, Some(id), &format!("{id} on"));
        app.run("view.proofColors", json!({"on": false})).unwrap();
        assert_only_checked(&app, Some(id), &format!("{id} after Proof Colors off"));
        app.run("view.proofColors", json!({"on": true})).unwrap();
        assert_only_checked(&app, Some(id), &format!("{id} after Proof Colors on"));
    }
}

#[test]
fn proof_setup_checks_custom_when_no_fixed_entry_matches() {
    let mut app = new_app();
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();

    // Non-default options on Working CMYK check Custom….
    for (label, params) in [
        ("working-cmyk perceptual", json!({"profile": "working-cmyk", "intent": "perceptual"})),
        ("working-cmyk bpc off", json!({"profile": "working-cmyk", "bpc": false})),
        ("working-cmyk simulate paper", json!({"profile": "working-cmyk", "simulatePaper": true})),
        ("srgb via command without preset", json!({"profile": "srgb"})),
        ("display-p3", json!({"profile": "display-p3"})),
        ("coated-cmyk", json!({"profile": "coated-cmyk"})),
    ] {
        app.run("view.proofSetup", params).unwrap();
        assert_only_checked(&app, Some("view.proofSetup.custom"), label);
    }

    // Proof Colors off/on keeps Custom… checked.
    app.run("view.proofColors", json!({"on": false})).unwrap();
    assert_only_checked(&app, Some("view.proofSetup.custom"), "custom with Proof Colors off");
    app.run("view.proofColors", json!({"on": true})).unwrap();
    assert_only_checked(&app, Some("view.proofSetup.custom"), "custom with Proof Colors on");

    // Picking Internet Standard RGB and then confirming sRGB in the Custom… dialog checks Custom….
    invoke(&mut app, &ctx, "view.proofSetup.internetStandardRgb", Value::Null).unwrap();
    assert_only_checked(&app, Some("view.proofSetup.internetStandardRgb"), "before Custom dialog");
    let dialog = crate::filter_dialog::open(&mut app, "view.proofSetup").unwrap();
    crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
    assert_only_checked(&app, Some("view.proofSetup.custom"), "sRGB confirmed in Custom… dialog");

    // Default Working CMYK via view.proofSetup matches Working CMYK again.
    app.run("view.proofSetup", json!({"profile": "working-cmyk"})).unwrap();
    assert_only_checked(&app, Some("view.proofSetup.workingCmyk"), "working-cmyk default options");

    // The aliases that resolve to the same working CMYK profile check Working CMYK too, but only with default options.
    for alias in ["workingCmyk", "working", "default"] {
        app.run("view.proofSetup", json!({"profile": "srgb"})).unwrap();
        app.run("view.proofSetup", json!({"profile": alias})).unwrap();
        assert_only_checked(&app, Some("view.proofSetup.workingCmyk"), alias);
        app.run("view.proofSetup", json!({"profile": alias, "bpc": false})).unwrap();
        assert_only_checked(&app, Some("view.proofSetup.custom"), &format!("{alias} bpc off"));
    }

    // Non-default options on an RGB preset also check Custom….
    app.run("view.proofSetup", json!({"profile": "internetStandardRgb", "intent": "perceptual"})).unwrap();
    assert_only_checked(&app, Some("view.proofSetup.custom"), "internetStandardRgb with perceptual intent");
}

#[test]
fn proof_setup_check_follows_active_document() {
    let mut app = new_app();
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 16, "height": 16, "name": "a.png"})).unwrap();
    app.run("file.new", json!({"width": 16, "height": 16, "name": "b.png"})).unwrap();

    // Document 0: Monitor RGB.
    app.run("document.activate", json!({"document": 0})).unwrap();
    invoke(&mut app, &ctx, "view.proofSetup.monitorRgb", Value::Null).unwrap();
    assert_only_checked(&app, Some("view.proofSetup.monitorRgb"), "doc 0 monitorRgb");

    // Document 1: still fresh Working CMYK; then switch it to Custom….
    app.run("document.activate", json!({"document": 1})).unwrap();
    assert_only_checked(&app, Some("view.proofSetup.workingCmyk"), "doc 1 fresh");
    app.run("view.proofSetup", json!({"profile": "display-p3"})).unwrap();
    assert_only_checked(&app, Some("view.proofSetup.custom"), "doc 1 custom");

    // Switching back and forth updates the cached menu model immediately.
    app.run("document.activate", json!({"document": 0})).unwrap();
    let m0 = model(&mut app, &ctx);
    assert_eq!(row(m0.rows(), "view.proofSetup.monitorRgb").unwrap().kind.checked(), Some(true));
    assert_eq!(row(m0.rows(), "view.proofSetup.custom").unwrap().kind.checked(), Some(false));

    app.run("document.activate", json!({"document": 1})).unwrap();
    let m1 = model(&mut app, &ctx);
    assert_eq!(row(m1.rows(), "view.proofSetup.custom").unwrap().kind.checked(), Some(true));
    assert_eq!(row(m1.rows(), "view.proofSetup.monitorRgb").unwrap().kind.checked(), Some(false));
}
