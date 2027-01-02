//! #30411: while a type layer is being edited, the Image menu is greyed, all but Canvas Size, as in the reference
//! application, and its rows run nothing from the menu. After the edit, the entries are enabled as before. A shortcut and
//! an automation call keep today's behaviour (not measured), on macOS too: the greyed rows lose their key equivalents in
//! the menu bar for as long as the edit lasts.
#![cfg(not(target_arch = "wasm32"))]

use serde_json::json;

use super::*;

/// An app with one point type layer, the Type tool picked, and no editing session open.
fn app_with_point_type() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    let layer =
        app.run("type.create", json!({"text": "Hello", "size": 24, "x": 10, "y": 60})).unwrap()["layer"].as_u64().expect("type.create returns the new layer");
    app.ui.tool = crate::state::Tool::Type;
    (app, layer)
}

/// The editing session the Type tool holds while the caret is in `layer`.
fn editing(layer: u64) -> crate::state::TextEdit {
    crate::state::TextEdit {
        layer,
        document: None,
        caret: 3,
        anchor: 3,
        session: "image-menu-greyed".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    }
}

/// Image menu entries the reference greys while type is edited, all enabled on this document otherwise.
const GREYED: [&str; 6] = ["image.imageSize", "image.imageRotation.90cw", "image.duplicate", "image.revealAll", "image.mode.grayscale", "image.trim"];

#[test]
fn the_image_menu_is_greyed_but_canvas_size_while_type_is_edited() {
    let (mut app, layer) = app_with_point_type();
    let before: Vec<(&str, bool)> = GREYED.iter().map(|id| (*id, is_enabled(&app, id))).collect();
    assert!(before.iter().all(|(_, on)| *on), "all enabled before the edit: {before:?}");
    assert!(is_enabled(&app, "image.canvasSize"));

    app.ui.text_edit = Some(editing(layer));
    for id in GREYED {
        assert!(!is_enabled(&app, id), "{id} is greyed while type is edited");
    }
    assert!(is_enabled(&app, "image.canvasSize"), "Canvas Size stays enabled");
    // Every Image row the menu lists, Analysis and the submenus included, but Canvas Size.
    let rows = menu_rows(&app);
    let live: Vec<&str> = crate::menu_catalog::CATALOG
        .iter()
        .filter(|r| r.0.first() == Some(&"Image"))
        .map(|r| r.3)
        .filter(|id| row(&rows, id).is_some_and(|r| r.enabled))
        .collect();
    assert_eq!(live, ["image.canvasSize"], "only Canvas Size is live in the Image menu");

    app.ui.text_edit = None;
    let after: Vec<(&str, bool)> = GREYED.iter().map(|id| (*id, is_enabled(&app, id))).collect();
    assert_eq!(after, before, "enabled again after the edit");
}

#[test]
fn a_greyed_image_row_runs_nothing_from_the_menu_and_automation_keeps_running() {
    let (mut app, layer) = app_with_point_type();
    app.ui.text_edit = Some(editing(layer));
    let ctx = app.ctx().clone();
    let size = app.session.active().unwrap().doc.size;
    let (request, _reply) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"command": "image.imageRotation.90cw"}));
    let reply = crate::control::handle(&mut app, &ctx, &request);
    assert!(matches!(reply, crate::control::Reply::Done(ref r) if r["ok"] == false), "the greyed row refuses");
    let crate::control::Reply::Done(refused) = reply else { panic!("the refusal is immediate") };
    assert_eq!(refused["errorCode"], "command_disabled", "{refused}");
    assert!(refused.to_string().contains("type is being edited"), "the reply names the type edit as the reason: {refused}");
    assert_eq!(app.session.active().unwrap().doc.size, size, "the canvas did not turn");
    // An automation call to the engine command keeps today's behaviour.
    app.run("image.imageRotation.90cw", json!({})).expect("the engine command still runs");
    assert_ne!(app.session.active().unwrap().doc.size, size);
}

#[test]
fn on_macos_the_greyed_rows_keep_no_key_equivalent_while_type_is_edited() {
    let (mut h, _transport) = crate::lifecycle_tests::app_harness(crate::Services::default(), 1);
    let app = h.state_mut();
    app.ui.tool = crate::state::Tool::Type;
    let layer = app.run("type.create", json!({"text": "Hello", "size": 24, "x": 10, "y": 60})).unwrap()["layer"].as_u64().unwrap();
    let ctx = h.ctx.clone();
    let keys = |app: &mut PhotocraftApp| {
        let bar = crate::menus::native_menu::laid_out(app, &ctx).bar;
        let has = |id: &str| bar.items().into_iter().find(|item| item.command.id == id).unwrap_or_else(|| panic!("{id}'s row")).shortcut.is_some();
        (has("image.imageSize"), has("image.canvasSize"))
    };
    assert_eq!(keys(h.state_mut()), (true, true), "both rows carry their shortcut before the edit");
    h.state_mut().ui.text_edit = Some(editing(layer));
    assert_eq!(keys(h.state_mut()), (false, true), "Image Size's press reaches the app; Canvas Size keeps its key");
    h.state_mut().ui.text_edit = None;
    assert_eq!(keys(h.state_mut()), (true, true), "the shortcut is back after the edit");
}

#[test]
fn the_image_submenus_are_greyed_with_their_rows_while_type_is_edited() {
    let (mut app, layer) = app_with_point_type();
    let submenus = |app: &PhotocraftApp| -> Vec<(String, bool)> {
        let bar = crate::menus::fresh_bar(app);
        let image = bar.menus.iter().find(|menu| menu.title == "Image").expect("the Image menu");
        image
            .children
            .iter()
            .filter_map(|node| match node {
                craft::menu::Node::Submenu { label, english, enabled, .. } => Some((english.clone().unwrap_or_else(|| label.clone()), *enabled)),
                _ => None,
            })
            .collect()
    };
    let before = submenus(&app);
    for name in ["Mode", "Adjustments", "Image Rotation"] {
        assert!(before.iter().any(|(n, on)| n == name && *on), "{name} is open before the edit: {before:?}");
    }
    app.ui.text_edit = Some(editing(layer));
    let during = submenus(&app);
    assert!(during.iter().all(|(_, on)| !on), "every Image submenu is greyed: {during:?}");
    app.ui.text_edit = None;
    assert_eq!(submenus(&app), before, "the submenus come back after the edit");
}

#[test]
fn the_measurement_logs_record_button_keeps_its_state_while_type_is_edited() {
    const RECORD: &str = "image.analysis.recordMeasurements";
    let (mut app, layer) = app_with_point_type();
    // A selection is something to record.
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 16, "height": 16})).unwrap();
    let before = is_enabled_outside_the_menu(&app, RECORD);
    assert!(before, "Record Measurements can run on this document");
    assert_eq!(before, is_enabled(&app, RECORD), "the button and the row agree outside a type edit");
    app.ui.text_edit = Some(editing(layer));
    assert!(!is_enabled(&app, RECORD), "the menu row is greyed");
    assert_eq!(is_enabled_outside_the_menu(&app, RECORD), before, "the panel's button keeps today's state");
}

#[test]
fn an_edit_open_in_another_document_greys_no_image_row_here() {
    let (mut app, layer) = app_with_point_type();
    let first = app.session.active().map(|st| st.doc.id.0).expect("a document");
    app.ui.text_edit = Some(crate::state::TextEdit { document: Some(first), ..editing(layer) });
    assert!(!is_enabled(&app, "image.imageSize"), "greyed in the document being edited");

    // A second document is active now; the edit stays open in the first.
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    assert_ne!(app.session.active().map(|st| st.doc.id.0), Some(first), "the new document is active");
    assert!(app.ui.text_edit.is_some(), "the edit is still open");
    assert!(!image_menu_greyed_by_type_edit(&app, "image.imageSize"), "no edit here: the rule does not apply");
    assert!(is_enabled(&app, "image.imageSize"), "Image Size is enabled in the other document");
    let bar = crate::menus::fresh_bar(&app);
    let image = bar.menus.iter().find(|menu| menu.title == "Image").expect("the Image menu");
    assert!(
        image.children.iter().any(|node| matches!(node, craft::menu::Node::Submenu { enabled: true, .. })),
        "the Image submenus stay open in the other document"
    );
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"command": "image.imageSize"}));
    let reply = crate::control::handle(&mut app, &ctx, &request);
    assert!(
        !matches!(reply, crate::control::Reply::Done(ref r) if r.to_string().contains("type is being edited")),
        "the menu click is not refused for an edit elsewhere"
    );
}
