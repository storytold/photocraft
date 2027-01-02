//! #13250: the Line tool's options bar shows W, a link button and H after the stroke controls. With
//! no line active they read 0 px and the link is off; with a line active W is its length and H its
//! thickness (the weight, or the arrowhead width when wider). Typing W or H resizes the line in its
//! own rotated frame as one "Scale Paths" step, keeping it a live line; the tool's own Weight and
//! arrowhead options for the next line do not change.
//!
//! H follows the measured numbers: the start of a 15 px thick line moves from 400,300 to
//! 398.88,302.24 for H 20, a scale about the edge of the line's box on the start's side, not its
//! centre line (a scale about the centre line would keep the start at 400,300).

use egui::Key;
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LiveShape;
use serde_json::json;

use super::testing::{Bar, active, bar, enter, line_size, live, new_app, shown, steps};
use crate::state::Tool;

/// The bar over a line from 400,300 to 600,400, 1 px thick, with an End arrowhead 15 px wide and 10 px long.
fn arrow_bar() -> Bar {
    let mut app = new_app(Tool::Line);
    let line = json!({"kind": "line", "from": [400, 300], "to": [600, 400], "weight": 1, "arrowEnd": true, "arrowWidth": 15, "arrowLength": 10});
    app.run("shape.create", line).unwrap();
    bar(app)
}

/// Types `text` into the field and Tabs out of it.
fn type_into(h: &mut Bar, label: &str, text: &str) {
    enter(h, label, text, Key::Tab);
}

/// The number the field shows.
fn number(h: &Bar, label: &str) -> f64 {
    shown(h, label).parse().unwrap_or_else(|e| panic!("the {label} field shows a number, not {:?} ({e})", shown(h, label)))
}

/// The live arrow line: from, to, weight, width, length.
fn arrow(h: &Bar) -> ([f64; 2], [f64; 2], f64, f64, f64) {
    match live(h.state()) {
        LiveShape::ArrowLine { from, to, weight, width, length, end: true, .. } => (from, to, weight, width, length),
        other => panic!("a live line with its End arrowhead, got {other:?}"),
    }
}

/// The live plain line (no arrow parameters): from, to, weight.
fn plain(h: &Bar) -> ([f64; 2], [f64; 2], f64) {
    match live(h.state()) {
        LiveShape::Line { from, to, weight } => (from, to, weight),
        other => panic!("a live plain line, got {other:?}"),
    }
}

fn undo_label(h: &Bar) -> Option<String> {
    h.state().session.active().unwrap().history.undo_label().map(str::to_owned)
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn assert_pt(got: [f64; 2], want: [f64; 2], what: &str) {
    assert!(near(got[0], want[0], 0.01) && near(got[1], want[1], 0.01), "{what}: {got:?}, want {want:?}");
}

/// The tool's own settings the next line is drawn with.
fn tool_settings(h: &Bar) -> (f32, bool, bool, f32, f32) {
    let o = &h.state().ui.tool_options;
    (o.line_weight, o.arrow_start, o.arrow_end, o.arrow_width, o.arrow_length)
}

#[test]
fn with_no_line_the_fields_read_zero_and_edit_nothing_and_the_link_is_off() {
    let mut h = bar(new_app(Tool::Line));
    let link = h.get_by_role_and_label(Role::Button, "Maintain aspect ratio").accesskit_node().toggled();
    assert_ne!(link, Some(Toggled::True), "the link is off");
    let before = steps(h.state());
    type_into(&mut h, "W", "300");
    type_into(&mut h, "H", "20");
    assert_eq!(steps(h.state()), before);
    assert_eq!((number(&h, "W"), number(&h, "H")), (0.0, 0.0));
}

#[test]
fn w_then_h_scale_the_line_in_its_own_frame_as_scale_paths_steps() {
    let mut h = arrow_bar();
    let tool = tool_settings(&h);
    assert_eq!(number(&h, "H"), 15.0, "the thickness includes the 15 px arrowhead");
    let before_w = (arrow(&h), steps(h.state()));

    type_into(&mut h, "W", "300");
    let (from, to, weight, width, length) = arrow(&h);
    assert_pt(from, [400.0, 300.0], "W keeps the start");
    assert_pt(to, [668.33, 434.16], "W moves the end along the line");
    assert!(near(length, 13.416, 0.001), "arrowhead length {length}");
    assert!(near(weight, 1.0, 1e-9) && near(width, 15.0, 1e-9), "weight {weight}, width {width}");
    assert_eq!(steps(h.state()), before_w.1 + 1, "one step");
    assert_eq!(undo_label(&h).as_deref(), Some("Scale Paths"));
    assert!(near(number(&h, "W"), 300.0, 0.006));

    let before_h = (arrow(&h), steps(h.state()));
    type_into(&mut h, "H", "20");
    let (from, to, weight, width, length) = arrow(&h);
    assert!(near(weight, 1.333, 0.001), "weight {weight}");
    assert!(near(width, 20.0, 1e-9), "arrowhead width {width}");
    assert!(near(length, 13.416, 0.001), "arrowhead length {length}");
    assert_pt(from, [398.88, 302.24], "H moves the start across the line");
    assert!(near((to[0] - from[0]).hypot(to[1] - from[1]), 300.0, 1e-6), "H keeps the length");
    assert_eq!(steps(h.state()), before_h.1 + 1, "one step");
    assert_eq!(undo_label(&h).as_deref(), Some("Scale Paths"));
    assert_eq!(number(&h, "H"), 20.0);

    assert_eq!(tool_settings(&h), tool, "the tool's Weight and arrowhead options are unchanged");

    // Each edit undoes in one step.
    h.state_mut().session.undo();
    h.run_steps(2);
    assert_eq!((arrow(&h), steps(h.state())), before_h);
    h.state_mut().session.undo();
    h.run_steps(2);
    assert_eq!((arrow(&h), steps(h.state())), before_w);
}

#[test]
fn what_is_no_size_changes_nothing_and_one_under_the_arrowhead_minimum_says_why() {
    // A zero or negative value is clamped to 1 px (#19759, `line_tool_wh_range_tests`).
    let mut h = arrow_bar();
    let before = (arrow(&h), steps(h.state()));
    for (label, typed) in [("W", "NaN"), ("H", "inf")] {
        type_into(&mut h, label, typed);
        assert_eq!((arrow(&h), steps(h.state())), before, "{label} {typed}");
    }
    // #23414: a W under the arrowhead's minimum would leave the outline resized but drop the line's live controls. The
    // 223.61 px line allows W 2.24 (its head at 0.1 px) and H 0.1, below the field's own 1 px floor, so only W can go under.
    h.state_mut().ui.status.clear();
    h.state_mut().ui.status_error = false;
    type_into(&mut h, "W", "2");
    assert_eq!((arrow(&h), steps(h.state())), before);
    let ui = &h.state().ui;
    assert!(ui.status_error && ui.status.contains("2.24 px"), "{:?}", ui.status);
    // The smallest whole size above it is taken, as is an H below the arrowhead's width, and the line stays live.
    type_into(&mut h, "W", "3");
    type_into(&mut h, "H", "2");
    let (.., width, _) = arrow(&h);
    assert!(near(line_size(h.state()).0, 3.0, 1e-6) && near(width, 2.0, 1e-6), "{:?}", arrow(&h));
    assert_eq!(steps(h.state()), before.1 + 2);
}

#[test]
fn the_frame_scale_helper_refuses_sizes_that_are_not_positive_and_finite() {
    use photocraft_engine::vector_cmds::{line_frame_scale, line_frame_size};
    let line =
        LiveShape::ArrowLine { from: [400.0, 300.0], to: [600.0, 400.0], weight: 1.0, start: false, end: true, width: 15.0, length: 10.0, concavity: 0.0 };
    let (len, thick) = line_frame_size(&line).unwrap();
    assert!(near(len, 223.607, 0.001) && thick == 15.0);
    for (l, t) in [(0.0, 15.0), (300.0, 0.0), (f64::NAN, 15.0), (300.0, f64::INFINITY), (-1.0, 15.0)] {
        assert!(line_frame_scale(&line, l, t).is_none(), "{l} x {t}");
    }
    let flat = LiveShape::ArrowLine { from: [1.0, 1.0], to: [1.0, 1.0], weight: 1.0, start: false, end: false, width: 15.0, length: 10.0, concavity: 0.0 };
    assert!(line_frame_size(&flat).is_none() && line_frame_scale(&flat, 300.0, 20.0).is_none());
    let rect = LiveShape::Rect { rect: [0.0, 0.0, 10.0, 10.0], radii: [0.0; 4] };
    assert!(line_frame_size(&rect).is_none() && line_frame_scale(&rect, 300.0, 20.0).is_none());
    // A plain line's thickness is its weight, whatever the (hidden) arrowhead width.
    let plain =
        LiveShape::ArrowLine { from: [400.0, 300.0], to: [600.0, 400.0], weight: 1.0, start: false, end: false, width: 15.0, length: 10.0, concavity: 0.0 };
    assert_eq!(line_frame_size(&plain).map(|s| s.1), Some(1.0));
}

#[test]
fn another_transform_of_a_line_keeps_its_history_name() {
    let mut app = new_app(Tool::Line);
    app.run("shape.create", json!({"kind": "line", "from": [400, 300], "to": [600, 400], "weight": 4})).unwrap();
    let id = active(&app).0;
    let (s, c) = 0.3f64.sin_cos();
    // A rotation is no scale in the line's frame, and a move is none either.
    for transform in [[c, s, -s, c, 0.0, 0.0], [1.0, 0.0, 0.0, 1.0, 5.0, 5.0]] {
        let before = steps(&app);
        app.run("shape.edit", json!({"layer": id, "transform": transform})).unwrap();
        assert_eq!(steps(&app), before + 1);
        assert_ne!(app.session.active().unwrap().history.undo_label(), Some("Scale Paths"), "{transform:?}");
    }
}

#[test]
fn w_then_h_keep_a_diagonal_plain_line_live() {
    // `shape.create` without arrow keys (or an imported line) makes a plain `LiveShape::Line`.
    let mut app = new_app(Tool::Line);
    app.run("shape.create", json!({"kind": "line", "from": [0, 0], "to": [200, 100], "weight": 4})).unwrap();
    let mut h = bar(app);
    assert!(near(number(&h, "W"), 223.61, 0.006), "W {}", number(&h, "W"));
    assert_eq!(number(&h, "H"), 4.0);
    let link = h.get_by_role_and_label(Role::Button, "Maintain aspect ratio").accesskit_node().toggled();
    assert_ne!(link, Some(Toggled::True), "the link is off while a line is active");

    type_into(&mut h, "W", "300");
    let (from, to, weight) = plain(&h);
    assert_pt(from, [0.0, 0.0], "W keeps the start");
    assert_pt(to, [268.33, 134.16], "W moves the end along the line");
    assert!(near(weight, 4.0, 1e-9), "weight {weight}");
    assert_eq!(undo_label(&h).as_deref(), Some("Scale Paths"));
    assert!(near(number(&h, "W"), 300.0, 0.006));

    type_into(&mut h, "H", "8");
    let (from, to, weight) = plain(&h);
    assert!(near(weight, 8.0, 1e-9), "weight {weight}");
    assert!(near((to[0] - from[0]).hypot(to[1] - from[1]), 300.0, 1e-6), "H keeps the length");
    // The pivot is the box edge 2 px off the start; doubling the thickness moves the start 2 px
    // along the normal (-0.447, 0.894).
    assert_pt(from, [-0.894, 1.789], "H moves the start across the line");
    assert_eq!(undo_label(&h).as_deref(), Some("Scale Paths"));
    assert_eq!(number(&h, "H"), 8.0);
}
