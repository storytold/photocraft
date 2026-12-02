use std::sync::Arc;

use serde_json::json;

use crate::PhotocraftApp;

const DEFINE: &str = "edit.defineBrushPreset";
const DIRECT: &str = "brush.defineFromSelection";

fn document(mode: &str, depth: u32, background: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 12, "mode": mode, "depth": depth, "background": background})).unwrap();
    app
}

/// A painted pixel on its own layer, leaving no selection.
fn pixel(app: &mut PhotocraftApp, color: &str) -> u64 {
    let layer = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("select.rect", json!({"x": 2, "y": 3, "width": 1, "height": 1})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    layer
}

fn open_menu(app: &mut PhotocraftApp) {
    assert!(crate::menus::is_enabled(app, DEFINE), "the menu remains enabled");
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, DEFINE, json!({})).unwrap();
}

#[test]
fn empty_visible_areas_open_an_alert_before_the_name_dialog() {
    for case in ["white", "selected white", "transparent", "hidden paint", "gray16"] {
        let mut app = match case {
            "transparent" | "hidden paint" => document("rgb", 8, "transparent"),
            "gray16" => document("gray", 16, "#ffffff"),
            _ => document("rgb", 8, "#ffffff"),
        };
        match case {
            "white" => {
                app.run("layer.new.layer", json!({})).unwrap();
            }
            "selected white" => {
                pixel(&mut app, "#000000");
                app.run("select.rect", json!({"x": 8, "y": 6, "width": 4, "height": 3})).unwrap();
            }
            "hidden paint" => {
                let layer = pixel(&mut app, "#000000");
                app.run("layer.setProps", json!({"layer": layer, "visible": false})).unwrap();
            }
            _ => {}
        }
        let (doc, history, count) = {
            let st = app.session.active().unwrap();
            (Arc::clone(&st.doc), st.history.past_len(), app.session.tools.presets.len())
        };

        open_menu(&mut app);
        let open = app.framework.dialogs.open_dialogs();
        assert!(open.iter().all(|dialog| dialog.key.as_deref() != Some(DEFINE)), "{case}: a name is not requested yet");
        let alert = open.iter().find(|dialog| dialog.key.as_deref() == Some("alert")).expect("the empty area raises an alert");
        assert!(alert.fields.as_ref().and_then(|fields| fields["message"].as_str()).is_some(), "{case}: the alert has a message");
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, alert.id).unwrap();
        assert!(app.framework.dialogs.is_empty(), "{case}: the alert does not advance to naming");
        for command in [DEFINE, DIRECT] {
            let error = app.run(command, json!({"name": "Empty tip"})).unwrap_err();
            assert!(error.contains("no paint"), "{case}, {command}: {error}");
        }

        let st = app.session.active().unwrap();
        assert!(Arc::ptr_eq(&doc, &st.doc), "{case}: document and selection remain untouched");
        assert_eq!(st.history.past_len(), history, "{case}: no history entry");
        assert_eq!(app.session.tools.presets.len(), count, "{case}: no preset");
    }
}

#[test]
fn one_near_white_pixel_opens_naming_and_cancel_leaves_the_preset_list_unchanged() {
    let mut app = document("rgb", 8, "#ffffff");
    pixel(&mut app, "#fefefe");
    let count = app.session.tools.presets.len();
    let ctx = app.ctx().clone();

    let name_dialog = |app: &mut PhotocraftApp| {
        open_menu(app);
        let open = app.framework.dialogs.open_dialogs();
        assert!(open.iter().all(|dialog| dialog.key.as_deref() != Some("alert")));
        open.iter().find(|dialog| dialog.key.as_deref() == Some(DEFINE)).expect("one painted pixel opens naming").id
    };
    let id = name_dialog(&mut app);
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert_eq!(app.session.tools.presets.len(), count);

    let id = name_dialog(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, "name", json!("Near white tip")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.session.tools.presets.len(), count + 1);
    assert_eq!(app.session.tools.current_preset.as_deref(), Some("Near white tip"));
}

#[test]
fn an_offset_selection_can_capture_a_painted_pixel_past_the_first_band() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 600, "background": "#ffffff"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 5, "y": 575, "width": 1, "height": 1})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#fefefe"})).unwrap();
    app.run("select.rect", json!({"x": 4, "y": 300, "width": 3, "height": 284})).unwrap();

    open_menu(&mut app);
    let open = app.framework.dialogs.open_dialogs();
    assert!(open.iter().all(|dialog| dialog.key.as_deref() != Some("alert")));
    let name = open.iter().find(|dialog| dialog.key.as_deref() == Some(DEFINE)).expect("paint in the selected area opens naming");
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, name.id, "name", json!("Selected tip")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, name.id).unwrap();
    assert_eq!(app.session.tools.current_preset.as_deref(), Some("Selected tip"));
}

#[test]
fn unmeasured_document_modes_and_the_recorded_action_editor_still_open_naming() {
    for (mode, depth) in [("rgb", 32), ("cmyk", 8), ("lab", 8)] {
        let mut app = document(mode, depth, "#ffffff");
        open_menu(&mut app);
        assert!(app.framework.dialogs.open_dialogs().iter().any(|dialog| dialog.key.as_deref() == Some(DEFINE)), "{mode} {depth}");
    }

    let mut app = document("rgb", 8, "#ffffff");
    crate::dialogs::open_command_dialog(&mut app, DEFINE, "Define Brush Preset").unwrap();
    assert!(app.framework.dialogs.open_dialogs().iter().any(|dialog| dialog.key.as_deref() == Some(DEFINE)));
}
