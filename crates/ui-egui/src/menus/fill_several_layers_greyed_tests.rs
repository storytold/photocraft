//! Edit › Fill… with several layers selected: greyed in the Edit menu, and its key opens no dialog.

use serde_json::json;

use crate::PhotocraftApp;

fn fill_in_menu(app: &PhotocraftApp) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::items::row(&rows, "edit.fill").expect("Fill is in the menu").enabled
}

#[test]
fn several_selected_layers_grey_fill_and_open_no_dialog() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 40, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    app.run("layer.new.layer", json!({"name": "B"})).unwrap();
    app.sync_views();
    assert!(fill_in_menu(&app), "one pixel layer");

    app.run("layer.select", json!({"name": "Paint", "mode": "add"})).unwrap();
    assert!(!fill_in_menu(&app), "two layers");
    let ctx = app.ctx().clone();
    assert!(crate::menus::invoke(&mut app, &ctx, "edit.fill", json!({})).is_err());
    assert!(app.framework.dialogs.stack().top().is_none(), "no Fill dialog opened");

    app.run("layer.select", json!({"name": "Paint"})).unwrap();
    assert!(fill_in_menu(&app), "one layer again");
    crate::menus::invoke(&mut app, &ctx, "edit.fill", json!({})).unwrap();
    assert!(app.framework.dialogs.stack().top().is_some(), "the Fill dialog opens for one layer");
}
