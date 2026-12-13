//! #13285: ⇧ pressed during a Path Selection drag locks the move as the reference application does:
//! (+60,+25) moves the selected components by (60,0) and (+60,+50) by (50,50). The live outline
//! shows the same offset the release applies. ⇧ held at the press keeps adding or removing
//! components, as before; the reference application moves nothing then, which this leaves open.
//! A ⇧ drag of a component not selected before the press is not measured and moves freely.

use egui::Modifiers;
use photocraft_doc::vector::Path;
use photocraft_geom::Affine;
use serde_json::json;

use super::{MovedPath, path_selection_preview};
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;
use craft::ui::runtime::env::{Env, UnitKind};

/// On the square's top edge and on the triangle's top edge.
const ON_SQUARE: [f64; 2] = [200.0, 300.0];
const ON_TRIANGLE: [f64; 2] = [500.0, 300.0];
/// Off both components: a click there deselects them.
const OFF_BOTH: [f64; 2] = [700.0, 100.0];

/// The work path with two components, the square 100,300–300,500 and the triangle 400,300 /
/// 600,300 / 500,500, both selected with Path Selection.
fn setup() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let square = json!({"closed": true, "knots": [[100.0, 300.0], [300.0, 300.0], [300.0, 500.0], [100.0, 500.0]]});
    let triangle = json!({"closed": true, "knots": [[400.0, 300.0], [600.0, 300.0], [500.0, 500.0]]});
    app.run("path.set", json!({"path": {"subpaths": [square, triangle]}})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    app.ui.extras.snap = false;
    click(&mut app, ON_SQUARE, Modifiers::NONE);
    click(&mut app, ON_TRIANGLE, Modifiers::SHIFT);
    app
}

fn click(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: at[0], y: at[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: at[0], y: at[1] }, mods);
}

/// Presses at `from` with `press` held, moves half-way with it, then to `from + by` with `held`.
fn drag_to(app: &mut PhotocraftApp, from: [f64; 2], by: [f64; 2], press: Modifiers, held: Modifiers) -> [f64; 2] {
    let to = [from[0] + by[0], from[1] + by[1]];
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, press);
    tool_event(app, ToolEvent::Move { x: from[0] + by[0] / 2.0, y: from[1] + by[1] / 2.0, pressure: 1.0 }, press);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, held);
    to
}

fn work(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.work_path.clone().unwrap()
}

fn preview(app: &PhotocraftApp) -> Option<Path> {
    let (which, path) = path_selection_preview(app, &app.session.active().unwrap().doc)?;
    assert_eq!(which, MovedPath::Work);
    Some(path)
}

/// A drag of both components by `by` with ⇧ pressed after the press: the path the live outline
/// shows, which must be the one the release leaves.
fn shift_drag(by: [f64; 2]) -> (Path, Path) {
    let mut app = setup();
    let before = work(&app);
    let to = drag_to(&mut app, ON_SQUARE, by, Modifiers::NONE, Modifiers::SHIFT);
    let shown = preview(&app).expect("the drag previews the move");
    tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::SHIFT);
    assert_eq!(work(&app), shown, "the release lands where the live outline showed");
    (before, shown)
}

#[test]
fn shift_during_a_shallow_drag_keeps_it_horizontal() {
    let (before, after) = shift_drag([60.0, 25.0]);
    assert_eq!(after, before.transform(&Affine::translate(60.0, 0.0)));
}

#[test]
fn shift_during_a_steep_drag_keeps_the_shorter_leg_on_the_diagonal() {
    let (before, after) = shift_drag([60.0, 50.0]);
    assert_eq!(after, before.transform(&Affine::translate(50.0, 50.0)));
}

#[test]
fn a_drag_without_shift_still_moves_freely() {
    let mut app = setup();
    let before = work(&app);
    let to = drag_to(&mut app, ON_SQUARE, [60.0, 25.0], Modifiers::NONE, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::NONE);
    assert_eq!(work(&app), before.transform(&Affine::translate(60.0, 25.0)));
}

#[test]
fn shift_released_before_the_release_moves_freely() {
    let mut app = setup();
    let before = work(&app);
    let to = drag_to(&mut app, ON_SQUARE, [60.0, 25.0], Modifiers::NONE, Modifiers::SHIFT);
    tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::NONE);
    assert_eq!(work(&app), before.transform(&Affine::translate(60.0, 25.0)));
}

#[test]
fn shift_at_the_press_still_removes_the_component() {
    let mut app = setup();
    let before = work(&app);
    // ⇧-press on the selected triangle takes it out of the selection, so it stays where it is.
    let to = drag_to(&mut app, ON_TRIANGLE, [60.0, 25.0], Modifiers::SHIFT, Modifiers::SHIFT);
    let shown = preview(&app).expect("the drag previews the move");
    tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::SHIFT);
    let after = work(&app);
    assert_eq!(after, shown, "the release lands where the live outline showed");
    assert_eq!(after.subpaths[1], before.subpaths[1], "the triangle was deselected and stays");
}

/// Not measured, so as before: ⇧ during a drag that starts on a component not selected before the
/// press (the press selects it alone) moves it freely.
fn shift_drag_of_the_triangle_moves_freely(app: &mut PhotocraftApp) {
    let before = work(app);
    let to = drag_to(app, ON_TRIANGLE, [60.0, 25.0], Modifiers::NONE, Modifiers::SHIFT);
    let shown = preview(app).expect("the drag previews the move");
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::SHIFT);
    let after = work(app);
    assert_eq!(after, shown, "the release lands where the live outline showed");
    assert_eq!(after.subpaths[1], before.transform(&Affine::translate(60.0, 25.0)).subpaths[1]);
    assert_eq!(after.subpaths[0], before.subpaths[0], "the square was deselected and stays");
}

#[test]
fn shift_drag_of_an_unselected_component_moves_freely() {
    let mut app = setup();
    click(&mut app, OFF_BOTH, Modifiers::NONE);
    click(&mut app, ON_SQUARE, Modifiers::NONE);
    shift_drag_of_the_triangle_moves_freely(&mut app);
}

#[test]
fn shift_drag_with_no_component_selected_moves_freely() {
    let mut app = setup();
    click(&mut app, OFF_BOTH, Modifiers::NONE);
    shift_drag_of_the_triangle_moves_freely(&mut app);
}

/// Readout and outline consume the same constrained offset, without editing the path early.
#[test]
fn the_constrained_readout_and_outline_match_the_committed_move() {
    let mut app = setup();
    let before = work(&app);
    let revision = app.session.active().unwrap().revision;
    let from = ON_SQUARE;
    tool_event(&mut app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: from[0] + 30.0, y: from[1] + 12.5, pressure: 1.0 }, Modifiers::NONE);
    let end = [from[0] + 60.0, from[1] + 25.0];
    let response = tool_event_response(&mut app, ToolEvent::Move { x: end[0], y: end[1], pressure: 1.0 }, Modifiers::SHIFT);
    let rows = response.readout.expect("the selected path reports its constrained distance").rows;
    let units = Env::of_root(app.ctx()).units();
    assert_eq!(
        rows.iter().map(|(label, value)| (label.as_str(), value.clone())).collect::<Vec<_>>(),
        vec![("→", units.text(UnitKind::Pixels, 60.0, 1..=1)), ("↓", units.text(UnitKind::Pixels, 0.0, 1..=1))]
    );
    let shown = preview(&app).expect("the live outline");
    assert_eq!(shown, before.transform(&Affine::translate(60.0, 0.0)));
    assert_eq!(work(&app), before, "preview does not write the path");
    assert_eq!(app.session.active().unwrap().revision, revision, "preview adds no document revision");
    tool_event(&mut app, ToolEvent::Up { x: end[0], y: end[1] }, Modifiers::SHIFT);
    assert_eq!(work(&app), shown);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(work(&app), before);
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(work(&app), shown);
}

#[test]
fn shift_changes_the_stationary_outline_without_further_pointer_travel() {
    let mut app = setup();
    let before = work(&app);
    let end = drag_to(&mut app, ON_SQUARE, [60.0, 25.0], Modifiers::NONE, Modifiers::NONE);
    assert_eq!(preview(&app).unwrap(), before.transform(&Affine::translate(60.0, 25.0)));
    // Same document point, only the held modifier changes in the native input stream.
    tool_event(&mut app, ToolEvent::Move { x: end[0], y: end[1], pressure: 1.0 }, Modifiers::SHIFT);
    let shown = preview(&app).unwrap();
    assert_eq!(shown, before.transform(&Affine::translate(60.0, 0.0)));
    tool_event(&mut app, ToolEvent::Up { x: end[0], y: end[1] }, Modifiers::SHIFT);
    assert_eq!(work(&app), shown);
}

#[test]
fn shift_added_during_an_alt_copy_keeps_the_existing_copy_route() {
    let mut app = setup();
    let before = work(&app);
    let alt = Modifiers { alt: true, ..Modifiers::NONE };
    let end = drag_to(&mut app, ON_SQUARE, [60.0, 25.0], alt, Modifiers { shift: true, ..alt });
    let shown = preview(&app).expect("the duplicated components preview");
    tool_event(&mut app, ToolEvent::Up { x: end[0], y: end[1] }, Modifiers { shift: true, ..alt });
    let after = work(&app);
    assert_eq!(after, shown);
    assert_eq!(after.subpaths.len(), 4);
    assert_eq!(after.subpaths[..2], before.subpaths, "the source components stay");
    assert_eq!(after.subpaths[2..], before.transform(&Affine::translate(60.0, 25.0)).subpaths, "copies keep raw travel");
}

fn snapping_saved_path(guide: f64) -> Box<PhotocraftApp> {
    let mut app = setup();
    app.run("path.set", json!({"name": "Snapped", "path": photocraft_engine::vector_cmds::path_json(&work(&app))})).unwrap();
    app.ui.selected_path = Some("Snapped".into());
    app.run("view.newGuide", json!({"orientation": "horizontal", "position": guide})).unwrap();
    app.ui.extras.snap = true;
    app.ui.extras.guides = true;
    app.ui.view.snap_to.guides = true;
    app.ui.view.snap_to.layers = false;
    app.ui.view.snap_to.document_bounds = false;
    click(&mut app, ON_SQUARE, Modifiers::NONE);
    click(&mut app, ON_TRIANGLE, Modifiers::SHIFT);
    app
}

fn saved(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths.iter().find(|p| p.name == "Snapped").unwrap().path.clone()
}

#[test]
fn a_live_snap_target_cannot_pull_a_shift_locked_move_off_its_direction() {
    let mut control = snapping_saved_path(303.0);
    let before = saved(&control);
    let end = drag_to(&mut control, ON_SQUARE, [60.0, 0.0], Modifiers::NONE, Modifiers::NONE);
    tool_event(&mut control, ToolEvent::Up { x: end[0], y: end[1] }, Modifiers::NONE);
    assert_eq!(saved(&control), before.transform(&Affine::translate(60.0, 3.0)), "the real guide pulls a free drag");
    let mut app = snapping_saved_path(303.0);
    let before = saved(&app);
    let end = drag_to(&mut app, ON_SQUARE, [60.0, 25.0], Modifiers::NONE, Modifiers::SHIFT);
    let (kind, shown) = path_selection_preview(&app, &app.session.active().unwrap().doc).unwrap();
    assert_eq!(kind, MovedPath::Saved);
    assert_eq!(shown, before.transform(&Affine::translate(60.0, 0.0)));
    tool_event(&mut app, ToolEvent::Up { x: end[0], y: end[1] }, Modifiers::SHIFT);
    assert_eq!(saved(&app), shown, "release retains the constraint beside a snap target");
}

#[test]
fn releasing_shift_without_pointer_travel_refreshes_the_existing_snap_pull() {
    let mut app = snapping_saved_path(328.0);
    let before = saved(&app);
    let end = drag_to(&mut app, ON_SQUARE, [60.0, 25.0], Modifiers::NONE, Modifiers::SHIFT);
    let (_, locked) = path_selection_preview(&app, &app.session.active().unwrap().doc).unwrap();
    assert_eq!(locked, before.transform(&Affine::translate(60.0, 0.0)));
    tool_event(&mut app, ToolEvent::Move { x: end[0], y: end[1], pressure: 1.0 }, Modifiers::NONE);
    let (_, shown) = path_selection_preview(&app, &app.session.active().unwrap().doc).unwrap();
    assert_eq!(shown, before.transform(&Affine::translate(60.0, 28.0)), "the unchanged free-drag route resumes its real guide pull");
    tool_event(&mut app, ToolEvent::Up { x: end[0], y: end[1] }, Modifiers::NONE);
    assert_eq!(saved(&app), shown, "the preview and release use the same refreshed snap");
}

/// A real OS-style pointer batch, not WindowHost's deliberately one-pass-per-injected-step helper.
/// H0 holds input after the press; the press machine can then owe Release after DragStart. A stable view
/// (`testing::shown`) alone does not mean that input has reached the tool. Follow the framework's
/// `Fixture::frame_through` contract with bounded empty frames, recording the real tool's phases.
fn pointer_batch(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], pressed: Modifiers, released: Modifiers) {
    use crate::canvas::testing;
    use craft::behavior::GesturePhase;
    use craft::ui::testing::Frames;

    fn frame(app: &mut PhotocraftApp, frames: &mut Frames, events: Vec<egui::Event>, phases: &mut Vec<GesturePhase>) {
        let ctx = app.ctx().clone();
        app.canvas_tools.last_response = None;
        app.framework_before_input(&ctx);
        frames.frame_without_input(events, |ui| {
            crate::shortcut_dispatch::record_view_commands(app);
            crate::shortcuts::handle(app, &ui.ctx().clone());
            egui::CentralPanel::default().show(ui, |ui| testing::document_area(app, ui));
            if let Some(phase) = app.canvas_tools.last_response.as_ref().and_then(|response| response.gesture) {
                phases.push(phase);
            }
            crate::dialogs::run(app, ui);
            crate::shortcuts::escape_keys(app, &ui.ctx().clone());
        });
    }

    testing::modifiers(app, Modifiers::NONE);
    testing::shown(app);
    let (from, to) = (testing::to_screen(app, from), testing::to_screen(app, to));
    let mut frames = app.canvas_tools.frames.take().expect("the existing native canvas fixture");
    let mut phases = Vec::new();
    frame(
        app,
        &mut frames,
        vec![
            egui::Event::PointerMoved(from),
            egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: pressed },
            egui::Event::PointerMoved(to),
            egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: released },
        ],
        &mut phases,
    );
    // The original OS envelope stays a single frame. Only the runtime's deferred delivery is pumped.
    for _ in 0..8 {
        if phases.contains(&GesturePhase::Commit) {
            break;
        }
        frame(app, &mut frames, Vec::new(), &mut phases);
    }
    app.canvas_tools.frames = Some(frames);
    let begin = phases.iter().position(|phase| *phase == GesturePhase::Begin);
    let update = phases.iter().position(|phase| *phase == GesturePhase::Update);
    assert!(matches!((begin, update), (Some(begin), Some(update)) if begin < update), "the actual canvas tool began then dragged: {phases:?}");
    assert_eq!(phases.last(), Some(&GesturePhase::Commit), "the deferred release reached the actual canvas tool: {phases:?}");
    assert!(!crate::canvas::tools::in_gesture(app), "no raw gesture remains pending");
    testing::shown(app);
}

#[test]
fn coalesced_native_events_keep_both_measured_shift_constraints() {
    for (by, locked) in [([60.0, 25.0], [60.0, 0.0]), ([60.0, 50.0], [50.0, 50.0])] {
        let mut app = setup();
        let before = work(&app);
        pointer_batch(&mut app, ON_SQUARE, [ON_SQUARE[0] + by[0], ON_SQUARE[1] + by[1]], Modifiers::NONE, Modifiers::SHIFT);
        assert_eq!(work(&app), before.transform(&Affine::translate(locked[0], locked[1])));
    }
}

#[test]
fn coalesced_native_events_keep_press_time_shift_selection() {
    let mut app = setup();
    let before = work(&app);
    pointer_batch(&mut app, ON_TRIANGLE, [ON_TRIANGLE[0] + 60.0, ON_TRIANGLE[1] + 25.0], Modifiers::SHIFT, Modifiers::NONE);
    let after = work(&app);
    assert_eq!(after.subpaths[1], before.subpaths[1], "the press removes the triangle before the move");
    assert_eq!(after.subpaths[0], before.transform(&Affine::translate(60.0, 25.0)).subpaths[0]);
}

#[test]
fn coalesced_native_events_leave_new_and_unselected_component_drags_free() {
    for keep_square in [false, true] {
        let mut app = setup();
        click(&mut app, OFF_BOTH, Modifiers::NONE);
        if keep_square {
            click(&mut app, ON_SQUARE, Modifiers::NONE);
        }
        let before = work(&app);
        pointer_batch(&mut app, ON_TRIANGLE, [ON_TRIANGLE[0] + 60.0, ON_TRIANGLE[1] + 25.0], Modifiers::NONE, Modifiers::SHIFT);
        let after = work(&app);
        assert_eq!(after.subpaths[0], before.subpaths[0]);
        assert_eq!(after.subpaths[1], before.transform(&Affine::translate(60.0, 25.0)).subpaths[1]);
    }
}

#[test]
fn a_release_queued_before_drain_uses_that_drains_press_hit_test() {
    use super::{
        super::host::{VectorTools, drain},
        PathSelectionEvent,
    };
    let mut app = setup();
    let before = work(&app);
    let mut tools = VectorTools::default();
    // The pass already took its drag at release; no live drag remains for Press to update.
    tools.path_selection.events.push(PathSelectionEvent::Press { at: ON_SQUARE, shift: false });
    tools.path_selection.events.push(PathSelectionEvent::Release {
        start: ON_SQUARE,
        end: [ON_SQUARE[0] + 60.0, ON_SQUARE[1] + 25.0],
        snap: [0.0; 2],
        shift: false,
        owner: None,
        duplicate: false,
        shift_now: true,
        on_selected: false,
    });
    drain(&mut app, &mut tools, &craft::ui::canvas::ToolHostResponse::default());
    assert_eq!(work(&app), before.transform(&Affine::translate(60.0, 0.0)), "the ordered hit test, not the stale release snapshot, authorizes the lock");
}

/// The rectangle outlines painted by exactly one modifier-only framework pass, before any settling frame.
/// Inspect actual draw commands, not the drag model after ToolHost::each_pass has already changed it.
fn modifier_only_paint(app: &mut PhotocraftApp, mods: Modifiers) -> Vec<egui::Rect> {
    use crate::canvas::testing;
    fn outlines(shape: &egui::Shape, transform: egui::emath::TSTransform, out: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| outlines(shape, transform, out)),
            egui::Shape::PaintChunk(shapes) => {
                shapes.iter().for_each(|clipped| outlines(&clipped.shape, transform * clipped.transform_after_tessellation, out))
            }
            egui::Shape::Path(path) if path.closed && path.points.len() >= 4 && !path.stroke.is_empty() => {
                out.push(egui::Rect::from_points(&path.points.iter().map(|point| transform * *point).collect::<Vec<_>>()));
            }
            _ => {}
        }
    }
    let ctx = app.ctx().clone();
    let mut frames = app.canvas_tools.frames.take().unwrap();
    frames.record_paint();
    app.canvas_tools.last_response = None;
    app.framework_before_input(&ctx);
    let mut passes = 0;
    frames.frame_without_input(vec![egui::Event::ModifiersChanged(mods)], |ui| {
        passes += 1;
        crate::shortcut_dispatch::record_view_commands(app);
        crate::shortcuts::handle(app, &ui.ctx().clone());
        egui::CentralPanel::default().show(ui, |ui| testing::document_area(app, ui));
        crate::dialogs::run(app, ui);
        crate::shortcuts::escape_keys(app, &ui.ctx().clone());
    });
    let mut paint = frames.take_paint().unwrap();
    paint.textures_delta.clear();
    app.canvas_tools.frames = Some(frames);
    assert_eq!(passes, 1, "the observation is the first modifier-only pass, with no settling or layout rerun");
    let mut rects = Vec::new();
    for clipped in paint.shapes {
        outlines(&clipped.shape, clipped.transform_after_tessellation, &mut rects);
    }
    rects
}

fn assert_painted_square(app: &PhotocraftApp, rects: &[egui::Rect], offset: [f64; 2], stale: [f64; 2]) {
    let square = |by: [f64; 2]| {
        egui::Rect::from_two_pos(
            crate::canvas::testing::to_screen(app, [100.0 + by[0], 300.0 + by[1]]),
            crate::canvas::testing::to_screen(app, [300.0 + by[0], 500.0 + by[1]]),
        )
    };
    let near = |a: egui::Rect, b: egui::Rect| a.min.distance(b.min) < 1.0 && a.max.distance(b.max) < 1.0;
    assert!(
        rects.iter().any(|rect| near(*rect, square(offset))),
        "this pass painted the current square outline: expected {:?}, painted {rects:?}",
        square(offset)
    );
    assert!(!rects.iter().any(|rect| near(*rect, square(stale))), "this pass did not paint the previous constraint: {rects:?}");
    let rows = &app.canvas_tools.last_response.as_ref().unwrap().readout.as_ref().unwrap().rows;
    let units = Env::of_root(app.ctx()).units();
    assert_eq!(
        rows.iter().map(|(label, value)| (label.as_str(), value.clone())).collect::<Vec<_>>(),
        vec![("→", units.text(UnitKind::Pixels, offset[0], 1..=1)), ("↓", units.text(UnitKind::Pixels, offset[1], 1..=1))]
    );
}

#[test]
fn the_first_stationary_shift_pass_paints_the_constraint_matching_its_readout() {
    let mut app = setup();
    let before = work(&app);
    drag_to(&mut app, ON_SQUARE, [60.0, 25.0], Modifiers::NONE, Modifiers::NONE);
    let painted = modifier_only_paint(&mut app, Modifiers::SHIFT);
    assert_painted_square(&app, &painted, [60.0, 0.0], [60.0, 25.0]);
    assert_eq!(work(&app), before, "presentation does not write the document");
}

#[test]
fn the_first_stationary_shift_release_pass_paints_the_real_guide_pull_matching_its_readout() {
    let mut app = snapping_saved_path(328.0);
    let before = saved(&app);
    drag_to(&mut app, ON_SQUARE, [60.0, 25.0], Modifiers::NONE, Modifiers::SHIFT);
    let painted = modifier_only_paint(&mut app, Modifiers::NONE);
    assert_painted_square(&app, &painted, [60.0, 28.0], [60.0, 0.0]);
    assert_eq!(saved(&app), before, "presentation does not write the document");
}
