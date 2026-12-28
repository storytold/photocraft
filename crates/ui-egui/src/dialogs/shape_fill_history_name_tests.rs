//! #27157: a solid-colour change from Layer Content Options' Color Picker (Solid Color) on a shape layer adds one History
//! step named "Modify Color Fill Layer", as for a Solid Color fill layer; one undo restores the old colour. The options
//! bar, Properties and task bar pickers, a plain `shape.edit` with only `fill`, and other shape edits keep their names.
//! Cancel and OK without a change add no step.

use photocraft_doc::{Color, Fill, LayerContent, LayerId};
use serde_json::json;

use super::*;
use crate::color_picker_ui::testing;

const MODIFY: &str = "Modify Color Fill Layer";

/// A 64 x 48 document whose active layer is a rectangle shape filled with 0080ff.
fn app() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let id = app.run("shape.create", json!({"rect": [8, 8, 40, 30], "fill": "#0080ff"})).unwrap()["layer"].as_u64().unwrap();
    (app, LayerId(id))
}

fn fill(app: &PhotocraftApp, id: LayerId) -> Option<Fill> {
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(sh) => sh.fill.clone(),
        _ => None,
    }
}

fn history(app: &PhotocraftApp) -> (usize, Option<String>) {
    let history = &app.session.active().unwrap().history;
    (history.past_len(), history.undo_label().map(String::from))
}

#[test]
fn layer_content_options_names_the_step_modify_color_fill_layer() {
    let (mut app, id) = app();
    let before = fill(&app, id);
    let (steps, _) = history(&app);
    let dialog = open(&mut app).expect("Layer Content Options opens the Solid Color picker");
    testing::set_color(&mut app, dialog, "#ffff00");
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    assert_eq!(history(&app), (steps + 1, Some(MODIFY.to_owned())));
    assert_eq!(fill(&app, id), Some(Fill::Solid(Color::rgba(1.0, 1.0, 0.0, 1.0))));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(fill(&app, id), before, "one undo restores the old colour");
}

#[test]
fn ok_without_a_change_and_cancel_add_no_step() {
    let (mut app, _) = app();
    let before = history(&app);
    let dialog = open(&mut app).unwrap();
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    assert_eq!(history(&app), before, "OK without a change");
    let dialog = open(&mut app).unwrap();
    testing::set_color(&mut app, dialog, "#ffff00");
    crate::dialogs::testing::cancel(&mut app, dialog).unwrap();
    assert_eq!(history(&app), before, "Cancel");
}

#[test]
fn the_other_pickers_and_a_plain_edit_keep_edit_shape() {
    let (mut app, id) = app();
    // The options bar, Properties and task bar pickers open without the thumbnail.
    let dialog = open_paint(&mut app, Paint::Fill, Some(id), false, [0.0, 0.0, 0.0, 1.0]).unwrap();
    testing::set_color(&mut app, dialog, "#ff0000");
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    assert_eq!(history(&app).1.as_deref(), Some("Edit Shape"));
    app.run("shape.edit", json!({"layer": id.0, "fill": "#00ff00"})).unwrap();
    assert_eq!(history(&app).1.as_deref(), Some("Edit Shape"), "a plain shape.edit with only fill");
}

#[test]
fn shape_edit_refuses_the_new_step_name_without_a_fill() {
    let (mut app, id) = app();
    assert!(app.run("shape.edit", json!({"layer": id.0, "move": [1, 0], "stepName": MODIFY})).is_err());
}
