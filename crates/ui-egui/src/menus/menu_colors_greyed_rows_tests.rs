//! #25066: a greyed menu row keeps its Edit › Menus colour. The row look lives in craft-libs; here the shell hands it
//! the colour of a row that is greyed, which `ui.menu.list` also reports.

use serde_json::json;

use super::items::{menu_rows, row};
use crate::PhotocraftApp;

#[test]
fn a_greyed_row_keeps_the_colour_it_was_given() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("edit.menus", json!({"color": {"file.revert": "magenta"}})).unwrap();
    let rows = menu_rows(&app);
    let revert = row(&rows, "file.revert").expect("the File menu's Revert row");
    assert!(!revert.enabled, "Revert is greyed with no document");
    assert!(revert.tint.is_some(), "the greyed row still carries its colour");
}

#[test]
fn the_colour_goes_with_show_menu_colors() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("edit.menus", json!({"color": {"file.revert": "magenta"}})).unwrap();
    app.run("prefs.set", json!({"path": "interface.showMenuColors", "value": false})).unwrap();
    let rows = menu_rows(&app);
    assert!(row(&rows, "file.revert").expect("the Revert row").tint.is_none(), "with Show Menu Colors off the greyed row is plain too");
}
