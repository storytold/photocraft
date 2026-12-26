//! #30298: Window > Glyphs opens the panel from an icon of its own in the default workspace's icon column.

use craft::behavior::dock::{Action, DockPlacement};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panels::panel_docking::{self, is_front, is_shown, probe::group_of};

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn choose_glyphs(app: &mut PhotocraftApp) {
    invoke(app, "window.panel.glyphs", json!({}));
}

/// Whether Glyphs is an icon in the column Navigator is in, a group of its own.
fn has_its_own_icon(app: &PhotocraftApp) -> bool {
    let layout = app.ui.docking.layout();
    let column = |panel: &str| layout.place(&panel.to_owned()).and_then(|place| layout.column(&place));
    column("glyphs").is_some_and(|glyphs| glyphs.iconic && column("navigator") == Some(glyphs)) && group_of(app, "glyphs") == ["glyphs"]
}

#[test]
fn glyphs_opens_from_its_own_icon_and_close_takes_the_icon_away() {
    let mut app = app();
    assert!(!is_shown(&app, "glyphs"), "not shown before it is opened");
    choose_glyphs(&mut app);
    assert!(has_its_own_icon(&app) && is_front(&app, "glyphs"));
    let opened = app.ui.docking.layout().clone();

    choose_glyphs(&mut app);
    assert!(has_its_own_icon(&app) && !is_front(&app, "glyphs"), "the entry collapses it to its icon");

    invoke(&mut app, "window.panel.close", json!({"panel": "glyphs"}));
    assert!(!is_shown(&app, "glyphs"));
    choose_glyphs(&mut app);
    assert!(is_front(&app, "glyphs"));
    assert_eq!(app.ui.docking.layout(), &opened, "the same place and size as before Close");
}

/// The user's place for Glyphs, docked or floating, holds after it is closed and through a saved layout.
#[test]
fn a_place_the_user_chose_is_kept_after_a_restart() {
    for docked in [true, false] {
        let mut before = app();
        choose_glyphs(&mut before);
        if docked {
            panel_docking::apply(&mut before, vec![Action::move_beside("glyphs".to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
        } else {
            invoke(&mut before, "window.panel.float", json!({"panel": "glyphs"}));
        }
        invoke(&mut before, "window.panel.close", json!({"panel": "glyphs"}));
        let mut relaunched = app();
        panel_docking::load_at_launch(&mut relaunched, &crate::dock::snapshot(&before));
        assert!(!is_shown(&relaunched, "glyphs"));
        choose_glyphs(&mut relaunched);
        let floats = relaunched.ui.docking.layout().floating.iter().any(|window| window.contains("glyphs"));
        assert_eq!((group_of(&relaunched, "glyphs").contains(&"layers".to_owned()), floats), (docked, !docked));
    }
}
