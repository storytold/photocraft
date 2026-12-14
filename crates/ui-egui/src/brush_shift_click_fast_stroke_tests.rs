//! A ⇧-click line starts where the previous Brush stroke's paint ended (#17941). With Smoothing
//! (10 % by default) and Catch-up on Stroke End off, a quick stroke's brush stops behind the
//! pointer, so the line must start at the brush, not at the pointer's release point.

use egui::{Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Brush;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 600.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let ctx = ui.ctx().clone();
            if !ctx.fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [100.0, 50.0];
    v.clear_pending();
    h.run_steps(2);
    h
}

/// The pointer position that records the document point (x, y): a native mouse Brush sample sits half a physical
/// pixel past the pointer (#18236), which is half a document pixel at the zoom of 1 these tests use; the Eraser's
/// Block mode records the pointer as it is.
fn screen(h: &Harness<'static, Box<PhotocraftApp>>, x: f32, y: f32) -> Pos2 {
    let offset = if h.state().ui.tool == Tool::Brush { 0.5 } else { 0.0 };
    crate::canvas::testing::to_screen(h.state(), [f64::from(x) - offset, f64::from(y) - offset])
}

/// The points of every committed `paint.stroke` (or `paint.pencil`, the Eraser's Block mode), oldest first.
fn strokes(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<Vec<[f64; 2]>> {
    h.state()
        .session
        .journal
        .iter()
        .filter(|(id, _)| id == "paint.stroke" || id == "paint.pencil")
        .map(|(_, p)| {
            let points = p["points"].as_array().expect("points");
            points.iter().map(|q| [q[0].as_f64().expect("x"), q[1].as_f64().expect("y")]).collect()
        })
        .collect()
}

/// The layer's pixel at (x, y), red channel 0..255 (the canvas is white, the brush black).
fn red(h: &Harness<'static, Box<PhotocraftApp>>, x: f64, y: f64) -> u8 {
    let st = h.state().session.active().unwrap();
    let c = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x.floor() as i32, y.floor() as i32);
    (c[0] * 255.0).round() as u8
}

/// A quick Brush stroke through `path` (document points), one pointer move per 60 fps frame,
/// released at its last point; then a ⇧-click at `click`. The stroke's and the line's points.
fn flick_then_shift_click(h: &mut Harness<'static, Box<PhotocraftApp>>, path: &[[f32; 2]], click: [f32; 2]) -> (Vec<[f64; 2]>, Vec<[f64; 2]>) {
    let (Some(first), Some(last)) = (path.first(), path.last()) else { panic!("a path") };
    let start = screen(h, first[0], first[1]);
    h.event(egui::Event::PointerMoved(start));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for q in &path[1..] {
        let q = screen(h, q[0], q[1]);
        h.event(egui::Event::PointerMoved(q));
    }
    h.run_steps(1);
    let end = screen(h, last[0], last[1]);
    h.event(egui::Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    let stroke = strokes(h).last().cloned().expect("the stroke committed");
    let click = screen(h, click[0], click[1]);
    h.event(egui::Event::ModifiersChanged(Modifiers::SHIFT));
    h.event(egui::Event::PointerMoved(click));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: click, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::SHIFT });
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: click, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::SHIFT });
    h.run_steps(3);
    let line = strokes(h).last().cloned().expect("the line committed");
    (stroke, line)
}

/// A 3 px hard brush with `smoothing` (`tools.setBrush` form).
fn small_brush(h: &mut Harness<'static, Box<PhotocraftApp>>, smoothing: Value) {
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": 3, "hardness": 1.0, "smoothing": smoothing}})).unwrap();
}

/// Points from `a` to `b`, `n` steps, without `a`.
fn segment(a: [f32; 2], b: [f32; 2], n: usize) -> impl Iterator<Item = [f32; 2]> {
    (1..=n).map(move |i| {
        let t = i as f32 / n as f32;
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
    })
}

/// Undoes the line, leaving the stroke's paint, and asserts the line started on it.
fn assert_line_starts_on_the_paint(h: &mut Harness<'static, Box<PhotocraftApp>>, line: &[[f64; 2]]) -> [f64; 2] {
    assert_eq!(line.len(), 2, "one line segment: {line:?}");
    let start = line[0];
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(1);
    assert!(red(h, start[0], start[1]) < 64, "the line starts on the stroke's paint, at {start:?}");
    start
}

/// A quick straight stroke at the default 10 % Smoothing: the brush stops about 10 px short of
/// where the pointer came up, and the line starts at the paint's end, not past it.
#[test]
fn a_shift_click_line_after_a_quick_smoothed_stroke_starts_where_the_paint_ended() {
    let mut h = harness();
    small_brush(&mut h, json!({"amount": 0.1, "catchUpOnEnd": false}));
    let path: Vec<[f32; 2]> = std::iter::once([10.0, 90.0]).chain(segment([10.0, 90.0], [130.0, 15.0], 24)).collect();
    let (stroke, line) = flick_then_shift_click(&mut h, &path, [180.0, 80.0]);
    assert_eq!(stroke.last().copied(), Some([130.0, 15.0]), "the stroke's points end at the release");
    let start = assert_line_starts_on_the_paint(&mut h, &line);
    assert_eq!(red(&h, 130.0, 15.0), 255, "the smoothed paint stops short of the release point");
    assert!(start[0] < 125.0, "the line starts behind the release point, where the paint ended: {start:?}");
}

/// The issue's picture: a flick whose tail hooks back along the stroke as the pen comes up. The
/// smoothed paint follows the hook only partly, so it ends further along the stroke than where the
/// pointer came up; the line starts where the paint ended.
#[test]
fn a_shift_click_line_after_a_flick_that_hooks_back_starts_where_the_paint_ended() {
    let mut h = harness();
    small_brush(&mut h, json!({"amount": 0.1, "catchUpOnEnd": false}));
    let path: Vec<[f32; 2]> =
        std::iter::once([10.0, 90.0]).chain(segment([10.0, 90.0], [130.0, 15.0], 24)).chain(segment([130.0, 15.0], [98.0, 35.0], 2)).collect();
    let (stroke, line) = flick_then_shift_click(&mut h, &path, [180.0, 80.0]);
    assert_eq!(stroke.last().copied(), Some([98.0, 35.0]), "the pointer came up partway back along the stroke");
    let start = assert_line_starts_on_the_paint(&mut h, &line);
    assert!(start[0] > 105.0, "the line starts where the paint ended, past where the pointer came up: {start:?}");
}

/// Without smoothing, and with Catch-up on Stroke End, the brush reaches the release point: the
/// line starts there, as before.
#[test]
fn a_shift_click_line_starts_at_the_release_point_when_the_brush_reached_it() {
    for smoothing in [json!({"amount": 0.0}), json!({"amount": 0.1, "catchUpOnEnd": true})] {
        let mut h = harness();
        small_brush(&mut h, smoothing.clone());
        let path: Vec<[f32; 2]> = std::iter::once([10.0, 90.0]).chain(segment([10.0, 90.0], [130.0, 15.0], 24)).collect();
        let (_, line) = flick_then_shift_click(&mut h, &path, [180.0, 80.0]);
        assert_eq!(line, vec![[130.0, 15.0], [180.0, 80.0]], "smoothing {smoothing}");
    }
}

/// The Eraser in Block mode isn't smoothed: the block ends at the release point, so the line starts
/// there even with Smoothing on and Catch-up on Stroke End off. The Eraser's brush is installed first
/// (the first press would do it, replacing the brush with an unsmoothed one), so the smoothing set after
/// it stays in force.
#[test]
fn a_shift_click_line_after_a_block_eraser_stroke_starts_at_the_release_point() {
    let mut h = harness();
    h.state_mut().ui.tool = Tool::Eraser;
    h.state_mut().ui.tool_options.eraser_mode = "block".into();
    crate::canvas::paint_mouse::sync_tool_brush(h.state_mut());
    small_brush(&mut h, json!({"amount": 0.1, "catchUpOnEnd": false}));
    assert_eq!(h.state().session.tools.brush.smoothing.amount, 0.1, "the smoothing is set on the Eraser's brush");
    let path: Vec<[f32; 2]> = std::iter::once([10.0, 90.0]).chain(segment([10.0, 90.0], [130.0, 15.0], 24)).collect();
    let (stroke, line) = flick_then_shift_click(&mut h, &path, [180.0, 80.0]);
    assert_eq!(h.state().session.tools.brush.smoothing.amount, 0.1, "the first press kept the Eraser's smoothing");
    assert_eq!(stroke.last().copied(), Some([130.0, 15.0]), "the stroke ends at the release");
    assert_eq!(line, vec![[130.0, 15.0], [180.0, 80.0]], "the line starts where the block ended");
}

/// Smoothing changed during the drag (⌥+1 runs `tools.smoothing.1`) leaves the stroke being drawn
/// with the Smoothing it started with: its live pixels are the ones committed, so the line starts
/// where that unsmoothed paint ended, the release point, not where 10 % Smoothing would have left
/// the brush (#18541 review).
#[test]
fn a_shift_click_line_follows_the_smoothing_the_stroke_was_drawn_with() {
    let mut h = harness();
    small_brush(&mut h, json!({"amount": 0.0, "catchUpOnEnd": false}));
    let path: Vec<[f32; 2]> = std::iter::once([10.0, 90.0]).chain(segment([10.0, 90.0], [130.0, 15.0], 24)).collect();
    let start = screen(&h, path[0][0], path[0][1]);
    h.event(egui::Event::PointerMoved(start));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for q in &path[1..] {
        let q = screen(&h, q[0], q[1]);
        h.event(egui::Event::PointerMoved(q));
    }
    h.run_steps(1);
    assert!(h.state().live_stroke.is_some(), "the stroke is drawn live");
    // What ⌥+1 runs mid-stroke: the session's Smoothing changes, the stroke being drawn keeps its own.
    h.state_mut().run("tools.setBrush", json!({"brush": {"smoothing": {"enabled": true, "amount": 0.1}}})).unwrap();
    assert_eq!(h.state().session.tools.brush.smoothing.amount, 0.1);
    let end = screen(&h, 130.0, 15.0);
    h.event(egui::Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    assert!(red(&h, 130.0, 15.0) < 64, "the committed paint is the live stroke's, which reached the release point");
    let click = screen(&h, 180.0, 80.0);
    h.event(egui::Event::ModifiersChanged(Modifiers::SHIFT));
    h.event(egui::Event::PointerMoved(click));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: click, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::SHIFT });
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: click, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::SHIFT });
    h.run_steps(3);
    let line = strokes(&h).last().cloned().expect("the line committed");
    assert_eq!(line, vec![[130.0, 15.0], [180.0, 80.0]], "the line starts where the stroke's paint ended");
}
