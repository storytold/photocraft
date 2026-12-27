//! View › Show › Pattern Preview Tile Bounds (#18315): a check item after Pixel Grid, live only while Pattern Preview
//! is on and checked again each time it is turned on, kept per document, checked by Show › All; while checked, a solid
//! ring one device pixel wide outlines the document itself among its Pattern Preview copies, and Extras hides it.

use egui::epaint::{ClippedShape, Mesh};
use serde_json::{Value, json};

use super::*;
use crate::view_cmds::TILE_BOUNDS;

fn app_with(docs: usize) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for _ in 0..docs {
        app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    }
    app.sync_views();
    app
}

fn menu(app: &mut PhotocraftApp, id: &str) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({}))
}

/// The View › Show rows' command ids, in menu order.
fn show_rows(app: &PhotocraftApp) -> Vec<String> {
    crate::menus::menu_rows(app).into_iter().filter(|r| r.path == ["View", "Show"]).map(|r| r.command.id.to_string()).collect()
}

fn checked(app: &PhotocraftApp) -> bool {
    let rows = crate::menus::menu_rows(app);
    let row = crate::menus::row(&rows, TILE_BOUNDS).expect("the View › Show › Pattern Preview Tile Bounds row");
    let craft::menu::ItemKind::Check(on) = row.kind else { panic!("Pattern Preview Tile Bounds must be a check row") };
    on
}

fn enabled(app: &PhotocraftApp) -> bool {
    crate::menus::is_enabled(app, TILE_BOUNDS)
}

#[test]
fn the_item_follows_pixel_grid_and_is_greyed_without_a_document_or_pattern_preview() {
    let mut app = app_with(0);
    let rows = show_rows(&app);
    // #18526 (measured) takes Pixel Grid out of View › Show; the item sits right after Notes.
    let notes = rows.iter().position(|id| id == "view.show.notes").expect("Notes in View › Show");
    assert_eq!(rows.get(notes + 1).map(String::as_str), Some(TILE_BOUNDS), "right after Notes: {rows:?}");
    assert!(!enabled(&app), "greyed with no document");
    assert!(menu(&mut app, TILE_BOUNDS).is_err(), "refused with no document");

    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    assert!(!enabled(&app), "greyed while Pattern Preview is off");
    assert!(menu(&mut app, TILE_BOUNDS).is_err(), "refused while Pattern Preview is off");

    menu(&mut app, "view.patternPreview").unwrap();
    assert!(enabled(&app) && checked(&app), "turning Pattern Preview on enables and checks it");
}

#[test]
fn turning_pattern_preview_on_checks_it_again_and_a_toggle_adds_no_history() {
    let mut app = app_with(1);
    menu(&mut app, "view.patternPreview").unwrap();
    let before = std::sync::Arc::clone(&app.session.active().unwrap().doc);
    let history = app.session.active().unwrap().history.past_len();

    assert_eq!(menu(&mut app, TILE_BOUNDS), Ok(json!(false)));
    assert!(!checked(&app));
    assert_eq!(app.session.active().unwrap().history.past_len(), history, "no history state");
    assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc), "the document is untouched");
    assert_eq!(menu(&mut app, TILE_BOUNDS), Ok(json!(true)));
    assert!(checked(&app));

    menu(&mut app, TILE_BOUNDS).unwrap();
    menu(&mut app, "view.patternPreview").unwrap();
    menu(&mut app, "view.patternPreview").unwrap();
    assert!(checked(&app), "checked again after Pattern Preview is turned back on");
}

#[test]
fn each_document_keeps_its_own_state_and_show_all_checks_it() {
    let mut app = app_with(2);
    menu(&mut app, "view.patternPreview").unwrap();
    // The second document is active: uncheck it there only.
    menu(&mut app, TILE_BOUNDS).unwrap();
    assert!(!checked(&app));
    menu(&mut app, "window.document.0").unwrap();
    assert!(checked(&app), "the first document keeps its own check");
    menu(&mut app, "window.document.1").unwrap();
    assert!(!checked(&app), "the second document stays unchecked");

    menu(&mut app, "view.show.all").unwrap();
    assert!(checked(&app), "Show › All checks it");
}

#[test]
fn a_document_reopened_under_a_closed_ones_id_shows_its_outline() {
    let mut app = app_with(1);
    menu(&mut app, "view.patternPreview").unwrap();
    let copy = (*app.session.active().unwrap().doc).clone();
    menu(&mut app, TILE_BOUNDS).unwrap();
    assert!(!checked(&app));
    // A saved copy carries the closed document's persisted id; no sync runs in between, as within one command batch.
    drop(app.session.close(0));
    let index = app.session.add_document(copy.clone(), None);
    assert_eq!(app.session.documents()[index].doc.id, copy.id, "the reopened document takes the closed one's id");
    assert!(checked(&app), "the reopened document is checked");
    app.sync_views();
    assert!(app.ui.view.tile_bounds_hidden.is_empty(), "the closed document's choice goes with it");
    let reopened = crate::view_cmds::doc_instance(&app, copy.id).unwrap();
    assert!(app.ui.view.shows_tile_bounds(reopened));
}

#[test]
fn extras_hides_the_outline_without_changing_the_check() {
    let mut app = app_with(1);
    menu(&mut app, "view.patternPreview").unwrap();
    let doc = crate::view_cmds::doc_instance(&app, app.session.active().unwrap().doc.id).unwrap();
    assert!(app.ui.view.shows_tile_bounds(doc));
    menu(&mut app, "view.extras").unwrap();
    assert!(!app.ui.view.shows_tile_bounds(doc), "Extras off hides it");
    assert!(checked(&app), "the check mark stays");
    menu(&mut app, "view.extras").unwrap();
    assert!(app.ui.view.shows_tile_bounds(doc), "Extras on shows it again");
}

fn covers(mesh: &Mesh, sample: Pos2) -> bool {
    let side = |a: Pos2, b: Pos2| (b.x - a.x) * (sample.y - a.y) - (b.y - a.y) * (sample.x - a.x);
    mesh.indices.as_chunks::<3>().0.iter().any(|tri| {
        let [a, b, c] = (*tri).map(|i| mesh.vertices[i as usize].pos);
        let signs = [side(a, b), side(b, c), side(c, a)];
        signs.iter().all(|&s| s >= 0.0) || signs.iter().all(|&s| s <= 0.0)
    })
}

#[test]
fn the_ring_is_one_device_pixel_on_the_first_column_and_row_and_just_past_the_last_at_every_zoom() {
    let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(1200.0, 900.0));
    for (device_zoom, ppp) in [(1.0, 1.0), (2.0, 1.0), (0.5, 1.0), (1.0, 2.0), (3.0, 2.0)] {
        // A 400 x 300 document whose top left is at screen (100, 50).
        let zoom = CanvasView::points_per_unit(device_zoom, ppp);
        let center = screen.center();
        let view = CanvasView::new(screen, Point::new(f64::from(center.x - 100.0) / zoom, f64::from(center.y - 50.0) / zoom), zoom);
        let shapes = tile_bounds_shapes(&view, ppp, 400, 300);
        let [egui::Shape::Mesh(mesh)] = shapes.as_slice() else { panic!("one ring mesh, got {shapes:?}") };
        let px = 1.0 / ppp;
        let (top_left, bottom_right) = (view.to_screen(Point::ORIGIN), view.to_screen(Point::new(400.0, 300.0)));
        let (left, top, right, bottom) = (top_left.x, top_left.y, bottom_right.x, bottom_right.y);
        let zoom = device_zoom;
        let mid = egui::pos2((left + right) / 2.0, (top + bottom) / 2.0);
        let case = format!("zoom {zoom}, ppp {ppp}");
        assert!(covers(mesh, egui::pos2(left + px / 2.0, mid.y)), "the left line is on the first column ({case})");
        assert!(!covers(mesh, egui::pos2(left - px / 2.0, mid.y)), "nothing left of the document ({case})");
        assert!(!covers(mesh, egui::pos2(left + 1.5 * px, mid.y)), "one device pixel wide ({case})");
        assert!(covers(mesh, egui::pos2(mid.x, top + px / 2.0)), "the top line is on the first row ({case})");
        assert!(!covers(mesh, egui::pos2(mid.x, top - px / 2.0)), "nothing above the document ({case})");
        assert!(covers(mesh, egui::pos2(right + px / 2.0, mid.y)), "the right line is just past the document ({case})");
        assert!(!covers(mesh, egui::pos2(right - px / 2.0, mid.y)), "the last column stays clear ({case})");
        assert!(covers(mesh, egui::pos2(mid.x, bottom + px / 2.0)), "the bottom line is just past the document ({case})");
        assert!(!covers(mesh, egui::pos2(mid.x, bottom + 1.5 * px)), "one device pixel tall ({case})");
        assert!(!covers(mesh, mid), "the inside stays clear ({case})");
        for corner in [egui::pos2(left, top), egui::pos2(right, top), egui::pos2(right, bottom), egui::pos2(left, bottom)] {
            assert!(covers(mesh, corner + egui::vec2(px / 2.0, px / 2.0)), "the corners join ({case})");
        }
    }
}

#[test]
fn a_document_narrower_than_a_device_pixel_on_screen_keeps_its_outline() {
    // At 50 % a one-pixel document centred on screen spans 199.75 to 200.25: both edges round to the same device pixel.
    let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 400.0));
    for (width, height) in [(1, 300), (300, 1), (1, 1)] {
        let center = Point::new(f64::from(width) / 2.0, f64::from(height) / 2.0);
        let view = CanvasView::new(screen, center, 0.5);
        let shapes = tile_bounds_shapes(&view, 1.0, width, height);
        let [egui::Shape::Mesh(mesh)] = shapes.as_slice() else { panic!("{width} x {height}: one ring mesh, got {shapes:?}") };
        let top_left = view.to_screen(Point::ORIGIN);
        assert!(covers(mesh, top_left + egui::vec2(0.25, 0.25)), "{width} x {height}: the outline shows at the document's corner");
    }
}

fn ring_meshes(shapes: &[ClippedShape]) -> usize {
    fn count(shape: &egui::Shape) -> usize {
        match shape {
            egui::Shape::Mesh(mesh) if !mesh.vertices.is_empty() && mesh.vertices.iter().all(|v| v.color == TILE_BOUNDS_COLOR) => 1,
            egui::Shape::Vec(shapes) => shapes.iter().map(count).sum(),
            egui::Shape::PaintChunk(shapes) => shapes.iter().map(|clipped| count(&clipped.shape)).sum(),
            _ => 0,
        }
    }
    shapes.iter().map(|shape| count(&shape.shape)).sum()
}

#[test]
fn the_canvas_outlines_the_document_once_among_its_copies_while_checked() {
    let mut app = app_with(1);
    app.ui.extras.rulers = false;
    let ctx = egui::Context::default();
    PhotocraftApp::setup_context(&ctx, crate::theme::AppTheme::pro());
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0));
    let view = View { zoom: 1.0, center: [20.0, 15.0], doc_size: [40, 30], ..Default::default() };
    let draw = |app: &mut Box<PhotocraftApp>| {
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            super::super::canvas_view(app, ui, CanvasHost::main(0), rect, view.clone(), true);
        });
        output.textures_delta.clear();
        ring_meshes(&output.shapes)
    };
    assert_eq!(draw(&mut app), 0, "no outline without Pattern Preview");
    menu(&mut app, "view.patternPreview").unwrap();
    assert_eq!(draw(&mut app), 1, "one outline, around the document and not its copies");
    menu(&mut app, "view.extras").unwrap();
    assert_eq!(draw(&mut app), 0, "Extras off hides it");
    menu(&mut app, "view.extras").unwrap();
    menu(&mut app, TILE_BOUNDS).unwrap();
    assert_eq!(draw(&mut app), 0, "unchecked: no outline");
}

#[test]
fn the_outline_is_the_reference_light_blue_and_opaque() {
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 400.0)), Point::new(20.0, 15.0), 4.0);
    let shapes = tile_bounds_shapes(&view, 1.0, 40, 30);
    let [egui::Shape::Mesh(mesh)] = shapes.as_slice() else { panic!("one ring mesh, got {shapes:?}") };
    assert!(mesh.vertices.iter().all(|v| v.color == egui::Color32::from_rgb(85, 142, 240)), "RGB (85, 142, 240), opaque");
}
