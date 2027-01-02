use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

use crate::PhotocraftApp;

use super::tab_title_at;

const CONVERT: &str = "edit.convertToProfile";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "name": "oracle", "background": "white"})).unwrap();
    app.sync_views();
    app
}

fn open(app: &mut PhotocraftApp, command: &str) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, command, json!({})).unwrap();
    app.framework.dialogs.get::<HostedParamDialog>().unwrap().id()
}

fn set(app: &mut PhotocraftApp, dialog: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, dialog, key, value).unwrap();
}

fn title(app: &PhotocraftApp) -> String {
    tab_title_at(app, app.session.active_index().unwrap(), 100.0)
}

#[test]
fn the_suffix_follows_the_checkbox_of_the_convert_dialog_alone_and_redraws_the_document_area() {
    let mut app = app();
    let normal = title(&app);
    assert_eq!(normal, "oracle @ 100% (RGB/8)");
    let ctx = app.ctx().clone();
    for command in ["edit.assignProfile", "filter.blur.gaussianBlur"] {
        let other = open(&mut app, command);
        set(&mut app, other, "preview", json!(true));
        assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(other).unwrap().is_previewing());
        assert_eq!(title(&app), normal, "{command}");
        crate::dialogs::cancel(&mut app, &ctx, other).unwrap();
    }

    let dialog = open(&mut app, CONVERT);
    set(&mut app, dialog, "preview", json!(false));
    let version = crate::panels::region_versions::canvas(&app);
    set(&mut app, dialog, "preview", json!(true));
    assert_eq!(title(&app), "oracle @ 100% (RGB/8/Preview)");
    assert!(app.filter_preview.is_none(), "the title does not wait for the pixel preview worker");
    assert_ne!(crate::panels::region_versions::canvas(&app), version);
    set(&mut app, dialog, "preview", json!(false));
    assert_eq!(title(&app), normal);
    assert_eq!(crate::panels::region_versions::canvas(&app), version);
}

#[test]
fn ok_and_cancel_each_restore_the_normal_title() {
    let mut app = app();
    let normal = title(&app);
    for confirm in [false, true] {
        let dialog = open(&mut app, CONVERT);
        set(&mut app, dialog, "profile", json!("srgb"));
        set(&mut app, dialog, "preview", json!(true));
        assert!(title(&app).ends_with("/Preview)"));
        let ctx = app.ctx().clone();
        if confirm {
            crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
        } else {
            crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
        }
        assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog).is_none());
        assert_eq!(title(&app), normal);
    }
}

#[test]
fn only_the_active_document_gets_the_suffix_after_its_layer_mode_and_depth() {
    let mut app = app();
    app.run("file.new", json!({"width": 40, "height": 30, "mode": "grayscale", "depth": 16, "name": "other", "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    let dialog = open(&mut app, CONVERT);
    set(&mut app, dialog, "preview", json!(true));
    assert_eq!(tab_title_at(&app, 0, 50.0), "oracle @ 50% (RGB/8)");
    assert_eq!(tab_title_at(&app, 1, 100.0), "other @ 100% (Paint, Gray/16/Preview)");
}
