//! #18527: View › Show › None turns every Show item off and greys itself when they already are.

use serde_json::json;

use crate::PhotocraftApp;
use crate::menus::{invoke as menu, view_cmds};

fn app() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    let ctx = app.ctx().clone();
    (app, ctx)
}

#[test]
fn none_turns_every_show_flag_off_including_grid_and_guides() {
    let (mut app, ctx) = app();
    menu(&mut app, &ctx, "view.show.all", json!({})).unwrap();
    assert!(app.ui.extras.grid && app.ui.extras.guides);
    assert!(app.ui.view.show.selection_edges && app.ui.view.show.mesh);

    let before = app.session.active().unwrap().revision;
    menu(&mut app, &ctx, "view.show.none", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().revision, before, "None adds no history state");

    assert!(!app.ui.extras.grid && !app.ui.extras.guides);
    assert!(
        !app.ui.view.show.layer_edges
            && !app.ui.view.show.selection_edges
            && !app.ui.view.show.target_path
            && !app.ui.view.show.pixel_grid
            && !app.ui.view.show.smart_guides
            && !app.ui.view.show.brush_preview
            && !app.ui.view.show.slices
            && !app.ui.view.show.notes
            && !app.ui.view.show.mesh
            && !app.ui.view.show.edit_pins
            && !app.ui.view.show.count
            && !app.ui.view.show.canvas_guides
            && !app.ui.view.show.artboard_guides
    );
}

#[test]
fn none_is_greyed_when_everything_is_already_off() {
    let (mut app, ctx) = app();
    menu(&mut app, &ctx, "view.show.none", json!({})).unwrap();
    assert_eq!(view_cmds::is_enabled(&app, "view.show.none"), Some(false));
    menu(&mut app, &ctx, "view.show.selectionEdges", json!({"show": true})).unwrap();
    assert_eq!(view_cmds::is_enabled(&app, "view.show.none"), Some(true));
}

#[test]
fn none_turns_artboard_names_off_and_all_turns_them_back_on() {
    let (mut app, ctx) = app();
    menu(&mut app, &ctx, "view.show.all", json!({})).unwrap();
    assert_eq!(view_cmds::checked(&app, "view.show.artboardNames"), Some(true));

    menu(&mut app, &ctx, "view.show.none", json!({})).unwrap();
    assert_eq!(view_cmds::checked(&app, "view.show.artboardNames"), Some(false), "None clears Artboard Names too");
    assert_eq!(view_cmds::is_enabled(&app, "view.show.none"), Some(false));

    app.session.prefs.edit(|prefs| prefs.artboard_names_hidden = false);
    assert_eq!(view_cmds::is_enabled(&app, "view.show.none"), Some(true), "a shown Artboard Names leaves None something to clear");

    menu(&mut app, &ctx, "view.show.all", json!({})).unwrap();
    assert_eq!(view_cmds::checked(&app, "view.show.artboardNames"), Some(true));
}
