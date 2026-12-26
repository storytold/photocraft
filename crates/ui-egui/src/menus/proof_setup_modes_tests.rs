//! #32408: View › Proof Setup and Proof Colors are greyed per colour mode as in the reference application. On CMYK
//! and Lab documents the three RGB proofs are greyed; on a Bitmap document every Proof Setup entry and Proof Colors
//! are, and their commands refuse. RGB and Grayscale documents keep every entry.

use photocraft_engine::color_cmds::ColorExt;
use serde_json::json;

use crate::PhotocraftApp;

const PLATES: &[&str] = &[
    "view.proofSetup.workingCmyk",
    "view.proofSetup.workingCyanPlate",
    "view.proofSetup.workingMagentaPlate",
    "view.proofSetup.workingYellowPlate",
    "view.proofSetup.workingBlackPlate",
    "view.proofSetup.workingCmyPlate",
];
const RGB: &[&str] = &["view.proofSetup.legacyMacintoshRgb", "view.proofSetup.internetStandardRgb", "view.proofSetup.monitorRgb"];
const OTHERS: &[&str] =
    &["view.proofSetup.colorBlindnessProtanopia", "view.proofSetup.colorBlindnessDeuteranopia", "view.proofSetup.custom", "view.proofColors"];

fn app(params: serde_json::Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", params).unwrap();
    app
}

/// Whether each of `ids` is enabled in the menu model.
fn enabled(app: &PhotocraftApp, ids: &[&str]) -> Vec<(String, bool)> {
    let rows = crate::menus::menu_rows(app);
    ids.iter().map(|id| (id.to_string(), crate::menus::row(&rows, id).unwrap_or_else(|| panic!("a {id} row")).enabled)).collect()
}

fn all(ids: &[&str], on: bool) -> Vec<(String, bool)> {
    ids.iter().map(|id| (id.to_string(), on)).collect()
}

#[test]
fn the_entries_are_greyed_per_colour_mode() {
    for (what, params, rgb) in [
        ("RGB", json!({"width": 16, "height": 16}), true),
        ("Grayscale", json!({"width": 16, "height": 16, "mode": "grayscale"}), true),
        ("CMYK", json!({"width": 16, "height": 16, "mode": "cmyk"}), false),
        ("Lab", json!({"width": 16, "height": 16, "mode": "lab"}), false),
    ] {
        let app = app(params);
        assert_eq!(enabled(&app, PLATES), all(PLATES, true), "{what}: Working CMYK and the plates");
        assert_eq!(enabled(&app, RGB), all(RGB, rgb), "{what}: the RGB proofs");
        assert_eq!(enabled(&app, OTHERS), all(OTHERS, true), "{what}: colour blindness, Custom… and Proof Colors");
    }
    let bitmap = app(json!({"width": 16, "height": 16, "mode": "bitmap", "depth": 1}));
    for ids in [PLATES, RGB, OTHERS] {
        assert_eq!(enabled(&bitmap, ids), all(ids, false), "Bitmap: every entry is greyed");
    }
}

#[test]
fn a_greyed_proof_refuses_and_an_rgb_profile_stays_allowed_in_cmyk() {
    let mut cmyk = app(json!({"width": 16, "height": 16, "mode": "cmyk"}));
    assert!(cmyk.run("view.proofSetup.legacyMacintoshRgb", json!({})).is_err(), "Legacy Macintosh RGB refuses in CMYK");
    let doc = cmyk.session.active().unwrap().doc.id;
    assert!(!cmyk.session.color().proof(doc).enabled, "and Proof Colors stays off");
    cmyk.run("view.proofSetup", json!({"profile": "srgb"})).expect("Custom… still takes an RGB device in CMYK");

    let mut bitmap = app(json!({"width": 16, "height": 16, "mode": "bitmap", "depth": 1}));
    let doc = bitmap.session.active().unwrap().doc.id;
    assert!(bitmap.run("view.proofColors", json!({})).is_err(), "Proof Colors (Ctrl+Y) refuses in Bitmap");
    assert!(bitmap.run("view.proofSetup.workingCyanPlate", json!({})).is_err(), "and so does a plate");
    assert!(!bitmap.session.color().proof(doc).enabled, "the canvas is not proofed");
}

/// A proof turned on before a conversion to Bitmap can still be turned off there, and only then is Proof Colors greyed.
#[test]
fn a_proof_kept_through_a_conversion_to_bitmap_can_be_turned_off() {
    let mut app = app(json!({"width": 16, "height": 16, "mode": "grayscale"}));
    app.run("view.proofColors", json!({"on": true})).unwrap();
    app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    let doc = app.session.active().unwrap().doc.id;
    assert!(app.session.color().proof(doc).enabled, "the conversion keeps the proof on");
    assert_eq!(enabled(&app, &["view.proofColors"]), all(&["view.proofColors"], true), "so Proof Colors stays enabled");
    app.run("view.proofColors", json!({})).expect("Ctrl+Y turns it off");
    assert!(!app.session.color().proof(doc).enabled);
    assert_eq!(enabled(&app, &["view.proofColors"]), all(&["view.proofColors"], false), "then it is greyed");
    assert!(app.run("view.proofColors", json!({})).is_err(), "and refuses");
}

/// A greyed preset or Custom… refuses when it is invoked anyway, with or without params, before it changes the proof
/// or opens a dialog.
#[test]
fn a_greyed_preset_or_custom_refuses_when_invoked() {
    let mut cmyk = app(json!({"width": 16, "height": 16, "mode": "cmyk"}));
    let ctx = cmyk.ctx().clone();
    let doc = cmyk.session.active().unwrap().doc.id;
    for params in [json!({}), json!({"profile": "srgb"})] {
        for id in ["view.proofSetup.internetStandardRgb", "view.proofSetup.monitorRgb"] {
            assert!(crate::menus::invoke(&mut cmyk, &ctx, id, params.clone()).is_err(), "{id} {params} refuses in CMYK");
        }
    }
    assert!(!cmyk.session.color().proof(doc).enabled, "the proof stays off");
    crate::menus::invoke(&mut cmyk, &ctx, "view.proofSetup.workingCmyk", json!({})).expect("Working CMYK still runs in CMYK");

    let mut bitmap = app(json!({"width": 16, "height": 16, "mode": "bitmap", "depth": 1}));
    let ctx = bitmap.ctx().clone();
    assert!(crate::menus::invoke(&mut bitmap, &ctx, "view.proofSetup.custom", json!({})).is_err(), "Custom… refuses in Bitmap");
    assert!(bitmap.framework.dialogs.open_dialogs().into_iter().next().is_none(), "and opens no dialog");
}
