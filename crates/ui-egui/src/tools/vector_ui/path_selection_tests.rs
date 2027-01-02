//! #306: ⌘↩ (Ctrl+Enter off the Mac) loads a path as a selection, as in Photoshop: the path
//! being drawn with the Pen, the path selected in the Paths panel, or the work path. The key is
//! rebindable in Edit › Keyboard Shortcuts, and with no path it says why instead of doing nothing.

use egui::{Key, Modifiers};
use serde_json::json;

use craft::behavior::geometry::SelectionOperation;
use craft::draw::ui::paths::PathsEvent;

use super::overlay::overlay_paths;
use super::paths_panel::apply;
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::direct_select::PathRef;
use crate::state::Tool;
use crate::vector_ui::PenPath;

/// The canvas alone, on a 200 × 100 document with `tool`: the keys and the paths need nothing else of the window.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    app
}

/// A three-anchor open draft owned by the current document.
fn triangle(app: &PhotocraftApp) -> PenPath {
    PenPath::corners(&[[20.0, 20.0], [120.0, 20.0], [120.0, 80.0]], crate::vector_ui::capture_pen_owner(app))
}

fn rect_path(x: f64, y: f64, w: f64, h: f64) -> serde_json::Value {
    let k = |x: f64, y: f64| json!({"anchor": [x, y]});
    json!({"subpaths": [{"closed": true, "knots": [k(x, y), k(x + w, y), k(x + w, y + h), k(x, y + h)]}]})
}

/// The selection's bounds (x, y, width, height), if any.
fn selection(app: &PhotocraftApp) -> Option<[i64; 4]> {
    let r = app.session.active()?.doc.selection.as_ref()?.content_bounds();
    Some([r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0].map(i64::from))
}

#[test]
fn cmd_enter_while_drawing_finishes_the_path_and_loads_it() {
    let mut app = app(Tool::Pen);
    // Plain ↩ only finishes a path.
    app.ui.pen = Some(triangle(&app));
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    assert!(app.session.active().unwrap().doc.work_path.is_some());
    assert_eq!(selection(&app), None);

    app.run("path.delete", json!({"name": "work"})).unwrap();
    app.ui.hidden_work_path = None;
    app.ui.pen = Some(triangle(&app));
    testing::key(&mut app, Key::Enter, Modifiers::COMMAND);
    assert!(app.ui.pen.is_none(), "the pen path was finished");
    assert!(app.session.active().unwrap().doc.work_path.is_some(), "into the work path");
    assert!(selection(&app).is_some(), "and loaded as a selection: {}", app.ui.status);
    // Then deselected and no longer drawn, as in the reference application; the work path stays (#6079).
    assert_eq!(app.ui.selected_path, None);
    assert!(!crate::vector_ui::work_path_shown(&app));
}

#[test]
fn selecting_a_saved_path_keeps_the_hidden_work_path_hidden() {
    // #6079 review: only selecting the Work Path in the Paths panel shows it again.
    let mut app = app(Tool::Pen);
    app.run("path.set", json!({"name": "Saved", "path": rect_path(100.0, 40.0, 60.0, 50.0)})).unwrap();
    app.ui.pen = Some(triangle(&app));
    testing::key(&mut app, Key::Enter, Modifiers::COMMAND);
    assert!(!crate::vector_ui::work_path_shown(&app), "⌘↩ hid the work path");
    apply(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    assert_eq!(app.ui.selected_path.as_deref(), Some("Saved"));
    assert!(!crate::vector_ui::work_path_shown(&app), "a saved path doesn't show the Work Path");
    // So Delete with the Pen doesn't delete the invisible work path either.
    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    assert!(app.session.active().unwrap().doc.work_path.is_some(), "the hidden work path survives Delete");
    // Selecting the Work Path shows it; now Delete deletes it.
    apply(&mut app, PathsEvent::Select(Some(PathRef::Work)));
    assert_eq!(app.ui.selected_path.as_deref(), Some("work"));
    assert!(crate::vector_ui::work_path_shown(&app), "selecting the Work Path shows it");
    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    assert!(app.session.active().unwrap().doc.work_path.is_none(), "{}", app.ui.status);
}

#[test]
fn reselecting_the_hidden_work_path_ends_the_hide() {
    // #6079 review: once the Work Path is selected again in the Paths panel, deselecting it there
    // leaves an ordinary unselected Work Path (drawn and edited with a path tool, #6551), not the
    // hidden one from before.
    let mut app = app(Tool::Pen);
    app.ui.pen = Some(triangle(&app));
    testing::key(&mut app, Key::Enter, Modifiers::COMMAND);
    assert!(!crate::vector_ui::work_path_shown(&app), "⌘↩ hid the work path");
    apply(&mut app, PathsEvent::Select(Some(PathRef::Work)));
    assert_eq!(app.ui.selected_path.as_deref(), Some("work"));
    // A click on the panel's empty area deselects it.
    apply(&mut app, PathsEvent::Select(None));
    assert_eq!(app.ui.selected_path, None);
    assert!(crate::vector_ui::work_path_shown(&app), "the unchanged Work Path didn't go back into hiding");
    assert_eq!(crate::vector_ui::active_path_name(&app).as_deref(), Some("work"));
    // So Delete with the Pen deletes it, like any unselected Work Path.
    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    assert!(app.session.active().unwrap().doc.work_path.is_none(), "{}", app.ui.status);
}

#[test]
fn cmd_enter_loads_the_path_selected_in_the_paths_panel() {
    let mut app = app(Tool::Brush);
    app.run("path.set", json!({"name": "work", "path": rect_path(0.0, 0.0, 30.0, 30.0)})).unwrap();
    app.run("path.set", json!({"name": "Path 1", "path": rect_path(100.0, 40.0, 60.0, 50.0)})).unwrap();
    // Any tool, with a path selected in the Paths panel (as in Photoshop).
    app.ui.selected_path = Some("Path 1".into());
    testing::key(&mut app, Key::Enter, Modifiers::COMMAND);
    assert_eq!(selection(&app), Some([100, 40, 60, 50]), "{}", app.ui.status);
    // A selected path that went away falls back to the work path once that is selected again.
    app.run("path.delete", json!({"name": "Path 1"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.selected_path = Some("work".into());
    testing::key(&mut app, Key::Enter, Modifiers::COMMAND);
    assert_eq!(selection(&app), Some([0, 0, 30, 30]));
}

#[test]
fn cmd_enter_on_a_saved_path_leaves_no_target_path() {
    // #6079: after loading a saved path nothing is the target path; the shown Work Path must not
    // take over (a second ⌘↩ or the canvas menu's Delete Path would act on it).
    let mut app = app(Tool::Pen);
    app.run("path.set", json!({"name": "work", "path": rect_path(0.0, 0.0, 30.0, 30.0)})).unwrap();
    app.run("path.set", json!({"name": "Path 1", "path": rect_path(100.0, 40.0, 60.0, 50.0)})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    testing::key(&mut app, Key::Enter, Modifiers::COMMAND);
    assert_eq!(selection(&app), Some([100, 40, 60, 50]), "{}", app.ui.status);
    assert_eq!(app.ui.selected_path, None);
    assert_eq!(crate::vector_ui::active_path_name(&app), None, "the Work Path didn't become the target path");
    assert!(!crate::vector_ui::work_path_shown(&app), "the Work Path isn't drawn");
    // A second ⌘↩ has no path to load.
    app.run("select.deselect", json!({})).unwrap();
    testing::key(&mut app, Key::Enter, Modifiers::COMMAND);
    assert_eq!(selection(&app), None, "the unselected Work Path wasn't loaded");
    assert!(app.session.active().unwrap().doc.work_path.is_some(), "the Work Path stays");
}

#[test]
fn without_a_path_it_says_why_and_the_key_can_be_rebound() {
    let mut app = app(Tool::Pen);
    testing::key(&mut app, Key::Enter, Modifiers::COMMAND);
    assert!(app.session.active().unwrap().doc.selection.is_none());
    assert!(app.ui.status_error && app.ui.status.contains("No path"), "status: {}", app.ui.status);
    // It's a listed, rebindable shortcut.
    let cmd_enter = crate::shortcuts::parse("Cmd+Enter").unwrap();
    let bound = crate::shortcuts::effective_shortcut(&app, "path.toSelection", crate::shortcuts::default_shortcut("path.toSelection").as_deref());
    assert_eq!(bound.as_deref().and_then(crate::shortcuts::parse), Some(cmd_enter));
    app.run("edit.keyboardShortcuts", json!({"set": {"path.toSelection": "Cmd+Shift+Y"}})).unwrap();
    app.run("path.set", json!({"name": "work", "path": rect_path(10.0, 10.0, 20.0, 20.0)})).unwrap();
    testing::key(&mut app, Key::Enter, Modifiers::COMMAND);
    assert!(app.session.active().unwrap().doc.selection.is_none(), "⌘↩ was moved");
    let mut m = Modifiers::COMMAND;
    m.shift = true;
    testing::key(&mut app, Key::Y, m);
    assert_eq!(selection(&app), Some([10, 10, 20, 20]), "{}", app.ui.status);
}

/// A Cmd/Ctrl-click on a row's thumbnail, as the Paths panel reports it to the app.
// PLAN: assumed `paths_panel::apply(app: &mut PhotocraftApp, event: PathsEvent<PathRef>)` (tools-w36)
fn load(app: &mut PhotocraftApp, key: PathRef, operation: SelectionOperation) {
    apply(app, PathsEvent::load_selection(key, operation));
}

#[test]
fn thumbnail_selection_ctrl_click_paths_targets_thumbnail_and_clicked_path() {
    let mut app = app(Tool::Move);
    app.run("path.set", json!({"name":"work","path":rect_path(10.0,10.0,50.0,40.0)})).unwrap();
    app.run("path.set", json!({"name":"Saved","path":rect_path(100.0,40.0,60.0,50.0)})).unwrap();
    app.ui.selected_path = Some("Saved".into());
    load(&mut app, PathRef::Work, SelectionOperation::New);
    assert_eq!(selection(&app), Some([10, 10, 50, 40]), "{}", app.ui.status);
    assert_eq!(app.ui.selected_path.as_deref(), Some("Saved"), "loading a thumbnail does not change the selected path");
    app.run("edit.undo", json!({})).unwrap();
    assert!(selection(&app).is_none());
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(selection(&app), Some([10, 10, 50, 40]));
    app.run("select.deselect", json!({})).unwrap();
    load(&mut app, PathRef::Saved(0), SelectionOperation::New);
    assert_eq!(selection(&app), Some([100, 40, 60, 50]));
}

#[test]
fn thumbnail_selection_ctrl_click_paths_combines_with_shift_and_alt() {
    let mut app = app(Tool::Move);
    app.run("path.set", json!({"name":"work","path":rect_path(10.0,10.0,50.0,40.0)})).unwrap();
    app.run("select.rect", json!({"x":100,"y":40,"width":20,"height":20})).unwrap();
    load(&mut app, PathRef::Work, SelectionOperation::Add);
    let selected = app.session.active().unwrap().doc.selection.as_ref().unwrap();
    assert!(selected.sample_channel(20, 20, 0) > 0.99 && selected.sample_channel(110, 50, 0) > 0.99);
    app.run("select.all", json!({})).unwrap();
    load(&mut app, PathRef::Work, SelectionOperation::Subtract);
    let selected = app.session.active().unwrap().doc.selection.as_ref().unwrap();
    assert!(selected.sample_channel(20, 20, 0) < 0.01 && selected.sample_channel(110, 50, 0) > 0.99);
    app.run("select.rect", json!({"x":30,"y":0,"width":100,"height":100})).unwrap();
    load(&mut app, PathRef::Work, SelectionOperation::Intersect);
    assert_eq!(selection(&app), Some([30, 10, 30, 40]));
}

#[test]
fn thumbnail_selection_ctrl_click_layer_path_preserves_panel_target() {
    let mut app = app(Tool::Move);
    let shape = app.run("shape.create", json!({"kind":"rect","rect":[40,20,60,40],"fill":"#cc3333","name":"Badge"})).unwrap()["layer"].as_u64().unwrap();
    app.run("path.set", json!({"name":"work","path":rect_path(0.0,0.0,10.0,10.0)})).unwrap();
    app.ui.selected_path = Some("work".into());
    load(&mut app, PathRef::Layer(shape), SelectionOperation::New);
    assert_eq!(selection(&app), Some([40, 20, 60, 40]));
    assert_eq!(app.ui.selected_path.as_deref(), Some("work"));
    assert!(!app.ui.mask_target && !app.ui.vector_mask_target);
}

/// #3915: Clicking a shape with the Path Selection tool selects its layer.
#[test]
fn clicking_shape_with_path_selection_selects_its_layer() {
    let mut app = app(Tool::Pen);
    let rect_layer = app.run("shape.create", json!({"kind": "rect", "rect": [20, 20, 80, 60], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    // Add a new empty layer above so rect is not the active layer.
    let empty_layer = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(app.session.active().unwrap().active_layer.unwrap().0, empty_layer);

    // Clicking inside the rectangle with Path Selection selects the rect layer.
    app.ui.tool = Tool::PathSelection;
    crate::vector_ui::path_selection_finish(&mut app, [50.0, 50.0], [50.0, 50.0]);
    assert_eq!(app.session.active().unwrap().active_layer.unwrap().0, rect_layer);

    // Clicking outside with Select: All Layers (the default) deselects every layer (#13272; Active Layers keeps them,
    // `path_selection_select_mode_tests`).
    crate::vector_ui::path_selection_finish(&mut app, [150.0, 90.0], [150.0, 90.0]);
    assert!(app.session.active().unwrap().selected_layers().is_empty());
}

/// A work path selected in the Paths panel remains visible regardless of the active tool (one that is
/// not selected is hidden, #6551): the overlay holds it with Brush active.
#[test]
fn path_overlay_drawn_for_non_vector_tools() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.sync_views();
    app.run("path.set", json!({"name": "work", "path": rect_path(50.0, 10.0, 100.0, 80.0)})).unwrap();
    app.ui.selected_path = Some("work".into());
    app.ui.tool = Tool::Brush;
    let doc = app.session.active().unwrap().doc.id;
    assert!(overlay_paths(&app, doc).iter().any(|(which, ..)| *which == PathRef::Work), "the selected Work Path is drawn with any tool");
}

#[test]
fn loading_a_path_after_hiding_extras_restores_outline() {
    let mut app = app(Tool::Pen);
    app.run("path.set", json!({"name": "work", "path": rect_path(10.0, 10.0, 50.0, 40.0)})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "view.extras", json!({})).unwrap();
    assert!(!app.ui.view.extras);
    testing::key(&mut app, Key::Enter, Modifiers::COMMAND);
    assert_eq!(selection(&app), Some([10, 10, 50, 40]));
    assert!(crate::canvas::document_display::ants_shown(&app, crate::canvas::document_display::CanvasHost::main(0)).is_some());
    assert!(!app.ui.view.extras);
}

/// ⌘⇧↩ / ⌘⌥↩ (#8015) take the same path as ⌘↩: a path being drawn with the Pen is finished first
/// and combined, not the old work path.
#[test]
fn cmd_shift_enter_while_drawing_finishes_the_path_and_adds_it() {
    let mut app = app(Tool::Pen);
    app.run("path.set", json!({"name": "work", "path": rect_path(0.0, 0.0, 10.0, 10.0)})).unwrap();
    app.run("select.rect", json!({"x": 150, "y": 60, "width": 20, "height": 20})).unwrap();
    // The work path isn't selected in the Paths panel, so the Pen starts a new work path.
    app.ui.selected_path = None;
    app.ui.pen = Some(triangle(&app));
    testing::key(&mut app, Key::Enter, Modifiers { shift: true, ..Modifiers::COMMAND });
    assert!(app.ui.pen.is_none(), "the pen path was finished: {}", app.ui.status);
    // The new triangle (20..120 × 20..80) joins the selected square; the old work path is not used.
    assert_eq!(selection(&app), Some([20, 20, 150, 60]));
    assert_eq!(app.ui.selected_path, None, "loaded path deselected, as with ⌘↩");
}

#[test]
fn cmd_shift_and_alt_enter_use_the_path_selected_in_the_paths_panel() {
    let mut app = app(Tool::Brush);
    app.run("path.set", json!({"name": "work", "path": rect_path(0.0, 0.0, 30.0, 30.0)})).unwrap();
    app.run("path.set", json!({"name": "Path 1", "path": rect_path(100.0, 40.0, 60.0, 50.0)})).unwrap();
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 20, "height": 20})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    testing::key(&mut app, Key::Enter, Modifiers { shift: true, ..Modifiers::COMMAND });
    assert_eq!(selection(&app), Some([40, 40, 120, 50]), "{}", app.ui.status);
    // ⌘⌥↩ with the saved path selected again takes it back out, leaving the square.
    app.ui.selected_path = Some("Path 1".into());
    testing::key(&mut app, Key::Enter, Modifiers { alt: true, ..Modifiers::COMMAND });
    assert_eq!(selection(&app), Some([40, 40, 20, 20]), "{}", app.ui.status);
}

/// The selected area in pixels (partly selected pixels count in part).
fn selected_area(app: &PhotocraftApp) -> f32 {
    let d = &app.session.active().unwrap().doc;
    d.selection.as_ref().map_or(0.0, |s| s.read_region(d.bounds()).iter().sum())
}

/// #7726: as in Photoshop, ⇧⌘↩ adds the path to the selection, ⌥⌘↩ subtracts it and ⇧⌥⌘↩
/// intersects them. A 100×60 selection and a 100×20 path overlapping it by 40×20; the areas are
/// Photoshop 2025's for the same document.
#[test]
fn shift_and_option_with_cmd_enter_combine_the_path_with_the_selection() {
    let alt = Modifiers { alt: true, ..Modifiers::COMMAND };
    let shift = Modifiers { shift: true, ..Modifiers::COMMAND };
    let both = Modifiers { shift: true, ..alt };
    let mut app = app(Tool::Brush);
    app.run("path.set", json!({"name": "work", "path": rect_path(80.0, 40.0, 100.0, 20.0)})).unwrap();
    for (mods, area) in [(shift, 7200.0), (alt, 5200.0), (both, 800.0), (Modifiers::COMMAND, 2000.0)] {
        app.run("select.rect", json!({"x": 20, "y": 20, "width": 100, "height": 60, "antiAlias": false})).unwrap();
        testing::key(&mut app, Key::Enter, mods);
        assert!((selected_area(&app) - area).abs() < 0.5, "{mods:?}: {} px, wanted {area}: {}", selected_area(&app), app.ui.status);
        // Shown but not selected again for the next round: the load hid it.
        apply(&mut app, PathsEvent::Select(Some(PathRef::Work)));
        apply(&mut app, PathsEvent::Select(None));
    }
}
