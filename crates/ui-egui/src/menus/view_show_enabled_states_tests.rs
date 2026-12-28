//! View › Show items are greyed when they have nothing to show (#18528).

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::menus::state::{checked, is_enabled};

const SHOW: &str = "view.show.";

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

fn with_document() -> Box<PhotocraftApp> {
    let mut app = app();
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app
}

fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (req, _rx) = crate::control::ControlRequest::new(method, params);
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &req) else { panic!("{method} replies at once") };
    reply
}

/// The View › Show rows as automation lists them: id, enabled, checked.
fn show_rows(app: &mut PhotocraftApp) -> Vec<(String, bool, Option<bool>)> {
    let listed = control(app, "ui.menu.list", json!({}));
    let rows = listed["result"].as_array().or_else(|| listed.as_array()).cloned().expect("ui.menu.list lists rows");
    rows.iter()
        .filter(|row| row["path"] == json!(["View", "Show"]) && row["id"].as_str().is_some_and(|id| id.starts_with(SHOW)))
        .filter_map(|row| Some((row["id"].as_str()?.to_owned(), row["enabled"] == json!(true), row["checked"].as_bool())))
        .collect()
}

fn on(app: &PhotocraftApp, key: &str) -> bool {
    is_enabled(app, &format!("{SHOW}{key}"))
}

#[test]
fn without_a_document_only_show_extras_options_is_enabled() {
    let mut app = app();
    let rows = show_rows(&mut app);
    let catalog: Vec<&str> = crate::menu_catalog::CATALOG.iter().map(|row| row.3).filter(|id| id.starts_with(SHOW)).collect();
    assert_eq!(rows.iter().map(|row| row.0.as_str()).collect::<Vec<_>>(), catalog, "every View › Show row is listed");
    for (id, enabled, _) in &rows {
        assert_eq!(*enabled, id == "view.show.showExtrasOptions", "{id}");
    }
    let marked = |id: &str| rows.iter().find(|row| row.0 == id).and_then(|row| row.2);
    assert_eq!(marked("view.show.selectionEdges"), Some(true), "greyed items keep the defaults' marks");
}

#[test]
fn with_a_document_each_item_needs_something_to_show() {
    let mut app = with_document();
    for key in ["layerEdges", "grid", "smartGuides", "slices", "showExtrasOptions"] {
        assert!(on(&app, key), "{key} is always enabled with a document");
    }
    for key in ["selectionEdges", "targetPath", "guides", "canvasGuides", "artboardGuides", "count", "notes", "mesh", "editPins"] {
        assert!(!on(&app, key), "{key} has nothing to show");
    }

    app.run("select.all", json!({})).unwrap();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 40})).unwrap();
    app.run("count.add", json!({"x": 20, "y": 20})).unwrap();
    app.run("notes.add", json!({"x": 30, "y": 30})).unwrap();
    for key in ["selectionEdges", "guides", "canvasGuides", "count", "notes"] {
        assert!(on(&app, key), "{key} has something to show");
    }
    assert!(!on(&app, "artboardGuides"), "a canvas guide is no artboard guide");
}

/// #26787: only a guide inside a board is an artboard guide; one on the board's edge or beside it is not.
#[test]
fn artboard_guides_is_enabled_only_with_a_guide_on_an_artboard() {
    let mut app = with_document();
    app.run("layer.new.artboard", json!({"rect": [50, 50, 100, 50]})).unwrap();
    for (position, enabled) in [(20, false), (50, false), (80, true)] {
        app.run("view.newGuide", json!({"orientation": "vertical", "position": position})).unwrap();
        assert_eq!(on(&app, "artboardGuides"), enabled, "with a guide at {position}");
    }
    app.run("view.clearSelectedArtboardGuides", json!({})).unwrap();
    assert!(!on(&app, "artboardGuides") && on(&app, "canvasGuides"), "only canvas guides are left");
}

#[test]
fn target_path_needs_a_targeted_path_not_just_one() {
    let mut app = with_document();
    let path = json!({"subpaths": [{"closed": true, "knots": [
        {"anchor": [10, 10], "in": [10, 10], "out": [10, 10]},
        {"anchor": [80, 10], "in": [80, 10], "out": [80, 10]},
        {"anchor": [80, 80], "in": [80, 80], "out": [80, 80]}
    ]}]});
    app.run("path.set", json!({"name": "Outline", "path": path})).unwrap();
    app.ui.selected_path = None;
    assert!(!on(&app, "targetPath"), "a saved path nobody targets");
    app.ui.selected_path = Some("Outline".into());
    assert!(on(&app, "targetPath"));
}

#[test]
fn greyed_selection_edges_count_and_notes_drop_their_check_but_keep_the_flag() {
    let mut app = with_document();
    assert!(app.ui.view.show.selection_edges && app.ui.view.show.count && app.ui.view.show.notes);
    for key in ["selectionEdges", "count", "notes"] {
        assert_eq!(checked(&app, &format!("{SHOW}{key}")), Some(false), "{key}");
    }
    assert_eq!(checked(&app, "view.show.canvasGuides"), Some(true), "greyed guide items keep theirs");

    app.run("select.all", json!({})).unwrap();
    assert_eq!(checked(&app, "view.show.selectionEdges"), Some(true));
}

#[test]
fn all_is_greyed_once_everything_is_on() {
    let mut app = with_document();
    assert!(on(&app, "all"));
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "view.show.all", json!({})).unwrap();
    assert!(!on(&app, "all"));
    crate::menus::invoke(&mut app, &ctx, "view.show.layerEdges", json!({})).unwrap();
    assert!(on(&app, "all"), "one item off again");
}

#[test]
fn the_pin_warp_enables_mesh_and_greys_what_it_hides() {
    let mut app = with_document();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 50, "height": 50})).unwrap();
    assert!(on(&app, "selectionEdges") && !on(&app, "mesh"));
    let ctx = app.ctx().clone();
    crate::puppet_ui::begin(&mut app, &ctx, "edit.puppetWarp").unwrap();
    assert!(on(&app, "mesh"));
    for key in ["selectionEdges", "targetPath", "editPins", "showExtrasOptions"] {
        assert!(!on(&app, key), "{key} during the pin warp");
    }
}

#[test]
fn field_blur_enables_edit_pins_and_greys_what_it_hides() {
    let mut app = with_document();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 50, "height": 50})).unwrap();
    crate::filter_dialog::open(&mut app, crate::blur_pins::COMMAND).unwrap();
    assert!(on(&app, "editPins"));
    for key in ["selectionEdges", "targetPath", "mesh", "showExtrasOptions"] {
        assert!(!on(&app, key), "{key} during Field Blur");
    }
}

/// The cached menu model's `enabled` of View › Show item `key`.
fn row_enabled(app: &mut PhotocraftApp, key: &str) -> bool {
    let ctx = app.ctx().clone();
    let id = format!("{SHOW}{key}");
    crate::menus::row(crate::menus::model(app, &ctx).rows(), &id).unwrap_or_else(|| panic!("{id} has a row")).enabled
}

#[test]
fn the_cached_model_follows_the_picked_path() {
    let mut app = with_document();
    let path = json!({"subpaths": [{"closed": true, "knots": [
        {"anchor": [10, 10], "in": [10, 10], "out": [10, 10]},
        {"anchor": [80, 10], "in": [80, 10], "out": [80, 10]},
        {"anchor": [80, 80], "in": [80, 80], "out": [80, 80]}
    ]}]});
    app.run("path.set", json!({"name": "Outline", "path": path})).unwrap();
    app.ui.selected_path = None;
    assert!(!row_enabled(&mut app, "targetPath"));
    app.ui.selected_path = Some("Outline".into());
    assert!(on(&app, "targetPath"));
    assert!(row_enabled(&mut app, "targetPath"), "the row follows the Paths panel's pick");
    app.ui.selected_path = None;
    assert!(!row_enabled(&mut app, "targetPath"), "and its release");
}

#[test]
fn the_cached_model_follows_the_pin_warp() {
    let mut app = with_document();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 50, "height": 50})).unwrap();
    assert!(!row_enabled(&mut app, "mesh") && row_enabled(&mut app, "selectionEdges"));
    let ctx = app.ctx().clone();
    crate::puppet_ui::begin(&mut app, &ctx, "edit.puppetWarp").unwrap();
    assert!(row_enabled(&mut app, "mesh"), "Mesh is enabled during the warp");
    assert!(!row_enabled(&mut app, "selectionEdges"), "Selection Edges is greyed during the warp");
}

#[test]
fn automation_refuses_a_greyed_item_and_leaves_its_flag() {
    let mut app = with_document();
    let reply = control(&mut app, "ui.menu.invoke", json!({"id": "view.show.notes"}));
    assert!(reply.to_string().contains("not available"), "{reply}");
    assert!(app.ui.view.show.notes);

    app.run("notes.add", json!({"x": 30, "y": 30})).unwrap();
    let reply = control(&mut app, "ui.menu.invoke", json!({"id": "view.show.notes"}));
    assert!(!reply.to_string().contains("not available"), "{reply}");
    assert!(!app.ui.view.show.notes);
}

#[test]
fn engine_execute_refuses_a_greyed_item_and_leaves_its_flag() {
    let mut app = with_document();
    let reply = control(&mut app, "engine.execute", json!({"command": "view.show.notes"}));
    assert!(reply.to_string().contains("not available"), "{reply}");
    assert!(app.ui.view.show.notes);

    app.run("notes.add", json!({"x": 30, "y": 30})).unwrap();
    let reply = control(&mut app, "engine.execute", json!({"command": "view.show.notes"}));
    assert!(!reply.to_string().contains("not available"), "{reply}");
    assert!(!app.ui.view.show.notes);
}

/// Whether automation refuses `view.show.all` through `method`.
fn all_refused(app: &mut PhotocraftApp, method: &str) -> bool {
    let params = if method == "engine.execute" { json!({"command": "view.show.all"}) } else { json!({"id": "view.show.all"}) };
    let reply = control(app, method, params);
    reply.to_string().contains("not available")
}

#[test]
fn all_is_enabled_again_after_artboard_names_is_unchecked() {
    let mut app = app();
    app.run("file.new", json!({"width": 400, "height": 300, "artboard": true})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "view.show.all", json!({})).unwrap();
    assert!(!on(&app, "all") && !row_enabled(&mut app, "all"), "everything is on");

    crate::menus::invoke(&mut app, &ctx, "view.show.artboardNames", json!({"on": false})).unwrap();
    assert!(on(&app, "all"), "All would show the names again");
    assert!(row_enabled(&mut app, "all"), "the cached row follows the preference");
    crate::menus::invoke(&mut app, &ctx, "view.show.all", json!({})).unwrap();
    assert!(!app.session.prefs().artboard_names_hidden);
    assert!(!on(&app, "all") && !row_enabled(&mut app, "all"));

    for method in ["ui.menu.invoke", "engine.execute"] {
        crate::menus::invoke(&mut app, &ctx, "view.show.artboardNames", json!({"on": false})).unwrap();
        assert!(!all_refused(&mut app, method), "{method} runs All");
        assert!(!app.session.prefs().artboard_names_hidden, "{method} shows the names again");
    }
}

#[test]
fn none_is_enabled_again_when_preview_shows_only_tile_bounds() {
    let mut app = with_document();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "view.show.none", json!({})).unwrap();
    assert!(!row_enabled(&mut app, "none"));

    crate::menus::invoke(&mut app, &ctx, "view.patternPreview", json!({})).unwrap();
    assert_eq!(checked(&app, crate::view_cmds::TILE_BOUNDS), Some(true));
    assert!(row_enabled(&mut app, "none"));

    control(&mut app, "ui.menu.invoke", json!({"id": "view.show.none"}));
    assert_eq!(checked(&app, crate::view_cmds::TILE_BOUNDS), Some(false));
    assert!(!row_enabled(&mut app, "none"));
}

#[test]
fn all_is_enabled_again_after_tile_bounds_is_unchecked() {
    let mut app = with_document();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "view.patternPreview", json!({})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "view.show.all", json!({})).unwrap();
    assert!(!on(&app, "all") && !row_enabled(&mut app, "all"), "everything is on");

    crate::menus::invoke(&mut app, &ctx, crate::view_cmds::TILE_BOUNDS, json!({"on": false})).unwrap();
    assert!(on(&app, "all"), "All would check the tile bounds again");
    assert!(row_enabled(&mut app, "all"), "the cached row follows the tile bounds");
    assert!(!all_refused(&mut app, "ui.menu.invoke"));
    assert_eq!(checked(&app, crate::view_cmds::TILE_BOUNDS), Some(true), "All checked the tile bounds again");
    assert!(!on(&app, "all") && !row_enabled(&mut app, "all"));

    crate::menus::invoke(&mut app, &ctx, crate::view_cmds::TILE_BOUNDS, json!({"on": false})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "view.patternPreview", json!({})).unwrap();
    assert!(!app.ui.view.pattern_preview);
    assert!(!on(&app, "all") && !row_enabled(&mut app, "all"), "the tile bounds count only while Pattern Preview is on");
}
