//! #31072: Enter and Escape work in Perspective Warp from the moment it opens, before a corner was clicked.

use craft::ui::runtime::overlay::open_popups;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;

/// Perspective Warp just opened on a painted layer of a 200 x 120 document.
fn warping() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 190, 110), &[0.2, 0.6, 0.9, 1.0]);
            Ok(())
        })
        .unwrap();
    testing::shown(&mut app);
    let ctx = app.ctx().clone();
    crate::distort_ui::menu(&mut app, &ctx, "edit.perspectiveWarp", &json!({})).unwrap().unwrap();
    testing::frame(&mut app);
    app
}

fn draw_plane(app: &mut PhotocraftApp) {
    testing::press(app, [40.0, 30.0], Modifiers::NONE);
    testing::move_to(app, [140.0, 90.0], Modifiers::NONE);
    testing::release(app, [140.0, 90.0], Modifiers::NONE);
    assert_eq!(planes(app), Some(1));
}

/// The planes of the open session; `None` once it ended.
fn planes(app: &PhotocraftApp) -> Option<usize> {
    app.distort.perspective.as_ref().map(|session| session.warp.planes().len())
}

/// The history steps and the layer's pixels.
fn document(app: &PhotocraftApp) -> (usize, Vec<f32>) {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let mut pixels = Vec::new();
    layer.surface().unwrap().read_region_into(st.doc.bounds(), &mut pixels);
    (st.history.past_len(), pixels)
}

#[test]
fn enter_and_escape_end_the_session_before_a_corner_was_clicked() {
    for key in [Key::Escape, Key::Enter] {
        for drawn in [false, true] {
            let mut app = warping();
            let before = document(&app);
            if drawn {
                draw_plane(&mut app);
            }
            testing::key(&mut app, key, Modifiers::NONE);
            assert_eq!(planes(&app), None, "{key:?}, a plane drawn: {drawn}");
            assert!(document(&app) == before, "{key:?}, a plane drawn: {drawn}: the layer and the history stay");
        }
    }
}

#[test]
fn escape_during_a_corner_drag_ends_the_drag_alone() {
    let mut app = warping();
    draw_plane(&mut app);
    let drawn = app.distort.perspective.as_ref().unwrap().warp.planes().to_vec();
    testing::press(&mut app, [40.0, 30.0], Modifiers::NONE);
    testing::move_to(&mut app, [60.0, 50.0], Modifiers::NONE);
    testing::key(&mut app, Key::Escape, Modifiers::NONE);
    testing::release(&mut app, [60.0, 50.0], Modifiers::NONE);
    assert_eq!(app.distort.perspective.as_ref().map(|session| session.warp.planes()), Some(&drawn[..]));
}

/// The real window with Perspective Warp just opened on a filled layer.
fn warping_window() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#3080c0"})).unwrap();
        app
    });
    h.run_steps(8);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.perspectiveWarp", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(planes(h.state()), Some(0));
    h
}

fn press_key(h: &mut Harness<'_, Box<PhotocraftApp>>, key: Key) {
    for pressed in [true, false] {
        h.event(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
}

/// A click in a panel leaves the focus on that panel's tab: Escape still ends the session, and Enter stays the tab's. The
/// options bar's own controls keep both keys.
#[test]
fn escape_ends_the_session_while_a_panel_has_the_focus() {
    for (role, label, key, ends) in [
        (Role::Tab, "Properties", Key::Escape, true),
        (Role::Tab, "Properties", Key::Enter, false),
        (Role::Button, "Cancel Perspective Warp", Key::Escape, false),
    ] {
        let mut h = warping_window();
        h.get_by_role_and_label(role, label).focus();
        h.run_steps(3);
        assert!(h.get_by_role_and_label(role, label).is_focused(), "{label}");
        press_key(&mut h, key);
        assert_eq!(planes(h.state()).is_none(), ends, "{label}, {key:?}");
    }
}

/// The first Escape closes a menu opened with the pointer, the next one ends the session.
#[test]
fn escape_closes_an_open_menu_before_it_ends_the_session() {
    for opener in ["More options", "Add image"] {
        let mut h = warping_window();
        let at = h.get_by_role_and_label(Role::Button, opener).rect().center();
        crate::layers_panel_nodes::click(&mut h, at, Modifiers::NONE);
        assert!(!open_popups(&h.ctx).is_empty(), "{opener} opens");
        press_key(&mut h, Key::Escape);
        h.run_steps(20);
        assert!(open_popups(&h.ctx).is_empty(), "{opener} closes");
        assert_eq!(planes(h.state()), Some(0), "{opener}: the session goes on");
        press_key(&mut h, Key::Escape);
        assert_eq!(planes(h.state()), None, "{opener}: the next Escape ends it");
    }
}

/// Hiding the options bar while one of its buttons has the focus takes the focus away, so Escape ends the session again.
#[test]
fn escape_ends_the_session_after_the_focused_options_bar_was_hidden() {
    for click in [false, true] {
        let mut h = warping_window();
        h.get_by_role_and_label(Role::Button, "Cancel Perspective Warp").focus();
        h.run_steps(3);
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "window.panel.options", json!({"show": false})).unwrap();
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Button, "Cancel Perspective Warp").is_none(), "the bar is hidden");
        if click {
            let middle = h.ctx.content_rect().center();
            crate::layers_panel_nodes::click(&mut h, middle, Modifiers::NONE);
        }
        assert_eq!(planes(h.state()), Some(0));
        press_key(&mut h, Key::Escape);
        assert_eq!(planes(h.state()), None, "a click on the canvas first: {click}");
    }
}
