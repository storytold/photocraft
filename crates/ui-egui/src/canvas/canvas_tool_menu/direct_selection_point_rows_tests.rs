//! #13210, #25563: the measured Direct Selection menu cases: a segment, a shown anchor, an anchor
//! that is not shown (Add, beside it) and empty canvas (no top row).

use craft::behavior::geometry::quad::BoxState;
use craft::behavior::kurbo::Point;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;
use photocraft_doc::vector::Path;
use serde_json::{Value, json};

use super::tests::{confirm_hosted, harness, menu_row, right_click, screen_of};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The measured square, line and S-curve, plus a separate closed square as an independent
/// fill/stroke oracle. Everything is repository-owned synthetic geometry over a pixel layer.
fn app(depth: u32, selected: &[[f64; 2]]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.run(
        "path.set",
        json!({"name": "Path 1", "path": {"subpaths": [
            {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
            {"closed": false, "knots": [[400, 300], [700, 300]]},
            {"closed": false, "knots": [
                {"anchor": [400, 450], "in": [400, 450], "out": [500, 350]},
                {"anchor": [700, 450], "in": [600, 550], "out": [700, 450]}
            ]},
            {"closed": true, "knots": [[500, 60], [600, 60], [600, 160], [500, 160]]}
        ]}}),
    )
    .unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = Tool::DirectSelection;
    for (i, &at) in selected.iter().enumerate() {
        testing::click(&mut app, at, if i == 0 { Modifiers::NONE } else { Modifiers::SHIFT });
    }
    app
}

fn saved(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths.iter().find(|p| p.name == "Path 1").unwrap().path.clone()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn open(app: Box<PhotocraftApp>, at: [f32; 2]) -> H {
    let original = saved(&app);
    let selected = app.ui.direct_selection.anchors.clone();
    let before = steps(&app);
    let mut h = harness(app);
    let p = screen_of(h.state(), at);
    right_click(&mut h, p, Modifiers::NONE);
    assert!(h.state().ui.canvas_tool_menu.as_ref().is_some_and(|m| m.tool == Tool::DirectSelection), "a real on-path secondary click opens the menu");
    assert_eq!(saved(h.state()), original, "opening the menu edits no path");
    assert_eq!(steps(h.state()), before, "opening the menu adds no history");
    assert_eq!(h.state().ui.direct_selection.anchors, selected, "the secondary click selects nothing");
    h
}

fn rows(h: &H, point: &str, enabled: bool, selected: bool) {
    let top = menu_row(h, point).expect("the point row");
    assert_eq!(!top.accesskit_node().is_disabled(), enabled);
    assert!(top.rect().top() < menu_row(h, "Create Vector Mask").unwrap().rect().top());
    let other = if point == "Add Anchor Point" { "Delete Anchor Point" } else { "Add Anchor Point" };
    assert!(menu_row(h, other).is_none());
    for (full, part) in [("Fill Path…", "Fill Subpath…"), ("Stroke Path…", "Stroke Subpath…"), ("Free Transform Path", "Free Transform Points")] {
        assert!(menu_row(h, if selected { part } else { full }).is_some());
        assert!(menu_row(h, if selected { full } else { part }).is_none());
    }
}

fn alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layers.iter().find(|layer| layer.name == "Red").unwrap().surface().unwrap().rgba(x, y)[3]
}

fn close_and_nudge(h: &mut H) {
    if h.state().ui.canvas_tool_menu.is_some() {
        h.key_press(Key::Escape);
        h.run_steps(2);
    }
    h.key_press(Key::ArrowRight);
    h.run_steps(2);
}

#[test]
fn a_segment_offers_add_at_the_clicked_point_with_one_undoable_history_step() {
    let mut h = open(app(8, &[]), [550.0, 300.0]);
    rows(&h, "Add Anchor Point", true, false);
    let (before, original) = (steps(h.state()), saved(h.state()));
    menu_row(&h, "Add Anchor Point").unwrap().click();
    h.run_steps(2);
    let edited = saved(h.state());
    assert_eq!(edited.subpaths[1].knots.len(), 3);
    let added = edited.subpaths[1].knots[1].anchor;
    assert!((added.x - 550.0).abs() < 3.0 && (added.y - 300.0).abs() < 3.0, "the clicked segment point: {added:?}");
    assert_eq!(edited.subpaths[0], original.subpaths[0]);
    assert_eq!(steps(h.state()), before + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Add Anchor Point"));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(saved(h.state()), original);
    h.state_mut().run("edit.redo", json!({})).unwrap();
    assert_eq!(saved(h.state()), edited);
}

#[test]
fn a_segment_offers_add_after_another_segment_was_left_clicked() {
    let mut app = app(8, &[]);
    testing::click(&mut app, [450.0, 300.0], Modifiers::NONE);
    assert!(app.ui.direct_selection.segment.is_some() && app.ui.direct_selection.anchors.is_empty(), "the left click selected only a segment");
    let mut h = open(app, [550.0, 300.0]);
    rows(&h, "Add Anchor Point", true, false);
    let (before, original) = (steps(h.state()), saved(h.state()));
    menu_row(&h, "Add Anchor Point").unwrap().click();
    h.run_steps(2);
    let edited = saved(h.state());
    assert_eq!(edited.subpaths[1].knots.len(), 3);
    assert_eq!(&edited.subpaths[2..], &original.subpaths[2..]);
    assert_eq!(steps(h.state()), before + 1);
}

#[test]
fn a_selected_anchor_offers_delete_at_the_pointer_with_one_undoable_step() {
    let mut h = open(app(8, &[[300.0, 300.0]]), [300.0, 300.0]);
    rows(&h, "Delete Anchor Point", true, true);
    let (before, original) = (steps(h.state()), saved(h.state()));
    menu_row(&h, "Delete Anchor Point").unwrap().click();
    h.run_steps(2);
    let edited = saved(h.state());
    assert!(edited.subpaths[0].closed);
    assert_eq!(edited.subpaths[0].knots.len(), 3);
    assert!(!edited.subpaths[0].knots.iter().any(|k| k.anchor.x == 300.0 && k.anchor.y == 300.0));
    assert_eq!(&edited.subpaths[1..], &original.subpaths[1..]);
    assert_eq!(steps(h.state()), before + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Delete Anchor Point"));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(saved(h.state()), original);
}

#[test]
fn a_shown_unselected_anchor_does_not_join_the_selection_and_nudge_moves_only_the_old_anchor() {
    let mut h = open(app(8, &[[300.0, 300.0]]), [100.0, 300.0]);
    rows(&h, "Delete Anchor Point", true, true);
    assert_eq!(h.state().ui.direct_selection.anchors, vec![[0, 1]]);
    let original = saved(h.state());
    close_and_nudge(&mut h);
    let mut expected = original;
    let knot = &mut expected.subpaths[0].knots[1];
    knot.anchor.x += 1.0;
    knot.in_ctrl.x += 1.0;
    knot.out_ctrl.x += 1.0;
    assert_eq!(saved(h.state()), expected, "only the previously selected anchor and its handles nudge");
}

#[test]
fn deleting_a_shown_unselected_anchor_removes_the_clicked_anchor_in_one_step() {
    let mut h = open(app(8, &[[300.0, 300.0]]), [100.0, 300.0]);
    rows(&h, "Delete Anchor Point", true, true);
    let (original, before) = (saved(h.state()), steps(h.state()));
    assert_eq!(h.state().ui.direct_selection.anchors, vec![[0, 1]]);
    menu_row(&h, "Delete Anchor Point").unwrap().click();
    h.run_steps(2);
    let edited = saved(h.state());
    assert_eq!(edited.subpaths[0].knots.len(), 3);
    assert!(!edited.subpaths[0].knots.iter().any(|k| k.anchor.x == 100.0 && k.anchor.y == 300.0));
    assert!(edited.subpaths[0].knots.iter().any(|k| k.anchor.x == 300.0 && k.anchor.y == 300.0), "the selected anchor is not the deletion target");
    assert_eq!(steps(h.state()), before + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Delete Anchor Point"));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(saved(h.state()), original);
}

/// #25563, measured: the new anchor lands on the arriving segment right before the clicked corner,
/// which stays, in one step, and is the selected anchor afterwards.
#[test]
fn add_on_a_hidden_anchor_inserts_beside_it_at_the_click_and_selects_the_new_anchor() {
    let mut h = open(app(8, &[]), [300.0, 300.0]);
    rows(&h, "Add Anchor Point", true, false);
    let (original, before) = (saved(h.state()), steps(h.state()));
    menu_row(&h, "Add Anchor Point").unwrap().click();
    h.run_steps(2);
    let edited = saved(h.state());
    assert_eq!(edited.subpaths[0].knots.len(), 5);
    let (added, corner) = (edited.subpaths[0].knots[1], edited.subpaths[0].knots[2]);
    assert_eq!(corner.anchor, original.subpaths[0].knots[1].anchor, "the clicked anchor stays");
    assert_eq!(added.anchor.y, 300.0, "on the arriving segment");
    assert!(added.anchor.x < 300.0 && added.anchor.x > 298.0, "at the click, not on the anchor: {:?}", added.anchor);
    assert_eq!(&edited.subpaths[1..], &original.subpaths[1..]);
    assert_eq!(steps(h.state()), before + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Add Anchor Point"));
    close_and_nudge(&mut h);
    let nudged = saved(h.state());
    assert_eq!(nudged.subpaths[0].knots[1].anchor.x, added.anchor.x + 1.0, "the new anchor is the selected one");
    assert_eq!(nudged.subpaths[0].knots[2].anchor, corner.anchor);
}

/// An open line's first anchor has only the segment that leaves it.
#[test]
fn add_on_the_hidden_first_anchor_of_an_open_line_splits_the_segment_leaving_it() {
    let mut h = open(app(8, &[[300.0, 300.0]]), [400.0, 300.0]);
    rows(&h, "Add Anchor Point", true, false);
    menu_row(&h, "Add Anchor Point").unwrap().click();
    h.run_steps(2);
    let line = &saved(h.state()).subpaths[1];
    assert_eq!(line.knots.len(), 3);
    assert_eq!(line.knots[0].anchor.x, 400.0);
    assert!(line.knots[1].anchor.x > 400.0 && line.knots[1].anchor.x < 402.0, "{:?}", line.knots[1].anchor);
    assert_eq!(h.state().ui.direct_selection.anchors, vec![[1, 1]], "the new anchor replaces the earlier selection");
}

/// Off every path the menu opens too, without a point entry, under each tool whose overlay covers
/// the canvas.
#[test]
fn empty_canvas_opens_the_path_menu_without_a_point_entry() {
    for tool in [Tool::DirectSelection, Tool::AddAnchorPoint, Tool::DeleteAnchorPoint] {
        let mut app = app(8, &[]);
        app.ui.tool = tool;
        let before = (saved(&app), steps(&app));
        let mut h = harness(app);
        let p = screen_of(h.state(), [350.0, 560.0]);
        right_click(&mut h, p, Modifiers::NONE);
        assert!(h.state().ui.canvas_tool_menu.as_ref().is_some_and(|m| m.tool == tool), "{tool:?}: the menu opens");
        assert!(menu_row(&h, "Add Anchor Point").is_none() && menu_row(&h, "Delete Anchor Point").is_none(), "{tool:?}: no top row");
        for label in ["Fill Path…", "Stroke Path…", "Free Transform Path"] {
            assert!(menu_row(&h, label).is_some(), "{tool:?}: {label}");
        }
        assert_eq!((saved(h.state()), steps(h.state())), before, "{tool:?}: opening edits nothing");
        assert!(h.state().ui.direct_selection.anchors.is_empty());
    }
}

#[test]
fn a_hidden_anchor_on_another_subpath_keeps_the_existing_anchor_selection() {
    let mut h = open(app(8, &[[300.0, 300.0]]), [400.0, 300.0]);
    rows(&h, "Add Anchor Point", true, false);
    assert_eq!(h.state().ui.direct_selection.anchors, vec![[0, 1]]);
    close_and_nudge(&mut h);
    assert_eq!(saved(h.state()).subpaths[0].knots[1].anchor.x, 301.0);
    assert_eq!(saved(h.state()).subpaths[1].knots[0].anchor.x, 400.0);
}

#[test]
fn fill_subpath_confirms_only_the_selected_subpath() {
    let mut h = open(app(8, &[[300.0, 300.0]]), [100.0, 300.0]);
    menu_row(&h, "Fill Subpath…").unwrap().click();
    h.run_steps(2);
    let ctx = h.ctx.clone();
    confirm_hosted(h.state_mut(), &ctx);
    assert!(alpha(h.state(), 200, 400) > 0.99);
    assert_eq!(alpha(h.state(), 550, 110), 0.0, "the independent closed subpath is not filled");
    let params = h.state().session.journal.iter().rev().find(|(id, _)| id == "path.fill").map(|(_, p)| p.clone()).unwrap_or(Value::Null);
    assert_eq!(params["subpaths"], json!([0]));
}

#[test]
fn stroke_subpath_confirms_only_the_selected_subpath() {
    let mut h = open(app(8, &[[300.0, 300.0]]), [100.0, 300.0]);
    menu_row(&h, "Stroke Subpath…").unwrap().click();
    h.run_steps(2);
    let ctx = h.ctx.clone();
    confirm_hosted(h.state_mut(), &ctx);
    assert!(alpha(h.state(), 100, 400) > 0.5);
    assert_eq!(alpha(h.state(), 500, 110), 0.0, "the independent closed subpath is not stroked");
    let params = h.state().session.journal.iter().rev().find(|(id, _)| id == "path.stroke").map(|(_, p)| p.clone()).unwrap_or(Value::Null);
    assert_eq!(params["subpaths"], json!([0]));
}

/// A ring (one shape of two subpaths, the inner one joined) beside an independent square, with `anchor` selected.
fn ring(anchor: [f64; 2]) -> Box<PhotocraftApp> {
    let mut app = app(8, &[]);
    app.run(
        "path.set",
        json!({"name": "Path 1", "path": {"subpaths": [
            {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
            {"closed": true, "op": "Join", "knots": [[150, 350], [150, 450], [250, 450], [250, 350]]},
            {"closed": true, "knots": [[500, 60], [600, 60], [600, 160], [500, 160]]}
        ]}}),
    )
    .unwrap();
    testing::click(&mut app, anchor, Modifiers::NONE);
    app
}

/// Each subpath of the ring: the anchor to select, where to open the menu, and the subpath's index.
const RING_ANCHORS: [([f64; 2], [f32; 2], usize); 2] = [([300.0, 300.0], [100.0, 300.0], 0), ([250.0, 350.0], [150.0, 350.0], 1)];

#[test]
fn fill_and_stroke_subpath_take_one_subpath_of_a_ring() {
    for (anchor, menu_at, subpath) in RING_ANCHORS {
        for (row, command) in [("Fill Subpath…", "path.fill"), ("Stroke Subpath…", "path.stroke")] {
            let mut h = open(ring(anchor), menu_at);
            menu_row(&h, row).unwrap().click();
            h.run_steps(2);
            let ctx = h.ctx.clone();
            confirm_hosted(h.state_mut(), &ctx);
            let params = h.state().session.journal.iter().rev().find(|(id, _)| id == command).map(|(_, p)| p.clone()).unwrap_or(Value::Null);
            assert_eq!(params["subpaths"], json!([subpath]), "{command} {anchor:?}");
        }
    }
}

/// An anchor on either subpath of the ring makes Make Selection take both.
#[test]
fn make_selection_uses_the_whole_shape_of_the_selected_anchor() {
    for (anchor, menu_at, _) in RING_ANCHORS {
        let mut h = open(ring(anchor), menu_at);
        menu_row(&h, "Make Selection…").unwrap().click();
        h.run_steps(2);
        let ctx = h.ctx.clone();
        confirm_hosted(h.state_mut(), &ctx);
        let selection = h.state().session.active().unwrap().doc.selection.clone().expect("a selection");
        let at = |x, y| selection.read_region(photocraft_geom::Rect::from_xywh(x, y, 1, 1))[0] > 0.99;
        assert!(at(120, 320), "the ring is selected: {anchor:?}");
        assert!(!at(200, 400), "the hole stays out: {anchor:?}");
        assert!(!at(550, 110), "the independent subpath stays out: {anchor:?}");
        let params = h.state().session.journal.iter().rev().find(|(id, _)| id == "path.toSelection").map(|(_, p)| p.clone()).unwrap_or(Value::Null);
        assert_eq!(params["subpaths"], json!([0, 1]), "{anchor:?}");
    }
}

#[test]
fn free_transform_points_uses_the_selected_anchor_box_and_one_history_step() {
    let mut h = open(app(8, &[[300.0, 300.0], [100.0, 500.0]]), [300.0, 300.0]);
    let (before, original) = (steps(h.state()), saved(h.state()));
    menu_row(&h, "Free Transform Points").unwrap().click();
    h.run_steps(2);
    assert!(h.state().ui.transform.is_some(), "the actual menu entry opens Free Transform, not a numeric whole-path dialog");
    assert_eq!(steps(h.state()), before);
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| {
        *b = BoxState::new([[150.0, 350.0], [250.0, 350.0], [250.0, 450.0], [150.0, 450.0]].map(|[x, y]| Point::new(x, y)), b.pivot);
    });
    crate::transform_tool::commit(h.state_mut());
    assert!(h.state().ui.transform.is_none());
    let edited = saved(h.state());
    assert_eq!(
        edited.subpaths[0].knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect::<Vec<_>>(),
        [[100.0, 300.0], [250.0, 350.0], [300.0, 500.0], [150.0, 450.0]]
    );
    assert_eq!(&edited.subpaths[1..], &original.subpaths[1..]);
    assert_eq!(steps(h.state()), before + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Transform Points"));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(saved(h.state()), original);
}

#[test]
fn multi_subpath_selection_and_rgb16_keep_the_existing_whole_path_menu() {
    for (depth, selected) in [(8, vec![[300.0, 300.0], [400.0, 300.0]]), (16, vec![[300.0, 300.0]])] {
        let h = open(app(depth, &selected), [300.0, 300.0]);
        assert!(menu_row(&h, "Add Anchor Point").is_none() && menu_row(&h, "Delete Anchor Point").is_none());
        assert!(menu_row(&h, "Fill Path…").is_some() && menu_row(&h, "Free Transform Path").is_some());
    }
}

#[test]
fn shape_and_locked_pixel_layers_keep_the_existing_whole_path_menu() {
    for shape in [false, true] {
        let mut app = app(8, &[]);
        if shape {
            app.run("shape.create", json!({"kind": "rect", "rect": [20, 20, 30, 30]})).unwrap();
            app.ui.selected_path = Some("Path 1".into());
        } else {
            app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
        }
        let h = open(app, [550.0, 300.0]);
        assert!(menu_row(&h, "Add Anchor Point").is_none() && menu_row(&h, "Delete Anchor Point").is_none());
        assert!(menu_row(&h, "Fill Path…").is_some() && menu_row(&h, "Free Transform Path").is_some());
    }
}

/// #33497: the outline of the active shape layer heads the menu with the point row as a saved path does, behind
/// the live-shape question; inside the shape there is no such row.
#[test]
fn the_active_shape_offers_add_and_delete_after_the_live_shape_question() {
    use crate::dialogs::live_shape_prompt::LiveShapeAsk;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [450, 100, 200, 150]})).unwrap()["layer"].as_u64().unwrap();
    app.ui.tool = Tool::DirectSelection;
    let shape = crate::direct_select::PathRef::Layer(id);
    let knots = |app: &PhotocraftApp| crate::direct_select::path_of(app, &shape).unwrap().subpaths[0].knots.clone();
    let mut h = harness(app);
    let click_row = |h: &mut H, at: [f32; 2], row: &str| {
        let p = screen_of(h.state(), at);
        right_click(h, p, Modifiers::NONE);
        rows(h, row, true, false);
        menu_row(h, row).unwrap().click();
        h.run_steps(2);
    };
    let answer_yes = |h: &mut H| {
        let question = crate::dialogs::alerts::prompt_tagged::<LiveShapeAsk>(h.state()).expect("a live shape asks first");
        let ctx = h.ctx.clone();
        crate::dialogs::confirm(h.state_mut(), &ctx, question).unwrap();
        h.run_steps(2);
    };

    let p = screen_of(h.state(), [500.0, 200.0]);
    right_click(&mut h, p, Modifiers::NONE);
    assert!(menu_row(&h, "Free Transform Path").is_some(), "the menu opens inside the shape");
    assert!(menu_row(&h, "Add Anchor Point").is_none() && menu_row(&h, "Delete Anchor Point").is_none());
    h.key_press(Key::Escape);
    h.run_steps(2);

    let before = steps(h.state());
    click_row(&mut h, [550.0, 100.0], "Add Anchor Point");
    assert_eq!((knots(h.state()).len(), steps(h.state())), (4, before), "nothing changes before the answer");
    answer_yes(&mut h);
    let edited = knots(h.state());
    assert_eq!((edited.len(), steps(h.state())), (5, before + 1));
    let [[0, added]] = h.state().ui.direct_selection.anchors[..] else { panic!("the new anchor is selected") };
    let at = edited[added].anchor;
    assert!((at.x - 550.0).abs() < 3.0 && at.y == 100.0, "at the clicked point: {at:?}");

    // Live again, with another corner of the shape selected.
    h.state_mut().run("edit.undo", json!({})).unwrap();
    super::select_right_clicked_anchor(h.state_mut(), shape, [0, 0]);
    click_row(&mut h, [650.0, 250.0], "Delete Anchor Point");
    assert_eq!(knots(h.state()).len(), 4, "nothing changes before the answer");
    answer_yes(&mut h);
    let left = knots(h.state());
    assert_eq!(left.len(), 3);
    assert!(!left.iter().any(|k| (k.anchor.x, k.anchor.y) == (650.0, 250.0)));
}

#[test]
fn an_edit_after_opening_disables_the_point_entry_and_a_stale_choice_changes_nothing() {
    let mut h = open(app(8, &[[300.0, 300.0]]), [300.0, 300.0]);
    rows(&h, "Delete Anchor Point", true, true);
    h.state_mut().run("path.addAnchor", json!({"name": "Path 1", "subpath": 0, "knot": 0, "t": 0.5})).unwrap();
    let (original, before) = (saved(h.state()), steps(h.state()));
    let menu = h.state().ui.canvas_tool_menu.as_ref().expect("the popup is still captured before its next canvas pass");
    assert!(!super::available(h.state(), menu, "path.deleteAnchor"));
    let ctx = h.ctx.clone();
    super::choose(h.state_mut(), &ctx, "path.deleteAnchor");
    assert_eq!(saved(h.state()), original);
    assert_eq!(steps(h.state()), before);
}

#[test]
fn captured_subpath_rows_refuse_revision_and_selection_changes_without_whole_path_fallback() {
    for revise in [false, true] {
        for (command, label) in [("path.fill", "Fill Subpath…"), ("path.stroke", "Stroke Subpath…"), ("path.transform", "Free Transform Points")] {
            let mut h = open(app(8, &[[300.0, 300.0]]), [300.0, 300.0]);
            if revise {
                h.state_mut().run("path.addAnchor", json!({"name": "Path 1", "subpath": 0, "knot": 0, "t": 0.5})).unwrap();
            } else {
                // A control changes only the runtime selection: document/revision remain the same.
                h.state_mut().ui.direct_selection.anchors.clear();
            }
            let (original, before) = (saved(h.state()), steps(h.state()));
            let pixels = photocraft_compose::flatten(&h.state().session.active().unwrap().doc).px.clone();
            let inspected = crate::control::inspect(h.state(), &h.ctx);
            let entries = inspected["canvasToolMenu"]["entries"].as_array().expect("the same captured popup before its next frame");
            for (id, captured) in [("path.fill", "Fill Subpath…"), ("path.stroke", "Stroke Subpath…"), ("path.transform", "Free Transform Points")] {
                let entry = entries.iter().find(|entry| entry["id"] == id).expect("the captured action remains listed");
                assert_eq!(entry["label"], captured, "a stale {id} never becomes a whole-path row");
                assert_eq!(entry["enabled"], false, "a stale {id} cannot run");
            }
            let ctx = h.ctx.clone();
            super::choose(h.state_mut(), &ctx, command);
            assert!(!super::tests::dialog_open(h.state()), "stale {label} opens no whole-path dialog");
            assert!(h.state().ui.transform.is_none(), "stale {label} opens no whole-path transform");
            assert_eq!(saved(h.state()), original);
            assert_eq!(photocraft_compose::flatten(&h.state().session.active().unwrap().doc).px.as_slice(), pixels.as_slice());
            assert_eq!(steps(h.state()), before);
        }
    }
}

#[test]
fn serialized_legacy_menus_without_runtime_ownership_keep_the_existing_whole_path_rows() {
    let mut h = open(app(8, &[[300.0, 300.0]]), [300.0, 300.0]);
    let saved = serde_json::to_value(h.state().ui.canvas_tool_menu.as_ref().unwrap()).unwrap();
    assert!(saved.get("direct_points").is_none(), "runtime source ownership is never persisted");
    let legacy: super::CanvasToolMenu = serde_json::from_value(saved).unwrap();
    h.state_mut().run("path.addAnchor", json!({"name": "Path 1", "subpath": 0, "knot": 0, "t": 0.5})).unwrap();
    assert!(super::target_current(h.state(), &legacy), "an unstamped menu gains no new ownership restriction");
    assert_eq!(super::row_label(h.state(), &legacy, "Fill Path…", "path.fill"), "Fill Path…");
    assert!(super::available(h.state(), &legacy, "path.fill"));
}

#[test]
fn closing_and_reopening_a_persisted_document_id_drops_the_live_add_popup() {
    let mut h = open(app(8, &[]), [550.0, 300.0]);
    rows(&h, "Add Anchor Point", true, false);
    let st = h.state().session.active().unwrap();
    let id = st.doc.id;
    let bytes = photocraft_format::save_to_bytes(&st.doc, &photocraft_format::SaveOptions::default()).unwrap();
    h.state_mut().run("file.close", json!({})).unwrap();
    assert!(h.state().ui.canvas_tool_menu.is_none(), "the actual close route clears the live Add popup synchronously");
    let reopened = photocraft_format::load_from_bytes(&bytes).unwrap();
    assert_eq!(reopened.id, id, "the native file preserves the document identity");
    h.state_mut().session.add_document(reopened, None);
    h.state_mut().sync_views();
    assert!(h.state().ui.canvas_tool_menu.is_none(), "the old popup is not restored onto the replacement");
    let (original, before) = (saved(h.state()), steps(h.state()));
    let ctx = h.ctx.clone();
    super::choose(h.state_mut(), &ctx, "path.addAnchor");
    assert_eq!(saved(h.state()), original, "a delayed control choice inserts nothing into the replacement");
    assert_eq!(steps(h.state()), before);
}
