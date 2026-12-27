//! #28310: Lock Workspace keeps panels where they are; F7 and the Window menu still hide and show them.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::{PhotocraftApp, is_front, is_shown, show, show_panel};
use crate::app::framework::BuildApp;

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params)
}

#[test]
fn a_toggle_hides_and_shows_a_panel_under_the_lock_and_a_close_is_still_refused() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    // A docked tab, and a panel in a window of its own.
    invoke(&mut app, "window.panel.float", json!({"panel": "info"})).unwrap();
    invoke(&mut app, "window.panel.layers", json!({"show": true})).unwrap();
    invoke(&mut app, "workspace.lock", json!({})).unwrap();
    for panel in ["layers", "info"] {
        assert!(is_front(&app, panel), "{panel} starts in front");
        let before = app.ui.docking.layout().clone();

        let refused = invoke(&mut app, "window.panel.close", json!({"panel": panel}));
        assert!(refused.is_err() && is_shown(&app, panel), "the lock refuses closing {panel}: {refused:?}");

        invoke(&mut app, &format!("window.panel.{panel}"), json!({})).unwrap();
        assert!(!is_shown(&app, panel), "the toggle hides {panel}");
        invoke(&mut app, &format!("window.panel.{panel}"), json!({})).unwrap();
        let after = app.ui.docking.layout();
        assert!(after.same_arrangement(&before), "the toggle shows {panel} at its place again");
        assert_eq!(after.floating[0].rect, before.floating[0].rect, "{panel}: the window's place");
    }
    assert!(app.workspaces.set.locked, "the lock stays on");
}

/// A button in a panel's body toggles while the dock draws, so the panel is hidden when the pass ends.
#[test]
fn a_toggle_from_a_panel_body_hides_a_panel_under_the_lock() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    for (panel, x) in [("gradientEditor", 100), ("gradients", 700)] {
        show_panel(&mut app, panel, Some(true)).unwrap();
        invoke(&mut app, "window.panel.float", json!({"panel": panel, "x": x, "y": 100})).unwrap();
    }
    invoke(&mut app, "workspace.lock", json!({})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1400.0, 900.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                show(app, ui, false);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    assert!(is_front(h.state(), "gradients"));
    h.get_by_role_and_label(Role::Button, "Gradients").click();
    h.run_steps(4);
    assert!(!is_shown(h.state(), "gradients"), "the editor's button hides the Gradients panel");
    assert!(is_shown(h.state(), "gradientEditor"));
}
