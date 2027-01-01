//! #29519: an empty layer stops Displace before its first dialog.

use crate::PhotocraftApp;
use photocraft_engine::filters::DISPLACE_EMPTY;
use serde_json::json;

const DISPLACE: &str = "filter.distort.displace";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":16, "height":16, "background":"white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app
}

#[test]
fn the_enabled_menu_opens_only_the_empty_area_alert() {
    let mut app = app();
    let ctx = app.ctx().clone();
    assert!(crate::menus::is_enabled(&app, DISPLACE));
    let reason = crate::menus::invoke(&mut app, &ctx, DISPLACE, json!({})).unwrap_err();
    assert!(reason.ends_with(DISPLACE_EMPTY), "{reason}");
    let dialogs = app.framework.dialogs.open_dialogs();
    assert_eq!(dialogs.len(), 1);
    assert_eq!(dialogs[0].key.as_deref(), Some("alert"));
    assert_eq!(dialogs[0].fields.as_ref().unwrap()["message"], DISPLACE_EMPTY);
    crate::dialogs::testing::confirm(&mut app, dialogs[0].id).unwrap();
    assert!(!app.dialog_open());
}

/// A painted layer below the empty active one: `(app, painted, empty)`.
fn painted_and_empty() -> (Box<PhotocraftApp>, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":16, "height":16, "background":"white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(1, 1, 10, 10), &[0.5, 0.25, 0.125, 1.0]);
            Ok(())
        })
        .unwrap();
    let painted = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("layer.new.layer", json!({})).unwrap();
    let empty = app.session.active().unwrap().active_layer.unwrap().0;
    (app, painted, empty)
}

#[test]
fn a_recorded_step_is_checked_on_the_layer_it_names() {
    let (mut app, painted, empty) = painted_and_empty();
    // The active layer is empty, the step names the painted one: the dialog opens.
    let dialog = crate::panels::actions::open_recorded_editor(&mut app, DISPLACE, &json!({"layer": painted})).unwrap();
    assert_eq!(app.framework.dialogs.open_dialogs().iter().find(|open| open.id == dialog).and_then(|open| open.key.as_deref()), Some(DISPLACE));
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, dialog);

    // The step names the empty layer while the painted one is active: the alert, and no dialog.
    app.run("layer.select", json!({"layer": painted})).unwrap();
    let reason = crate::panels::actions::open_recorded_editor(&mut app, DISPLACE, &json!({"layer": empty})).unwrap_err();
    assert!(reason.ends_with(DISPLACE_EMPTY), "{reason}");
    let dialogs = app.framework.dialogs.open_dialogs();
    assert_eq!(dialogs.len(), 1);
    assert_eq!(dialogs[0].key.as_deref(), Some("alert"));
}

#[test]
fn a_recorded_mask_step_opens_on_an_empty_layer() {
    let (mut app, _, _) = painted_and_empty();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    crate::panels::actions::open_recorded_editor(&mut app, DISPLACE, &json!({"target": "mask"})).unwrap();
    assert_eq!(app.framework.dialogs.open_dialogs()[0].key.as_deref(), Some(DISPLACE));
}

#[test]
fn an_error_other_than_the_empty_layer_leaves_the_dialog_to_open() {
    let (mut app, _, _) = painted_and_empty();
    crate::panels::actions::open_recorded_editor(&mut app, DISPLACE, &json!({"layer": 999_999})).unwrap();
    assert_eq!(app.framework.dialogs.open_dialogs()[0].key.as_deref(), Some(DISPLACE));
}

#[test]
fn a_mask_or_channel_on_the_empty_layer_still_gets_the_dialog() {
    for command in ["layer.layerMask.revealAll", "channel.new", "select.editInQuickMaskMode"] {
        let mut app = app();
        app.run(command, json!({})).unwrap();
        if command == "layer.layerMask.revealAll" {
            app.ui.mask_target = true;
        }
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, DISPLACE, json!({})).unwrap_or_else(|e| panic!("{command}: {e}"));
        let dialogs = app.framework.dialogs.open_dialogs();
        assert_eq!(dialogs.len(), 1);
        assert_eq!(dialogs[0].key.as_deref(), Some(DISPLACE), "{command}");
    }
}
