//! Transparent Indexed layers have the short export/artboard menus.
use craft::layers::ui::panel::MenuTarget;
use craft::layers::ui::tree::LayerRowKey;
use craft::ui::menu::PanelRow;
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::layers_tree::{PhotoLayers, row_menu};

const SHORT: [Option<&str>; 4] = [Some("layer.quickExportAsPng"), Some("layer.exportAs"), None, Some("layer.new.artboardFromLayers")];

/// The row menu: [`SHORT`], then the Copy CSS block #18302 (later) ends every ordinary layer's row menu with.
const ROW: [Option<&str>; 7] = [SHORT[0], SHORT[1], SHORT[2], SHORT[3], None, Some("layer.copyCSS"), Some("layer.copySvg")];

fn app(transparent: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "background": if transparent { "transparent" } else { "white" }})).unwrap();
    app.run("image.mode.indexedColor", json!({"palette": "adaptive", "forced": "none", "dither": "none"})).unwrap();
    if transparent {
        // An opacity below 1 makes the Index layer an ordinary one.
        let id = app.session.active().unwrap().active_layer.unwrap();
        app.run("layer.setProps", json!({"layer": id.0, "opacity": 0.5})).unwrap();
    }
    app
}

#[test]
fn indexed_index_row_has_only_exports_and_artboard() {
    let app = app(true);
    let st = app.session.active().unwrap();
    let id = st.active_layer.unwrap();
    assert!(!st.doc.is_background(id));
    let tree = PhotoLayers::new(&app, st, &Default::default(), false, None);
    let target = MenuTarget::new(Some(LayerRowKey::Layer(id)));
    let entries = row_menu(&app, &tree, &target);
    let ids: Vec<_> = entries.iter().map(|entry| entry.value().map(String::as_str)).collect();
    assert_eq!(ids, ROW);
}

#[test]
fn indexed_index_panel_has_short_menu_before_panel_settings() {
    let app = app(true);
    let rows = crate::panels::layers_panel_ui::panel_rows(&app);
    let words = craft::ui::runtime::env::Env::of_root(app.ctx()).words::<craft::layers::ui::panel::LayersPanelWords>();
    let settings = craft::layers::ui::panel::panel_rows(&words);
    let ids = |rows: &[PanelRow]| -> Vec<Option<String>> {
        rows.iter()
            .filter_map(|row| match row {
                PanelRow::Command(command) => Some(Some(command.id.clone())),
                PanelRow::Separator => Some(None),
                _ => None,
            })
            .collect()
    };
    let mut expected: Vec<_> = SHORT.into_iter().map(|id| id.map(str::to_owned)).collect();
    expected.push(None);
    expected.extend(ids(&settings));
    assert_eq!(ids(&rows), expected);
}

#[test]
fn indexed_opaque_background_keeps_ordinary_menus() {
    let app = app(false);
    let st = app.session.active().unwrap();
    let layer = st.doc.background().unwrap();
    let mut expected = vec![Some(("Layer from Background…", "layer.new.layerFromBackground")), None];
    expected.extend(super::entries(layer, false, false));
    assert_eq!(super::row_entries(layer, false, false, true, false, st.doc.mode, false), expected);
    let rows = crate::panels::layers_panel_ui::panel_rows(&app);
    assert!(matches!(&rows[0], PanelRow::Command(command) if command.id == "layer.new.layerFromBackground"));
    assert!(rows.iter().any(|row| matches!(row, PanelRow::Command(command) if command.id == "layer.flattenImage")));
}

#[test]
fn a_group_never_gets_the_short_menu() {
    use photocraft_color::ColorMode;
    assert!(super::short_background_menu(ColorMode::Indexed, false, false, false));
    assert!(!super::short_background_menu(ColorMode::Indexed, false, false, true));
}

/// An opaque Background that Color Table cleared (no artboard lock) is the Index layer for the panel as for the engine.
fn color_table_cleared_background() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    app.run("image.mode.colorTable", json!({"transparent": 0})).unwrap();
    app
}

#[test]
fn color_table_cleared_background_is_the_index_layer_in_the_panel() {
    let app = color_table_cleared_background();
    let st = app.session.active().unwrap();
    let id = st.doc.background().unwrap().id;
    assert!(!st.doc.background().unwrap().locks.artboard, "Color Table sets no artboard lock");
    assert!(photocraft_engine::extra_cmds::is_transparent_index(&st.doc));
    assert!(!super::menu_background(&st.doc, id, app.doc_queries.transparent_index(&app.session, st)));
    let tree = PhotoLayers::new(&app, st, &Default::default(), false, None);
    let entries = row_menu(&app, &tree, &MenuTarget::new(Some(LayerRowKey::Layer(id))));
    let ids: Vec<_> = entries.iter().map(|entry| entry.value().map(String::as_str)).collect();
    assert_eq!(ids, ROW);
    let rows = crate::panels::layers_panel_ui::panel_rows(&app);
    assert!(!rows.iter().any(|row| matches!(row, PanelRow::Command(command) if command.id == "layer.new.layerFromBackground")));
}

#[test]
fn opaque_background_with_an_unused_transparent_entry_keeps_background_menus_in_the_panel() {
    let app = app(false);
    let st = app.session.active().unwrap();
    assert!(st.doc.color_table.as_ref().unwrap().transparent.is_some());
    assert!(super::menu_background(&st.doc, st.doc.background().unwrap().id, app.doc_queries.transparent_index(&app.session, st)));
}

/// The pixel scan of an opaque Background runs once per document revision, not once per frame, and follows a change
/// of the document (Color Table clearing pixels, then undo).
#[test]
fn index_layer_scan_is_cached_per_revision() {
    let mut app = app(false);
    let builds = |app: &PhotocraftApp| app.doc_queries.builds();
    let first = crate::panels::layers_panel_ui::panel_rows(&app);
    let after_first = builds(&app);
    for _ in 0..5 {
        assert_eq!(crate::panels::layers_panel_ui::panel_rows(&app).len(), first.len());
    }
    assert_eq!(builds(&app), after_first, "repeated reads of one revision scan nothing");
    let index = |app: &PhotocraftApp| app.doc_queries.transparent_index(&app.session, app.session.active().unwrap());
    assert!(!index(&app));
    app.run("image.mode.colorTable", json!({"transparent": 0})).unwrap();
    assert!(index(&app), "a new revision is read again");
    app.run("edit.undo", json!({})).unwrap();
    assert!(!index(&app), "undo is another revision");
}
