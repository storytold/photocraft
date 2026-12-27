//! #31969: the items Show Extras Options lists, and its Grid and Artboard Names boxes.

use craft::menu::ItemKind;
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::menus::{invoke, menu_rows, row};
use crate::{PhotocraftApp, Services};

const OPTIONS: &str = "view.show.showExtrasOptions";
const NAMES: &str = "view.show.artboardNames";

fn menu(app: &mut PhotocraftApp, id: &str) -> Value {
    let ctx = app.ctx().clone();
    invoke(app, &ctx, id, json!({})).unwrap()
}

/// Opens the dialog, sets the Grid and Artboard Names boxes to `on` and presses OK. Returns what the two opened with.
fn set_boxes(app: &mut PhotocraftApp, on: bool) -> [Value; 2] {
    menu(app, OPTIONS);
    let ctx = app.ctx().clone();
    let (id, opened) = app.framework.dialogs.open_dialogs().last().map(|d| (d.id, json!(d.fields))).expect("the dialog is open");
    for key in ["pixel_grid", "brush_preview"] {
        assert!(opened.get(key).is_none(), "no {key} box");
    }
    for key in ["grid", "artboard_names"] {
        app.framework.dialogs.set_json_field(&ctx, id, key, json!(on)).unwrap();
    }
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    [opened["grid"].clone(), opened["artboard_names"].clone()]
}

/// A new document with one artboard.
fn board(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 300, "height": 200, "artboard": true})).unwrap();
    app.sync_views();
}

/// Whether the active document shows its grid and its artboard's name.
fn shown(app: &PhotocraftApp) -> (bool, bool) {
    let idx = app.session.active_index().unwrap();
    let pages = crate::canvas::artboard_ui::pages(app, idx);
    assert_eq!(pages.len(), 1, "one artboard");
    (app.grid_visible(app.session.active().map(|st| st.doc.id)), pages[0].name.is_some())
}

fn names_mark(app: &PhotocraftApp) -> Option<ItemKind> {
    row(&menu_rows(app), NAMES).map(|r| r.kind)
}

#[test]
fn grid_and_artboard_names_left_out_stay_when_extras_goes_off() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    board(&mut app);
    menu(&mut app, "view.show.grid");
    assert_eq!(shown(&app), (true, true));
    menu(&mut app, "view.extras");
    assert_eq!((shown(&app), names_mark(&app)), ((false, false), Some(ItemKind::Mixed)), "Extras hides both at first");
    menu(&mut app, "view.extras");

    assert_eq!(set_boxes(&mut app, false), [json!(true), json!(true)]);
    menu(&mut app, "view.extras");
    assert_eq!((shown(&app), names_mark(&app)), ((true, true), Some(ItemKind::Check(true))), "left out, both stay");

    let ctx = app.ctx().clone();
    crate::view_cmds::persist(&mut app, &ctx);
    let saved = app.session.prefs().view_extras.clone();
    let mut session = Session::new();
    session.edit_prefs(|prefs| prefs.view_extras = saved);
    let mut next = PhotocraftApp::new(session, Services::default());
    board(&mut next);
    assert_eq!(shown(&next), (true, true), "kept over a restart");
    assert_eq!(set_boxes(&mut next, true), [json!(false), json!(false)]);
    assert_eq!(shown(&next), (false, false), "checked again, Extras hides both");
}

#[test]
fn a_grid_left_out_can_be_snapped_to_with_extras_off() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
    app.sync_views();
    menu(&mut app, "view.show.grid");
    menu(&mut app, "view.extras");
    let doc = app.session.active().map(|st| st.doc.id);
    let snap = |app: &PhotocraftApp| (crate::view_cmds::is_enabled(app, "view.snapTo.grid"), crate::canvas::snap_ui::options(app, doc).grid);
    assert_eq!(snap(&app), (Some(false), false));
    set_boxes(&mut app, false);
    assert_eq!(snap(&app), (Some(true), true));

    // Turned on again while left out, the grid still follows Extras once its box is checked.
    menu(&mut app, "view.show.grid");
    menu(&mut app, "view.show.grid");
    assert!(app.grid_visible(doc));
    set_boxes(&mut app, true);
    assert!(!app.grid_visible(doc));
}
