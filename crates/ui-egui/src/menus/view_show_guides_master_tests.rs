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
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    // No artboard kind in play: both Show flags off, then Guides on/off moves Canvas Guides only.
    app.ui.view.show.canvas_guides = false;
    app.ui.view.show.artboard_guides = false;

    assert_eq!(invoke(&mut app, &ctx, GUIDES, json!({})).unwrap(), json!(true));
    assert_eq!(flags(&app), (true, false, Some(true)));
    assert_eq!(checked(&app, CANVAS), Some(true));

    // Through the measured cycle back to both off (Canvas unchecked).
    assert_eq!(invoke(&mut app, &ctx, GUIDES, json!({})).unwrap(), json!(true));
    assert_eq!(flags(&app), (true, true, Some(true)));
    assert_eq!(invoke(&mut app, &ctx, GUIDES, json!({})).unwrap(), json!(false));
    assert_eq!(flags(&app), (false, false, Some(false)));
    assert_eq!(checked(&app, CANVAS), Some(false));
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
fn canvas_guides_turned_on_after_guides_off_take_clicks() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    app.ui.view.show.canvas_guides = true;
    app.ui.view.show.artboard_guides = true;
    invoke(&mut app, &ctx, GUIDES, json!({})).unwrap();
    assert!(!crate::guide_select::interactive(&app));

    invoke(&mut app, &ctx, CANVAS, json!({})).unwrap();
    assert!(app.ui.view.show.canvas_guides);
    assert!(crate::guide_select::interactive(&app), "shown canvas guides must take clicks and snap");
}
