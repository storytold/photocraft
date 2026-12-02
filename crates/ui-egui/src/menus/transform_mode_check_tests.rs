use serde_json::json;

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};

const MODES: [&str; 6] =
    ["edit.freeTransform", "edit.transform.scale", "edit.transform.rotate", "edit.transform.skew", "edit.transform.distort", "edit.transform.perspective"];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 24, "height": 24})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app
}

fn choose(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap();
}

fn assert_checked(app: &mut PhotocraftApp, wanted: Option<&str>) {
    let rows = crate::menus::menu_rows(app);
    for id in MODES {
        let row = crate::menus::row(&rows, id).unwrap();
        assert_eq!(row.kind.checked(), Some(wanted == Some(id)), "{id}");
    }
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new("ui.menu.list", json!({}));
    let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("expected menu list") };
    assert_eq!(reply["ok"], true);
    for id in MODES {
        let row = reply["result"].as_array().unwrap().iter().find(|row| row["id"] == id).unwrap();
        assert_eq!(row["checked"], wanted == Some(id), "listed {id}");
    }
}

#[test]
fn each_mode_stays_checked_after_commit_and_cancel() {
    for commit in [false, true] {
        let mut app = app();
        assert_checked(&mut app, None);
        for id in MODES {
            choose(&mut app, id);
            assert!(app.ui.transform.is_some());
            assert_checked(&mut app, Some(id));
            if commit {
                crate::transform_tool::commit(&mut app);
            } else {
                crate::transform_tool::cancel(&mut app);
            }
            assert!(app.ui.transform.is_none());
            assert_checked(&mut app, Some(id));
        }
    }
}

#[test]
fn switching_an_open_box_checks_only_the_new_mode() {
    let mut app = app();
    choose(&mut app, MODES[0]);
    let session = app.ui.transform.as_ref().unwrap().id;
    for id in MODES.into_iter().rev() {
        choose(&mut app, id);
        assert_eq!(app.ui.transform.as_ref().unwrap().id, session);
        assert_checked(&mut app, Some(id));
    }
}

#[test]
fn a_greyed_distort_keeps_its_check_on_a_type_layer() {
    let mut app = app();
    choose(&mut app, "edit.transform.distort");
    crate::transform_tool::cancel(&mut app);
    app.run("type.create", json!({"x": 4, "y": 24, "text": "Sample"})).unwrap();
    assert!(!crate::menus::is_enabled(&app, "edit.transform.distort"));
    assert_checked(&mut app, Some("edit.transform.distort"));
    let ctx = app.ctx().clone();
    assert!(crate::menus::invoke(&mut app, &ctx, "edit.transform.distort", json!({})).is_err());
    assert_checked(&mut app, Some("edit.transform.distort"));
}

#[test]
fn move_controls_check_free_transform_before_any_mode_is_used() {
    let mut app = app();
    app.ui.tool = crate::state::Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    app.ui.view.extras = true;
    assert_checked(&mut app, Some("edit.freeTransform"));
}

#[test]
fn warp_keeps_its_existing_check_rule() {
    let mut app = app();
    choose(&mut app, "edit.transform.warp");
    assert!(super::checked(&app, "edit.transform.warp").unwrap());
    crate::transform_tool::cancel(&mut app);
    assert!(!super::checked(&app, "edit.transform.warp").unwrap());
}

#[test]
fn menu_cache_follows_a_cancelled_mode_and_move_controls() {
    let mut app = app();
    let before = crate::menus::facts::key(&app);
    choose(&mut app, "edit.transform.skew");
    crate::transform_tool::cancel(&mut app);
    assert_ne!(crate::menus::facts::key(&app), before);
    let mut app = self::app();
    app.ui.tool = crate::state::Tool::Move;
    let before = crate::menus::facts::key(&app);
    app.ui.tool_options.move_show_transform = !app.ui.tool_options.move_show_transform;
    assert_ne!(crate::menus::facts::key(&app), before);
}
