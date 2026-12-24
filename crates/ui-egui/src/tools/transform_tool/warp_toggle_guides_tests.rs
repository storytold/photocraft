//! #28970: Toggle Guides, in Warp's right-click menu and in Edit › Transform, swaps the guide options' Show Guides mode
//! between Always and the last other mode, and is greyed with no warp grid drawn.

use egui_kittest::kittest::{NodeT, Queryable};

use super::*;
use crate::canvas::document_display::active_view;
use crate::canvas_tool_menu::tests::{menu_row, right_click};
use crate::state::WarpGuideShow;

const TOGGLE: &str = "edit.transform.toggleWarpGuides";

fn warping() -> Box<PhotocraftApp> {
    let mut app = app_with_square(640, photocraft_geom::Rect::new(80, 80, 560, 560));
    let ctx = app.ctx().clone();
    begin_warp(&mut app, &ctx).unwrap();
    app
}

fn toggle(app: &mut PhotocraftApp) -> Result<serde_json::Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, TOGGLE, json!({}))
}

fn show(app: &PhotocraftApp) -> WarpGuideShow {
    app.ui.tool_options.warp_guides.show
}

/// Whether Edit › Transform › Toggle Guides is enabled, as the menu bar builds it.
fn enabled(app: &PhotocraftApp) -> bool {
    let rows = crate::menus::menu_rows(app);
    let row = crate::menus::row(&rows, TOGGLE).expect("Toggle Guides is in the menu");
    assert_eq!(row.path, ["Edit", "Transform"]);
    row.enabled
}

#[test]
fn the_right_click_row_swaps_always_and_the_other_mode() {
    let mut h = harness(warping(), egui::vec2(1400.0, 1200.0));
    h.run_steps(4);
    let mesh = &session_warp(h.state()).mesh;
    let (a, b) = (mesh.point(0, 0), mesh.point(3, 3));
    let at = active_view(h.state()).expect("a view").to_screen(a.midpoint(b));
    for want in [WarpGuideShow::Auto, WarpGuideShow::Always] {
        right_click(&mut h, at, egui::Modifiers::NONE);
        h.run_steps(2);
        let row = menu_row(&h, "Toggle Guides").expect("Toggle Guides in the Warp menu");
        assert!(!row.accesskit_node().is_disabled(), "enabled in Warp");
        row.click();
        h.run_steps(4);
        assert_eq!(show(h.state()), want);
    }
}

#[test]
fn never_picked_in_the_popup_is_what_the_toggle_goes_back_to() {
    let app = warping();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1800.0, 900.0)).build_ui_state(|ui, app| options_bar(app, ui), app);
    h.run_steps(4);
    h.get_by_label("Set warp guide line display options").click();
    h.run_steps(3);
    for row in ["Never Show Guides", "Always Show Guides"] {
        h.get_by_label(row).click();
        h.run_steps(3);
    }
    for want in [WarpGuideShow::Never, WarpGuideShow::Always, WarpGuideShow::Never] {
        toggle(h.state_mut()).unwrap();
        assert_eq!(show(h.state()), want);
    }
}

#[test]
fn toggling_guides_keeps_an_isolated_channel_warp_open() {
    let mut app = app_with_square(640, photocraft_geom::Rect::new(80, 80, 560, 560));
    app.run("channel.target", json!({"channel":"red"})).unwrap();
    let ctx = app.ctx().clone();
    begin_warp(&mut app, &ctx).unwrap();
    let target = open(&app).target.clone().unwrap();
    let before = show(&app);
    assert!(enabled(&app));
    toggle(&mut app).unwrap();
    assert_ne!(show(&app), before);
    assert_eq!(open(&app).target.as_ref(), Some(&target));
    assert!(photocraft_engine::channel_transform::locked(&app.session));
}

#[test]
fn edit_transform_greys_it_with_no_warp_open() {
    let mut app = warping();
    assert!(enabled(&app), "enabled in Warp");
    cancel(&mut app);
    assert!(!enabled(&app), "greyed with no box open");
    let before = show(&app);
    assert!(toggle(&mut app).is_err(), "refused, not a silent no-op");
    assert_eq!(show(&app), before);
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    assert!(!enabled(&app), "greyed in the box's own modes");
}

#[test]
fn edit_transform_greys_it_over_a_cylinder_warp() {
    let mut app = warping();
    let cylinder = cylinder_start(rect_of(open(&app)));
    set_warp(&mut app, cylinder);
    assert!(!enabled(&app), "greyed: a cylinder has no grid");
    let before = show(&app);
    assert!(toggle(&mut app).is_err(), "refused, not a silent change of the saved mode");
    assert_eq!(show(&app), before);
}

#[test]
fn edit_transform_greys_it_while_the_warp_commits_in_the_background() {
    let mut app = warping();
    app.transform_preview.as_mut().unwrap().committing = Some(JobId(u64::MAX));
    assert!(!enabled(&app), "greyed: the grid is hidden while the commit runs");
    let before = show(&app);
    assert!(toggle(&mut app).is_err(), "refused, not a silent change of the saved mode");
    assert_eq!(show(&app), before);
    app.transform_preview.as_mut().unwrap().committing = None;
    assert!(enabled(&app), "enabled again once no commit runs");
}

#[test]
fn edit_transform_greys_it_in_warp_over_type() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    app.run("type.create", json!({"x": 10, "y": 60, "text": "Hello"})).unwrap();
    let ctx = app.ctx().clone();
    begin_warp(&mut app, &ctx).unwrap();
    assert!(session_warp(&app).on_type, "Warp is open over type");
    assert!(!enabled(&app), "greyed: type has no grid");
    let before = show(&app);
    assert!(toggle(&mut app).is_err(), "refused, not a silent change of the saved mode");
    assert_eq!(show(&app), before);
}
