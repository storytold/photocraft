//! #12091: a right-click with the Vertical Type Mask tool while no mask is being edited opens a
//! menu: the measured selection menu ([`MEASURED_SELECTION_MENU`], the rows the Type, Red Eye and
//! Object Selection tools show) when the document has an active selection,
//! and the generic layer menu #12042 added for the Horizontal Type tool ([`COUNT_MENU`]) when it has
//! none. The same rows, the same enablement and the same commands as those tools show today: no new
//! table and no menu-local rule, which entries are greyed was not measured. The right-click starts
//! no mask and journals nothing; while a mask is being edited its own menu stays (#12084). The
//! Vertical Type and Horizontal Type Mask tools were not measured and keep opening nothing.

use serde_json::json;

use super::count_tests::{listed, right_click};
use super::tests::{labels, screen_of};
use super::{COUNT_MENU, CanvasToolMenu, MEASURED_SELECTION_MENU, MenuKind, Tool, rows};
use crate::PhotocraftApp;

/// The reference document, small: 64 × 48 with committed "Hello" at the left and a pixel layer
/// "Ink" active on top. Away from the glyphs: (30, 2) and (42, 32); over them: (16, 16).
const GLYPH: (f64, f64) = (16.0, 16.0);
const OFF_TEXT: (f64, f64) = (30.0, 2.0);
/// The selection of the "with a selection" runs: (42, 32) is inside it, (30, 2) outside it.
const RECT: [i64; 4] = [40, 30, 10, 10];
/// A 64 × 48 document with committed type, a pixel layer "Ink" active, and the Vertical Type Mask tool chosen.
fn mask_app() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = Tool::Type;
    app.run("type.create", json!({"text": "Hello", "size": 14, "x": 1, "y": 22})).unwrap();
    assert!(app.ui.text_edit.is_none(), "committed: no edit running");
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    app.ui.tool = Tool::VerticalTypeMask;
    app.sync_views();
    let ctx = app.ctx().clone();
    (app, ctx)
}

/// `mask_app` with a rectangular selection at [`RECT`].
fn selected_mask_app() -> (Box<PhotocraftApp>, egui::Context) {
    let (mut app, ctx) = mask_app();
    app.run("select.rect", json!({"x": RECT[0], "y": RECT[1], "width": RECT[2], "height": RECT[3]})).unwrap();
    app.sync_views();
    (app, ctx)
}

/// The open menu, or panic with the app state.
fn open_menu(app: &PhotocraftApp) -> CanvasToolMenu {
    app.ui.canvas_tool_menu.clone().expect("the right-click opened a menu")
}

/// A table's rows as `ui.inspect` lists the open menu: ids, with `―` for a separator.
fn listed_ids(table: &[super::Row]) -> Vec<String> {
    table.iter().map(|row| row.map(|(_, id)| id.to_string()).unwrap_or_else(|| "―".to_string())).collect()
}

#[test]
fn with_a_selection_the_right_click_opens_the_measured_selection_menu() {
    // Outside the selection: the menu depends on the selection, not on the point.
    let (mut app, ctx) = selected_mask_app();
    right_click(&mut app, OFF_TEXT.0, OFF_TEXT.1);
    let menu = open_menu(&app);
    assert_eq!(menu.tool, Tool::VerticalTypeMask, "the menu is the Vertical Type Mask tool's");
    assert!(matches!(menu.kind, MenuKind::Tool), "the tool menu, not a type menu: {:?}", menu.kind);
    // Reachable over the control channel: `ui.inspect` lists the entries in the table's order.
    assert_eq!(listed(&mut app, &ctx), listed_ids(MEASURED_SELECTION_MENU));
    // The menu sits at the pointer.
    let at = screen_of(&app, [OFF_TEXT.0 as f32, OFF_TEXT.1 as f32]);
    let (dx, dy) = (menu.pos[0] - at.x, menu.pos[1] - at.y);
    assert!(dx.abs() <= 0.01 && dy.abs() <= 0.01, "menu at {:?}, pointer at {at:?}", menu.pos);
}

#[test]
fn without_a_selection_the_right_click_opens_the_type_tools_layer_menu() {
    let (mut app, ctx) = mask_app();
    right_click(&mut app, OFF_TEXT.0, OFF_TEXT.1);
    let menu = open_menu(&app);
    assert_eq!(menu.tool, Tool::VerticalTypeMask, "the menu is the Vertical Type Mask tool's");
    assert!(matches!(menu.kind, MenuKind::Tool), "the generic layer menu, not a type menu: {:?}", menu.kind);
    assert_eq!(listed(&mut app, &ctx), listed_ids(COUNT_MENU), "the layer menu #12042 added for the Type tool, same entries and order");
}

#[test]
fn the_right_click_starts_no_mask_and_changes_nothing() {
    let (mut app, _ctx) = selected_mask_app();
    let st = app.session.active().unwrap();
    let (doc, revision, steps, active, selected, selection) =
        (st.doc.clone(), st.revision, st.history.past_len(), st.active_layer, st.selected_layers().to_vec(), st.doc.selection.clone());
    right_click(&mut app, OFF_TEXT.0, OFF_TEXT.1);
    let st = app.session.active().unwrap();
    assert!(app.ui.text_edit.is_none(), "no mask edit starts");
    assert_eq!(st.doc, doc, "the layers stay as they are");
    assert_eq!(st.revision, revision, "no document revision is bumped");
    assert_eq!(st.history.past_len(), steps, "no history state is added");
    assert_eq!(st.active_layer, active, "the active layer does not change");
    assert_eq!(st.selected_layers().to_vec(), selected, "the layer selection does not change");
    assert_eq!(st.doc.selection, selection, "the selection does not change");
    assert!(app.ui.canvas_tool_menu.is_some(), "only the menu opens");
}

#[test]
fn over_committed_type_the_mask_still_opens_the_layer_menu() {
    // To the Type Mask tools existing type is just pixels, so `type_layer_at` leaves them out
    // (#7324): over a glyph the idle right-click is the layer menu, not the type layer menu.
    let (mut app, ctx) = mask_app();
    right_click(&mut app, GLYPH.0, GLYPH.1);
    let menu = open_menu(&app);
    assert!(matches!(menu.kind, MenuKind::Tool), "the generic layer menu, got {:?}", menu.kind);
    assert_eq!(labels(rows(&menu)), labels(COUNT_MENU), "the layer menu, same as away from the glyphs");
    let listed = listed(&mut app, &ctx);
    assert!(!listed.iter().any(|id| id == "type.editText"), "no type layer rows for a mask tool: {listed:?}");
}
