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
        crate::shortcut_dispatch::dispatch(&mut app, &ctx, "edit.freeTransform");
        assert!(app.ui.transform.is_none());
        assert!(app.distort.puppet.is_some());
        menus::invoke(&mut app, &ctx, "edit.puppetWarp", json!({"ui": {finish: true}})).unwrap();
        assert!(app.distort.puppet.is_none());
        for id in edits {
            assert!(enabled(&app, id), "{id} after {finish}");
        }
    }
}
