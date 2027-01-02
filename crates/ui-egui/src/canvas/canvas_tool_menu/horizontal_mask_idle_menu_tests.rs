//! #34023: a right-click with the Horizontal Type Mask tool while no mask is being edited opens the
//! Type tool's menus: the layer menu, the selection menu, and the type layer menu over type.

use serde_json::json;

use super::count_tests::right_click;
use super::tests::labels;
use super::{COUNT_MENU, MEASURED_SELECTION_MENU, MenuKind, Tool, available, rows};
use crate::PhotocraftApp;

#[test]
fn an_idle_right_click_opens_the_layer_selection_or_type_layer_menu() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = Tool::Type;
    app.run("type.create", json!({"text": "Hello", "size": 14, "x": 1, "y": 22})).unwrap();
    let text = app.session.active().unwrap().active_layer;
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    app.ui.tool = Tool::HorizontalTypeMask;
    app.sync_views();
    let ink = app.session.active().unwrap().active_layer;
    assert_ne!(ink, text);

    // Away from the type, with nothing selected.
    right_click(&mut app, 30.0, 2.0);
    let menu = app.ui.canvas_tool_menu.take().expect("the layer menu opens");
    assert_eq!(labels(rows(&menu)), labels(COUNT_MENU));
    assert_eq!(app.session.active().unwrap().active_layer, ink, "the active layer stays");

    // On the letters: their layer becomes active and its type menu opens, no mask starts.
    right_click(&mut app, 16.0, 16.0);
    let menu = app.ui.canvas_tool_menu.take().expect("the type layer menu opens");
    assert!(matches!(menu.kind, MenuKind::TypeLayer { .. }), "{:?}", menu.kind);
    assert!(available(&app, &menu, "type.editText"), "its rows act on the clicked layer");
    assert_eq!(app.session.active().unwrap().active_layer, text);
    assert!(app.ui.text_edit.is_none());

    // With a selection, away from the type.
    app.run("select.rect", json!({"x": 40, "y": 30, "width": 10, "height": 10})).unwrap();
    app.sync_views();
    right_click(&mut app, 30.0, 2.0);
    let menu = app.ui.canvas_tool_menu.take().expect("the selection menu opens");
    assert_eq!(labels(rows(&menu)), labels(MEASURED_SELECTION_MENU));

    // With a selection, on the letters: the type layer menu still comes first.
    right_click(&mut app, 16.0, 16.0);
    let menu = app.ui.canvas_tool_menu.take().expect("the type layer menu opens");
    assert!(matches!(menu.kind, MenuKind::TypeLayer { .. }), "{:?}", menu.kind);
}
