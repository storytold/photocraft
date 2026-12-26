//! #33466: with Delete Anchor Point a bare Enter puts the saved path targeted in the Paths panel away: its outline goes,
//! the panel selects no path, and the next clicks delete nothing.

use egui::{Key, Modifiers, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;

use super::tests::{click, steps};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::direct_select::{active_paths, candidates};
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    prepared(PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default()))
}

fn prepared(mut app: Box<PhotocraftApp>) -> Box<PhotocraftApp> {
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let square = json!({"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]}]});
    app.run("path.set", json!({"name": "Path 1", "path": square})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::DeleteAnchorPoint;
    app.ui.selected_path = Some("Path 1".into());
    app
}

/// After a click on empty canvas, which hides the anchors, and after one more on a corner, which selects it.
#[test]
fn enter_puts_the_targeted_path_away_and_clicks_then_delete_nothing() {
    for select_corner in [false, true] {
        let mut app = app();
        click(&mut app, [750.0, 100.0], Modifiers::NONE);
        if select_corner {
            click(&mut app, [300.0, 300.0], Modifiers::NONE);
            assert_eq!(app.ui.direct_selection.anchors, [[0, 1]]);
        }
        let (before, n) = (app.session.active().unwrap().doc.paths[0].path.clone(), steps(&app));
        testing::key(&mut app, Key::Enter, Modifiers::NONE);
        assert_eq!(app.ui.selected_path, None, "corner selected: {select_corner}");
        assert!(active_paths(&app).is_empty() && candidates(&app).is_empty(), "no outline or anchors are drawn");
        click(&mut app, [300.0, 300.0], Modifiers::NONE);
        click(&mut app, [300.0, 300.0], Modifiers::NONE);
        assert_eq!(app.session.active().unwrap().doc.paths[0].path, before);
        assert_eq!(steps(&app), n, "neither Enter nor the clicks add a History step");
    }
}

/// A click on the path's row leaves the keyboard on the panel's list, which gets the Enter instead of the canvas.
#[test]
fn enter_right_after_the_click_on_the_paths_row_puts_it_away_too() {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = prepared(PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default()));
        app.ui.selected_path = None;
        crate::panel_docking::show_panel(&mut app, "paths", Some(true)).unwrap();
        app
    });
    h.run_steps(8);
    let pos = h.get_by_role_and_label(egui::accesskit::Role::ListItem, "Path 1").rect().left_center() + vec2(60.0, 0.0);
    h.event(egui::Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
    assert_eq!(h.state().ui.selected_path.as_deref(), Some("Path 1"));
    let n = steps(h.state());
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().ui.selected_path, None);
    assert_eq!(steps(h.state()), n, "Enter adds no History step");
}
