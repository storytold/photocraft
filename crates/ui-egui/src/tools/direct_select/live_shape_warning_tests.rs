//! #13216: a Direct Selection edit (anchor, handle or segment drag, nudge) of a live shape's path
//! asks the live-shape question first — "This operation will turn a live shape into a regular
//! path. Continue?", Yes (default) and No, and the "Don't show again" box shared with the Delete
//! Anchor Point question (#12768) — instead of converting silently. No leaves the document,
//! History and the live shape alone; Yes applies the edit as one History step and the shape is no
//! longer live. Saved paths, the work path and shapes that are not live are edited at once, and
//! the other tools and the path menu keep today's route.

use craft::ui::dialog::{DialogId, StackDialog as _, StandardPrompt};
use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::dialogs::alerts;
use crate::dialogs::live_shape_prompt::LiveShapeAsk;
use crate::state::Tool;

/// The measured document's corner: the live rectangle 550,50–750,200 on 800 x 600, dragged
/// (750,50) by (+20,−20); after Yes the anchor sits at (770,30).
const CORNER: [f64; 2] = [750.0, 50.0];

/// [`CORNER`] after the measured drag.
const MOVED: [f64; 2] = [770.0, 30.0];

/// 800 x 600 with one live rectangle shape layer (550,50–750,200) as the active layer.
fn live(tool: Tool) -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    let shape = app.run("shape.create", json!({"kind": "rect", "rect": [550, 50, 200, 150], "fill": "#000000"})).unwrap()["layer"].as_u64().unwrap();
    (app, shape)
}

fn info(app: &mut PhotocraftApp, shape: u64) -> Value {
    app.run("shape.info", json!({"layer": shape})).unwrap()
}

/// The live shape's anchors, document points.
fn anchors(app: &mut PhotocraftApp, shape: u64) -> Vec<[f64; 2]> {
    info(app, shape)["path"]["subpaths"][0]["knots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| {
            let a = k["anchor"].as_array().unwrap();
            [a[0].as_f64().unwrap(), a[1].as_f64().unwrap()]
        })
        .collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// Whether any anchor of `shape` sits at `at`: a drag's delta carries the view's `f32` mapping of
/// a pointer to document pixels, so compare with the tolerance the other drag tests use.
#[track_caller]
fn has_anchor(app: &mut PhotocraftApp, shape: u64, at: [f64; 2]) -> bool {
    anchors(app, shape).iter().any(|a| (a[0] - at[0]).abs() < 1e-3 && (a[1] - at[1]).abs() < 1e-3)
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    testing::press(app, from, mods);
    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    testing::move_to(app, mid, mods);
    testing::move_to(app, to, mods);
    testing::release(app, to, mods);
}

/// The measured drag: the rectangle's top-right corner by (+20, −20).
fn drag_corner(app: &mut PhotocraftApp) {
    drag(app, CORNER, MOVED, Modifiers::NONE);
}

/// The open live-shape question.
fn question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<LiveShapeAsk>(app)
}

/// Answers the question with Yes, ticking "Don't show again" when `skip`.
fn answer_yes(app: &mut PhotocraftApp, id: DialogId, skip: bool) {
    let ctx = app.ctx().clone();
    if skip {
        app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
    }
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// Answers the question with No.
fn answer_no(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!("cancel")).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

#[test]
fn a_drag_of_a_live_shapes_anchor_asks_and_only_yes_edits_it() {
    let (mut app, shape) = live(Tool::DirectSelection);
    let (before, n) = (info(&mut app, shape), steps(&app));
    assert_ne!(before["live"], Value::Null);
    let at = anchors(&mut app, shape).iter().position(|a| (a[0] - CORNER[0]).abs() < 1e-3 && (a[1] - CORNER[1]).abs() < 1e-3).expect("the corner is an anchor");
    drag_corner(&mut app);
    let id = question(&app).expect("the release asks instead of editing");
    assert_eq!((info(&mut app, shape), steps(&app)), (before.clone(), n), "nothing goes before the answer");
    let fields = app.framework.dialogs.get::<StandardPrompt>().and_then(|prompt| prompt.json_fields()).expect("the question lists its fields");
    assert_eq!(fields["skip"], json!(false), "the Don't show again box starts unticked");
    answer_no(&mut app, id);
    assert!(question(&app).is_none(), "No closes the question");
    assert_eq!((info(&mut app, shape), steps(&app)), (before, n), "and changes nothing");

    // No is not recorded: the next drag asks again.
    drag_corner(&mut app);
    let id = question(&app).expect("the question");
    answer_yes(&mut app, id, false);
    assert!(question(&app).is_none());
    assert!(has_anchor(&mut app, shape, MOVED), "the anchor moved to (770,30): {:?}", anchors(&mut app, shape));
    let info = info(&mut app, shape);
    assert_eq!((&info["live"], &info["kind"]), (&Value::Null, &json!("path")), "the shape became a work path");
    let [_, y, _, _]: [i64; 4] = serde_json::from_value(info["bounds"].clone()).unwrap();
    assert!(y <= 30, "the shape is drawn again: {}", info["bounds"]);
    assert_eq!(steps(&app), n + 1, "one History step for the answered drag");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Drag Anchor Point"));
    // Yes leaves the drag's own anchor selection behind, bound to the step it made, as a
    // question-free drag does.
    assert_eq!(
        (app.ui.direct_selection.target, app.ui.direct_selection.anchors.clone()),
        (Some(crate::direct_select::PathRef::Layer(shape)), vec![[0, at]]),
        "the dragged anchor stays selected after Yes"
    );
    assert!(app.session.undo(), "Undo takes the answered drag back");
    assert!(!has_anchor(&mut app, shape, MOVED));
}

/// These edits of a live shape ask as well: a handle, a segment, Direct Selection's ⌥-drag of a segment, which
/// copies the subpath (#13211), and an arrow key. The click that only selects asks nothing.
#[test]
fn handle_segment_copy_and_nudge_edits_of_a_live_shape_ask_first() {
    let (mut app, shape) = live(Tool::DirectSelection);
    let ellipse = app.run("shape.create", json!({"kind": "ellipse", "rect": [100, 350, 200, 150], "fill": "#000000"})).unwrap()["layer"].as_u64().unwrap();
    let top = [200.0, 350.0];
    testing::click(&mut app, top, Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.anchors.len(), 1, "the click selects the anchor");
    assert!(question(&app).is_none(), "selecting asks nothing");
    let knot = info(&mut app, ellipse)["path"]["subpaths"][0]["knots"][app.ui.direct_selection.anchors[0][1]].clone();
    let [hx, hy]: [f64; 2] = serde_json::from_value(knot["out"].clone()).unwrap();
    assert!((hx - top[0]).abs() + (hy - top[1]).abs() > 1.0, "the smooth anchor has a handle to drag");

    let edge = [650.0, 50.0];
    for (what, layer, from, to, mods) in [
        ("a handle", ellipse, [hx, hy], [hx + 20.0, hy + 20.0], Modifiers::NONE),
        ("a segment", shape, edge, [650.0, 30.0], Modifiers::NONE),
        ("a copy", shape, edge, [650.0, 90.0], Modifiers::ALT),
    ] {
        let (before, n) = (info(&mut app, layer), steps(&app));
        drag(&mut app, from, to, mods);
        let id = question(&app).unwrap_or_else(|| panic!("{what}: the drag asks"));
        assert_eq!((info(&mut app, layer), steps(&app)), (before.clone(), n), "{what}: nothing changes before the answer");
        answer_yes(&mut app, id, false);
        assert_eq!((&info(&mut app, layer)["live"], steps(&app)), (&Value::Null, n + 1), "{what}: Yes edits in one step");
        let subpaths = info(&mut app, layer)["path"]["subpaths"].as_array().unwrap().clone();
        assert_eq!(subpaths.len() == 2, mods.alt, "{what}: only ⌥ copies");
        if mods.alt {
            let y = |subpath: &Value| subpath["knots"][0]["anchor"][1].as_f64().unwrap();
            let moved = [0, 1].map(|s| y(&subpaths[s]) - y(&before["path"]["subpaths"][0]));
            assert!(moved[0].abs() < 1e-3 && (moved[1] - 40.0).abs() < 1e-3, "the original stays, the copy moves: {moved:?}");
        }
        assert!(app.session.undo());
    }

    testing::click(&mut app, CORNER, Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.anchors.len(), 1, "the corner is selected");
    let (before, n) = (info(&mut app, shape), steps(&app));
    testing::key(&mut app, egui::Key::ArrowRight, Modifiers::NONE);
    let id = question(&app).expect("the nudge asks");
    assert_eq!((info(&mut app, shape), steps(&app)), (before, n));
    answer_yes(&mut app, id, false);
    // A nudge is one screen pixel: the corner went right, its row unchanged (the zoom scales it).
    assert!(
        anchors(&mut app, shape).iter().any(|a| a[0] > CORNER[0] + 0.5 && a[0] < CORNER[0] + 2.5 && (a[1] - CORNER[1]).abs() < 1e-3),
        "Yes nudged the corner right: {:?}",
        anchors(&mut app, shape)
    );
    assert_eq!((&info(&mut app, shape)["live"], steps(&app)), (&Value::Null, n + 1));
}

/// Direct Selection's ⌥-drag on a segment (#13211) or an anchor (#33524) copies the subpath — still an edit of the
/// live shape, so it asks. The copy exists only after Yes, and is selected then, so the next nudge moves it.
#[test]
fn an_alt_drag_of_a_live_shape_asks_and_yes_copies_in_one_step_and_selects_the_copy() {
    for from in [[650.0, 50.0], CORNER] {
        let (mut app, shape) = live(Tool::DirectSelection);
        let (held, n) = (anchors(&mut app, shape), steps(&app));
        drag(&mut app, from, [from[0], from[1] + 40.0], Modifiers::ALT);
        let id = question(&app).expect("the ⌥-drag asks");
        assert_eq!(steps(&app), n, "nothing ran while the question was open");
        answer_yes(&mut app, id, false);
        assert_eq!(&info(&mut app, shape)["live"], &Value::Null);
        assert_eq!(steps(&app), n + 1, "one History step for the answered copy");
        assert_eq!(app.ui.direct_selection.anchors, vec![[1, 0], [1, 1], [1, 2], [1, 3]], "the copy is selected, dragged from {from:?}");
        testing::key(&mut app, egui::Key::ArrowRight, Modifiers::NONE);
        assert_eq!(anchors(&mut app, shape), held, "neither the drag nor the nudge moves the original");
        let corner = info(&mut app, shape)["path"]["subpaths"][1]["knots"][0]["anchor"].clone();
        let by = [corner[0].as_f64().unwrap() - held[0][0], corner[1].as_f64().unwrap() - held[0][1]];
        assert!(by[0] > 0.5 && by[0] < 2.5 && (by[1] - 40.0).abs() < 0.5, "the drag, then the nudge moved the copy: {by:?}");
    }
}

/// While the question waits the selection is the one from before the release; Yes selects the anchors of the copy,
/// as a drag without a question does, and No keeps the selection it had.
#[test]
fn yes_to_an_alt_segment_drag_selects_the_copy_and_no_keeps_the_selection() {
    let (mut app, shape) = live(Tool::DirectSelection);
    drag(&mut app, [650.0, 50.0], [650.0, 90.0], Modifiers::ALT);
    let id = question(&app).expect("the ⌥-drag asks");
    let waiting = app.ui.direct_selection.clone();
    assert!(waiting.anchors.iter().all(|[subpath, _]| *subpath == 0), "the copy does not exist yet: {:?}", waiting.anchors);
    answer_no(&mut app, id);
    assert_eq!(app.ui.direct_selection, waiting, "No keeps the selection");

    drag(&mut app, [650.0, 50.0], [650.0, 90.0], Modifiers::ALT);
    let id = question(&app).expect("the ⌥-drag asks again");
    answer_yes(&mut app, id, false);
    let selection = &app.ui.direct_selection;
    assert_eq!(selection.target, Some(crate::direct_select::PathRef::Layer(shape)));
    assert!(!selection.anchors.is_empty() && selection.anchors.iter().all(|[subpath, _]| *subpath == 1), "the copy's anchors: {:?}", selection.anchors);
}

#[test]
fn a_ticked_dont_show_again_skips_the_later_questions_too() {
    let (mut app, shape) = live(Tool::DirectSelection);
    drag_corner(&mut app);
    let id = question(&app).expect("the question");
    answer_yes(&mut app, id, true);
    assert_eq!(&info(&mut app, shape)["live"], &Value::Null, "Yes with the box applied the drag");
    assert!(alerts::dismissed(&app, crate::dialogs::live_shape_prompt::PREF), "under the preference the Delete Anchor Point tool shares");
    // Another live shape: the answer was recorded, so the edit goes at once.
    let other = app.run("shape.create", json!({"kind": "rect", "rect": [100, 400, 100, 100], "fill": "#000000"})).unwrap()["layer"].as_u64().unwrap();
    let n = steps(&app);
    drag(&mut app, [200.0, 500.0], [220.0, 520.0], Modifiers::NONE);
    assert!(question(&app).is_none(), "the question does not come back");
    assert_eq!(&info(&mut app, other)["live"], &Value::Null, "the second shape was converted at once");
    assert_eq!(steps(&app), n + 1);
}

/// Not measured, so pinned at today's behaviour: the Insert key (`edits::insert`) and a click of the Convert Point tool
/// ask nothing. Nor does a drag once the shape is no longer live.
#[test]
fn other_routes_and_a_shape_that_is_not_live_are_edited_without_asking() {
    let (mut app, shape) = live(Tool::DirectSelection);
    let n = steps(&app);
    testing::click(&mut app, CORNER, Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.anchors.len(), 1, "an anchor is focused");
    testing::key(&mut app, egui::Key::Insert, Modifiers::NONE);
    assert!(question(&app).is_none(), "the Insert key asks nothing");
    assert_eq!(anchors(&mut app, shape).len(), 5, "the anchor was added");
    assert_eq!((&info(&mut app, shape)["live"], steps(&app)), (&Value::Null, n + 1), "and the shape converts at once");
    assert!(app.session.undo());

    app.ui.tool = Tool::ConvertPoint;
    testing::click(&mut app, [550.0, 200.0], Modifiers::NONE);
    assert!(question(&app).is_none(), "Convert Point asks nothing");
    assert_eq!((&info(&mut app, shape)["live"], steps(&app)), (&Value::Null, n + 1), "the click converted");

    app.ui.tool = Tool::DirectSelection;
    drag_corner(&mut app);
    assert!(question(&app).is_none(), "a converted shape layer asks nothing");
    assert!(has_anchor(&mut app, shape, MOVED));
}

/// Same for the canvas path menu the anchor tools open: its Delete Anchor Point entry runs the
/// command at once, question-free, as today.
#[test]
fn the_path_menu_still_deletes_a_live_shapes_anchor_without_asking() {
    use egui_kittest::kittest::Queryable;
    let (app, shape) = live(Tool::DeleteAnchorPoint);
    let mut h = crate::canvas::canvas_tool_menu::tests::harness(app);
    let p = testing::to_screen(h.state(), CORNER);
    crate::canvas::canvas_tool_menu::tests::right_click(&mut h, p, Modifiers::NONE);
    let before = steps(h.state());
    h.get_by_label("Delete Anchor Point").click();
    h.run_steps(2);
    assert!(question(h.state()).is_none(), "the menu asked nothing");
    let info = h.state_mut().run("shape.info", json!({"layer": shape})).unwrap();
    assert_eq!(info["path"]["subpaths"][0]["knots"].as_array().unwrap().len(), 3, "the anchor is gone");
    assert_eq!(&info["live"], &Value::Null, "the menu converted it, as today");
    assert_eq!(steps(h.state()), before + 1);
}

/// The answer belongs to the path as it was asked (an edit straight through the engine; `app.run`
/// refuses one while the question is open):
/// a path that changed meanwhile gets no edit, as the Delete Anchor Point question refuses.
#[test]
fn yes_after_the_path_changed_edits_nothing() {
    let (mut app, shape) = live(Tool::DirectSelection);
    drag_corner(&mut app);
    let id = question(&app).expect("the question");
    app.session.execute("path.addAnchor", json!({"name": "layer", "layer": shape, "subpath": 0, "knot": 0, "t": 0.5})).unwrap();
    let (before, n) = (anchors(&mut app, shape), steps(&app));
    answer_yes(&mut app, id, false);
    assert_eq!(anchors(&mut app, shape), before, "the answered drag moved nothing");
    assert!(!before.contains(&MOVED));
    assert_eq!(steps(&app), n, "and made no step");
}

/// #33485: Lock Position keeps the shape's path from every edit of the tool: nothing asks, changes or falls
/// through to the layer, and the status bar says why.
#[test]
fn a_position_locked_shape_is_not_edited() {
    let (mut app, shape) = live(Tool::DirectSelection);
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    let (before, n) = (info(&mut app, shape), steps(&app));
    let mut refused = |what: &str, edit: &dyn Fn(&mut PhotocraftApp)| {
        (app.ui.status, app.ui.status_error) = (String::new(), false);
        edit(&mut app);
        assert!(question(&app).is_none() && app.ui.status_error, "{what}");
        assert_eq!(app.ui.status, "Could not use the Direct Selection tool because the layer is locked.", "{what}");
        assert_eq!((info(&mut app, shape), steps(&app)), (before.clone(), n), "{what}");
    };
    // First: an anchor that has the keyboard focus would take the key.
    refused("Delete on a segment", &|app| {
        testing::click(app, [650.0, 50.0], Modifiers::NONE);
        assert!(app.ui.direct_selection.segment.is_some());
        testing::key(app, egui::Key::Delete, Modifiers::NONE);
    });
    refused("drag of an anchor", &drag_corner);
    refused("drag of a segment", &|app| drag(app, [650.0, 50.0], [650.0, 20.0], Modifiers::NONE));
    refused("arrow key after a marquee", &|app| {
        drag(app, [700.0, 20.0], [790.0, 80.0], Modifiers::NONE);
        assert_eq!(app.ui.direct_selection.anchors.len(), 1, "the marquee selects the corner");
        assert!(!app.ui.status_error, "and says nothing");
        testing::key(app, egui::Key::ArrowRight, Modifiers::NONE);
    });
    for key in [egui::Key::ArrowRight, egui::Key::Insert, egui::Key::Delete] {
        refused("key on the anchor", &|app| {
            testing::click(app, CORNER, Modifiers::NONE);
            assert_eq!(app.ui.direct_selection.anchors.len(), 1, "a click still selects");
            assert!(!app.ui.status_error, "and says nothing");
            testing::key(app, key, Modifiers::NONE);
        });
    }
}
