//! #31862: Select and Mask with a selection and a targeted layer mask starts from the selection; the targeted mask
//! supplies the start only when there is no selection. `select.refineEdge` with `target: "mask"` is unchanged.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::select_mask_ui;

/// A 300 x 100 document with a mask over x 100..200 on the active layer, the mask targeted.
fn app_with_mask() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 300, "height": 100, "depth": 8})).unwrap();
    app.session.execute("select.rect", json!({"x": 100, "y": 10, "width": 100, "height": 50})).unwrap();
    app.session.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    // Revealing may or may not leave the selection standing; either way none is wanted here.
    let _ = app.session.execute("select.deselect", json!({}));
    app.ui.mask_target = true;
    app.sync_views();
    assert!(app.layer_mask_targeted());
    app
}

fn ui(app: &mut PhotocraftApp, v: Value) -> Value {
    let ctx = app.ctx().clone();
    crate::control::dialogs::workspace_ui(app, &ctx, "select.selectAndMask", &v).unwrap()
}

/// Opens the workspace and returns the pixels its preview starts from (the unedited selection it shows).
fn starting_pixels(app: &mut PhotocraftApp) -> u64 {
    select_mask_ui::open(app).unwrap();
    preview_pixels(app)
}

/// Opens the workspace through `select.selectAndMask` with `params`, as the entry points do.
fn starting_pixels_via_command(app: &mut PhotocraftApp, params: Value) -> u64 {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "select.selectAndMask", params).unwrap();
    preview_pixels(app)
}

fn preview_pixels(app: &mut PhotocraftApp) -> u64 {
    for _ in 0..3 {
        crate::canvas::testing::frame(app);
    }
    ui(app, json!({"waitPreview": true}));
    for _ in 0..2 {
        crate::canvas::testing::frame(app);
    }
    ui(app, json!({}))["selectedProxyPixels"].as_u64().unwrap()
}

#[test]
fn a_selection_wins_over_the_targeted_mask() {
    let mut app = app_with_mask();
    app.session.execute("select.rect", json!({"x": 20, "y": 10, "width": 50, "height": 50})).unwrap();
    assert_eq!(starting_pixels(&mut app), 50 * 50, "the 50 x 50 selection, not the 100 x 50 mask");
}

/// The entries that are about the mask (thumbnail double click, Refine Mask and Enhance, the Properties button) keep
/// the mask as the start with a selection standing; the Select menu's plain command starts from the selection.
#[test]
fn the_mask_entries_start_from_the_mask_with_a_selection() {
    let mut app = app_with_mask();
    app.session.execute("select.rect", json!({"x": 20, "y": 10, "width": 50, "height": 50})).unwrap();
    assert_eq!(starting_pixels_via_command(&mut app, select_mask_ui::on_mask_params()), 100 * 50, "the 100 x 50 mask");
}

#[test]
fn the_menu_command_starts_from_the_selection_with_a_targeted_mask() {
    let mut app = app_with_mask();
    app.session.execute("select.rect", json!({"x": 20, "y": 10, "width": 50, "height": 50})).unwrap();
    assert_eq!(starting_pixels_via_command(&mut app, json!({})), 50 * 50, "the 50 x 50 selection");
}

#[test]
fn the_targeted_mask_starts_the_workspace_without_a_selection() {
    let mut app = app_with_mask();
    assert_eq!(starting_pixels(&mut app), 100 * 50, "the 100 x 50 mask");
}
