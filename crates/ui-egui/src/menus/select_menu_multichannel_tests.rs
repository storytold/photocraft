//! #28417: a Multichannel document greys Focus Area…, Subject, Sky and Select and Mask… in the
//! Select menu, with and without a selection; the selection items next to them and the other
//! colour modes keep their state.

use serde_json::json;

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};

const GREYED: [&str; 4] = ["select.focusArea", "select.subject", "select.sky", "select.selectAndMask"];
const STAY: [&str; 9] = [
    "select.colorRange",
    "select.modify.border",
    "select.modify.smooth",
    "select.modify.expand",
    "select.modify.contract",
    "select.modify.feather",
    "select.grow",
    "select.similar",
    "select.transformSelection",
];

/// A document converted with the Image › Mode command `mode`, without a selection.
fn app(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.run(mode, json!({})).unwrap_or_else(|e| panic!("{mode}: {e}"));
    app.sync_views();
    app
}

fn select(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 10})).unwrap();
}

/// The Select menu row's state as the menu builds it.
fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::items::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled
}

fn assert_greyed(app: &mut PhotocraftApp, case: &str) {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new("ui.menu.list", json!({}));
    let Reply::Done(listed) = handle(app, &ctx, &req) else { panic!("ui.menu.list answers at once") };
    for id in GREYED {
        assert!(!enabled(app, id), "{case}: {id} is greyed");
        let row = listed["result"].as_array().unwrap().iter().find(|it| it["id"] == id);
        assert_eq!(row.map(|it| it["enabled"].clone()), Some(json!(false)), "{case}: {id} in ui.menu.list");
    }
}

#[test]
fn multichannel_greys_the_image_based_selections() {
    let mut app = app("image.mode.multichannel");
    assert_greyed(&mut app, "no selection");
    select(&mut app);
    assert_greyed(&mut app, "a selection");
    // The measured document: only one ink left.
    app.run("channel.delete", json!({"channel": 0})).unwrap();
    app.run("channel.delete", json!({"channel": 0})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.channels.len(), 1);
    assert_greyed(&mut app, "one ink, a selection");
}

#[test]
fn multichannel_keeps_the_other_selection_items() {
    let mut app = app("image.mode.multichannel");
    select(&mut app);
    for id in STAY {
        assert!(enabled(&app, id), "{id} stays enabled");
    }
}

#[test]
fn other_modes_keep_them_enabled() {
    for mode in ["image.mode.rgb", "image.mode.cmyk", "image.mode.lab", "image.mode.grayscale"] {
        let mut app = app(mode);
        select(&mut app);
        for id in GREYED.into_iter().chain(STAY) {
            assert!(enabled(&app, id), "{mode}: {id}");
        }
    }
}
