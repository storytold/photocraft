//! Stroke Path shares its last confirmed tool across paths. A plain click only reads that choice.

use craft::draw::ui::paths::{PathsEvent, PathsFooterButton};
use craft::keymap::Mods;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::json;

use super::paths_panel::apply;
use crate::PhotocraftApp;
use crate::canvas_tool_menu::tests::{confirm_hosted, hosted};
use crate::direct_select::PathRef;
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    for (name, y) in [("First", 20), ("Second", 70)] {
        app.run("path.set", json!({"name": name, "path": {"subpaths": [{"closed": false, "knots": [[10, y], [90, y]]}]}})).unwrap();
    }
    app.ui.tool = Tool::Move;
    app
}

fn click(app: &mut PhotocraftApp, row: usize, mods: Mods) {
    apply(app, PathsEvent::footer(PathsFooterButton::Stroke, vec![PathRef::Saved(row)], mods));
}

fn confirm_pencil(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    click(app, 0, Mods::ALT);
    assert_eq!(hosted(app).fields().text("tool"), Some("brush"));
    hosted(app).set_field("tool", "pencil".into());
    confirm_hosted(app, &ctx);
}

#[test]
fn the_dialog_remembers_only_the_confirmed_tool_across_paths() {
    let mut app = app();
    let ctx = app.ctx().clone();
    confirm_pencil(&mut app);
    app.ui.tool = Tool::Brush;
    click(&mut app, 1, Mods::ALT);
    assert_eq!(hosted(&mut app).fields().text("name"), Some("Second"));
    assert_eq!(hosted(&mut app).fields().text("tool"), Some("pencil"));
    hosted(&mut app).set_field("tool", "eraser".into());
    assert!(app.framework.dialogs.cancel::<HostedParamDialog>(&ctx));
    click(&mut app, 0, Mods::ALT);
    assert_eq!(hosted(&mut app).fields().text("tool"), Some("pencil"));
}

#[test]
fn move_uses_brush_then_the_confirmed_choice_without_replacing_it() {
    let mut app = app();
    for expected in ["brush", "pencil"] {
        if expected == "pencil" {
            confirm_pencil(&mut app);
        }
        let before = app.session.journal.len();
        click(&mut app, 1, Mods::NONE);
        let (_, fields) = app.session.journal.iter().skip(before).find(|(id, _)| id == "path.stroke").expect("a new stroke");
        assert_eq!(fields["tool"], expected);
        assert_eq!(fields["name"], "Second");
        assert_eq!(app.ui.tool, Tool::Move);
    }
    click(&mut app, 1, Mods::ALT);
    assert_eq!(hosted(&mut app).fields().text("tool"), Some("pencil"));
}
