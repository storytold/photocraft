//! #18178: the options bar's Select and Mask… button stays enabled with no selection, and opens
//! the workspace; since #31860 the Select menu is enabled in that state too.
use craft::ui::runtime::commands::CommandRef;
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

use super::{SELECT_AND_MASK, command_states};
use crate::PhotocraftApp;
use crate::Services;
use crate::state::Tool;

fn app_with_doc() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app
}

fn button_state_enabled(app: &PhotocraftApp) -> bool {
    command_states(app).into_iter().find(|(c, _)| *c == CommandRef::new(SELECT_AND_MASK)).is_some_and(|(_, s)| s.is_enabled())
}

#[test]
fn options_bar_select_and_mask_stays_enabled_without_a_selection() {
    let mut app = app_with_doc();
    assert!(app.session.active().unwrap().doc.selection.is_none());
    assert!(button_state_enabled(&app), "options bar publishes enabled with no selection");
    assert!(crate::menus::is_enabled(&app, SELECT_AND_MASK), "the Select menu is enabled with no selection too (#31860)");

    app.run("select.all", json!({})).unwrap();
    assert!(button_state_enabled(&app), "options bar stays enabled with a selection");
    assert!(crate::menus::is_enabled(&app, SELECT_AND_MASK), "Select menu follows refineEdge with a selection");
}

#[test]
fn options_bar_select_and_mask_opens_the_same_workspace_as_the_menu() {
    let mut app = app_with_doc();
    app.run("select.all", json!({})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, SELECT_AND_MASK, json!({})).unwrap();
    assert!(app.select_mask_target.is_some(), "button path opens Select and Mask via select.selectAndMask");
}

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::SingleRowMarquee;
        app
    });
    h.run_steps(8);
    h
}

#[test]
fn marquee_options_bar_button_is_live_without_a_selection() {
    let h = harness();
    assert!(h.state().session.active().unwrap().doc.selection.is_none());
    let button = h.get_by_role_and_label(egui::accesskit::Role::Button, "Select and Mask…");
    assert!(!button.accesskit_node().is_disabled(), "Single Row Marquee: button is enabled with no selection");
}

/// The review of #18178: an enabled button that only put a refusal in the status bar was not what the issue asks.
#[test]
fn clicking_the_marquee_button_without_a_selection_opens_the_workspace() {
    let mut h = harness();
    assert!(h.state().session.active().unwrap().doc.selection.is_none());
    assert!(crate::menus::is_enabled(h.state(), SELECT_AND_MASK), "the Select menu is enabled in this state (#31860)");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Select and Mask…").click();
    h.run_steps(8);
    assert!(h.state().select_mask_target.is_some(), "the workspace opened: {:?}", h.state().ui.status);
    assert!(!h.state().ui.status_error, "no refusal in the status bar: {:?}", h.state().ui.status);
}

/// Bitmap and Indexed Color documents with a selection: the shortcut and the menu refuse with the mode's reason, not the
/// generic one, and the workspace opener gives the same reason (#31864).
#[test]
fn unsupported_modes_keep_their_reason_in_the_shortcut_menu_and_workspace_refusals() {
    for mode in ["bitmap", "indexed"] {
        let mut app = app_with_doc();
        if mode == "bitmap" {
            app.run("image.mode.grayscale", json!({})).unwrap();
            app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
        } else {
            app.run("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
        }
        app.run("select.all", json!({})).unwrap();
        let ctx = app.ctx().clone();

        let reason = crate::shortcut_dispatch::disabled_reason(&app, SELECT_AND_MASK);
        assert!(reason.contains("Bitmap and Indexed Color"), "{mode}: {reason}");
        let menu = crate::menus::invoke(&mut app, &ctx, SELECT_AND_MASK, json!({})).unwrap_err();
        assert!(menu.contains("Bitmap and Indexed Color") && !menu.contains("needs a selection"), "{mode}: {menu}");
        let direct = crate::select_mask_ui::open(&mut app).unwrap_err();
        assert!(direct.contains("Bitmap and Indexed Color") && !direct.contains("needs a selection"), "{mode}: {direct}");
        assert!(app.select_mask_target.is_none(), "{mode}");
    }
}
