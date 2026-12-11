//! #18533: View › Show › Guides masters Canvas Guides and Artboard Guides.

use serde_json::json;

use super::invoke;
use super::state::checked;
use crate::PhotocraftApp;

const GUIDES: &str = "view.show.guides";
const CANVAS: &str = "view.show.canvasGuides";
const ARTBOARD: &str = "view.show.artboardGuides";

fn flags(app: &PhotocraftApp) -> (bool, bool, Option<bool>) {
    (app.ui.view.show.canvas_guides, app.ui.view.show.artboard_guides, checked(app, GUIDES))
}

#[test]
fn guides_is_checked_when_any_guide_kind_is_on() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.ui.view.show.canvas_guides = false;
    app.ui.view.show.artboard_guides = false;
    assert_eq!(checked(&app, GUIDES), Some(false));

    app.ui.view.show.canvas_guides = true;
    assert_eq!(checked(&app, GUIDES), Some(true));

    app.ui.view.show.canvas_guides = false;
    app.ui.view.show.artboard_guides = true;
    assert_eq!(checked(&app, GUIDES), Some(true));
}

#[test]
fn clicking_guides_follows_the_measured_transitions() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
    app.run("layer.new.artboard", json!({"rect": [50, 50, 100, 100]})).unwrap();
    for position in [20, 80] {
        app.run("view.newGuide", json!({"orientation": "vertical", "position": position})).unwrap();
    }

    app.ui.view.show.canvas_guides = true;
    app.ui.view.show.artboard_guides = true;
    assert_eq!(invoke(&mut app, &ctx, GUIDES, json!({})).unwrap(), json!(false));
    assert_eq!(flags(&app), (false, false, Some(false)));

    assert_eq!(invoke(&mut app, &ctx, GUIDES, json!({})).unwrap(), json!(true));
    assert_eq!(flags(&app), (true, false, Some(true)));

    assert_eq!(invoke(&mut app, &ctx, GUIDES, json!({})).unwrap(), json!(true));
    assert_eq!(flags(&app), (true, true, Some(true)));

    app.ui.view.show.canvas_guides = false;
    app.ui.view.show.artboard_guides = true;
    assert_eq!(invoke(&mut app, &ctx, GUIDES, json!({})).unwrap(), json!(true));
    assert_eq!(flags(&app), (true, false, Some(true)));
}

#[test]
fn with_only_canvas_guides_guides_toggles_canvas_guides() {
    for has_artboard in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let ctx = app.ctx().clone();
        app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
        if has_artboard {
            app.run("layer.new.artboard", json!({"rect": [50, 50, 100, 100]})).unwrap();
        }
        app.run("view.newGuide", json!({"orientation": "vertical", "position": 20})).unwrap();
        for artboard in [true, false] {
            app.ui.view.show.canvas_guides = true;
            app.ui.view.show.artboard_guides = artboard;
            for enabled in [false, true, false] {
                assert_eq!(invoke(&mut app, &ctx, GUIDES, json!({})).unwrap(), json!(enabled));
                assert_eq!(flags(&app), (enabled, artboard, Some(enabled)));
                assert_eq!(checked(&app, CANVAS), Some(enabled));
            }
        }
    }
}

#[test]
fn canvas_and_artboard_guides_stay_plain_toggles() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    app.ui.view.show.canvas_guides = true;
    app.ui.view.show.artboard_guides = true;

    assert_eq!(invoke(&mut app, &ctx, CANVAS, json!({})).unwrap(), json!(false));
    assert!(!app.ui.view.show.canvas_guides);
    assert!(app.ui.view.show.artboard_guides);
    assert_eq!(checked(&app, GUIDES), Some(true));

    assert_eq!(invoke(&mut app, &ctx, ARTBOARD, json!({})).unwrap(), json!(false));
    assert_eq!(flags(&app), (false, false, Some(false)));
}

#[test]
fn guides_is_unchecked_when_canvas_guides_was_turned_off_in_a_canvas_only_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 20})).unwrap();
    app.ui.view.show.canvas_guides = true;
    app.ui.view.show.artboard_guides = true;
    assert_eq!(invoke(&mut app, &ctx, GUIDES, json!({})).unwrap(), json!(false));

    // A document with guides inside an artboard: Artboard Guides draws nothing, so no guide shows.
    app.run("layer.new.artboard", json!({"rect": [50, 50, 100, 100]})).unwrap();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 80})).unwrap();
    assert_eq!(checked(&app, GUIDES), Some(false));
    assert_eq!(invoke(&mut app, &ctx, GUIDES, json!({})).unwrap(), json!(true));
    assert_eq!(checked(&app, GUIDES), Some(true));
}

#[test]
fn guides_hidden_before_the_update_stay_hidden_after_a_restart() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    // What the preferences held before Canvas Guides was remembered: only the old Guides flag.
    app.session.prefs.edit(|p| p.view_extras = json!({"guides": false}));
    crate::view_cmds::restore(&mut app);
    assert!(!app.ui.extras.guides);
    assert!(!app.ui.view.show.canvas_guides);
    assert_eq!(checked(&app, GUIDES), Some(false));
    assert!(!crate::canvas::guide_select::interactive(&app));
}
