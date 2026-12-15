//! Live on-canvas brush size preview when resizing via UI controls (Brush Preset pickers, Brushes
//! panel, Brush Settings › Brush Tip Shape, Adjustment Brush task bar).

use egui::accesskit::Role;
use egui::epaint::Shape;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;
use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness(tool: Tool) -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        app.ui.tool = tool;
        app
    });
    h.run_steps(8);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [400.0, 300.0];
    v.clear_pending();
    h.run_steps(2);
    h
}

fn flatten<'a>(shape: &'a Shape, clip: Rect, out: &mut Vec<(&'a Shape, Rect)>) {
    match shape {
        Shape::Vec(v) => v.iter().for_each(|s| flatten(s, clip, out)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|c| flatten(&c.shape, clip.intersect(c.clip_rect), out)),
        _ => out.push((shape, clip)),
    }
}

/// Circle shapes stroked round `centre` (within 2 pt) in the last frame's output.
fn circles_at(h: &H, centre: Pos2) -> Vec<(f32, Rect)> {
    let mut found = Vec::new();
    for clipped in &h.output().shapes {
        let mut all = Vec::new();
        flatten(&clipped.shape, clipped.clip_rect, &mut all);
        for (shape, clip) in all {
            if let Shape::Circle(c) = shape
                && c.fill == Color32::TRANSPARENT
                && c.stroke.width > 0.0
                && c.center.distance(centre) <= 2.0
            {
                found.push((c.radius, clip));
            }
        }
    }
    found
}

/// Non-empty path shapes whose bounding box contains or sits round `centre` in the last frame.
fn paths_near(h: &H, centre: Pos2, reach: f32) -> Vec<(Rect, bool)> {
    let mut found = Vec::new();
    for clipped in &h.output().shapes {
        let mut all = Vec::new();
        flatten(&clipped.shape, clipped.clip_rect, &mut all);
        for (shape, _) in all {
            if let Shape::Path(p) = shape
                && p.stroke.width > 0.0
                && p.points.len() >= 2
            {
                let bounds = Rect::from_points(&p.points);
                if bounds.expand(reach).contains(centre) && bounds.width() < 600.0 && bounds.height() < 600.0 {
                    found.push((bounds, p.closed));
                }
            }
        }
    }
    found
}

fn size_slider(h: &H) -> Rect {
    h.query_all_by_role(Role::Slider)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Size"))
        .expect("a Size slider is shown")
        .rect()
}

fn open_popover_rect(h: &H) -> Rect {
    h.query_all_by_role(Role::Dialog)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.contains("Brush")))
        .expect("the Brush Preset popover is open")
        .rect()
}

fn press(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
}

#[test]
fn canvas_picker_size_drag_shows_growing_outline_beside_popover_and_clears_on_release() {
    let mut h = harness(Tool::Brush);
    let canvas = h.state().last_canvas_rect;
    // Open the canvas right-click Brush Preset picker right of centre so ample canvas lies to its left.
    let open_at = pos2(canvas.center().x + 80.0, canvas.center().y - 40.0);
    crate::brush_picker::open(h.state_mut(), [open_at.x, open_at.y]);
    h.run_steps(4);

    assert!(!h.state().brush_size_preview.active(), "no preview before touching Size");
    assert!(h.state().brush_size_preview.last_centre().is_none(), "nothing painted at rest");

    let popover = open_popover_rect(&h);
    let slider = size_slider(&h);
    let start = pos2(slider.left() + slider.width() * 0.15, slider.center().y);
    h.event(Event::PointerMoved(start));
    h.run_steps(1);
    press(&mut h, start, true);
    h.run_steps(1);

    let mut at = start;
    for _ in 0..4 {
        at += vec2(6.0, 0.0);
        h.event(Event::PointerMoved(at));
        h.run_steps(1);
    }
    assert!(h.state().brush_size_preview.active(), "preview is active during the drag");
    let c1 = h.state().brush_size_preview.last_centre().expect("preview painted during drag");
    assert!(canvas.contains(c1), "preview centre {c1:?} lies inside canvas {canvas:?}");
    assert!(c1.x < popover.left(), "preview centre {c1:?} sits to the left of the popover {popover:?}");
    let r1 = circles_at(&h, c1).into_iter().map(|(r, _)| r).fold(0.0f32, f32::max);
    assert!(r1 > 0.0, "a brush circle is stroked at {c1:?}");

    // Drag further right: the brush grows and the preview circle grows with it.
    let size_mid = h.state().session.tools.brush.size;
    for _ in 0..10 {
        at += vec2(8.0, 0.0);
        h.event(Event::PointerMoved(at));
        h.run_steps(1);
    }
    assert!(h.state().session.tools.brush.size > size_mid, "dragging right enlarged the brush");
    let c2 = h.state().brush_size_preview.last_centre().expect("preview stays painted");
    assert!(c2.x < popover.left(), "preview stays to the left of the popover without jumping");
    let r2 = circles_at(&h, c2).into_iter().map(|(r, _)| r).fold(0.0f32, f32::max);
    assert!(r2 > r1, "larger brush paints a larger preview circle ({r2} > {r1})");

    // Doubling canvas zoom doubles the painted preview circle's screen radius.
    h.state_mut().ui.views[0].zoom = 2.0;
    at += vec2(1.0, 0.0);
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    let c_zoom = h.state().brush_size_preview.last_centre().expect("preview paints at 200% zoom");
    let r_zoom = circles_at(&h, c_zoom).into_iter().map(|(r, _)| r).fold(0.0f32, f32::max);
    assert!(r_zoom > r2 * 1.5, "preview scales with canvas zoom ({r_zoom} vs {r2})");

    // Releasing ends the drag and clears the preview in the same frame.
    press(&mut h, at, false);
    h.run_steps(1);
    assert!(!h.state().brush_size_preview.active(), "release clears the preview");
    assert!(h.state().brush_size_preview.last_centre().is_none(), "no preview painted after release");
}

#[test]
fn canvas_picker_escape_clears_preview() {
    let mut h = harness(Tool::Brush);
    let c = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [c.x, c.y]);
    h.run_steps(4);

    let slider = size_slider(&h);
    let from = pos2(slider.left() + slider.width() * 0.2, slider.center().y);
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    press(&mut h, from, true);
    h.run_steps(1);
    h.event(Event::PointerMoved(from + vec2(30.0, 0.0)));
    h.run_steps(1);
    assert!(h.state().brush_size_preview.active(), "preview runs during drag");

    h.event(Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert!(!h.state().brush_size_preview.active(), "Escape clears the preview");
    assert!(h.state().brush_size_preview.last_centre().is_none(), "no preview painted after Escape");
}

#[test]
fn options_bar_picker_size_drag_places_preview_right_of_popover() {
    let mut h = harness(Tool::Brush);
    let chip = h
        .query_all_by_role(Role::Group)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l == "Brush Preset"))
        .expect("options bar Brush Preset chip")
        .rect();
    h.event(Event::PointerMoved(chip.center()));
    h.run_steps(1);
    press(&mut h, chip.center(), true);
    h.run_steps(1);
    press(&mut h, chip.center(), false);
    h.run_steps(4);

    let popover = open_popover_rect(&h);
    let slider = size_slider(&h);
    let from = pos2(slider.left() + slider.width() * 0.2, slider.center().y);
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    press(&mut h, from, true);
    h.run_steps(1);
    let mut at = from;
    for _ in 0..6 {
        at += vec2(8.0, 0.0);
        h.event(Event::PointerMoved(at));
        h.run_steps(1);
    }

    let canvas = h.state().last_canvas_rect;
    let centre = h.state().brush_size_preview.last_centre().expect("options bar picker paints preview");
    assert!(canvas.contains(centre), "preview centre {centre:?} lies inside canvas {canvas:?}");
    assert!(centre.x > popover.right(), "options bar picker sits on the left edge, so preview {centre:?} sits right of popover {popover:?}");
    assert!(!circles_at(&h, centre).is_empty(), "brush circle stroked beside options bar picker");

    press(&mut h, at, false);
    h.run_steps(1);
    assert!(!h.state().brush_size_preview.active(), "release clears options bar preview");
}

#[test]
fn brushes_panel_and_brush_settings_size_drags_preview_at_canvas_centre() {
    let mut h = harness(Tool::Brush);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.brushes", json!({"show": true})).unwrap();
    h.run_steps(6);

    let slider = size_slider(&h);
    let from = pos2(slider.left() + slider.width() * 0.2, slider.center().y);
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    press(&mut h, from, true);
    h.run_steps(1);
    let mut at = from;
    for _ in 0..6 {
        at += vec2(6.0, 0.0);
        h.event(Event::PointerMoved(at));
        h.run_steps(1);
    }
    let canvas_centre = h.state().last_canvas_rect.center();
    let centre = h.state().brush_size_preview.last_centre().expect("Brushes panel drag paints preview");
    assert!(centre.distance(canvas_centre) < 2.0, "docked Brushes panel previews at canvas centre ({centre:?} vs {canvas_centre:?})");
    assert!(!circles_at(&h, centre).is_empty(), "circle stroked at canvas centre");
    press(&mut h, at, false);
    h.run_steps(1);
    assert!(!h.state().brush_size_preview.active(), "release clears Brushes panel preview");

    // Brush Settings › Brush Tip Shape Size drag previews at canvas centre too.
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.brushes", json!({"show": false})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.brushSettings", json!({"show": true})).unwrap();
    h.state_mut().ui.brush_section = 0;
    h.run_steps(6);
    let slider = size_slider(&h);
    let from = pos2(slider.left() + slider.width() * 0.25, slider.center().y);
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    press(&mut h, from, true);
    h.run_steps(1);
    let mut at = from;
    for _ in 0..6 {
        at += vec2(6.0, 0.0);
        h.event(Event::PointerMoved(at));
        h.run_steps(1);
    }
    let centre = h.state().brush_size_preview.last_centre().expect("Brush Settings drag paints preview");
    assert!(centre.distance(h.state().last_canvas_rect.center()) < 2.0, "Brush Settings previews at canvas centre");
    press(&mut h, at, false);
    h.run_steps(1);
    assert!(!h.state().brush_size_preview.active(), "release clears Brush Settings preview");

    // Brush Settings › Dual Brush has its own Size slider, which must NOT trigger the primary tip preview.
    let dual_idx = crate::brush_panel::SECTIONS.iter().position(|(name, _)| *name == "Dual Brush").expect("Dual Brush section");
    h.state_mut().ui.brush_section = dual_idx;
    h.state_mut().run("tools.setBrush", json!({"brush": {"dualBrush": {"enabled": true}}})).unwrap();
    h.run_steps(4);
    let dual_slider = size_slider(&h);
    let d_from = pos2(dual_slider.left() + dual_slider.width() * 0.3, dual_slider.center().y);
    h.event(Event::PointerMoved(d_from));
    h.run_steps(1);
    press(&mut h, d_from, true);
    h.run_steps(1);
    h.event(Event::PointerMoved(d_from + vec2(12.0, 0.0)));
    h.run_steps(1);
    assert!(!h.state().brush_size_preview.active(), "Dual Brush Size must not arm the primary tip preview");
    assert!(h.state().brush_size_preview.last_centre().is_none(), "no primary tip preview during Dual Brush Size drag");
    press(&mut h, d_from + vec2(12.0, 0.0), false);
    h.run_steps(1);
}

#[test]
fn tip_shapes_soft_full_size_pencil_and_small_tip_render_matching_outlines() {
    let mut h = harness(Tool::Brush);
    let c = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [c.x + 80.0, c.y]);
    h.run_steps(4);

    // 1. Soft round brush: Full Size Brush Tip renders a wider ring than Normal Brush Tip.
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": 60, "hardness": 0.0, "roundness": 1.0, "angle": 0.0}})).unwrap();
    h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": "normalTip"})).unwrap();
    let slider = size_slider(&h);
    let at = pos2(slider.left() + slider.width() * 0.35, slider.center().y);
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    press(&mut h, at, true);
    h.run_steps(1);
    h.event(Event::PointerMoved(at + vec2(4.0, 0.0)));
    h.run_steps(1);
    let normal_centre = h.state().brush_size_preview.last_centre().expect("normal tip paints");
    let normal_r = circles_at(&h, normal_centre).into_iter().map(|(r, _)| r).fold(0.0f32, f32::max);

    h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": "fullSizeTip"})).unwrap();
    h.event(Event::PointerMoved(at + vec2(5.0, 0.0)));
    h.run_steps(1);
    let full_centre = h.state().brush_size_preview.last_centre().expect("full tip paints");
    let full_r = circles_at(&h, full_centre).into_iter().map(|(r, _)| r).fold(0.0f32, f32::max);
    assert!(full_r > normal_r, "Full Size Brush Tip ({full_r}) is wider than Normal Brush Tip ({normal_r}) for a soft brush");
    press(&mut h, at + vec2(5.0, 0.0), false);
    h.run_steps(1);

    // 2. Elliptical round brush: draws a closed traced outline, not a plain circle.
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": 60, "hardness": 1.0, "roundness": 0.35, "angle": 0.0}})).unwrap();
    h.run_steps(1);
    let e_at = pos2(slider.left() + slider.width() * 0.35, slider.center().y);
    h.event(Event::PointerMoved(e_at));
    h.run_steps(1);
    press(&mut h, e_at, true);
    h.run_steps(1);
    h.event(Event::PointerMoved(e_at + vec2(6.0, 0.0)));
    h.run_steps(1);
    let ell_centre = h.state().brush_size_preview.last_centre().expect("elliptical tip paints");
    let ell_paths = paths_near(&h, ell_centre, 4.0);
    assert!(
        ell_paths.iter().any(|(b, closed)| *closed && b.width() > b.height() * 1.5),
        "flattened elliptical tip paints a wide closed outline: {ell_paths:?}"
    );
    press(&mut h, e_at + vec2(6.0, 0.0), false);
    h.run_steps(1);

    // 3. Very small brush (1 px): draws small-tip crosshair arms extending beyond the dot.
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": 2, "hardness": 1.0, "roundness": 1.0, "angle": 0.0}})).unwrap();
    h.run_steps(1);
    // Step down to 1 px via keyboard arrow on the focused Size slider.
    h.event(Event::Key { key: Key::ArrowLeft, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert!((h.state().session.tools.brush.size - 1.0).abs() < 0.01, "ArrowLeft stepped size to 1 px");
    let small_centre = h.state().brush_size_preview.last_centre().expect("1 px tip paints");
    let arm_paths = paths_near(&h, small_centre, 12.0);
    assert!(arm_paths.iter().filter(|(_, closed)| !closed).count() >= 4, "1 px brush draws the four small-tip arms: {arm_paths:?}");

    // 4. Pencil tool: draws its aliased pixel cell.
    h.state_mut().ui.tool = Tool::Pencil;
    h.run_steps(2);
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": 12}})).unwrap();
    let slider = size_slider(&h);
    let p_at = pos2(slider.left() + slider.width() * 0.25, slider.center().y);
    h.event(Event::PointerMoved(p_at));
    h.run_steps(1);
    press(&mut h, p_at, true);
    h.run_steps(1);
    h.event(Event::PointerMoved(p_at + vec2(8.0, 0.0)));
    h.run_steps(1);
    let p_centre = h.state().brush_size_preview.last_centre().expect("Pencil tip paints");
    assert!(!circles_at(&h, p_centre).is_empty() || !paths_near(&h, p_centre, 20.0).is_empty(), "Pencil draws its pixel cell outline");
    press(&mut h, p_at + vec2(8.0, 0.0), false);
    h.run_steps(1);
}

#[test]
fn keyboard_arrow_on_size_slider_pulses_preview_and_expires() {
    let mut h = harness(Tool::Brush);
    let c = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [c.x + 80.0, c.y]);
    h.run_steps(4);

    let slider = size_slider(&h);
    // Focus the Size slider with a click on its thumb area, then step with Right arrow.
    h.event(Event::PointerMoved(slider.center()));
    h.run_steps(1);
    press(&mut h, slider.center(), true);
    h.run_steps(1);
    press(&mut h, slider.center(), false);
    h.run_steps(1);

    let before = h.state().session.tools.brush.size;
    h.event(Event::Key { key: Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert!(h.state().session.tools.brush.size > before, "ArrowRight grew the brush");
    assert!(h.state().brush_size_preview.active(), "keyboard step activates the timed preview");
    let centre = h.state().brush_size_preview.last_centre().expect("keyboard step paints preview");
    assert!(!circles_at(&h, centre).is_empty(), "brush circle paints after keyboard step");
    // Accessibility: focus stays on the Size slider and its exposed numeric value reflects the edit.
    let focused_slider = h
        .query_all_by_role(Role::Slider)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Size"))
        .expect("Size slider remains exposed in the accessibility tree");
    assert!(focused_slider.is_focused(), "preview must not steal keyboard focus from the Size slider");
    assert!(
        focused_slider.accesskit_node().numeric_value().is_some_and(|v| v > f64::from(before)),
        "Size slider accessibility numeric_value tracks the stepped brush size"
    );

    // Advance past PULSE_SECONDS: the preview clears on its own.
    let steps = ((PULSE_SECONDS * 60.0).ceil() as usize) + 4;
    h.run_steps(steps);
    assert!(!h.state().brush_size_preview.active(), "timed pulse expired");
    assert!(h.state().brush_size_preview.last_centre().is_none(), "no preview after pulse expiry");
}

#[test]
fn popover_placement_is_continuous_and_never_jumps_sides_as_brush_grows() {
    let canvas = Rect::from_min_max(pos2(40.0, 60.0), pos2(1040.0, 860.0));
    let gap = 16.0;

    // Popover with wider room on the left (like right-clicking in the middle/right of the canvas).
    let popover_right = Rect::from_min_max(pos2(540.0, 350.0), pos2(860.0, 720.0));
    let left_room = popover_right.left() - canvas.left();
    let mut prev_x = f32::INFINITY;
    for r in [2.0, 13.0, 40.0, 90.0, 150.0, 240.0, 400.0, 1500.0] {
        let p = anchor_centre(canvas, PreviewAnchor::Popover(popover_right), vec2(r, r), gap);
        assert!(canvas.contains(p), "radius {r}: centre {p:?} stays inside canvas");
        assert!(p.x < popover_right.left(), "radius {r}: stays on left side of popover");
        assert!(p.x <= prev_x, "radius {r}: moves monotonically left without jumping ({} <= {prev_x})", p.x);
        if 2.0 * r <= left_room {
            assert!(p.x - r >= canvas.left(), "radius {r}: left outline edge stays inside canvas");
            assert!(p.x + r <= popover_right.left(), "radius {r}: right outline edge stays clear of popover");
        }
        if 2.0 * r <= canvas.height() {
            assert!(p.y - r >= canvas.top() && p.y + r <= canvas.bottom(), "radius {r}: vertical outline stays inside canvas");
        }
        prev_x = p.x;
    }

    // Popover left of canvas centre where the right strip fits a 150 pt radius (420 pt) but the left (260 pt) does not.
    let popover_mid_left = Rect::from_min_max(pos2(300.0, 350.0), pos2(620.0, 720.0));
    let right_room = canvas.right() - popover_mid_left.right();
    let mut prev_x = f32::NEG_INFINITY;
    for r in [2.0, 13.0, 40.0, 90.0, 150.0, 200.0, 400.0] {
        let p = anchor_centre(canvas, PreviewAnchor::Popover(popover_mid_left), vec2(r, r), gap);
        assert!(canvas.contains(p), "radius {r}: centre {p:?} stays inside canvas");
        assert!(p.x > popover_mid_left.right(), "radius {r}: chooses the wider right side");
        assert!(p.x >= prev_x, "radius {r}: moves monotonically right without jumping ({} >= {prev_x})", p.x);
        if 2.0 * r <= right_room {
            assert!(p.x - r >= popover_mid_left.right(), "radius {r}: outline stays clear of popover");
            assert!(p.x + r <= canvas.right(), "radius {r}: outline stays inside canvas");
        }
        prev_x = p.x;
    }

    // Popover near the left edge of the canvas (like Options bar Brush Preset picker).
    let popover_left = Rect::from_min_max(pos2(50.0, 64.0), pos2(370.0, 460.0));
    let right_room = canvas.right() - popover_left.right();
    let mut prev_x = f32::NEG_INFINITY;
    for r in [2.0, 13.0, 40.0, 150.0, 400.0, 1500.0] {
        let p = anchor_centre(canvas, PreviewAnchor::Popover(popover_left), vec2(r, r), gap);
        assert!(canvas.contains(p), "radius {r}: centre {p:?} stays inside canvas");
        assert!(p.x > popover_left.right(), "radius {r}: stays on right side of popover");
        assert!(p.x >= prev_x, "radius {r}: moves monotonically right without jumping ({} >= {prev_x})", p.x);
        if 2.0 * r <= right_room {
            assert!(p.x - r >= popover_left.right(), "radius {r}: outline stays clear of popover");
            assert!(p.x + r <= canvas.right(), "radius {r}: outline stays inside canvas");
        }
        prev_x = p.x;
    }
}

#[test]
fn closing_brush_settings_mid_drag_schedules_idle_clear() {
    let mut h = harness(Tool::Brush);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.brushSettings", json!({"show": true})).unwrap();
    h.state_mut().ui.brush_section = 0;
    h.run_steps(6);

    let slider = size_slider(&h);
    let from = pos2(slider.left() + slider.width() * 0.25, slider.center().y);
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    press(&mut h, from, true);
    h.run_steps(1);
    let moved = from + vec2(12.0, 0.0);
    h.event(Event::PointerMoved(moved));
    h.run_steps(1);
    assert!(h.state().brush_size_preview.active(), "drag arms preview");

    // Hide Brush Settings mid-drag (like pressing F5), then release the pointer with no panel left to emit Commit.
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.brushSettings", json!({"show": false})).unwrap();
    h.run_steps(2);
    press(&mut h, moved, false);
    h.run_steps(1);

    // Before DRAG_IDLE_TIMEOUT expires, the preview schedules a repaint so it won't freeze on screen.
    assert!(h.state().brush_size_preview.active(), "drag waits out idle timeout right after release");
    let repaint_after = h.output().viewport_output.get(&ViewportId::ROOT).map_or(std::time::Duration::MAX, |v| v.repaint_delay);
    assert!(repaint_after.as_secs_f64() <= DRAG_IDLE_TIMEOUT + 0.05, "scheduled a repaint to clear orphaned drag: {repaint_after:?}");

    let steps = ((DRAG_IDLE_TIMEOUT * 60.0).ceil() as usize) + 4;
    h.run_steps(steps);
    assert!(!h.state().brush_size_preview.active(), "orphaned drag cleared after idle timeout");
    assert!(h.state().brush_size_preview.last_centre().is_none(), "no outline painted after idle timeout");
}

#[test]
fn flip_x_and_flip_y_pulse_preview_while_spacing_does_not() {
    let mut h = harness(Tool::Brush);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.brushSettings", json!({"show": true})).unwrap();
    h.state_mut().ui.brush_section = 0;
    h.run_steps(6);

    let click_checkbox = |h: &mut H, label: &str| {
        let rect = h
            .query_all_by_role(Role::CheckBox)
            .find(|n| n.accesskit_node().label().is_some_and(|l| l == label))
            .unwrap_or_else(|| panic!("checkbox {label:?} shown"))
            .rect();
        h.event(Event::PointerMoved(rect.center()));
        h.run_steps(1);
        press(h, rect.center(), true);
        h.run_steps(1);
        press(h, rect.center(), false);
        h.run_steps(1);
    };

    let expire = ((PULSE_SECONDS * 60.0).ceil() as usize) + 4;

    click_checkbox(&mut h, "Flip X");
    assert!(h.state().brush_size_preview.active(), "Flip X pulses the preview");
    assert!(h.state().brush_size_preview.last_centre().is_some(), "Flip X paints on canvas");
    h.run_steps(expire);
    assert!(!h.state().brush_size_preview.active(), "Flip X pulse expires");

    click_checkbox(&mut h, "Flip Y");
    assert!(h.state().brush_size_preview.active(), "Flip Y pulses the preview");
    assert!(h.state().brush_size_preview.last_centre().is_some(), "Flip Y paints on canvas");
    h.run_steps(expire);
    assert!(!h.state().brush_size_preview.active(), "Flip Y pulse expires");

    click_checkbox(&mut h, "Spacing");
    assert!(!h.state().brush_size_preview.active(), "Spacing toggle must not arm the tip preview");
    assert!(h.state().brush_size_preview.last_centre().is_none(), "Spacing toggle paints no preview");
}

#[test]
fn animated_zoom_preview_follows_displayed_zoom_not_target_zoom() {
    let mut h = harness(Tool::Brush);
    // `egui_kittest::Harness` sets `animation_time` to zero, turning motion off; the zoom ease needs it on.
    h.ctx.all_styles_mut(|style| style.animation_time = egui::Style::default().animation_time);
    h.state_mut().run("prefs.set", json!({"values": {"general.animatedZoom": true}})).unwrap();
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": 60, "hardness": 1.0, "roundness": 1.0, "angle": 0.0}})).unwrap();
    let c = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [c.x + 80.0, c.y]);
    h.run_steps(4);

    let slider = size_slider(&h);
    let at = pos2(slider.left() + slider.width() * 0.35, slider.center().y);
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    press(&mut h, at, true);
    h.run_steps(1);
    h.event(Event::PointerMoved(at + vec2(4.0, 0.0)));
    h.run_steps(1);
    let c1 = h.state().brush_size_preview.last_centre().expect("preview paints at 100%");
    let r_100 = circles_at(&h, c1).into_iter().map(|(r, _)| r).fold(0.0f32, f32::max);
    assert!(r_100 > 0.0, "100% radius is positive");

    // Start an animated zoom to 200 %: while easing, the outline tracks intermediate displayed zoom rather than jumping straight to 200 %.
    {
        let v = &mut h.state_mut().ui.views[0];
        v.request_zoom_animation(true);
        v.zoom = 2.0;
    }
    let mut seen = Vec::new();
    let midway = (0..30).any(|_| {
        h.run_steps(1);
        let Some(centre) = h.state().brush_size_preview.last_centre() else { return false };
        let r = circles_at(&h, centre).into_iter().map(|(r, _)| r).fold(0.0f32, f32::max);
        seen.push(r);
        r > r_100 * 1.05 && r < r_100 * 1.85
    });
    assert!(midway, "preview radius follows the eased displayed zoom between {r_100} and ~{}: {seen:?}", r_100 * 2.0);

    press(&mut h, at + vec2(4.0, 0.0), false);
    h.run_steps(1);
}

#[test]
fn flat_tip_resize_rebuilds_traced_contour_when_minimum_thickness_changes() {
    let mut h = harness(Tool::Brush);
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": 10, "hardness": 1.0, "roundness": 0.01, "angle": 0.0}})).unwrap();
    crate::brush_cursor::sync_tip(h.state_mut());

    // Growing a 1 % roundness brush from 10 px to 100 px drops the 0.5 px minimum-thickness floor from 10 % to 1 %.
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": 100, "hardness": 1.0, "roundness": 0.01, "angle": 0.0}})).unwrap();
    crate::brush_cursor::sync_tip(h.state_mut());

    let (_, tip) = h.state().brush_tip.as_ref().expect("traced tip cached");
    let BrushTipOutline::Traced { normal, .. } = &tip.outline else {
        panic!("flattened tip uses a traced outline");
    };
    let max_y = normal.rings().iter().flatten().fold(0.0f32, |m, p| m.max(p[1].abs()));
    let half_height_px = max_y * (tip.diameter as f32 / 2.0);
    assert!(
        half_height_px < 1.5,
        "100 px brush at 1 % roundness should rebuild contour to ~0.5 px half-height, not scale stale 10 px floor (got {half_height_px})"
    );
}
