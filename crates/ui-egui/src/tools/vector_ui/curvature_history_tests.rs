//! #12752: every Curvature Pen action is its own History step with the reference application's name, and Undo and Redo
//! go anchor by anchor while a path is being drawn.

use egui::{Key, Modifiers};
use serde_json::json;

use super::*;
use crate::canvas::testing;

const ANCHORS: [[f64; 2]; 5] = [[100.0, 300.0], [250.0, 150.0], [400.0, 300.0], [550.0, 150.0], [700.0, 300.0]];

fn app(mode: craft::draw::ui::VectorMode) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::CurvaturePen;
    app.ui.tool_options.vector_mode = mode;
    app
}

fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    testing::click(app, at, Modifiers::NONE);
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    testing::press(app, from, mods);
    testing::move_to(app, to, mods);
    testing::release(app, to, mods);
    testing::modifiers(app, Modifiers::NONE);
}

/// Past the double-click time, so that the next press is not the second of a double-click.
fn pause(app: &mut PhotocraftApp) {
    for _ in 0..60 {
        testing::frame(app);
    }
}

fn menu(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap();
    testing::frame(app);
}

/// The History steps `act` added.
fn added(app: &mut PhotocraftApp, act: impl FnOnce(&mut PhotocraftApp)) -> Vec<String> {
    let steps = |app: &PhotocraftApp| app.session.active().unwrap().history.entries();
    let before = steps(app).len();
    act(app);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    steps(app).split_off(before)
}

fn draw(app: &mut PhotocraftApp, points: &[[f64; 2]]) {
    for at in points {
        click(app, *at);
    }
}

fn work(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.work_path.clone().unwrap()
}

/// The anchors of the Work Path's subpath `i`.
fn anchors(app: &PhotocraftApp, i: usize) -> Vec<[f64; 2]> {
    work(app).subpaths[i].knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect()
}

/// The draft and the Work Path's subpath `i` are the same curve, handles included.
fn assert_draft_is_subpath(app: &PhotocraftApp, i: usize) {
    let draft = app.ui.pen.as_ref().expect("still drawing");
    assert!(draft.curvature, "with the Curvature Pen");
    assert_eq!(pen_path(draft).subpaths[0].knots, work(app).subpaths[i].knots);
}

#[test]
fn drawing_steps_undo_and_redo_anchor_by_anchor() {
    let mut app = app(craft::draw::ui::VectorMode::Path);
    assert_eq!(added(&mut app, |a| draw(a, &ANCHORS[..4])), ["New Work Path", "New Anchor Point", "New Anchor Point", "New Anchor Point"]);
    menu(&mut app, "edit.undo");
    menu(&mut app, "edit.undo");
    assert_eq!(anchors(&app, 0), ANCHORS[..2]);
    menu(&mut app, "edit.redo");
    assert_eq!(anchors(&app, 0), ANCHORS[..3]);
    assert_draft_is_subpath(&app, 0);
    assert_eq!(added(&mut app, |a| click(a, ANCHORS[3])), ["New Anchor Point"], "drawing goes on from the anchor Redo brought back");
    assert_eq!(anchors(&app, 0), ANCHORS[..4]);

    // An edit of the draft that is not solved again (#12757) comes back from Undo as it was, too.
    assert_eq!(added(&mut app, |a| drag(a, ANCHORS[1], [250.0, 200.0], Modifiers::COMMAND)), ["Drag Anchor Point"]);
    assert_eq!(added(&mut app, |a| click(a, ANCHORS[4])), ["New Anchor Point"]);
    menu(&mut app, "edit.undo");
    assert_draft_is_subpath(&app, 0);
    menu(&mut app, "edit.undo");

    assert_eq!(added(&mut app, |a| click(a, ANCHORS[1])), ["Drag Anchor Point"], "a click on an anchor");
    assert_eq!(added(&mut app, |a| testing::double_click(a, ANCHORS[2], Modifiers::NONE)), ["Drag Anchor Point", "Toggle Corner Point"]);
    assert_eq!(added(&mut app, |a| click(a, ANCHORS[0])), ["Close Path"]);
    assert!(work(&app).subpaths[0].closed);
    assert_eq!(added(&mut app, |a| draw(a, &[[100.0, 500.0], [200.0, 550.0]])), ["New Path Component", "New Anchor Point"]);
    assert_eq!(added(&mut app, |a| testing::key(a, Key::Escape, Modifiers::NONE)), [""; 0]);
    assert_eq!(added(&mut app, |a| click(a, [400.0, 500.0])), ["New Path Component"]);
}

#[test]
fn a_click_on_a_draft_anchor_after_a_command_drag_is_not_a_handle_drag() {
    let mut app = app(craft::draw::ui::VectorMode::Path);
    draw(&mut app, &ANCHORS[..4]);
    // The Ctrl/Cmd-drag leaves the draft unsolved; the next press on an anchor solves it again, so its handles change.
    assert_eq!(added(&mut app, |a| drag(a, ANCHORS[1], [250.0, 200.0], Modifiers::COMMAND)), ["Drag Anchor Point"]);
    pause(&mut app);
    assert_eq!(added(&mut app, |a| click(a, ANCHORS[2])), ["Drag Anchor Point"]);
}

#[test]
fn edits_of_a_finished_path_have_the_measured_names() {
    let mut app = app(craft::draw::ui::VectorMode::Path);
    draw(&mut app, &ANCHORS[..3]);
    testing::key(&mut app, Key::Escape, Modifiers::NONE);
    let before = work(&app);
    assert_eq!(added(&mut app, |a| click(a, ANCHORS[1])), ["Drag Anchor Point"]);
    assert_eq!(work(&app), before, "a click moves and solves nothing");
    pause(&mut app);
    assert_eq!(added(&mut app, |a| drag(a, ANCHORS[1], [250.0, 100.0], Modifiers::NONE)), ["Drag Anchor Point"]);
    pause(&mut app);
    assert_eq!(added(&mut app, |a| testing::double_click(a, [250.0, 100.0], Modifiers::NONE)), ["Drag Anchor Point", "Toggle Corner Point"]);

    // Several anchors of the path being drawn deleted at once are one step, and the finish adds none.
    let mut app = self::app(craft::draw::ui::VectorMode::Path);
    draw(&mut app, &ANCHORS);
    let delete = |a: &mut PhotocraftApp| {
        crate::direct_select::edits::delete_anchors(a, crate::direct_select::PathRef::Pen, &[[0, 1], [0, 2]], true);
        testing::key(a, Key::Enter, Modifiers::NONE);
    };
    assert_eq!(added(&mut app, delete), ["Delete Anchor Point"]);
    assert_eq!(anchors(&app, 0), [ANCHORS[0], ANCHORS[3], ANCHORS[4]]);
}

#[test]
fn the_first_click_in_shape_mode_makes_the_layer_and_each_anchor_is_a_step() {
    let mut app = app(craft::draw::ui::VectorMode::Shape);
    assert_eq!(added(&mut app, |a| draw(a, &ANCHORS[..3])), ["New Shape Layer", "New Anchor Point", "New Anchor Point"]);
    menu(&mut app, "edit.undo");
    menu(&mut app, "edit.redo");
    assert_eq!(app.ui.pen.as_ref().map(|p| (p.curvature, p.draft.knots.len())), Some((true, 3)), "Redo gives the anchor back to the Pen");
    menu(&mut app, "edit.undo");
    assert_eq!(added(&mut app, |a| draw(a, &[ANCHORS[2], ANCHORS[0]])), ["New Anchor Point", "Close Path"]);
    let st = app.session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("no shape layer") };
    assert_eq!((shape.path.subpaths[0].closed, shape.path.subpaths[0].knots.len()), (true, 3));
}

/// Carried on from its first anchor the path is drawn backwards, and the document turns round with the first new anchor.
#[test]
fn a_path_carried_on_from_its_first_anchor_steps_anchor_by_anchor() {
    let mut app = app(craft::draw::ui::VectorMode::Path);
    draw(&mut app, &ANCHORS[1..4]);
    testing::key(&mut app, Key::Escape, Modifiers::NONE);
    let before = work(&app);
    click(&mut app, ANCHORS[1]);
    let (next, last) = ([100.0, 100.0], [100.0, 400.0]);
    assert_eq!(added(&mut app, |a| draw(a, &[next, last])), ["New Anchor Point", "New Anchor Point"]);
    menu(&mut app, "edit.undo");
    assert_eq!(anchors(&app, 0), [ANCHORS[3], ANCHORS[2], ANCHORS[1], next]);
    menu(&mut app, "edit.undo");
    assert_eq!(work(&app), before, "the path is as it was");
    assert!(app.ui.pen.is_none(), "and nothing is being drawn");
    assert_eq!(added(&mut app, |a| click(a, last)), ["New Anchor Point"], "the next click carries on from the same end");
    assert_eq!(anchors(&app, 0), [ANCHORS[3], ANCHORS[2], ANCHORS[1], last]);
}

/// Backspace takes the first anchor out of the document as it does the others, and one Undo brings it back.
#[test]
fn backspace_on_every_anchor_leaves_no_anchor_in_the_document() {
    let left = |app: &PhotocraftApp, mode| {
        let st = app.session.active().unwrap();
        let path = if mode == craft::draw::ui::VectorMode::Path {
            st.doc.work_path.clone().unwrap_or_default()
        } else {
            let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("no shape layer") };
            shape.path.clone()
        };
        path.subpaths.iter().flat_map(|s| &s.knots).map(|k| [k.anchor.x, k.anchor.y]).collect::<Vec<_>>()
    };
    let (path, shape) = (craft::draw::ui::VectorMode::Path, craft::draw::ui::VectorMode::Shape);
    for (mode, one_frame) in [(path, false), (path, true), (shape, false), (shape, true)] {
        let mut app = app(mode);
        draw(&mut app, &ANCHORS[..2]);
        let removed = added(&mut app, |a| {
            if one_frame {
                // The canvas hands a tool each key once per frame, so the two delete keys take two anchors.
                testing::keys_in_one_frame(a, &[Key::Delete, Key::Backspace]);
            } else {
                (0..2).for_each(|_| testing::key(a, Key::Backspace, Modifiers::NONE));
            }
        });
        assert_eq!(removed, ["Delete Anchor Point"; 2], "{mode:?}, one frame {one_frame}");
        assert!(app.ui.pen.is_none());
        assert_eq!(left(&app, mode), [[0.0; 2]; 0], "{mode:?}, one frame {one_frame}");
        menu(&mut app, "edit.undo");
        assert_eq!(left(&app, mode), [ANCHORS[0]], "{mode:?}, one frame {one_frame}");
    }
}

/// #33420: the arrow keys move the anchor pressed last with its handles and nothing else, in a path being drawn and in a
/// finished one, and a run of presses is one step that one Undo takes back.
#[test]
fn arrow_keys_nudge_only_the_pressed_anchor_in_one_step() {
    let nudge = |app: &mut PhotocraftApp| {
        testing::key(app, Key::ArrowDown, Modifiers::NONE);
        testing::key(app, Key::ArrowDown, Modifiers::SHIFT);
    };
    let moved = |path: &Path| {
        let mut path = path.clone();
        let k = &mut path.subpaths[0].knots[1];
        for p in [&mut k.anchor, &mut k.in_ctrl, &mut k.out_ctrl] {
            p.y += 11.0;
        }
        path
    };
    let shape = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("no shape layer") };
        shape.path.clone()
    };
    type Read<'a> = &'a dyn Fn(&PhotocraftApp) -> Path;
    let cases: [(_, bool, Read<'_>); 3] = [
        (craft::draw::ui::VectorMode::Path, false, &work),
        (craft::draw::ui::VectorMode::Path, true, &work),
        (craft::draw::ui::VectorMode::Shape, false, &shape),
    ];
    for (mode, finished, path) in cases {
        let what = format!("{mode:?}, finished {finished}");
        let mut app = app(mode);
        draw(&mut app, &ANCHORS[..3]);
        if finished {
            testing::key(&mut app, Key::Escape, Modifiers::NONE);
        }
        pause(&mut app);
        click(&mut app, ANCHORS[1]);
        let before = path(&app);
        assert_eq!(added(&mut app, nudge), ["Nudge Path"], "{what}");
        assert_eq!(path(&app), moved(&before), "{what}");
        menu(&mut app, "edit.undo");
        assert_eq!(path(&app), before, "{what}: one Undo takes back the run");
        menu(&mut app, "edit.redo");
        assert_eq!(path(&app), moved(&before), "{what}");
        if !finished {
            assert_eq!(added(&mut app, nudge), ["Nudge Path"], "{what}: the same anchor after Undo and Redo");
            let twice = moved(&moved(&before));
            assert_eq!(added(&mut app, |a| testing::key(a, Key::Escape, Modifiers::NONE)), [""; 0], "{what}: the finish adds none");
            assert_eq!(path(&app), twice, "{what}: and solves nothing");
        }
    }
}

/// A press on an end point that only picks the path up writes no step, so Undo ends the drawing and leaves History alone.
#[test]
fn undo_of_a_pick_up_with_no_new_anchor_leaves_the_document_alone() {
    let mut app = app(craft::draw::ui::VectorMode::Path);
    draw(&mut app, &ANCHORS[..3]);
    testing::key(&mut app, Key::Escape, Modifiers::NONE);
    // With the layer's path in front of the Work Path, the press on the end reaches the pen and not the overlay.
    app.session.execute("shape.create", json!({"kind": "rect", "rect": [600.0, 450.0, 50.0, 50.0]})).unwrap();
    app.sync_views();
    app.ui.selected_path = None;
    testing::frame(&mut app);
    click(&mut app, ANCHORS[2]);
    assert_eq!(app.ui.pen.as_ref().map(|p| (p.kept, p.draft.knots.len())), Some((3, 3)), "picked up, nothing added");
    let before = app.session.active().unwrap().history.entries();
    menu(&mut app, "edit.undo");
    assert_eq!(app.session.active().unwrap().history.entries(), before);
    assert!(app.ui.pen.is_none(), "the drawing ends");
}

#[test]
fn a_live_shape_takes_align_edges_as_set_and_as_changed_while_drawing() {
    let flag = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("no shape layer") };
        shape.use_aligned_rendering
    };
    for on in [true, false] {
        let mut app = app(craft::draw::ui::VectorMode::Shape);
        app.ui.tool_options.align_edges = on;
        draw(&mut app, &ANCHORS[..3]);
        assert_eq!(flag(&app), on);
        crate::vector_ui::alignment::set_draft_align_edges(&mut app, !on);
        testing::frame(&mut app);
        assert_eq!(flag(&app), !on, "the layer being drawn follows the checkbox");
        menu(&mut app, "edit.undo");
        let checkbox = app.ui.pen.as_ref().and_then(|p| p.owner.as_ref()).map(|o| o.options.align_edges);
        assert_eq!((flag(&app), checkbox), (on, Some(on)), "Undo takes the change back");
        menu(&mut app, "edit.redo");
        assert_eq!(added(&mut app, |a| testing::key(a, Key::Enter, Modifiers::NONE)), [""; 0]);
        assert_eq!(flag(&app), !on);
    }
}

/// A tiled pane drawn before the one that was clicked sees the release too: the click is still the clicked pane's.
#[test]
fn a_click_on_a_saved_path_is_a_step_in_either_tiled_pane() {
    for active in [0, 1] {
        let mut app = app(craft::draw::ui::VectorMode::Path);
        draw(&mut app, &ANCHORS[..3]);
        testing::key(&mut app, Key::Escape, Modifiers::NONE);
        app.session.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
        app.sync_views();
        draw(&mut app, &ANCHORS[..3]);
        testing::key(&mut app, Key::Escape, Modifiers::NONE);
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
        app.session.set_active(active);
        app.sync_views();
        app.run("path.set", json!({"name": "Kept", "saved": true, "path": photocraft_engine::vector_cmds::path_json(&work(&app))})).unwrap();
        app.ui.selected_path = Some("Kept".into());
        testing::frame(&mut app);
        testing::frame(&mut app);
        assert_eq!(added(&mut app, |a| click(a, ANCHORS[1])), ["Drag Anchor Point"], "document {active}");
    }
}
