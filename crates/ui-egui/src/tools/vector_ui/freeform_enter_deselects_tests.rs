//! #12833: ↩ right after a Freeform Pen stroke deselects the Work Path, as in Photoshop: no
//! outline is drawn, the Make buttons are greyed, and the next stroke replaces it. Esc hides its
//! anchors and the next stroke joins it; a second Esc deselects it as ↩ does (#33955). In every other case ↩ changes nothing (not measured).

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::super::overlay::overlay_paths;
use super::super::pen_draw_tests::drag;
use super::super::test_input::harness;
use super::super::{PathRow, path_rows, work_path_shown};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;
use craft::draw::ui::VectorMode;
use craft::draw::ui::pen::AnchorsShown;

type H = Harness<'static, Box<PhotocraftApp>>;

const LINE: [[f32; 2]; 2] = [[20.0, 20.0], [120.0, 20.0]];

/// A sine wave across the canvas, starting at (30, 50).
fn sine() -> Vec<[f32; 2]> {
    (0..=12).map(|i| [30.0 + i as f32 * 12.0, 50.0 + 20.0 * (i as f32 * std::f32::consts::FRAC_PI_3).sin()]).collect()
}

/// How many paths the canvas overlay shows.
fn overlaid(h: &H) -> usize {
    let doc = h.state().session.active().unwrap().doc.id;
    overlay_paths(h.state(), doc).len()
}

/// Whether each path the canvas overlay shows has its anchors.
fn anchors(h: &H) -> Vec<AnchorsShown> {
    let doc = h.state().session.active().unwrap().doc.id;
    overlay_paths(h.state(), doc).into_iter().map(|(_, _, anchors)| anchors).collect()
}

/// The state a click on the Work Path's row in the Paths panel leaves: the Work Path selected and shown again.
fn select_work_path_row(app: &mut PhotocraftApp) {
    app.ui.hidden_work_path = None;
    app.ui.selected_path = Some("work".into());
    testing::frame(app);
    assert_eq!(app.ui.selected_path.as_deref(), Some("work"), "the Work Path stays selected");
}

fn press(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(2);
}

/// The first anchor of each subpath of the Work Path, if there is one.
fn work_starts(h: &H) -> Vec<[f64; 2]> {
    starts(h.state())
}

fn starts(app: &PhotocraftApp) -> Vec<[f64; 2]> {
    let doc = &app.session.active().unwrap().doc;
    doc.work_path.iter().flat_map(|p| &p.subpaths).filter_map(|s| s.knots.first()).map(|k| [k.anchor.x.round(), k.anchor.y.round()]).collect()
}

/// How many subpaths the path "Saved" has.
fn saved_subpaths(app: &PhotocraftApp) -> Option<usize> {
    let doc = &app.session.active().unwrap().doc;
    doc.paths.iter().find(|p| p.name == "Saved").map(|p| p.path.subpaths.len())
}

/// Make: Selection… and Shape (Mask's label isn't the bar's alone in the full app).
fn make_enabled(h: &H) -> [bool; 2] {
    ["Selection…", "Shape"].map(|label| !h.get_by_label(label).accesskit_node().is_disabled())
}

/// What ↩ could change: the Paths panel selection, whether the Work Path is drawn, the History.
fn state(h: &H) -> (Option<String>, bool, usize, Option<String>) {
    app_state(h.state())
}

fn app_state(app: &PhotocraftApp) -> (Option<String>, bool, usize, Option<String>) {
    let history = &app.session.active().unwrap().history;
    (app.ui.selected_path.clone(), work_path_shown(app), history.past_len(), history.undo_label().map(str::to_owned))
}

fn assert_enter_changes_nothing(app: &mut PhotocraftApp, case: &str) {
    let before = app_state(app);
    testing::key(app, Key::Enter, Modifiers::NONE);
    assert_eq!(app_state(app), before, "{case}");
}

/// The canvas alone, on a 200 × 100 document with the Freeform Pen: all the cases need that look only at the document
/// and the selected path.
fn canvas_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::FreeformPen;
    app
}

/// A stroke across the canvas below [`LINE`], starting at (30, 50).
const LOWER: [[f32; 2]; 3] = [[30.0, 50.0], [70.0, 70.0], [120.0, 50.0]];

/// A drag through `pts` by way of the middle of each step: a trace of two points is a click to the tool.
fn stroke(app: &mut PhotocraftApp, pts: &[[f32; 2]]) {
    let at = |p: &[f32; 2]| p.map(f64::from);
    testing::press(app, at(&pts[0]), Modifiers::NONE);
    for w in pts.windows(2) {
        testing::move_to(app, at(&[(w[0][0] + w[1][0]) / 2.0, (w[0][1] + w[1][1]) / 2.0]), Modifiers::NONE);
        testing::move_to(app, at(&w[1]), Modifiers::NONE);
    }
    testing::release(app, at(&pts[pts.len() - 1]), Modifiers::NONE);
}

#[test]
fn enter_deselects_the_work_path_and_the_next_stroke_replaces_it() {
    let mut h = harness(Tool::FreeformPen);
    drag(&mut h, &LINE, None);
    assert_eq!(h.state().ui.selected_path.as_deref(), Some("work"), "the stroke is committed on release");
    let (_, _, steps, label) = state(&h);
    press(&mut h, Key::Enter);
    let st = h.state().session.active().unwrap();
    assert!(path_rows(&st.doc, st.active_layer).iter().any(|r| r.kind == PathRow::Work), "the Work Path is still in the Paths panel");
    assert_eq!(state(&h), (None, false, steps, label), "but not selected nor drawn, and the History is as it was");
    assert_eq!(overlaid(&h), 0, "no outline on the canvas");
    assert_eq!(make_enabled(&h), [false; 2], "the Make buttons are greyed");

    drag(&mut h, &sine(), None);
    assert_eq!(work_starts(&h), [[30.0, 50.0]], "the sine replaced the line");
    assert_eq!(h.state().ui.selected_path.as_deref(), Some("work"), "and is selected");
}

#[test]
fn escape_hides_the_anchors_then_deselects_the_work_path() {
    let mut h = harness(Tool::FreeformPen);
    drag(&mut h, &LINE, None);
    assert_eq!(anchors(&h), [AnchorsShown::All]);
    let (before, canvas) = (state(&h), crate::panels::region_versions::canvas(h.state()));
    press(&mut h, Key::Escape);
    assert_eq!(state(&h), before, "still selected and drawn, with no History step");
    assert_eq!(anchors(&h), [AnchorsShown::Hidden]);
    assert_ne!(crate::panels::region_versions::canvas(h.state()), canvas, "the canvas is drawn again");
    assert_eq!(make_enabled(&h), [true; 2]);
    drag(&mut h, &sine(), None);
    assert_eq!(work_starts(&h), [[20.0, 20.0], [30.0, 50.0]], "a second subpath");
    assert_eq!(anchors(&h), [AnchorsShown::All], "the stroke shows the anchors again");

    let (_, _, steps, label) = state(&h);
    press(&mut h, Key::Escape);
    press(&mut h, Key::Escape);
    assert_eq!(state(&h), (None, false, steps, label), "the second Esc deselects it, with no History step");
    assert_eq!(overlaid(&h), 0);
    assert_eq!(make_enabled(&h), [false; 2]);
    drag(&mut h, &LINE, None);
    assert_eq!(work_starts(&h), [[20.0, 20.0]], "the next stroke replaces the Work Path");
}

/// #22326: the stroke leaves the canvas focused, which used to swallow ⌘↩ (Ctrl+Enter off the Mac).
#[test]
fn command_enter_right_after_a_stroke_makes_a_selection() {
    let mut h = harness(Tool::FreeformPen);
    drag(&mut h, &sine(), None);
    assert!(h.ctx.memory(|m| m.focused()).is_some(), "the canvas is focused");
    let steps = state(&h).2;
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    h.run_steps(3);
    let st = h.state().session.active().unwrap();
    assert!(st.doc.selection.is_some(), "{}", h.state().ui.status);
    assert_eq!((st.history.past_len(), st.history.undo_label()), (steps + 1, Some("Selection Change")));
    assert_eq!(work_starts(&h), [[30.0, 50.0]], "the Work Path stays");
}

/// Delete right after ↩ reaches Delete Layer, as after ↩ with the Pen (#12892), instead of
/// deleting the Work Path as after Esc (#5702).
#[test]
fn delete_after_enter_deletes_the_layer_not_the_work_path() {
    let mut app = canvas_app();
    app.run("layer.new.layer", json!({})).unwrap();
    stroke(&mut app, &LINE);
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().doc.layers.len(), 1, "only the Background is left");
    assert_eq!(starts(&app), [[20.0, 20.0]], "the Work Path stays");
}

/// Undo takes the stroke back, and Redo brings it back but is not a stroke: ↩ after either keeps today's behaviour.
#[test]
fn enter_does_nothing_after_undo_and_redo() {
    let mut app = canvas_app();
    for strokes in [&[LINE.as_slice()][..], &[LINE.as_slice(), LOWER.as_slice()]] {
        for pts in strokes {
            stroke(&mut app, pts);
        }
        testing::key(&mut app, Key::Z, Modifiers::COMMAND);
        assert_eq!(starts(&app).len(), strokes.len() - 1, "Undo took the last stroke back");
        if strokes.len() > 1 {
            assert_eq!(app_state(&app).0.as_deref(), Some("work"), "the Work Path that is left is still selected");
        }
        assert_enter_changes_nothing(&mut app, &format!("after {} strokes and Undo", strokes.len()));
    }
    testing::key(&mut app, Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(starts(&app).len(), 2, "Redo brought the second stroke back");
    assert_eq!(app_state(&app).0.as_deref(), Some("work"));
    assert_enter_changes_nothing(&mut app, "after Undo and Redo");
}

/// The Work Path selected in the Paths panel is no stroke into it: ↩ keeps today's behaviour with no stroke before,
/// after a stroke into a saved path, after ↩ (it deselects once per stroke) and right after a stroke (review of #23844).
#[test]
fn enter_does_nothing_after_selecting_the_work_path_in_the_paths_panel() {
    use craft::draw::ui::paths::PathsEvent;
    let mut app = canvas_app();
    let saved = json!({"subpaths": [{"closed": false, "knots": [{"anchor": [10, 90]}, {"anchor": [60, 90]}]}]});
    for name in ["work", "Saved"] {
        app.run("path.set", json!({"name": name, "path": saved})).unwrap();
    }
    select_work_path_row(&mut app);
    assert_enter_changes_nothing(&mut app, "no stroke since it was selected");

    app.ui.selected_path = Some("Saved".into());
    stroke(&mut app, &LINE);
    assert_eq!(starts(&app), [[10.0, 90.0]], "the Work Path is as it was");
    assert_eq!(saved_subpaths(&app), Some(2), "the stroke went into the saved path");
    select_work_path_row(&mut app);
    assert_enter_changes_nothing(&mut app, "a saved path stroke, then the Work Path selected");

    stroke(&mut app, &LINE);
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(app_state(&app).0, None, "↩ after a stroke into it deselects it");
    select_work_path_row(&mut app);
    assert_enter_changes_nothing(&mut app, "reselected after ↩");

    stroke(&mut app, &LOWER);
    assert_eq!(starts(&app), [[10.0, 90.0], [20.0, 20.0], [30.0, 50.0]], "the next stroke joins it");
    super::super::paths_panel::apply(&mut app, PathsEvent::Select(None));
    super::super::paths_panel::apply(&mut app, PathsEvent::Select(Some(crate::direct_select::PathRef::Work)));
    assert_eq!(app_state(&app).0.as_deref(), Some("work"), "the panel selects the Work Path again");
    assert_enter_changes_nothing(&mut app, "reselected right after a stroke");
    stroke(&mut app, &LINE);
    assert_eq!(starts(&app).len(), 4, "and the stroke after that joins it too");
}

#[test]
fn enter_keeps_a_saved_or_shape_layer_path_selected() {
    let mut app = canvas_app();
    let saved = json!({"subpaths": [{"closed": false, "knots": [{"anchor": [10, 90]}, {"anchor": [60, 90]}]}]});
    app.run("path.set", json!({"name": "Saved", "path": saved})).unwrap();
    app.ui.selected_path = Some("Saved".into());
    stroke(&mut app, &LINE);
    assert_eq!(saved_subpaths(&app), Some(2), "the stroke joined the saved path");
    assert_enter_changes_nothing(&mut app, "a saved path");

    app.ui.tool_options.vector_mode = VectorMode::Shape;
    stroke(&mut app, &LOWER);
    assert_eq!(app_state(&app).0.as_deref(), Some("layer"), "the stroke made a shape layer");
    assert_enter_changes_nothing(&mut app, "a shape layer's path");
}

#[test]
fn enter_after_a_stroke_into_a_vector_mask_changes_nothing() {
    let mut app = canvas_app();
    stroke(&mut app, &LINE);
    app.run("layer.new.layer", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.vectorMask.add", json!({"layer": id.0, "path": {"subpaths": [{"closed": true, "knots": [[150, 70], [190, 70], [190, 95]]}]}})).unwrap();
    app.ui.vector_mask_target = true;
    stroke(&mut app, &LOWER);
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.layer(id).unwrap().vector_mask.as_ref().map(|m| m.path.subpaths.len()), Some(2), "the stroke went into the mask");
    assert_eq!(starts(&app), [[20.0, 20.0]], "not into the Work Path");
    assert_enter_changes_nothing(&mut app, "a vector mask");
}

/// ↩ belongs to the document the stroke went into: after a stroke in A, ↩ back in B, whose last
/// step is also a Freeform Pen stroke and whose Work Path is selected again in the Paths panel,
/// changes nothing there.
#[test]
fn enter_in_another_document_after_a_stroke_changes_nothing() {
    let mut app = canvas_app();
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    stroke(&mut app, &LINE);
    assert!(app.session.set_active(0));
    stroke(&mut app, &LOWER);
    let revision = app.session.active().unwrap().revision;
    assert!(app.session.set_active(1));
    testing::frame(&mut app);
    select_work_path_row(&mut app);
    assert_eq!(app.session.active().unwrap().revision, revision, "only the document tells the two strokes apart");
    assert_enter_changes_nothing(&mut app, "a stroke in another document");
    stroke(&mut app, &LOWER);
    assert_eq!(starts(&app), [[20.0, 20.0], [30.0, 50.0]], "the next stroke joins B's line");
}

/// Review of #23844: ↩ while a second stroke is still held is no ↩ after a stroke. The Work Path
/// stays selected and the stroke joins it on release, instead of being dropped.
#[test]
fn enter_while_the_next_stroke_is_held_changes_nothing() {
    let mut app = canvas_app();
    stroke(&mut app, &LINE);
    testing::press(&mut app, [30.0, 50.0], Modifiers::NONE);
    testing::move_to(&mut app, [70.0, 70.0], Modifiers::NONE);
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(app_state(&app).0.as_deref(), Some("work"), "the Work Path stays selected");
    testing::move_to(&mut app, [120.0, 50.0], Modifiers::NONE);
    testing::release(&mut app, [120.0, 50.0], Modifiers::NONE);
    assert_eq!(starts(&app), [[20.0, 20.0], [30.0, 50.0]], "the held stroke joins the line");
}
