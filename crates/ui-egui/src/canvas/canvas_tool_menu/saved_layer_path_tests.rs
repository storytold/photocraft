//! #23869: with a saved path called "layer" selected in the Paths panel, the Pen canvas menu's path rows act on that
//! path and not on the active layer's own path (the name "layer" stands for both).

use craft::draw::ui::paths::PathsEvent;

use super::tests::{any_dialog, choose_open, confirm_hosted};
use super::*;
use crate::direct_select::PathRef;

/// A shape layer whose own path is at the left, and a saved path called "layer" at the right.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.run("shape.create", json!({"kind": "path", "path": {"subpaths": [{"closed": true, "knots": [[5, 5], [30, 5], [30, 30]]}]}, "fill": "#ff0000"}))
        .unwrap();
    app.run("path.set", json!({"name": "layer", "saved": true, "path": {"subpaths": [{"closed": true, "knots": [[60, 60], [90, 60], [90, 90]]}]}})).unwrap();
    app.ui.tool = Tool::Pen;
    app
}

fn selected_bounds(app: &PhotocraftApp) -> [i32; 4] {
    let r = app.session.active().unwrap().doc.selection.as_ref().expect("a selection was made").content_bounds();
    [r.x0, r.y0, r.x1, r.y1]
}

fn make_selection_from_menu(app: &mut PhotocraftApp) {
    choose_open(app, "path.toSelection");
    let ctx = app.ctx().clone();
    confirm_hosted(app, &ctx);
    assert!(!any_dialog(app));
}

#[test]
fn make_selection_uses_the_selected_saved_path_called_layer() {
    let mut app = app();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    make_selection_from_menu(&mut app);
    let [x0, y0, ..] = selected_bounds(&app);
    assert!(x0 >= 55 && y0 >= 55, "the saved path's area was selected, not the shape layer's");
}

#[test]
fn make_selection_uses_the_layers_own_path_once_its_row_is_selected_again() {
    let mut app = app();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Layer(layer))));
    make_selection_from_menu(&mut app);
    let [_, _, x1, y1] = selected_bounds(&app);
    assert!(x1 <= 35 && y1 <= 35, "the shape layer's own path was selected");
}

#[test]
fn a_work_path_renamed_to_layer_is_the_saved_path_the_menu_acts_on() {
    let mut app = app();
    app.run("path.delete", json!({"name": "layer", "saved": true})).unwrap();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[60, 60], [90, 60], [90, 90]]}]}})).unwrap();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Work)));
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::rename(PathRef::Work, "layer"));
    make_selection_from_menu(&mut app);
    let [x0, y0, ..] = selected_bounds(&app);
    assert!(x0 >= 55 && y0 >= 55, "the renamed saved path was selected, not the shape layer's");
}

#[test]
fn the_saved_path_called_layer_is_the_one_path_selection_edits() {
    let mut app = app();
    assert!(crate::vector_ui::selected_saved_path_index(&app).is_none(), "nothing selected yet");
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    assert_eq!(crate::vector_ui::selected_saved_path_index(&app).map(|(i, _)| i), Some(0));
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Layer(layer))));
    assert!(crate::vector_ui::selected_saved_path_index(&app).is_none(), "the layer row is not the saved path");
}

#[test]
fn a_cleared_selection_does_not_keep_the_saved_path_identity() {
    let mut app = app();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    app.ui.selected_path = None;
    assert!(!crate::vector_ui::active_path_is_saved(&app), "the layer row is the fallback target now");
}

/// Both rows carry the name "layer": the target the anchors were selected on, and the first Escape's stage, belong to
/// the row, not to the name.
#[test]
fn the_layer_row_and_the_saved_row_are_different_anchor_targets() {
    let mut app = app();
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Layer(layer))));
    let on_layer = crate::direct_select::Owner::current(&app).expect("an owner");
    app.ui.direct_selection.escape_hidden = Some(0);
    app.ui.direct_selection.escape_tool = Some(app.ui.tool);
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    assert!(crate::direct_select::Owner::current(&app).is_some_and(|now| now != on_layer), "the saved row is another target");
    assert_eq!(app.ui.direct_selection.escape_hidden, None, "another row starts the Escape presses again");
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    app.ui.direct_selection.escape_hidden = Some(0);
    app.ui.direct_selection.escape_tool = Some(app.ui.tool);
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    assert_eq!(app.ui.direct_selection.escape_hidden, Some(0), "the same row keeps the stage");
}

/// A saved path named otherwise is no different from the layer's own path by name, so renaming it and selecting its row
/// again is the same target: the Escape stage stays.
#[test]
fn renaming_a_path_and_selecting_its_row_again_keeps_the_target() {
    let mut app = app();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::rename(PathRef::Saved(0), "Cutout"));
    app.ui.direct_selection.escape_hidden = Some(0);
    app.ui.direct_selection.escape_tool = Some(app.ui.tool);
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    assert_eq!(app.ui.direct_selection.escape_hidden, Some(0), "the same row keeps the stage");
    assert!(!app.ui.selected_path_saved, "only a saved path called layer carries the flag");
}

#[test]
fn create_vector_mask_uses_the_selected_saved_path_called_layer() {
    for tool in [Tool::Pen, Tool::PathSelection] {
        let mut app = app();
        let pixel = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
        assert!(super::tests::open_here(&mut app, tool, [10.0, 10.0]));
        super::tests::pick(&mut app, "layer.vectorMask.fromPath");
        let st = app.session.active().unwrap();
        let mask = st.doc.layer(photocraft_doc::LayerId(pixel)).unwrap().vector_mask.as_ref().expect("vector mask should be created from saved path");
        assert!(mask.path.subpaths[0].knots[0].anchor.x >= 55.0, "{tool:?}: used saved path, not layer");

        // Replacing an existing vector mask on the pixel layer also uses the saved path, not the old mask.
        let own = json!({"subpaths": [{"closed": true, "knots": [[5, 5], [30, 5], [30, 30]]}]});
        app.run("layer.vectorMask.edit", json!({"layer": pixel, "path": own})).unwrap();
        crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
        assert!(super::tests::open_here(&mut app, tool, [10.0, 10.0]));
        super::tests::pick(&mut app, "layer.vectorMask.fromPath");
        let st = app.session.active().unwrap();
        let mask = st.doc.layer(photocraft_doc::LayerId(pixel)).unwrap().vector_mask.as_ref().expect("vector mask remains");
        assert!(mask.path.subpaths[0].knots[0].anchor.x >= 55.0, "{tool:?}: replaced from saved path, not self");
    }
}

#[test]
fn make_symmetry_path_targets_the_selected_saved_path_called_layer() {
    for tool in [Tool::Pen, Tool::PathSelection] {
        let mut app = app();
        crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
        assert!(super::tests::open_here(&mut app, tool, [10.0, 10.0]));
        let menu = app.ui.canvas_tool_menu.as_ref().unwrap();
        assert!(menu.path_saved && menu.path_name.as_deref() == Some("layer"), "{tool:?}: the menu targets the saved path");
        // The row is greyed, so `choose` never dispatches it; the engine still refuses what the menu would send for the
        // saved path (`saved: true`) rather than mirroring across the shape layer's own path.
        let refused = app.run("paint.symmetryFromPath", json!({"name": "layer", "saved": true})).unwrap_err();
        assert!(refused.contains("saved path called \"layer\""), "{tool:?}: {refused}");
        assert!(app.session.active().unwrap().symmetry.is_none(), "{tool:?}: must not mirror across the shape layer's own path");
    }
}

#[test]
fn make_symmetry_path_is_greyed_for_the_selected_saved_path_called_layer() {
    for tool in [Tool::Pen, Tool::PathSelection] {
        let mut app = app();
        // The engine refuses a saved path called "layer" as the painting symmetry, so the row is greyed rather than
        // offered to fail.
        crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
        assert!(super::tests::open_here(&mut app, tool, [10.0, 10.0]));
        let menu = app.ui.canvas_tool_menu.as_ref().unwrap();
        assert!(!entry_enabled(&app, menu, "paint.symmetryFromPath"), "{tool:?}: the saved path called layer cannot be the symmetry");
        assert!(entry_enabled(&app, menu, "path.toSelection"), "{tool:?}: the other path rows stay enabled");
        assert!(app.session.active().unwrap().symmetry.is_none(), "{tool:?}: no symmetry was made");
    }
}
