//! #16887: Window › Arrange › Tile fills its grid column by column (six documents: W1 over W2, W3 over W4, W5 over
//! W6) and leaves floating windows floating, one per cell of the grid over the document area, the active window in
//! the bottom-right cell. Measured in the reference application with six
//! documents W1..W6, W1 active (real app).

use egui::Rect;
use serde_json::json;

use crate::PhotocraftApp;

/// Where the document area of the undrawn app lies.
const AREA: Rect = Rect::from_min_max(egui::pos2(60.0, 80.0), egui::pos2(1160.0, 860.0));

/// An app that draws nothing, with six documents W1..W6 tabbed in one strip over [`AREA`], W1 active.
fn six_documents() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for i in 1..=6 {
        app.run("file.new", json!({"width": 300, "height": 200, "name": format!("W{i}")})).unwrap();
    }
    app.last_canvas_rect = AREA;
    app.document_arrange_area = Some(AREA);
    app.session.set_active(0);
    app.sync_views();
    app
}

fn run(app: &mut PhotocraftApp, command: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, &format!("window.arrange.{command}"), json!({})).unwrap();
    app.sync_views();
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
    let mut app = six_documents();
    run(&mut app, "tile");
    let area = app.last_canvas_rect;
    let panes = crate::canvas::arranged_cells(&app, area).expect("Tile splits the document area");
    let docs = app.session.documents();
    let cells: Vec<(String, Rect)> = panes.iter().map(|(index, pane)| (docs[*index].doc.name.clone(), *pane)).collect();
    assert_eq!(cells.len(), 6, "one pane per document: {cells:?}");
    assert_eq!(sorted(grid_places(&cells, area, 3.0, 2.0)), column_by_column(), "{cells:?}");
    assert_eq!(app.session.active().map(|st| st.doc.name.as_str()), Some("W1"), "W1 stays active");
}

#[test]
fn tile_lays_floating_windows_out_over_the_document_area_and_keeps_them_floating() {
    let mut app = six_documents();
    // The canvas is a part of the document area: the windows go over the whole area.
    app.last_canvas_rect = Rect::from_min_size(AREA.min, AREA.size() * 0.5);
    run(&mut app, "floatAllInWindows");
    run(&mut app, "tile");
    let windows = &app.ui.document_windows;
    assert_eq!(windows.floating.len(), 6, "the six windows stay floating: docked {:?}", windows.docked);
    assert!(windows.docked.iter().all(|group| group.documents.is_empty()), "nothing is docked: {:?}", windows.docked);
    assert_eq!(windows.arrangement, None, "the document area shows no split");
    let area = app.document_arrange_area.expect("the document area is laid out");
    let cells: Vec<(String, Rect)> = windows.floating.iter().map(|(group, rect)| (name(&app, group.documents[0].doc), *rect)).collect();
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
