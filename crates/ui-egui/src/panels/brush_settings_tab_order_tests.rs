//! #27467: Brush Settings comes before Brushes in the tab group they share in the built-in workspaces. Which tab a
//! command brings to the front, and what `dockTabs.brushes` counts, do not depend on that order.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panels::panel_docking::{is_front, is_shown, legacy_view, probe, show_panel};

const ORDER: [&str; 2] = ["brushSettings", "brushes"];

/// The app with Brushes opened, which Essentials does not show.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    show_panel(&mut app, "brushes", Some(true)).unwrap();
    app
}

fn invoke(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap();
}

fn ui_set(app: &mut PhotocraftApp, params: Value) {
    let ctx = app.ctx().clone();
    let (request, _) = crate::control::ControlRequest::new("ui.set", params);
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("ui.set replies at once") };
    assert_eq!(reply["ok"], json!(true), "{reply}");
}

/// The front tab of the shared group, also while its column shows icons only.
fn front_tab(app: &PhotocraftApp) -> Option<String> {
    let layout = app.ui.docking.layout();
    layout.group(&layout.place(&"brushes".to_owned())?)?.active_panel().cloned()
}

#[test]
fn window_brush_settings_opens_the_group_with_brush_settings_first() {
    let mut app = app();
    assert!(!is_shown(&app, "brushSettings"), "Brush Settings starts closed");
    invoke(&mut app, "window.panel.brushSettings");
    assert_eq!(probe::group_of(&app, "brushes"), ORDER);
    assert!(is_front(&app, "brushSettings"), "F5 brings Brush Settings to the front");
}

#[test]
fn window_brushes_brings_brushes_to_the_front_without_moving_the_tabs() {
    let mut app = app();
    invoke(&mut app, "window.panel.brushSettings");
    invoke(&mut app, "window.panel.brushes");
    assert_eq!(probe::group_of(&app, "brushes"), ORDER);
    assert!(is_front(&app, "brushes") && !is_front(&app, "brushSettings"));
}

#[test]
fn dock_tabs_still_count_brushes_as_zero_and_brush_settings_as_one() {
    let mut app = app();
    show_panel(&mut app, "brushSettings", Some(true)).unwrap();
    assert_eq!(probe::group_of(&app, "brushes"), ORDER);
    assert_eq!(legacy_view(&app)["dockTabs"]["brushes"], json!(1), "Brush Settings is in front");
    ui_set(&mut app, json!({"dockTabs": {"brushes": 0}}));
    assert_eq!(front_tab(&app).as_deref(), Some("brushes"));
    assert_eq!(legacy_view(&app)["dockTabs"]["brushes"], json!(0));
    ui_set(&mut app, json!({"dockTabs": {"brushes": 1}}));
    assert_eq!(front_tab(&app).as_deref(), Some("brushSettings"));
}

#[test]
fn showing_the_hidden_group_puts_brushes_in_front() {
    let mut app = app();
    show_panel(&mut app, "brushSettings", Some(true)).unwrap();
    ui_set(&mut app, json!({"panels": {"brushes": false}}));
    assert!(!is_shown(&app, "brushes") && !is_shown(&app, "brushSettings"));
    ui_set(&mut app, json!({"panels": {"brushes": true}}));
    assert!(is_shown(&app, "brushes") && is_shown(&app, "brushSettings"));
    assert_eq!(front_tab(&app).as_deref(), Some("brushes"));
}

#[test]
fn a_saved_workspace_keeps_the_order_it_was_saved_with() {
    use craft::behavior::dock::{Action, DockPlacement};
    let mut old = app();
    show_panel(&mut old, "brushSettings", Some(true)).unwrap();
    // The order workspaces were saved with before: Brushes, then Brush Settings.
    crate::panel_docking::apply(
        &mut old,
        vec![Action::move_beside("brushes".to_owned(), "brushSettings".to_owned(), DockPlacement::tab(Some("brushSettings".to_owned())))],
    )
    .unwrap();
    assert_eq!(probe::group_of(&old, "brushes"), ["brushes", "brushSettings"]);
    let saved = crate::dock::snapshot(&old);

    let mut new = app();
    crate::dock::apply(&mut new, &saved);
    assert_eq!(probe::group_of(&new, "brushes"), ["brushes", "brushSettings"]);
}
