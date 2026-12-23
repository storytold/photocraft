//! #16887: Window › Arrange › Tile fills its grid column by column (six documents: W1 over W2, W3 over W4, W5 over
//! W6) and leaves floating windows floating, one per cell of the grid over the document area, the active window in
//! the bottom-right cell. The n-up layouts keep their cell order. Measured in the reference application with six
//! documents W1..W6, W1 active (real app).

use egui::{Rect, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with six documents W1..W6 tabbed in one strip, W1 active.
fn six_documents() -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for i in 1..=6 {
            app.run("file.new", json!({"width": 300, "height": 200, "name": format!("W{i}")})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h.state_mut().session.set_active(0);
    h.run_steps(2);
    h
}

fn run(h: &mut H, command: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, &format!("window.arrange.{command}"), json!({})).unwrap();
    h.run_steps(4);
}

fn name(app: &PhotocraftApp, id: photocraft_doc::DocId) -> String {
    app.session.documents().iter().find(|st| st.doc.id == id).map(|st| st.doc.name.clone()).unwrap_or_default()
}

/// The column and row of each cell in a grid of `columns` x `rows` cells over `area`, keyed by the cell's centre.
fn grid_places(cells: &[(String, Rect)], area: Rect, columns: f32, rows: f32) -> Vec<(String, (u32, u32))> {
    let (w, h) = (area.width() / columns, area.height() / rows);
    cells
        .iter()
        .map(|(name, cell)| (name.clone(), (((cell.center().x - area.left()) / w).floor() as u32, ((cell.center().y - area.top()) / h).floor() as u32)))
        .collect()
}

fn sorted(mut places: Vec<(String, (u32, u32))>) -> Vec<(String, (u32, u32))> {
    places.sort_by_key(|(name, _)| name.clone());
    places
}

/// The columns and rows of the six measured cells: W1 over W2, W3 over W4, W5 over W6.
fn column_by_column() -> Vec<(String, (u32, u32))> {
    [(0, 0), (0, 1), (1, 0), (1, 1), (2, 0), (2, 1)].into_iter().enumerate().map(|(i, place)| (format!("W{}", i + 1), place)).collect()
}

#[test]
fn tile_fills_the_grid_column_by_column() {
    let mut h = six_documents();
    run(&mut h, "tile");
    let app = h.state();
    let area = app.last_canvas_rect;
    let panes = crate::canvas::arranged_cells(app, area).expect("Tile splits the document area");
    let docs = app.session.documents();
    let cells: Vec<(String, Rect)> = panes.iter().map(|(index, pane)| (docs[*index].doc.name.clone(), *pane)).collect();
    assert_eq!(cells.len(), 6, "one pane per document: {cells:?}");
    assert_eq!(sorted(grid_places(&cells, area, 3.0, 2.0)), column_by_column(), "{cells:?}");
    assert_eq!(app.session.active().map(|st| st.doc.name.as_str()), Some("W1"), "W1 stays active");
}

#[test]
fn tile_lays_floating_windows_out_over_the_document_area_and_keeps_them_floating() {
    let mut h = six_documents();
    run(&mut h, "floatAllInWindows");
    run(&mut h, "tile");
    let app = h.state();
    let windows = &app.ui.document_windows;
    assert_eq!(windows.floating.len(), 6, "the six windows stay floating: docked {:?}", windows.docked);
    assert!(windows.docked.iter().all(|group| group.documents.is_empty()), "nothing is docked: {:?}", windows.docked);
    assert_eq!(windows.arrangement, None, "the document area shows no split");
    let area = app.document_arrange_area.expect("the document area is laid out");
    let cells: Vec<(String, Rect)> = windows.floating.iter().map(|(group, rect)| (name(app, group.documents[0].doc), *rect)).collect();
    assert!(cells.iter().all(|(_, rect)| area.expand(0.5).contains_rect(*rect)), "the windows lie over the document area {area:?}: {cells:?}");
    let places = grid_places(&cells, area, 3.0, 2.0);
    let mut taken: Vec<_> = places.iter().map(|(_, place)| *place).collect();
    taken.sort_unstable();
    taken.dedup();
    assert_eq!(taken.len(), 6, "each window in its own cell of a 3 x 2 grid: {places:?}");
    let active = places.iter().find(|(name, _)| name == "W1").map(|(_, place)| *place);
    assert_eq!(active, Some((2, 1)), "the active W1 takes the bottom-right cell: {places:?}");
    assert_eq!(app.session.active().map(|st| st.doc.name.as_str()), Some("W1"), "W1 stays active");
}

#[test]
fn six_up_keeps_its_cells_in_reading_order() {
    let mut h = six_documents();
    run(&mut h, "sixUp");
    let app = h.state();
    let area = app.last_canvas_rect;
    let panes = crate::canvas::arranged_cells(app, area).expect("6-up splits the document area");
    // The docked groups' canvases in group order: group 0 top left, then across the first row, then the second.
    let cells: Vec<(String, Rect)> = panes.iter().map(|(index, pane)| (index.to_string(), *pane)).collect();
    let places: Vec<(u32, u32)> = grid_places(&cells, area, 3.0, 2.0).into_iter().map(|(_, place)| place).collect();
    assert_eq!(places, [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)], "{cells:?}");
}
