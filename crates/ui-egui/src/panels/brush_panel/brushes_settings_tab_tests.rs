//! Brush Settings and Brushes share one tab group in the default workspace (#17659).

use craft::behavior::dock::{Action, DockPlacement};
use craft::draw::ui::brush_presets::BrushPick;
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::panel_docking::{self, is_front, is_shown, probe, show_panel};

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap();
}

#[test]
fn default_workspace_puts_brush_settings_with_brushes() {
    let mut app = app();
    // Brushes starts as an icon in the Essentials column: shown, not front until its flyout opens.
    assert!(is_shown(&app, "brushes"), "Brushes starts in the default workspace");
    assert!(!is_shown(&app, "brushSettings"), "Brush Settings starts closed");

    show_panel(&mut app, "brushSettings", Some(true)).unwrap();
    assert_eq!(probe::group_of(&app, "brushes"), vec!["brushes".to_owned(), "brushSettings".to_owned()], "they share one tab group");
    assert!(is_front(&app, "brushSettings") && !is_front(&app, "brushes"), "opening Settings brings it to the front");
}

#[test]
fn window_menu_brings_the_matching_tab_forward() {
    let mut app = app();
    show_panel(&mut app, "brushSettings", Some(true)).unwrap();
    assert!(is_front(&app, "brushSettings"));

    invoke(&mut app, "window.panel.brushes", json!({}));
    assert!(is_front(&app, "brushes") && !is_front(&app, "brushSettings"), "Window › Brushes brings Brushes forward");

    invoke(&mut app, "window.panel.brushSettings", json!({}));
    assert!(is_front(&app, "brushSettings") && !is_front(&app, "brushes"), "Window › Brush Settings brings Settings forward");
}

#[test]
fn open_settings_pick_switches_to_brush_settings() {
    let mut app = app();
    invoke(&mut app, "window.panel.brushes", json!({}));
    assert!(is_front(&app, "brushes"));

    super::run_picks(&mut app, vec![BrushPick::OpenSettings], &[]);
    assert!(is_shown(&app, "brushSettings") && is_front(&app, "brushSettings"), "OpenSettings opens Brush Settings in front");
    assert_eq!(probe::group_of(&app, "brushes"), vec!["brushes".to_owned(), "brushSettings".to_owned()]);

    invoke(&mut app, "window.panel.brushes", json!({}));
    assert!(is_front(&app, "brushes"));
    super::run_picks(&mut app, vec![BrushPick::OpenSettings], &[]);
    assert!(is_front(&app, "brushSettings") && !is_front(&app, "brushes"), "OpenSettings switches the shared group to Settings");
}

#[test]
fn a_custom_layout_keeps_the_panels_apart() {
    let mut app = app();
    show_panel(&mut app, "brushSettings", Some(true)).unwrap();
    panel_docking::apply(&mut app, vec![Action::move_beside("brushSettings".to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
    assert!(probe::group_of(&app, "layers").contains(&"brushSettings".to_owned()), "Settings can leave the Brushes group");
    assert!(!probe::group_of(&app, "brushes").contains(&"brushSettings".to_owned()));
    assert!(is_shown(&app, "brushes"));
}
