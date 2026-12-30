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
