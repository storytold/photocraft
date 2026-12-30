//! #27962: the document title names the proof while View > Proof Colors is on, after the mode and depth.

use photocraft_engine::color_cmds::ColorExt as _;
use serde_json::json;

use super::{tab_title_at, unscaled_title_at};
use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "name": "oracle"})).unwrap();
    app.sync_views();
    app
}

fn title(app: &PhotocraftApp) -> String {
    tab_title_at(app, 0, 100.0)
}

#[test]
fn each_proof_setup_adds_its_short_name() {
    let mut app = app();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8)", "no proof yet");
    for (id, name) in [
        ("view.proofSetup.workingCyanPlate", "Cyan"),
        ("view.proofSetup.workingMagentaPlate", "Magenta"),
        ("view.proofSetup.workingYellowPlate", "Yellow"),
        ("view.proofSetup.workingBlackPlate", "Black"),
        ("view.proofSetup.workingCmyPlate", "CMY"),
        ("view.proofSetup.legacyMacintoshRgb", "Macintosh"),
        ("view.proofSetup.colorBlindnessProtanopia", "Protanopia"),
        ("view.proofSetup.colorBlindnessDeuteranopia", "Deuteranopia"),
    ] {
        app.run(id, json!({})).unwrap();
        assert_eq!(title(&app), format!("oracle @ 100% (RGB/8/{name})"), "{id}");
    }
    app.run("view.proofSetup", json!({"profile": "working-cmyk"})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8/CMYK)", "Working CMYK");
}

#[test]
fn a_custom_profile_shows_its_description() {
    let mut app = app();
    app.run("view.proofSetup", json!({"profile": "coated-cmyk"})).unwrap();
    let description = app.session.color().proof(app.session.active().unwrap().doc.id).setup.profile.description.clone();
    assert!(!description.is_empty());
    assert_eq!(title(&app), format!("oracle @ 100% (RGB/8/{description})"));
}

#[test]
fn proof_colors_off_takes_the_name_away_and_on_brings_it_back() {
    let mut app = app();
    app.run("view.proofSetup.workingCyanPlate", json!({})).unwrap();
    app.run("view.proofColors", json!({"on": false})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8)");
    app.run("view.proofColors", json!({"on": true})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8/Cyan)");
}

#[test]
fn each_document_names_its_own_proof_also_in_a_tab_that_is_not_active() {
    let mut app = app();
    app.run("view.proofSetup.workingCyanPlate", json!({})).unwrap();
    app.run("file.new", json!({"width": 8, "height": 8, "name": "second"})).unwrap();
    app.sync_views();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8/Cyan)", "the tab of the document that is not active");
    assert_eq!(tab_title_at(&app, 1, 100.0), "second @ 100% (RGB/8)", "a new document has no addition");
    app.run("view.proofSetup.legacyMacintoshRgb", json!({})).unwrap();
    assert_eq!(tab_title_at(&app, 1, 100.0), "second @ 100% (RGB/8/Macintosh)");
    assert_eq!(title(&app), "oracle @ 100% (RGB/8/Cyan)");
}

#[test]
fn the_other_marks_keep_their_places_and_the_printed_label_stays_without_the_name() {
    let mut app = app();
    app.run("edit.assignProfile", json!({"profile": "display-p3"})).unwrap();
    app.run("view.proofSetup.legacyMacintoshRgb", json!({})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8*/Macintosh)", "the profile mark comes before the proof");
    assert_eq!(unscaled_title_at(&app, 0, 100.0), "oracle @ 100% (RGB/8*)", "the label of File > Print");
}

#[test]
fn an_indexed_document_names_the_proof_after_its_mode() {
    let mut app = app();
    app.run("image.mode.indexedColor", json!({})).unwrap();
    app.run("view.proofSetup.workingCyanPlate", json!({})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Index/Cyan)");
}
