//! #13285: ⇧ pressed during a Path Selection drag locks the move as the reference application does:
//! (+60,+25) moves the selected components by (60,0) and (+60,+50) by (50,50). The live outline
//! shows the same offset the release applies. ⇧ held at the press on a selected component keeps
//! adding or removing components, and its drag moves nothing and adds no History state (#13707).
//! A ⇧ drag of a component not selected before the press is not measured and moves freely.

use egui::Modifiers;
use photocraft_doc::vector::Path;
use photocraft_geom::Affine;
use serde_json::json;

use super::{MovedPath, path_selection_preview};
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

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
fn shift_during_a_drag_locks_the_other_directions_alike() {
    let (before, after) = shift_drag([-25.0, -60.0]);
    assert_eq!(after, before.transform(&Affine::translate(0.0, -60.0)));
    let (before, after) = shift_drag([-60.0, 50.0]);
    assert_eq!(after, before.transform(&Affine::translate(-50.0, 50.0)));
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

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// #13707: ⇧ held before the press on a selected component, then a drag, moves nothing and adds no
/// History state.
#[test]
fn shift_at_the_press_on_a_selected_component_moves_nothing() {
    let mut app = setup();
    let (before, history) = (work(&app), history_len(&app));
    let to = drag_to(&mut app, ON_SQUARE, [60.0, 25.0], Modifiers::SHIFT, Modifiers::SHIFT);
    assert!(preview(&app).is_none_or(|shown| shown == before), "the live outline shows nothing moved");
    tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::SHIFT);
    assert_eq!(work(&app), before, "neither component moved");
    assert_eq!(history_len(&app), history, "no History state");
}

#[test]
fn shift_at_the_press_still_removes_the_component() {
    let mut app = setup();
    let before = work(&app);
    // ⇧-press on the selected triangle takes it out of the selection; the drag moves nothing.
    let to = drag_to(&mut app, ON_TRIANGLE, [60.0, 25.0], Modifiers::SHIFT, Modifiers::SHIFT);
    tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::SHIFT);
    assert_eq!(work(&app), before, "nothing moved");
    let (.., heads) = crate::path_components::selected(&app).expect("the square stays selected");
    assert_eq!(heads, vec![before.components()[0].start], "only the square is still selected");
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

/// A whole-path move keeps the component selection, as a partial one does, so the next ⇧ drag of
/// the same components locks alike: the gesture does not depend on a click before it.
#[test]
fn shift_locks_a_second_drag_after_a_whole_path_move() {
    let mut app = setup();
    let to = drag_to(&mut app, ON_SQUARE, [10.0, 0.0], Modifiers::NONE, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::NONE);
    let before = work(&app);
    let on_square = [ON_SQUARE[0] + 10.0, ON_SQUARE[1]];
    let to = drag_to(&mut app, on_square, [60.0, 25.0], Modifiers::NONE, Modifiers::SHIFT);
    let shown = preview(&app).expect("the drag previews the move");
    tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::SHIFT);
    let after = work(&app);
    assert_eq!(after, shown, "the release lands where the live outline showed");
    assert_eq!(after, before.transform(&Affine::translate(60.0, 0.0)));
}

/// Not measured: the switch from the axis to 45° lies where the shorter leg is half the longer
/// one (the exact tie goes through the screen mapping's rounding, so either side of it is tested).
#[test]
fn the_axis_holds_until_the_shorter_leg_passes_half_the_longer() {
    let (before, after) = shift_drag([60.0, 29.0]);
    assert_eq!(after, before.transform(&Affine::translate(60.0, 0.0)));
    let (before, after) = shift_drag([60.0, 31.0]);
    assert_eq!(after, before.transform(&Affine::translate(31.0, 31.0)));
}

#[test]
fn a_modifier_only_shift_pass_keeps_the_path_readout_in_step_with_its_outline() {
    use crate::canvas::testing;
    use craft::ui::runtime::env::{Env, UnitKind};

    let mut app = setup();
    let before = work(&app);
    let [x, y] = ON_SQUARE;
    let end = [x + 60.0, y + 25.0];
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: x + 30.0, y: y + 12.5, pressure: 1.0 }, Modifiers::NONE);
    let response = testing::tool_event_response(&mut app, ToolEvent::Move { x: end[0], y: end[1], pressure: 1.0 }, Modifiers::NONE);
    let unit = Env::of_root(app.ctx()).units();
    let free = unit.text(UnitKind::Pixels, 25.0, 1..=1);
    let locked = unit.text(UnitKind::Pixels, 0.0, 1..=1);
    let vertical = |app: &PhotocraftApp| {
        app.canvas_tools.last_response.as_ref().and_then(|r| r.readout.as_ref()).and_then(|r| r.rows.get(1)).map(|(_, value)| value.clone())
    };
    let initial = response.readout.as_ref().and_then(|r| r.rows.get(1)).map(|(_, value)| value.clone());
    assert_eq!(initial, Some(free.clone()), "the existing free gesture reports both axes");
    assert_eq!(preview(&app).unwrap(), before.transform(&Affine::translate(60.0, 25.0)));

    let modifier_only = |app: &mut PhotocraftApp, mods| {
        let ctx = app.ctx().clone();
        let mut frames = app.canvas_tools.frames.take().unwrap();
        app.canvas_tools.last_response = None;
        app.framework_before_input(&ctx);
        frames.frame_without_input(vec![egui::Event::ModifiersChanged(mods)], |ui| {
            crate::shortcut_dispatch::record_view_commands(app);
            crate::shortcuts::handle(app, &ui.ctx().clone());
            egui::CentralPanel::default().show(ui, |ui| testing::document_area(app, ui));
            crate::dialogs::run(app, ui);
            crate::shortcuts::escape_keys(app, &ui.ctx().clone());
        });
        app.canvas_tools.frames = Some(frames);
    };
    modifier_only(&mut app, Modifiers::SHIFT);
    assert_eq!(preview(&app).unwrap(), before.transform(&Affine::translate(60.0, 0.0)), "the live outline locks on a modifier-only pass");
    assert_eq!(work(&app), before, "a modifier-only pass does not write the document");
    assert_eq!(vertical(&app), Some(locked), "the retained readout reports the same axis-locked offset before another pointer event");
    modifier_only(&mut app, Modifiers::NONE);
    assert_eq!(preview(&app).unwrap(), before.transform(&Affine::translate(60.0, 25.0)));
    assert_eq!(vertical(&app), Some(free), "releasing Shift without moving restores the free readout");
    assert_eq!(work(&app), before);
    tool_event(&mut app, ToolEvent::Up { x: end[0], y: end[1] }, Modifiers::NONE);
    assert_eq!(work(&app), before.transform(&Affine::translate(60.0, 25.0)));
}
