//! #18113: Enter or a double-click on a Polygonal Lasso outline of two vertices closes a line that selects nothing.
//! In New mode it warns, records one "Polygonal Lasso" step and
//! leaves no selection; in Add mode it records the step and keeps the selection, with no warning. One vertex and
//! Enter, and the not measured Subtract and Intersect modes, do nothing, as before.

use egui::{Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The selection every case starts from.
const OLD: Rect = Rect::new(200, 100, 300, 200);

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.extras.snap = false;
    app.ui.tool = Tool::PolygonLasso;
    app.run("select.rect", json!({"x": OLD.x0, "y": OLD.y0, "width": OLD.width(), "height": OLD.height()})).unwrap();
    // The whole app: Enter reaches the tool through the real key routing and the alert is drawn.
    let mut h = app_harness(app);
    // 100 %: one document pixel per point.
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [200.0, 150.0];
    v.clear_pending();
    h.run_steps(4);
    h
}

fn screen(h: &H, x: f32, y: f32) -> Pos2 {
    crate::canvas::testing::to_screen(h.state(), [f64::from(x), f64::from(y)])
}

fn button(h: &mut H, p: Pos2, down: bool, m: Modifiers) {
    h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: down, modifiers: m });
    h.run_steps(1);
}

/// A click at document point `(x, y)`, then enough time that the next click is not a double-click.
fn click(h: &mut H, x: f32, y: f32, m: Modifiers) {
    let p = screen(h, x, y);
    h.event(egui::Event::ModifiersChanged(m));
    h.event(egui::Event::PointerMoved(p));
    h.run_steps(1);
    button(h, p, true, m);
    button(h, p, false, m);
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(30);
}

fn double_click(h: &mut H, x: f32, y: f32) {
    let p = screen(h, x, y);
    h.event(egui::Event::PointerMoved(p));
    h.run_steps(1);
    for _ in 0..2 {
        button(h, p, true, Modifiers::NONE);
        button(h, p, false, Modifiers::NONE);
    }
    h.run_steps(2);
}

fn enter(h: &mut H) {
    tap(h, Key::Enter, Modifiers::NONE);
}

fn history(h: &H) -> (usize, Option<String>) {
    let history = &h.state().session.active().unwrap().history;
    (history.past_len(), history.undo_label().map(str::to_owned))
}

fn selection(h: &H) -> Option<Rect> {
    h.state().session.active().unwrap().doc.selection.as_ref().map(|s| s.content_bounds())
}

fn alerts(h: &H) -> usize {
    crate::dialogs::alerts::alerts(h.state()).len()
}

/// Selects `OLD` again; the History length after it.
fn select_old(h: &mut H) -> usize {
    h.state_mut().run("select.rect", json!({"x": OLD.x0, "y": OLD.y0, "width": OLD.width(), "height": OLD.height()})).unwrap();
    history(h).0
}

/// The first vertex with `m` held (which latches the operation), the second plain.
fn two_vertices(h: &mut H, m: Modifiers) {
    click(h, 50.0, 50.0, m);
    click(h, 150.0, 60.0, Modifiers::NONE);
    assert!(h.state().canvas_tools.selection.outline_open(), "two vertices placed");
}

#[test]
fn a_two_vertex_close_selects_nothing_and_warns_in_new_mode_only() {
    let mut h = harness();
    let before = history(&h);
    // Closes that commit nothing: one vertex, Subtract and Intersect.
    for (first, case) in [(Modifiers::NONE, "one vertex"), (Modifiers::ALT, "Subtract"), (Modifiers::SHIFT | Modifiers::ALT, "Intersect")] {
        if case == "one vertex" {
            click(&mut h, 50.0, 50.0, first);
            assert!(h.state().canvas_tools.selection.outline_open(), "{case} placed");
        } else {
            two_vertices(&mut h, first);
        }
        enter(&mut h);
        assert!(!h.state().canvas_tools.selection.outline_open(), "{case}: the outline is gone");
        assert_eq!(selection(&h), Some(OLD), "{case}: the selection stays");
        assert_eq!(history(&h), before, "{case}: no step");
        assert_eq!(alerts(&h), 0, "{case}: no warning");
    }

    click(&mut h, 50.0, 50.0, Modifiers::SHIFT);
    double_click(&mut h, 150.0, 60.0);
    assert!(!h.state().canvas_tools.selection.outline_open(), "Add: the double-click closed the outline");
    assert_eq!(selection(&h), Some(OLD), "Add: the selection is unchanged");
    assert_eq!(history(&h), (before.0 + 1, Some("Polygonal Lasso".into())), "Add: one step");
    assert_eq!(alerts(&h), 0, "Add: no warning");

    two_vertices(&mut h, Modifiers::NONE);
    enter(&mut h);
    assert!(!h.state().canvas_tools.selection.outline_open(), "New: the outline is closed");
    assert_eq!(selection(&h), None, "New: the old selection is gone");
    assert_eq!(history(&h), (before.0 + 2, Some("Polygonal Lasso".into())), "New: one step");
    assert_eq!(alerts(&h), 1, "New: the warning is up");
    assert!(h.query_by_label_contains("No pixels are selected.").is_some(), "message in the accessibility tree");
    assert!(h.query_by_label("Don't show again").is_some(), "the box that keeps it closed");
    enter(&mut h);
    assert_eq!(alerts(&h), 0, "Enter answers OK");
    assert_eq!(history(&h).0, before.0 + 2, "OK adds no step");

    let steps = select_old(&mut h);
    click(&mut h, 50.0, 50.0, Modifiers::NONE);
    double_click(&mut h, 150.0, 60.0);
    assert!(!h.state().canvas_tools.selection.outline_open(), "New: the double-click closed the outline");
    assert_eq!(selection(&h), None, "New, closed by a double-click: the old selection is gone");
    assert_eq!(history(&h), (steps + 1, Some("Polygonal Lasso".into())), "New, closed by a double-click: one step");
    assert_eq!(alerts(&h), 1, "New, closed by a double-click: the warning again");
    enter(&mut h);
    assert_eq!(alerts(&h), 0, "Enter answers OK");

    let steps = select_old(&mut h);
    let reply = h.state_mut().run("select.lasso", json!({"points": [[50, 50], [150, 60]], "polygonal": true})).unwrap();
    assert_eq!(reply["selected"], json!(false), "the script selected nothing");
    assert_eq!(selection(&h), None, "the script removed the old selection");
    assert_eq!(history(&h), (steps + 1, Some("Polygonal Lasso".into())), "the script: one step");
    h.run_steps(2);
    assert_eq!(alerts(&h), 0, "a script gets no alert");
}

/// The scripted command takes two points only from the Polygonal Lasso (`polygonal`), which names the step; a plain
/// Lasso still needs three.
#[test]
fn select_lasso_takes_two_points_only_when_polygonal() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("select.rect", json!({"x": OLD.x0, "y": OLD.y0, "width": OLD.width(), "height": OLD.height()})).unwrap();
    let selection = |s: &photocraft_engine::Session| s.active().unwrap().doc.selection.as_ref().map(|s| s.content_bounds());
    let line = json!([[50, 50], [150, 60]]);
    assert!(s.execute("select.lasso", json!({"points": line})).is_err(), "a plain Lasso needs 3 points");
    assert_eq!(selection(&s), Some(OLD));
    let reply = s.execute("select.lasso", json!({"points": line, "polygonal": true, "mode": "add"})).unwrap();
    assert_eq!(reply["selected"], json!(true), "Add keeps the selection");
    assert_eq!(selection(&s), Some(OLD));
    let reply = s.execute("select.lasso", json!({"points": line, "polygonal": true, "feather": 4})).unwrap();
    assert_eq!(reply["selected"], json!(false), "New selects nothing, feathered too");
    assert_eq!(selection(&s), None);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Polygonal Lasso"));
}
