//! #28310: Lock Workspace keeps panels where they are; F7 and the Window menu still hide and show them.

use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use serde_json::{Value, json};

use super::{PhotocraftApp, is_front, is_shown, probe, show, show_panel};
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

/// A hide asked while the dock draws (as a button in a panel's body asks it) is held until the pass ends, and the
/// panel is hidden then, under the lock too.
#[test]
fn a_hide_asked_while_the_dock_draws_hides_the_panel_under_the_lock() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    for (panel, x) in [("info", 100), ("gradients", 700)] {
        show_panel(&mut app, panel, Some(true)).unwrap();
        invoke(&mut app, "window.panel.float", json!({"panel": panel, "x": x, "y": 100})).unwrap();
    }
    invoke(&mut app, "workspace.lock", json!({})).unwrap();
    let mut asked = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1400.0, 900.0)).build_app(
        move |ui, app: &mut PhotocraftApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                if !asked && is_front(app, "gradients") {
                    asked = true;
                    // What a panel body does: the hide goes to the running dock pass.
                    craft::ui::docking::open_requests::<String>(ui.ctx());
                    show_panel(app, "gradients", None).unwrap();
                    let _ = craft::ui::docking::close_requests::<String>(ui.ctx());
                    assert!(is_shown(app, "gradients"), "the hide waits for the end of the pass");
                }
                show(app, ui, false);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(6);
    assert!(!is_shown(h.state(), "gradients"), "the pass hid the Gradients panel");
    assert!(is_shown(h.state(), "info"), "the other panel stays");
    assert!(h.state().workspaces.set.locked, "the lock stays on");
}

/// A toggle while the mouse holds the divider above the bottom dock saves no step of the drag, locked or not; its end does.
/// Hiding Paths, the only panel there, takes the dragged divider away too.
#[test]
fn a_toggle_during_a_divider_drag_leaves_the_layout_unsaved_until_the_drag_ends() {
    for (locked, hidden) in [(false, "layers"), (true, "layers"), (true, "paths")] {
        let case = format!("locked {locked}, hiding {hidden}");
        let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": 400, "height": 300, "name": "Drag"})).unwrap();
            app
        });
        h.run_steps(6);
        invoke(h.state_mut(), "window.panel.move", json!({"panel": "paths", "anchor": "canvas", "zone": "bottom"})).unwrap();
        if locked {
            invoke(h.state_mut(), "workspace.lock", json!({})).unwrap();
        }
        h.run_steps(6);
        let saved = h.state().session.prefs().panel_layout.clone();
        assert!(saved.is_object(), "{case}: the move saved the layout");

        let button = |pos: Pos2, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let top = |h: &Harness<'_, Box<PhotocraftApp>>| probe::group_rect(h, "paths").expect("Paths below the documents").top();
        let start = top(&h);
        let from = pos2(h.state().last_canvas_rect.center().x, start - 1.0);
        let to = from - vec2(0.0, 60.0);
        h.event(Event::PointerMoved(from));
        h.run_steps(1);
        h.event(button(from, true));
        h.run_steps(1);
        for step in [0.5, 1.0] {
            h.event(Event::PointerMoved(from + (to - from) * step));
            h.run_steps(1);
        }
        // The pointer rests on the divider for a few passes.
        h.run_steps(2);
        assert!(top(&h) < start, "{case}: the divider moves with the pointer");

        invoke(h.state_mut(), &format!("window.panel.{hidden}"), json!({})).unwrap();
        assert!(!is_shown(h.state(), hidden), "{case}: the toggle hides the panel");
        assert_eq!(h.state().session.prefs().panel_layout, saved, "{case}: the toggle saves no step of the drag");

        // The dock ends the drag in its next pass, as the panels changed under it.
        h.event(button(to, false));
        h.run_steps(4);
        let after = h.state().session.prefs().panel_layout.clone();
        assert_ne!(after, saved, "{case}: the end of the drag saves the layout");
        assert_eq!(after, crate::dock::snapshot(h.state()), "{case}: as it is on screen");
    }
}
