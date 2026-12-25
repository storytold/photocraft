//! #28325: the zones around the Move tool's transform controls keep their size in screen pixels at every zoom.

use super::*;
use crate::canvas::testing;
use craft::behavior::{Cursor, CursorIcon, PaintedCursor, PointerButton};
use craft::keymap::Mods;
use craft::ui::canvas::ToolHost;
use craft::ui::runtime::windows::{Released, WindowHost};
use egui::Modifiers;
use serde_json::json;

/// A layer of `size` at 200,200 on a white Background, shown at `zoom` and `rotation` with the controls and Auto-Select on.
fn app(size: [f64; 2], zoom: f32, rotation: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    for (command, params) in [
        ("file.new", json!({"width": 600, "height": 550, "background": "white"})),
        ("layer.new.layer", json!({"name": "A"})),
        ("select.rect", json!({"x": 200, "y": 200, "width": size[0], "height": size[1]})),
        ("edit.fill", json!({"contents": "color", "color": "#ff0000"})),
        ("select.deselect", json!({})),
    ] {
        app.run(command, params).unwrap();
    }
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    app.ui.tool_options.move_auto_select = true;
    app.ui.tool_options.move_target = "layer".into();
    app.ui.panels.context_task_bar = false;
    app.ui.extras.snap = false;
    app.sync_views();
    app.ui.views[0].zoom = zoom;
    app.ui.views[0].rotation = rotation;
    app.ui.views[0].center = [200.0 + size[0] as f32 / 2.0, 200.0 + size[1] as f32 / 2.0];
    app.ui.views[0].clear_pending();
    testing::shown(&mut app);
    let shown = testing::view(&app).unwrap();
    assert!((shown.zoom * f64::from(app.ctx().pixels_per_point()) - f64::from(zoom)).abs() < 1e-6, "the canvas shows {zoom}");
    app
}

/// Points `pixels` screen pixels outside each side of a 200x150 layer, near a corner and near the middle.
fn beside(pixels: f64, zoom: f32) -> [[f64; 2]; 8] {
    let out = pixels / f64::from(zoom);
    [
        [400.0 + out, 220.0],
        [400.0 + out, 290.0],
        [200.0 - out, 330.0],
        [200.0 - out, 260.0],
        [220.0, 200.0 - out],
        [310.0, 200.0 - out],
        [380.0, 350.0 + out],
        [290.0, 350.0 + out],
    ]
}

fn pointer(app: &mut PhotocraftApp, at: [f64; 2]) -> Cursor {
    testing::move_to(app, at, Modifiers::NONE);
    craft::ui::runtime::cursor::current(app.ctx()).expect("the canvas supplies a pointer")
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], by: [f64; 2]) {
    let to = [from[0] + by[0], from[1] + by[1]];
    testing::press(app, from, Modifiers::NONE);
    testing::move_to(app, [from[0] + by[0] / 2.0, from[1] + by[1] / 2.0], Modifiers::NONE);
    testing::move_to(app, to, Modifiers::NONE);
    testing::release(app, to, Modifiers::NONE);
}

#[test]
fn a_drag_beside_any_edge_rotates_at_other_zooms() {
    for zoom in [0.5, 2.0] {
        for pixels in [11.0, 12.0, 22.0, 23.0] {
            let mut app = app([200.0, 150.0], zoom, 0.0);
            for at in beside(pixels, zoom) {
                assert!(matches!(pointer(&mut app, at), Cursor::Painted(PaintedCursor::Turn { .. })), "{at:?} at {zoom}: the rotate pointer");
            }
        }
        // One press on each side, at both ends of the band.
        for (side, pixels) in [12.0, 22.0, 12.0, 22.0].into_iter().enumerate() {
            let at = beside(pixels, zoom)[2 * side];
            let mut app = app([200.0, 150.0], zoom, 0.0);
            drag(&mut app, at, [40.0, -60.0]);
            let [a, b, ..] = app.ui.transform.as_ref().unwrap_or_else(|| panic!("{at:?} at {zoom} opens a session")).quad_array();
            assert!((b[1] - a[1]).abs() > 1.0, "{at:?} at {zoom}: the box turns");
            assert!(((b[0] - a[0]).hypot(b[1] - a[1]) - 200.0).abs() < 1e-3, "{at:?} at {zoom}: the size stays");
        }
    }
}

#[test]
fn a_press_past_the_rotate_band_stays_with_move_at_other_zooms() {
    for zoom in [0.5, 2.0] {
        let mut app = app([200.0, 150.0], zoom, 0.0);
        for pixels in [24.0, 26.0] {
            for at in beside(pixels, zoom) {
                assert!(!matches!(pointer(&mut app, at), Cursor::Painted(PaintedCursor::Turn { .. })), "{at:?} at {zoom}");
            }
        }
        drag(&mut app, beside(26.0, zoom)[0], [0.0, -60.0]);
        assert!(app.ui.transform.is_none(), "at {zoom}: no session opens");
    }
}

#[test]
fn the_edges_scale_outside_and_move_on_the_line_and_inside_at_other_zooms() {
    for zoom in [0.5, 2.0] {
        let mut shown = app([200.0, 150.0], zoom, 0.0);
        for at in beside(5.0, zoom) {
            let cursor = pointer(&mut shown, at);
            assert!(matches!(cursor, Cursor::System(CursorIcon::ResizeHorizontal | CursorIcon::ResizeVertical)), "{at:?} at {zoom}: {cursor:?}");
        }
        // On the right and bottom lines, whose pixels lie past the layer, and 4 screen pixels inside the others; halfway
        // between a corner and a middle handle, clear of both handles' reach at half size.
        let inside = 4.0 / f64::from(zoom);
        for at in [[400.0, 238.0], [250.0, 350.0], [200.0 + inside, 238.0], [250.0, 200.0 + inside]] {
            let mut app = app([200.0, 150.0], zoom, 0.0);
            drag(&mut app, at, [40.0, 0.0]);
            assert!(app.ui.transform.is_none(), "{at:?} at {zoom}: no session opens");
            let moved = frame(&app).expect("the layer stays selected");
            assert_eq!([moved.x0, moved.y0, moved.width(), moved.height()], [240.0, 200.0, 200.0, 150.0], "{at:?} at {zoom}");
        }
    }
}

/// With Auto-Select off, a press on the right or bottom line (whose pixel lies past the layer) with ⌘ or Shift held still
/// acts on the layer the box frames: it neither deselects it nor draws a marquee, and the drag moves it.
#[test]
fn a_modified_press_on_the_line_moves_the_framed_layer_at_every_zoom() {
    for zoom in [0.5, 1.0, 2.0] {
        for mods in [Modifiers::COMMAND, Modifiers::SHIFT] {
            for at in [[400.0, 238.0], [250.0, 350.0]] {
                let mut app = app([200.0, 150.0], zoom, 0.0);
                app.ui.tool_options.move_auto_select = false;
                let by = if at[0] == 400.0 { [40.0, 0.0] } else { [0.0, 40.0] };
                let to = [at[0] + by[0], at[1] + by[1]];
                testing::press(&mut app, at, mods);
                testing::move_to(&mut app, [at[0] + by[0] / 2.0, at[1] + by[1] / 2.0], mods);
                testing::move_to(&mut app, to, mods);
                testing::release(&mut app, to, mods);
                assert!(app.ui.transform.is_none(), "{at:?} at {zoom}, {mods:?}: no session opens");
                assert!(!app.session.active().unwrap().selected_layers().is_empty(), "{at:?} at {zoom}, {mods:?}: the layer stays selected");
                let moved = frame(&app).expect("the layer stays selected");
                let expected = [200.0 + by[0], 200.0 + by[1], 200.0, 150.0];
                assert_eq!([moved.x0, moved.y0, moved.width(), moved.height()], expected, "{at:?} at {zoom}, {mods:?}");
            }
        }
    }
}

/// A 200x20 strip turned 45 degrees: its upright frame is 156 pixels square, but its own short side is 20.
#[test]
fn a_thin_turned_smart_object_keeps_its_zones_at_every_zoom() {
    for zoom in [0.5, 2.0] {
        let mut app = app([200.0, 20.0], 1.0, 0.0);
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.run("edit.transform", json!({"rotate": 45})).unwrap();
        app.sync_views();
        app.ui.views[0].zoom = zoom;
        app.ui.views[0].clear_pending();
        testing::shown(&mut app);
        let view = testing::view(&app).unwrap();
        let ppp = app.ctx().pixels_per_point();
        let bounds = frame(&app).unwrap();
        let (_, state) = box_start(&mut app, bounds);
        assert!(state.quad[0].distance(state.quad[1]).min(state.quad[1].distance(state.quad[2])) < 21.0, "the box drawn is the thin turned strip");
        // The upright frame alone would count as large enough, at half size too.
        assert!(measured_bands(&view, &BoxState::from_rect(bounds), ppp).is_some(), "at {zoom}: the upright frame is large");
        assert!(measured_bands(&view, &state, ppp).is_none(), "at {zoom}: the drawn box is too thin for the measured bands");
        let mid = state.quad[0].midpoint(state.quad[1]);
        assert!(!on_edge_line(&mut app, &view, [mid.x, mid.y]), "at {zoom}: no line rule on a box that keeps its legacy zones");
    }
}

/// 60 document pixels are 30 on screen at half size, too few for the bands of opposite sides.
#[test]
fn boxes_small_on_screen_and_rotated_views_keep_their_zones() {
    for (size, zoom, rotation) in [([60.0, 60.0], 0.5, 0.0), ([200.0, 150.0], 2.0, 30.0)] {
        let mut app = app(size, zoom, rotation);
        let at = [200.0 + size[0] + 20.0 / f64::from(zoom), 200.0 + size[1] / 2.0];
        assert!(!matches!(pointer(&mut app, at), Cursor::Painted(PaintedCursor::Turn { .. })), "{size:?} at {zoom}, {rotation}");
        drag(&mut app, at, [0.0, -60.0]);
        assert!(app.ui.transform.is_none(), "{size:?} at {zoom}, {rotation}: no rotate band beside the edge");
    }
}

/// The document's front view floats at half size while the main window shows its other view at double size: a drag from
/// the box's right line in the main window is measured there, and moves the layer.
#[test]
fn a_press_on_the_line_is_measured_in_the_pressed_view() {
    use crate::canvas::{document_display::CanvasHost, document_windows};
    let mut app = app([200.0, 150.0], 2.0, 0.0);
    let ctx = app.ctx().clone();
    let id = app.session.documents()[0].doc.id;
    crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let (pressed, front) = (crate::state::ViewKey::first(id), document_windows::front_key(&app, 0).unwrap());
    assert_ne!(pressed, front, "New Window opened a second view as the front one");
    app.ui.document_windows.float(&front, egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(300.0, 200.0))).unwrap();
    for (key, zoom) in [(pressed, 2.0), (front, 0.5)] {
        let view = document_windows::view_mut(&mut app, key).unwrap();
        view.zoom = zoom;
        view.center = [380.0, 260.0];
        view.clear_pending();
    }
    for _ in 0..4 {
        testing::frame(&mut app);
    }
    assert_eq!(document_windows::front_key(&app, 0), Some(front), "the floating view is still the front one");
    let view = ToolHost::shown_space(&ctx, CanvasHost::main(0).canvas_id()).expect("the main window shows the other view").view;
    let [from, to] = [400.0, 440.0].map(|x| view.to_screen(kurbo::Point::new(x, 238.0)));
    assert!(view.rect.contains(from) && view.rect.contains(to));

    let window = WindowHost::of(&ctx);
    let root = egui::ViewportId::ROOT;
    let settle = |app: &mut PhotocraftApp| (0..4).for_each(|_| testing::frame(app));
    window.inject_click(root, from, PointerButton::Primary, 1, Mods::NONE, true);
    settle(&mut app);
    window.inject_move(root, from + (to - from) / 2.0, Mods::NONE, 0.0);
    settle(&mut app);
    window.inject_move(root, to, Mods::NONE, 0.0);
    settle(&mut app);
    window.inject_release(root, Some(to), Released::Button(PointerButton::Primary));
    settle(&mut app);
    let moved = frame(&app).expect("the layer stays selected");
    assert_eq!([moved.x0, moved.y0, moved.width(), moved.height()], [240.0, 200.0, 200.0, 150.0]);
}
