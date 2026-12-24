use std::sync::Arc;

use photocraft_engine::brush_cmds::EMPTY_BRUSH_AREA;
use photocraft_geom::Rect;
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
        let message = alert.fields.as_ref().and_then(|fields| fields["message"].as_str());
        assert_eq!(message, Some(EMPTY_BRUSH_AREA), "{case}: the same message as the refusal after naming");
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, alert.id).unwrap();
        assert!(app.framework.dialogs.is_empty(), "{case}: the alert does not advance to naming");
        for command in [DEFINE, DIRECT] {
            let error = app.run(command, json!({"name": "Empty tip"})).unwrap_err();
            assert!(error.contains(EMPTY_BRUSH_AREA), "{case}, {command}: {error}");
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

/// Which dialog the menu click opens: `true` for the empty-area alert, `false` for the name dialog. An alert must agree
/// with the command itself refusing the area.
fn menu_reports_empty(app: &mut PhotocraftApp, case: &str) -> bool {
    open_menu(app);
    let open = app.framework.dialogs.open_dialogs();
    let alert = open.iter().any(|dialog| dialog.key.as_deref() == Some("alert"));
    let naming = open.iter().any(|dialog| dialog.key.as_deref() == Some(DEFINE));
    assert!(alert != naming, "{case}: exactly one of the alert and the name dialog");
    let ctx = app.ctx().clone();
    for dialog in open {
        crate::dialogs::cancel(app, &ctx, dialog.id).unwrap();
    }
    if alert {
        let error = app.run(DIRECT, json!({"name": "Channel tip"})).unwrap_err();
        assert!(error.contains(EMPTY_BRUSH_AREA), "{case}: {error}");
    }
    alert
}

#[test]
fn a_targeted_channel_is_the_source_the_empty_check_reads() {
    // Black paint in the image, a pure red square, and an alpha channel that is white except where `dark` says.
    let channel_doc = |dark: Option<Rect>| {
        let mut app = document("rgb", 8, "#ffffff");
        pixel(&mut app, "#000000");
        app.run("channel.new", json!({})).unwrap();
        app.session
            .edit("Channel", |doc, active| {
                let layer = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                layer.fill_rect(Rect::new(8, 6, 12, 10), &[1.0, 0.0, 0.0, 1.0]);
                let ch = &mut doc.channels[0].surface;
                ch.fill_rect(Rect::new(0, 0, 16, 12), &[1.0]);
                if let Some(r) = dark {
                    ch.fill_rect(r, &[0.0]);
                }
                Ok(())
            })
            .unwrap();
        // A new channel takes the target; start each case from the composite.
        app.run("channel.target", json!({"channel": "composite"})).unwrap();
        app
    };

    let mut app = channel_doc(None);
    assert!(!menu_reports_empty(&mut app, "composite"), "the composite holds the black pixel");
    app.run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    assert!(menu_reports_empty(&mut app, "white alpha"), "an all-white alpha channel is empty whatever the image holds");
    let mut app = channel_doc(Some(Rect::new(14, 10, 15, 11)));
    app.run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    assert!(!menu_reports_empty(&mut app, "one dark alpha pixel"), "one dark channel pixel is paint");

    // Red: the red square is 255 there, but the black pixel is 0 -> paint. Inside a selection over the square only, empty.
    let mut app = channel_doc(None);
    app.run("channel.target", json!({"channel": "red"})).unwrap();
    assert!(!menu_reports_empty(&mut app, "red, whole canvas"));
    app.run("select.rect", json!({"x": 8, "y": 6, "width": 4, "height": 4})).unwrap();
    assert!(menu_reports_empty(&mut app, "red over the red square"), "the square is white in Red");
    app.run("channel.target", json!({"channel": "green"})).unwrap();
    assert!(!menu_reports_empty(&mut app, "green over the red square"), "the square is black in Green");

    // An all-white Quick Mask (no selection) is the source even over painted pixels.
    let mut app = channel_doc(None);
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(menu_reports_empty(&mut app, "white quick mask"));
}
