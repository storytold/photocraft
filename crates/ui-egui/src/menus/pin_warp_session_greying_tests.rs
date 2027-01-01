//! Edit commands during an open pin warp (#31220).

use crate::{PhotocraftApp, menus};
use serde_json::json;

fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    menus::items::row(&menus::menu_rows(app), id).unwrap_or_else(|| panic!("missing {id}")).enabled
}

#[test]
fn pin_warp_holds_edits_until_commit_or_cancel() {
    for finish in ["commit", "cancel"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = app.ctx().clone();
        app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
        app.sync_views();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        let edits =
            ["edit.copy", "edit.paste", "edit.pasteSpecial.pasteInPlace", "edit.fill", "edit.puppetWarp", "edit.freeTransform", "edit.transform.rotate90Cw"];
        for id in edits {
            assert!(enabled(&app, id), "{id} before opening");
        }
        let search = enabled(&app, "edit.search");
        let toggle = enabled(&app, "edit.toggleLastState");
        menus::invoke(&mut app, &ctx, "edit.puppetWarp", json!({})).unwrap();
        for id in edits {
            assert!(!enabled(&app, id), "{id} while open");
            assert!(menus::invoke(&mut app, &ctx, id, json!({})).is_err(), "{id} refused");
        }
        assert_eq!(enabled(&app, "edit.search"), search);
        assert_eq!(enabled(&app, "edit.toggleLastState"), toggle);
        let layers = app.session.active().unwrap().doc.layers.len();
        for key in [
            "edit.freeTransform",
            "edit.freeTransformCopy",
            "edit.fillForeground",
            "edit.fillBackground",
            "edit.fillForegroundPreserve",
            "edit.fillBackgroundPreserve",
            "edit.fillHistory",
        ] {
            crate::shortcut_dispatch::dispatch(&mut app, &ctx, key);
            assert_eq!(crate::shortcut_dispatch::disabled_reason(&app, key), crate::enable_rules::PIN_WARP_FIRST, "{key}");
            assert!(app.ui.transform.is_none(), "{key} opened a transform box");
            assert_eq!(app.session.active().unwrap().doc.layers.len(), layers, "{key} changed the layer count");
        }
        let reason = crate::enable_rules::PIN_WARP_FIRST;
        assert_eq!(crate::shortcut_dispatch::disabled_reason(&app, "edit.copy"), reason);
        assert!(app.ui.status.ends_with(reason), "{}", app.ui.status);
        assert!(app.ui.transform.is_none());
        assert!(app.distort.puppet.is_some());
        menus::invoke(&mut app, &ctx, "edit.puppetWarp", json!({"ui": {finish: true}})).unwrap();
        assert!(app.distort.puppet.is_none());
        for id in edits {
            assert!(enabled(&app, id), "{id} after {finish}");
        }
    }
}

/// A greyed row swallows its key equivalent on macOS, so Cut, Copy and Paste give theirs up while the warp is open and
/// a focused options-bar field still gets the keys.
#[test]
fn clipboard_keys_reach_a_focused_field_during_a_pin_warp() {
    let (mut h, _transport) = crate::lifecycle_tests::app_harness(crate::Services::default(), 1);
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    let keyed = |app: &mut PhotocraftApp| {
        let bar = menus::native_menu::laid_out(app, &ctx).bar;
        ["edit.cut", "edit.copy", "edit.paste"].map(|id| bar.items().into_iter().find(|item| item.command.id == id).is_some_and(|item| item.shortcut.is_some()))
    };
    assert_eq!(keyed(app), [true; 3], "the keys before the warp");
    menus::invoke(app, &ctx, "edit.puppetWarp", json!({})).unwrap();
    assert_eq!(keyed(app), [false; 3], "the rows are greyed and give up their keys");
    menus::invoke(app, &ctx, "edit.puppetWarp", json!({"ui": {"cancel": true}})).unwrap();
    assert_eq!(keyed(app), [true; 3], "the keys are back after the warp");
}

#[test]
fn pin_warp_blocks_a_channel_box_before_it_can_drop_a_floating_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width":64,"height":64})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color":"#ff0000"})).unwrap();
    menus::invoke(&mut app, &ctx, "edit.puppetWarp", json!({})).unwrap();
    app.session.execute("select.rect", json!({"x":2,"y":2,"width":8,"height":8})).unwrap();
    app.session.execute("select.float", json!({"target":{"color":0},"dx":1})).unwrap();
    assert!(app.distort.puppet.is_some());
    assert!(crate::move_ui::floating_channel(&app).is_some());
    for id in ["edit.freeTransform", "edit.transform.warp"] {
        assert!(!enabled(&app, id));
        let err = menus::invoke(&mut app, &ctx, id, json!({})).unwrap_err();
        assert!(err.contains(crate::enable_rules::PIN_WARP_FIRST), "{err}");
        assert!(app.ui.transform.is_none());
        assert_eq!(crate::move_ui::floating_channel(&app).unwrap().offset, (1, 0));
    }
}
