//! #30829: the slice New Layer Based Slice makes is the selected slice, and shows as selected with every tool.
use super::*;
use egui::epaint::ColorMode;
use egui::{Color32, Pos2, RawInput, Rect, Shape, vec2};

const COMMAND: &str = "layer.newLayerBasedSlice";

/// A 400 x 300 document with a filled layer that covers a part of it, and the Move tool.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    filled_layer(&mut app, [100, 80, 200, 120]);
    app.ui.tool = Tool::Move;
    app.ui.extras.rulers = false;
    app.ui.view.extras = true;
    app.ui.view.show.slices = true;
    app.sync_views();
    let view = &mut app.ui.views[0];
    view.zoom = 1.0;
    view.center = [200.0, 150.0];
    view.clear_pending();
    app
}

fn filled_layer(app: &mut PhotocraftApp, rect: [i32; 4]) -> u64 {
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    active_layer(app)
}

fn active_layer(app: &PhotocraftApp) -> u64 {
    app.session.active().unwrap().active_layer.unwrap().0
}

/// The origin of the selected slice.
fn selected(app: &PhotocraftApp) -> Option<SliceOrigin> {
    resolved(app, app.ui.slices.selected?).map(|slice| slice.origin)
}

fn enabled(app: &PhotocraftApp, command: SliceCommand) -> bool {
    let command = CommandRef::from(command);
    command_states(app).iter().any(|(listed, state)| *listed == command && state.is_enabled())
}

/// The colours of the closed frames the canvas draws, in order.
fn frames(app: &mut PhotocraftApp) -> Vec<Color32> {
    frames_of(app, 0)
}

fn frames_of(app: &mut PhotocraftApp, document: usize) -> Vec<Color32> {
    let ctx = app.ctx().clone();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let view = app.ui.views[document].clone();
    let mut output = ctx.run_ui(RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        crate::canvas::canvas_view(app, ui, CanvasHost::main(document), rect, view.clone(), true);
    });
    output.textures_delta.clear();
    let mut found = Vec::new();
    let mut shapes: Vec<_> = output.shapes.iter().map(|item| &item.shape).collect();
    while let Some(shape) = shapes.pop() {
        match shape {
            Shape::Vec(children) => shapes.extend(children),
            Shape::PaintChunk(children) => shapes.extend(children.iter().map(|item| &item.shape)),
            Shape::Path(path) if path.closed => {
                if let ColorMode::Solid(color) = path.stroke.color {
                    found.push(color);
                }
            }
            _ => {}
        }
    }
    found
}

#[test]
fn the_new_slice_is_selected_and_the_tool_stays() {
    let mut app = app();
    app.run("slice.new", json!({"rect": [0, 0, 60, 60]})).unwrap();
    app.ui.slices.selected = Some(1);
    app.run(COMMAND, json!({})).unwrap();
    assert_eq!(selected(&app), Some(SliceOrigin::Layer));
    assert!(app.ui.tool == Tool::Move, "the active tool does not change");
    app.ui.tool = Tool::SliceSelect;
    assert!(enabled(&app, SliceCommand::Promote), "Promote is enabled at once");
}

#[test]
fn it_shows_as_selected_with_the_move_tool() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    let shown = frames(&mut app);
    let number = app.ui.slices.selected.take();
    let unselected = frames(&mut app);
    assert!(shown.len() > unselected.len(), "the selected frame is drawn: {shown:?} {unselected:?}");
    app.ui.slices.selected = number;
    app.ui.view.show.slices = false;
    assert!(frames(&mut app).len() < unselected.len(), "View > Show > Slices hides it");
}

#[test]
fn another_active_layer_keeps_it_selected() {
    let mut app = app();
    let other = active_layer(&app);
    filled_layer(&mut app, [20, 20, 60, 40]);
    app.run(COMMAND, json!({})).unwrap();
    let number = app.ui.slices.selected;
    app.run("layer.select", json!({"layer": other})).unwrap();
    assert_eq!(active_layer(&app), other);
    assert_eq!((app.ui.slices.selected, selected(&app)), (number, Some(SliceOrigin::Layer)));
}

#[test]
fn a_refused_command_keeps_the_old_selection() {
    let mut app = app();
    app.run("slice.new", json!({"rect": [0, 0, 60, 60]})).unwrap();
    app.run("view.lockSlices", json!({"on": true})).unwrap();
    app.ui.slices.selected = Some(1);
    assert!(app.run(COMMAND, json!({})).is_err());
    assert_eq!(app.ui.slices.selected, Some(1));
}

/// Not measured in the reference application (#30563): the selection stays as it was.
#[test]
fn several_new_slices_leave_the_selection_alone() {
    let mut app = app();
    let first = active_layer(&app);
    filled_layer(&mut app, [20, 20, 60, 40]);
    app.run("layer.select", json!({"layer": first, "mode": "add"})).unwrap();
    app.run(COMMAND, json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.slices.list.len(), 2);
    assert_eq!(app.ui.slices.selected, None);
}

/// The selection is a slice number, which another document can have too.
#[test]
fn another_document_shows_no_selected_frame() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    let selected = app.ui.slices.selected;
    app.run("image.duplicate", json!({})).unwrap();
    app.sync_views();
    let view = app.ui.views[0].clone();
    app.ui.views[1] = view;
    app.ui.view.extras = true;
    app.ui.view.show.slices = true;
    assert_eq!((app.session.active_index(), app.ui.slices.selected), (Some(1), selected));
    let shown = frames_of(&mut app, 1);
    app.ui.slices.selected = None;
    assert_eq!(shown.len(), frames_of(&mut app, 1).len());
}

/// Whether the Move tool shows a slice as selected.
fn shows_selected(app: &mut PhotocraftApp) -> bool {
    app.ui.tool = Tool::Move;
    let shown = frames(app).len();
    let number = app.ui.slices.selected.take();
    let unselected = frames(app).len();
    app.ui.slices.selected = number;
    shown > unselected
}

#[test]
fn a_slice_made_earlier_shows_as_selected_once_slice_select_picks_it() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    let first = app.ui.slices.selected.unwrap();
    filled_layer(&mut app, [20, 220, 60, 40]);
    app.run(COMMAND, json!({})).unwrap();
    app.ui.tool = Tool::SliceSelect;
    let center = slices::resolve(&app.session.active().unwrap().doc).into_iter().find(|slice| slice.number == first).unwrap().rect;
    let (x, y) = (f64::from(center.x0 + 5), f64::from(center.y0 + 5));
    crate::canvas::tool_event(&mut app, crate::canvas::ToolEvent::Down { x, y, pressure: 1.0 }, egui::Modifiers::NONE);
    crate::canvas::tool_event(&mut app, crate::canvas::ToolEvent::Up { x, y }, egui::Modifiers::NONE);
    assert_eq!((app.ui.slices.selected, selected(&app)), (Some(first), Some(SliceOrigin::Layer)));
    assert!(shows_selected(&mut app));
}

#[test]
fn a_promoted_slice_does_not_show_as_selected_with_other_tools() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    assert!(shows_selected(&mut app));
    app.ui.tool = Tool::SliceSelect;
    run_command(&mut app, SliceCommand::Promote);
    assert_eq!(selected(&app), Some(SliceOrigin::User));
    assert!(!shows_selected(&mut app));
}

/// A slice above or left of the selected one takes over its number. The selection stays with its slice.
#[test]
fn the_selection_follows_its_slice_when_the_numbers_change() {
    let mut app = app();
    app.ui.tool = Tool::SliceSelect;
    draw(&mut app, DocRect::new(200.0, 200.0, 260.0, 260.0));
    let (number, id) = (app.ui.slices.selected.unwrap(), resolved(&app, app.ui.slices.selected.unwrap()).unwrap().id);
    // Two layers' slices at once: the selection is the user slice's still, which has another number now.
    let first = active_layer(&app);
    filled_layer(&mut app, [20, 20, 60, 40]);
    app.run("layer.select", json!({"layer": first, "mode": "add"})).unwrap();
    app.run(COMMAND, json!({})).unwrap();
    assert!(resolved(&app, number).unwrap().id != id, "the old number is another slice");
    run_command(&mut app, SliceCommand::Delete);
    let left = &app.session.active().unwrap().doc.slices.list;
    assert_eq!(left.len(), 2, "one slice went");
    assert!(left.iter().all(|slice| Some(slice.id) != id), "the selected one");
}

#[test]
fn another_document_has_no_selected_slice() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    app.run("image.duplicate", json!({})).unwrap();
    app.ui.tool = Tool::SliceSelect;
    assert!(!enabled(&app, SliceCommand::Delete), "the menu says so at once");
    run_command(&mut app, SliceCommand::Delete);
    assert_eq!(app.session.active().unwrap().doc.slices.list.len(), 1, "the slice of the other document stays");
    assert_eq!(app.ui.slices.selected, None);
}

/// An auto slice has no id, but it is selected in one document only.
#[test]
fn a_selected_auto_slice_is_not_selected_in_another_document() {
    let mut app = app();
    select(&mut app, Some(1));
    assert_eq!(selected_now(&app), Some(1));
    app.run("image.duplicate", json!({})).unwrap();
    assert_eq!(selected_now(&app), None);
    follow_selected(&mut app);
    assert_eq!(app.ui.slices.selected, None);
}

/// Slices From Guides numbers the new slices from 1 again, so the id of the selected slice names another slice afterwards.
#[test]
fn slices_from_guides_and_clear_slices_drop_the_selection() {
    for command in ["slice.fromGuides", "view.clearSlices"] {
        let mut app = app();
        app.run(COMMAND, json!({})).unwrap();
        assert_eq!(selected(&app), Some(SliceOrigin::Layer));
        app.session
            .edit("guides", |doc, _| {
                doc.guides.vertical = vec![40.0];
                Ok(())
            })
            .unwrap();
        app.run(command, json!({})).unwrap();
        assert_eq!(app.ui.slices.selected, None, "{command}");
        follow_selected(&mut app);
        assert_eq!(app.ui.slices.selected, None, "{command}: nothing takes the place of the old slice");
    }
}

/// Puts a vertical guide in the document, so that Slices From Guides has something to cut.
fn set_a_guide(app: &mut PhotocraftApp) {
    app.session
        .edit("guides", |doc, _| {
            doc.guides.vertical = vec![40.0];
            Ok(())
        })
        .unwrap();
}

/// A played action that makes the slices from guides gives the ids again, also when the step runs outside `run`.
#[test]
fn slices_from_guides_in_a_played_action_drop_the_selection() {
    use craft::automation::actions::ActionStep;
    use photocraft_engine::actions_cmds::{Action as RecordedAction, ActionsExt};
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    assert_eq!(selected(&app), Some(SliceOrigin::Layer));
    set_a_guide(&mut app);
    let step = ActionStep::new("slice.fromGuides", json!({}));
    app.session.actions_mut().list.push(RecordedAction::new("Guides", vec![step])).unwrap();
    let played = app.run("actions.play", json!({"action": "Guides"})).unwrap();
    assert_eq!(played["ran"], 1, "{played}");
    assert_eq!(app.ui.slices.selected, None);
    follow_selected(&mut app);
    assert_eq!(app.ui.slices.selected, None, "no guide slice takes the place of the layer-based one");
}

/// Undo brings the old slices back with their old ids: a guide slice that was picked is not the layer-based slice of that id.
#[test]
fn undo_and_redo_of_slices_from_guides_drop_the_selection() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    set_a_guide(&mut app);
    app.run("slice.fromGuides", json!({})).unwrap();
    let guide = app.session.active().unwrap().doc.slices.list.iter().find(|slice| slice.id == 1).map(|slice| slice.origin);
    assert_eq!(guide, Some(SliceOrigin::User));
    let number = number_of(&app, 1).unwrap();
    assert!(select_for_menu(&mut app, u32::try_from(number).unwrap()));
    assert_eq!(selected(&app), Some(SliceOrigin::User));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.ui.slices.selected, None, "undo");
    follow_selected(&mut app);
    assert_eq!(app.ui.slices.selected, None, "the layer-based slice with id 1 is not the one picked");
    let number = number_of(&app, 1).unwrap();
    assert!(select_for_menu(&mut app, u32::try_from(number).unwrap()));
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(app.ui.slices.selected, None, "redo");
}

/// Toggle Last State is a step back or forward too, and a script runs its steps on the session: neither keeps the selection
/// when the slices it leaves are other ones.
#[test]
fn toggle_last_state_and_a_script_drop_the_selection_when_the_slices_change() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    set_a_guide(&mut app);
    app.run("slice.fromGuides", json!({})).unwrap();
    let number = number_of(&app, 1).unwrap();
    assert!(select_for_menu(&mut app, u32::try_from(number).unwrap()));
    assert_eq!(selected(&app), Some(SliceOrigin::User));
    app.run("edit.toggleLastState", json!({})).unwrap();
    assert_eq!(app.ui.slices.selected, None, "Toggle Last State");
    follow_selected(&mut app);
    assert_eq!(app.ui.slices.selected, None, "the layer-based slice with id 1 is not the one picked");

    let mut app = self::app();
    app.run(COMMAND, json!({})).unwrap();
    assert_eq!(selected(&app), Some(SliceOrigin::Layer));
    set_a_guide(&mut app);
    app.run("file.scripts.browse", json!({"steps": [["slice.fromGuides", {}]]})).unwrap();
    assert_eq!(app.ui.slices.selected, None, "a script step");
    follow_selected(&mut app);
    assert_eq!(app.ui.slices.selected, None, "no guide slice takes the place of the layer-based one");
}

/// An Opened Files Batch plays its steps on the open documents in place, the active one included.
#[test]
fn an_opened_files_batch_that_makes_slices_from_guides_drops_the_selection() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    assert_eq!(selected(&app), Some(SliceOrigin::Layer));
    set_a_guide(&mut app);
    app.run("file.automate.batch", json!({"source": "open", "steps": [["slice.fromGuides", {}]]})).unwrap();
    assert_eq!(app.ui.slices.selected, None);
    follow_selected(&mut app);
    assert_eq!(app.ui.slices.selected, None, "no guide slice takes the place of the layer-based one");
}

/// Undoing or redoing the move of a selected user slice puts its rectangle back: no slice was replaced, so it stays selected.
#[test]
fn undo_of_a_slice_move_keeps_the_selection() {
    let mut app = app();
    app.ui.tool = Tool::SliceSelect;
    draw(&mut app, DocRect::new(200.0, 200.0, 260.0, 260.0));
    let number = app.ui.slices.selected.unwrap();
    let id = resolved(&app, number).unwrap().id.unwrap();
    let rect_of = |app: &PhotocraftApp| app.session.active().unwrap().doc.slices.get(id).unwrap().rect;
    let drawn = rect_of(&app);
    commit_slice(&mut app, number, Some(DocRect::new(200.0, 200.0, 260.0, 260.0)), DocRect::new(210.0, 200.0, 270.0, 260.0));
    let moved = rect_of(&app);
    assert_ne!(moved, drawn, "the slice moved");
    let number = app.ui.slices.selected.unwrap();
    assert_eq!(resolved(&app, number).unwrap().id, Some(id));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(rect_of(&app), drawn, "the move was undone");
    assert!(app.ui.slices.selected.is_some(), "undo");
    assert!(enabled(&app, SliceCommand::Delete), "its commands stay on");
    follow_selected(&mut app);
    assert_eq!(resolved(&app, app.ui.slices.selected.unwrap()).unwrap().id, Some(id), "still the same slice");
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(rect_of(&app), moved, "the move was redone");
    assert!(app.ui.slices.selected.is_some(), "redo");
}

/// An undo that leaves the slices as they were keeps the selection.
#[test]
fn an_undo_that_leaves_the_slices_keeps_the_selection() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    let number = app.ui.slices.selected;
    assert!(number.is_some());
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.ui.slices.selected, number);
}

/// A selected slice that another command removed is dropped before the next command, so a new slice with the same id is not it.
#[test]
fn a_slice_made_after_the_selected_one_went_is_not_selected() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    let id = resolved(&app, app.ui.slices.selected.unwrap()).unwrap().id.unwrap();
    app.run("slice.delete", json!({"slice": id})).unwrap();
    app.run("slice.new", json!({"rect": [0, 0, 60, 60]})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.slices.list.iter().map(|slice| slice.id).collect::<Vec<_>>(), vec![id]);
    follow_selected(&mut app);
    assert_eq!(app.ui.slices.selected, None);
}
