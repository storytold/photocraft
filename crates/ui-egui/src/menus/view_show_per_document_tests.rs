//! #18534: View › Show per-document state and new-document defaults.

use egui::{Color32, Pos2, Rect, Shape, vec2};
use photocraft_engine::prefs::{GuideLineStyle, LineStyle};
use photocraft_engine::{Session, prefs::SavedPrefsExt};
use serde_json::{Value, json};

use crate::canvas::document_display::CanvasHost;
use crate::{PhotocraftApp, Services};

use super::{invoke, menu_rows, row};

const LAYER_EDGES: &str = "view.show.layerEdges";
const SELECTION_EDGES: &str = "view.show.selectionEdges";
const TARGET_PATH: &str = "view.show.targetPath";
const GRID: &str = "view.show.grid";
const GUIDES: &str = "view.show.guides";
const CANVAS_GUIDES: &str = "view.show.canvasGuides";
const ARTBOARD_GUIDES: &str = "view.show.artboardGuides";
const SMART_GUIDES: &str = "view.show.smartGuides";
const SLICES: &str = "view.show.slices";
const COUNT: &str = "view.show.count";
const NOTES: &str = "view.show.notes";
const MESH: &str = "view.show.mesh";
const EDIT_PINS: &str = "view.show.editPins";

fn menu(app: &mut PhotocraftApp, id: &str) -> Value {
    let ctx = app.ctx().clone();
    invoke(app, &ctx, id, json!({})).unwrap()
}

fn checked(app: &PhotocraftApp, id: &str) -> bool {
    let rows = menu_rows(app);
    let item = row(&rows, id).unwrap_or_else(|| panic!("missing menu row {id}"));
    item.kind.checked().unwrap_or_else(|| panic!("{id} must be a check row"))
}

fn assert_menu_flags(app: &PhotocraftApp, expected: &[(&str, bool)], context: &str) {
    for &(id, want) in expected {
        assert_eq!(checked(app, id), want, "{context}: {id}");
    }
}

fn create_doc(app: &mut PhotocraftApp, name: &str) {
    app.run("file.new", json!({"name": name, "width": 300, "height": 200, "background": "white"})).unwrap();
    app.sync_views();
}

/// A new document with a selection: Selection Edges greys and shows no check with nothing to show (#18528, later
/// than these tests), so a document whose Selection Edges flag is read has one.
fn create_selected_doc(app: &mut PhotocraftApp, name: &str) {
    create_doc(app, name);
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.sync_views();
}

/// A new document with a count and a note, so Count and Notes have something to show (#18528) and their checks read.
fn create_counted_doc(app: &mut PhotocraftApp, name: &str) {
    create_doc(app, name);
    app.run("count.add", json!({"x": 20, "y": 20})).unwrap();
    app.run("notes.add", json!({"x": 40, "y": 40})).unwrap();
    app.sync_views();
}

fn add_paint_selection_and_guide(app: &mut PhotocraftApp) {
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 100, "height": 80})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 150})).unwrap();
    app.sync_views();
}

fn shows_color(shape: &Shape, color: Color32) -> bool {
    match shape {
        Shape::Vec(shapes) => shapes.iter().any(|s| shows_color(s, color)),
        Shape::PaintChunk(shapes) => shapes.iter().any(|c| shows_color(&c.shape, color)),
        Shape::LineSegment { stroke, .. } => stroke.color == color,
        Shape::Mesh(mesh) => mesh.vertices.iter().any(|v| v.color == color),
        _ => false,
    }
}

fn draw_canvas_colors(app: &mut PhotocraftApp, idx: usize) -> (bool, bool, bool) {
    let ctx = app.ctx().clone();
    app.ui.extras.rulers = false;
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 200.0));
    let mut view = app.ui.views[idx].clone();
    view.zoom = 1.0;
    view.center = [150.0, 100.0];
    view.clear_pending();
    let input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
    let mut output = ctx.run_ui(input, |ui| {
        crate::canvas::canvas_view(app, ui, CanvasHost::main(idx), rect, view.clone(), app.session.active_index() == Some(idx));
    });
    output.textures_delta.clear();
    let has = |c| output.shapes.iter().any(|clipped| shows_color(&clipped.shape, c));
    (has(Color32::from_rgb(0x39, 0xaf, 0x42)), has(Color32::from_rgb(0xbc, 0x25, 0x4d)), has(Color32::from_rgb(0, 0, 255)))
}

#[test]
fn per_document_show_flags_stay_isolated_in_menus_and_canvas() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.session.prefs.edit(|prefs| {
        let g = &mut prefs.guides_grid_and_slices;
        g.grid_color = "#39af42".into();
        g.guide_color = "#bc254d".into();
        g.grid_style = LineStyle::Lines;
        g.guide_style = GuideLineStyle::Lines;
    });

    create_doc(&mut app, "Doc A");
    add_paint_selection_and_guide(&mut app);
    create_doc(&mut app, "Doc B");
    add_paint_selection_and_guide(&mut app);

    let history_before = app.session.active().unwrap().history.past_len();
    for (id, want) in [
        (GRID, true),
        (LAYER_EDGES, true),
        (SLICES, true),
        (SELECTION_EDGES, false),
        (TARGET_PATH, false),
        (SMART_GUIDES, false),
        (CANVAS_GUIDES, false),
        (ARTBOARD_GUIDES, false),
    ] {
        assert_eq!(menu(&mut app, id), json!(want), "toggle {id}");
    }
    assert_eq!(app.session.active().unwrap().history.past_len(), history_before, "View > Show toggles record no history");

    let doc_b_flags = [
        (GRID, true),
        (LAYER_EDGES, true),
        (SLICES, true),
        (SELECTION_EDGES, false),
        (TARGET_PATH, false),
        (SMART_GUIDES, false),
        (CANVAS_GUIDES, false),
        (ARTBOARD_GUIDES, false),
        (GUIDES, false),
    ];
    let doc_a_flags = [
        (GRID, false),
        (LAYER_EDGES, false),
        (SLICES, false),
        (SELECTION_EDGES, true),
        (TARGET_PATH, true),
        (SMART_GUIDES, true),
        (CANVAS_GUIDES, true),
        (ARTBOARD_GUIDES, true),
        (GUIDES, true),
    ];

    assert_menu_flags(&app, &doc_b_flags, "Doc B active");
    assert_eq!(draw_canvas_colors(&mut app, 1), (true, false, true));
    assert!(crate::canvas::document_display::ants_shown(&app, 1, None).is_none());
    assert!(!crate::snap_ui::snap(&app, 1).options().smart_guides);

    // Even while Doc B is active, Doc A keeps its own canvas overlays and snapping.
    assert_eq!(draw_canvas_colors(&mut app, 0), (false, true, false));
    assert!(crate::canvas::document_display::ants_shown(&app, 0, None).is_some());
    assert!(crate::snap_ui::snap(&app, 0).options().smart_guides);

    // Switching to Doc A via Window menu (with no frame in between) immediately restores Doc A's menu state.
    menu(&mut app, "window.document.0");
    assert_menu_flags(&app, &doc_a_flags, "Doc A after Window menu switch");
    assert_eq!(draw_canvas_colors(&mut app, 0), (false, true, false));
    assert!(crate::canvas::document_display::ants_shown(&app, 0, None).is_some());

    // Reordering documents keeps Show state tied to document identity, not index.
    app.run("document.move", json!({"document": 1, "to": 0})).unwrap();
    app.run("document.activate", json!({"document": 0})).unwrap();
    assert_menu_flags(&app, &doc_b_flags, "Doc B after reorder");
}

#[test]
fn new_document_uses_fixed_defaults_and_last_set_grid_smart_guides_and_guides() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    create_doc(&mut app, "Doc A");

    for (id, want) in
        [(LAYER_EDGES, true), (SLICES, true), (SELECTION_EDGES, false), (TARGET_PATH, false), (GRID, true), (SMART_GUIDES, false), (CANVAS_GUIDES, false)]
    {
        assert_eq!(menu(&mut app, id), json!(want), "Doc A {id}");
    }

    // Doc B gets fixed defaults for Layer Edges/Slices/Selection Edges/Target Path
    // and last-set values for Grid, Smart Guides and the guide kinds.
    create_selected_doc(&mut app, "Doc B");
    assert_menu_flags(
        &app,
        &[
            (LAYER_EDGES, false),
            (SLICES, false),
            (SELECTION_EDGES, true),
            (TARGET_PATH, true),
            (GRID, true),
            (SMART_GUIDES, false),
            (CANVAS_GUIDES, false),
            (ARTBOARD_GUIDES, true),
            (GUIDES, true),
        ],
        "new Doc B",
    );

    // Update Grid, Smart Guides and Guides in Doc B; switch back to Doc A (must NOT overwrite last-set).
    assert_eq!(menu(&mut app, GRID), json!(false));
    assert_eq!(menu(&mut app, SMART_GUIDES), json!(true));
    assert_eq!(menu(&mut app, GUIDES), json!(true));
    assert_menu_flags(&app, &[(CANVAS_GUIDES, true), (ARTBOARD_GUIDES, false)], "Doc B after Guides click");

    menu(&mut app, "window.document.0");
    assert_menu_flags(
        &app,
        &[
            (GRID, true),
            (LAYER_EDGES, true),
            (SLICES, true),
            (SELECTION_EDGES, false),
            (TARGET_PATH, false),
            (SMART_GUIDES, false),
            (CANVAS_GUIDES, false),
            (ARTBOARD_GUIDES, true),
        ],
        "Doc A untouched",
    );

    // Persist while Doc A is active: saved prefs must record Doc B's last-set values and omit fixed-default flags.
    let ctx = app.ctx().clone();
    crate::view_cmds::persist(&mut app, &ctx);
    let saved = app.session.prefs().view_extras.clone();
    assert!(saved.get("grid").is_none(), "last-set Grid is default false, not Doc A's true: {saved}");
    for fixed_key in ["layerEdges", "slices", "selectionEdges", "targetPath"] {
        assert!(saved["show"].get(fixed_key).is_none(), "fixed-default {fixed_key} must not persist: {saved}");
    }
    assert_eq!(saved["boardGuides"], json!(false), "last-set Artboard Guides persists: {saved}");

    // Close all documents and create Doc C: still takes the last setting.
    for index in [1, 0] {
        app.run("file.close", json!({"document": index, "save": "discard"})).unwrap();
    }
    assert!(app.session.documents().is_empty());
    create_selected_doc(&mut app, "Doc C");
    assert_menu_flags(
        &app,
        &[
            (LAYER_EDGES, false),
            (SLICES, false),
            (SELECTION_EDGES, true),
            (TARGET_PATH, true),
            (GRID, false),
            (SMART_GUIDES, true),
            (CANVAS_GUIDES, true),
            (ARTBOARD_GUIDES, false),
            (GUIDES, true),
        ],
        "Doc C after closing all",
    );

    // Across restart (even with stale legacy fixed-default keys in prefs), a new document keeps fixed defaults
    // and restores last-set Grid, Smart Guides and guide kinds.
    let mut session = Session::new();
    session.load_prefs_json(&app.session.prefs_to_json()).unwrap();
    session.edit_prefs(|p| {
        p.view_extras["grid"] = json!(true);
        p.view_extras["show"]["smartGuides"] = json!(false);
        p.view_extras["show"]["layerEdges"] = json!(true);
        p.view_extras["show"]["slices"] = json!(true);
        p.view_extras["show"]["selectionEdges"] = json!(false);
        p.view_extras["show"]["targetPath"] = json!(false);
    });
    let mut restarted = PhotocraftApp::new(session, Services::default());
    create_selected_doc(&mut restarted, "Doc D");
    assert_menu_flags(
        &restarted,
        &[
            (LAYER_EDGES, false),
            (SLICES, false),
            (SELECTION_EDGES, true),
            (TARGET_PATH, true),
            (GRID, true),
            (SMART_GUIDES, false),
            (CANVAS_GUIDES, true),
            (ARTBOARD_GUIDES, false),
            (GUIDES, true),
        ],
        "Doc D after restart",
    );
}

#[test]
fn app_wide_show_items_stay_shared_across_documents() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    create_counted_doc(&mut app, "Doc A");
    create_counted_doc(&mut app, "Doc B");

    for id in [COUNT, NOTES, MESH, EDIT_PINS] {
        assert!(checked(&app, id), "{id} starts on");
        assert_eq!(menu(&mut app, id), json!(false), "turn {id} off on Doc B");
    }

    menu(&mut app, "window.document.0");
    for id in [COUNT, NOTES, MESH, EDIT_PINS] {
        assert!(!checked(&app, id), "{id} stays app-wide on Doc A");
    }

    create_counted_doc(&mut app, "Doc C");
    for id in [COUNT, NOTES, MESH, EDIT_PINS] {
        assert!(!checked(&app, id), "{id} stays app-wide on new Doc C");
    }
}

#[test]
fn show_all_stays_scoped_to_active_document_and_extras_options_switches_no_item() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    let ctx = app.ctx().clone();
    create_doc(&mut app, "Doc A");
    create_doc(&mut app, "Doc B");

    // Show Extras Options only chooses what Extras hides (#31966).
    invoke(&mut app, &ctx, "view.show.showExtrasOptions", json!({"smart_guides": false, "canvas_guides": false})).unwrap();
    assert_menu_flags(&app, &[(LAYER_EDGES, false), (SMART_GUIDES, true), (CANVAS_GUIDES, true)], "Doc B after Show Extras Options");

    // Turn off Smart Guides and Canvas Guides on Doc B, and turn on Layer Edges.
    for id in [LAYER_EDGES, SMART_GUIDES, CANVAS_GUIDES] {
        menu(&mut app, id);
    }
    assert_menu_flags(&app, &[(LAYER_EDGES, true), (SMART_GUIDES, false), (CANVAS_GUIDES, false)], "Doc B after the Show items");

    // Doc A is untouched.
    menu(&mut app, "window.document.0");
    assert_menu_flags(&app, &[(LAYER_EDGES, false), (SMART_GUIDES, true), (CANVAS_GUIDES, true)], "Doc A untouched by Doc B's Show items");

    // New Doc C inherits Smart Guides & Canvas Guides from Doc B, but keeps Layer Edges off.
    create_doc(&mut app, "Doc C");
    assert_menu_flags(&app, &[(LAYER_EDGES, false), (SMART_GUIDES, false), (CANVAS_GUIDES, false)], "Doc C at first");

    // View > Show > All on Doc C turns on Grid/Layer Edges/Smart Guides/Guides on Doc C without altering Doc B.
    assert_eq!(menu(&mut app, "view.show.all"), json!(true));
    assert_menu_flags(&app, &[(GRID, true), (LAYER_EDGES, true), (SMART_GUIDES, true), (CANVAS_GUIDES, true)], "Doc C after Show All");

    menu(&mut app, "window.document.1");
    assert_menu_flags(&app, &[(GRID, false), (LAYER_EDGES, true), (SMART_GUIDES, false), (CANVAS_GUIDES, false)], "Doc B untouched by Show All");
}
