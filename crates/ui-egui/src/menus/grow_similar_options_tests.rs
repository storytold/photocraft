//! #31851: Select > Grow and Select > Similar from the menu bar use the Magic Wand's Tolerance and Sample All Layers,
//! whichever tool is active. A script that passes its own params keeps them, and one without params gets the wand's.

use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// Four 8 px columns of grey 100, 110, 140 and 100 on the active layer; the first column is selected.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    for (i, g) in [100u8, 110, 140, 100].into_iter().enumerate() {
        app.run("select.rect", json!({"x": 8 * i, "y": 0, "width": 8, "height": 48})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": format!("#{g:02x}{g:02x}{g:02x}")})).unwrap();
    }
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 48})).unwrap();
    app.ui.tool = Tool::RectMarquee;
    app
}

fn menu(app: &mut PhotocraftApp, command: &str, params: serde_json::Value) {
    crate::menus::invoke(app, &egui::Context::default(), command, params).unwrap();
}

/// The width of the selection along row 20.
fn width(app: &PhotocraftApp) -> usize {
    let sel = app.session.active().unwrap().doc.selection.as_ref().expect("a selection");
    let b = sel.content_bounds();
    (b.x0..b.x1).filter(|x| sel.pixel(*x, 20)[0] > 0.5).count()
}

#[test]
fn the_menu_entries_use_the_wands_tolerance_with_another_tool_active() {
    for (command, tolerance, want) in [("select.grow", 12.0, 16), ("select.grow", 5.0, 8), ("select.similar", 12.0, 24), ("select.similar", 5.0, 16)] {
        let mut app = app();
        app.ui.tool_options.magic_wand_tolerance = tolerance;
        menu(&mut app, command, json!({}));
        assert_eq!(width(&app), want, "{command} at tolerance {tolerance}");
    }
}

#[test]
fn the_menu_entries_follow_the_wands_sample_all_layers() {
    for command in ["select.grow", "select.similar"] {
        let widths = [false, true].map(|sample_all| {
            let mut app = app();
            // The grey columns are on the lower layer; the active one above is empty.
            app.run("layer.new.layer", json!({})).unwrap();
            app.run("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 48})).unwrap();
            app.ui.tool_options.magic_wand_tolerance = 12.0;
            app.ui.tool_options.sample_all.magic_wand = sample_all;
            menu(&mut app, command, json!({}));
            width(&app)
        });
        assert_ne!(widths[0], widths[1], "{command}: Sample All Layers changes what it selects");
    }
}

/// Params that are not an object are not replaced by the wand's options: the engine rejects them.
#[test]
fn params_that_are_not_an_object_are_not_replaced() {
    for params in [json!([]), json!("x"), json!(1), json!(true)] {
        let mut app = app();
        app.ui.tool_options.magic_wand_tolerance = 12.0;
        let before = width(&app);
        let r = crate::menus::invoke(&mut app, &egui::Context::default(), "select.grow", params.clone());
        assert!(r.is_err(), "{params} is refused");
        assert_eq!(width(&app), before, "{params} changes nothing");
    }
}

/// With params the command runs as given (a script or an action); the engine default of 32 stays.
#[test]
fn params_and_the_command_itself_ignore_the_wands_options() {
    let mut app = app();
    app.ui.tool_options.magic_wand_tolerance = 40.0;
    menu(&mut app, "select.grow", json!({"tolerance": 5}));
    assert_eq!(width(&app), 8, "the menu with params uses them");
    let mut app = self::app();
    app.ui.tool_options.magic_wand_tolerance = 5.0;
    app.run("select.grow", json!({})).unwrap();
    assert_eq!(width(&app), 16, "the command without params keeps its default of 32");
}
