//! #8762: the toolbar chips' Color Picker has command ids, so Edit > Keyboard Shortcuts lists a row
//! for each under Tools (unbound), and running one opens the same picker the chip opens.

use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::color_picker_ui::PickTarget;

const FOREGROUND: &str = "color.picker.foreground";
const BACKGROUND: &str = "color.picker.background";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app
}

#[test]
fn each_picker_has_one_unbound_row_under_tools() {
    let app = app();
    let rows = crate::shortcut_dispatch::command_rows(&app);
    for id in [FOREGROUND, BACKGROUND] {
        let mut found = rows.iter().filter(|r| r.command.id == id);
        let row = found.next().unwrap_or_else(|| panic!("{id} has no Keyboard Shortcuts row"));
        assert!(found.next().is_none(), "{id} is listed once");
        assert_eq!(row.paths.len(), 1);
        assert_eq!(row.paths[0].first().map(String::as_str), Some("Tools"), "{id} is filed under Tools");
        assert!(row.defaults.is_empty(), "{id} has no default key");
    }
}

#[test]
fn running_each_command_opens_the_picker_for_its_colour() {
    for (id, want_foreground) in [(FOREGROUND, true), (BACKGROUND, false)] {
        let mut app = app();
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
        let targets: Vec<_> = app.color_targets.values().collect();
        assert_eq!(targets.len(), 1, "{id} opens one picker");
        match targets[0] {
            PickTarget::Foreground => assert!(want_foreground, "{id} opened the foreground picker"),
            PickTarget::Background => assert!(!want_foreground, "{id} opened the background picker"),
            other => panic!("{id} opened {other:?}"),
        }
    }
}

#[test]
fn a_key_assigned_to_each_command_opens_the_picker() {
    // A key goes through the shortcut dispatcher, which asks the menus whether the command is enabled first.
    for id in [FOREGROUND, BACKGROUND] {
        let mut app = app();
        let ctx = app.ctx().clone();
        assert!(crate::menus::is_enabled(&app, id), "{id} is enabled");
        crate::shortcut_dispatch::dispatch(&mut app, &ctx, id);
        assert_eq!(app.color_targets.len(), 1, "{id}: the key opens one picker, status: {}", app.ui.status);
    }
}

#[test]
fn a_key_opens_the_picker_while_a_crop_is_pending() {
    // The toolbar chips open the picker during a pending crop; the keys for the same commands do too.
    use crate::canvas::{ToolEvent, tool_event};
    for id in [FOREGROUND, BACKGROUND] {
        let mut app = app();
        app.ui.tool = crate::state::Tool::Crop;
        app.ui.tool_options.crop.shield.classic_mode = true;
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        crate::crop_ui::each_pass(&mut app);
        crate::canvas::testing::frame(&mut app);
        let none = egui::Modifiers::NONE;
        tool_event(&mut app, ToolEvent::Down { x: 2.0, y: 2.0, pressure: 1.0 }, none);
        tool_event(&mut app, ToolEvent::Move { x: 10.0, y: 8.0, pressure: 1.0 }, none);
        tool_event(&mut app, ToolEvent::Up { x: 10.0, y: 8.0 }, none);
        assert!(crate::crop_ui::pending(&app), "{id}: a crop frame is pending");
        let ctx = app.ctx().clone();
        crate::shortcut_dispatch::dispatch(&mut app, &ctx, id);
        assert_eq!(app.color_targets.len(), 1, "{id}: the key opens one picker during the crop, status: {}", app.ui.status);
    }
}
