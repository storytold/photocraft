//! #18535: Mesh defaults on and shares pin-warp Show Mesh; Edit Pins hides blur pins.

use egui::{Pos2, Rect, vec2};
use photocraft_geom::Rect as DocRect;
use serde_json::json;

use super::invoke;
use crate::PhotocraftApp;
use crate::blur_pins::{self, COMMAND};
use crate::menus::view_cmds::Show;
use crate::tools::puppet_ui::{self, begin, control};

fn paint_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 100, "height": 80, "depth": 8})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(DocRect::new(20, 30, 80, 50), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app
}

#[test]
fn mesh_defaults_on_and_edit_pins_defaults_on() {
    let show = Show::default();
    assert!(show.mesh);
    assert!(show.edit_pins);
}

#[test]
fn pin_warp_show_mesh_writes_view_show_mesh() {
    let mut app = paint_app();
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx, "edit.puppetWarp").unwrap();
    assert!(app.ui.view.show.mesh);
    assert!(app.distort.puppet.as_ref().unwrap().warp.show_mesh());

    control(&mut app, &json!({"showMesh": false})).unwrap();
    assert!(!app.ui.view.show.mesh);
    assert!(!app.distort.puppet.as_ref().unwrap().warp.show_mesh());
}

#[test]
fn begin_takes_view_show_mesh() {
    let mut app = paint_app();
    app.ui.view.show.mesh = false;
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx, "edit.puppetWarp").unwrap();
    assert!(!app.distort.puppet.as_ref().unwrap().warp.show_mesh());
}

#[test]
fn menu_mesh_reaches_an_open_pin_warp() {
    let mut app = paint_app();
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx, "edit.puppetWarp").unwrap();
    assert_eq!(invoke(&mut app, &ctx, "view.show.mesh", json!({})).unwrap(), json!(false));
    assert!(!app.ui.view.show.mesh);

    ctx.run_ui(Default::default(), |ui| puppet_ui::options_bar(&mut app, ui)).textures_delta.clear();
    assert!(!app.distort.puppet.as_ref().unwrap().warp.show_mesh());
}

#[test]
fn edit_pins_off_skips_blur_overlay() {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    crate::filter_dialog::open(&mut app, COMMAND).unwrap();
    assert!(app.framework.dialogs.get::<HostedParamDialog>().is_some());

    let ctx = app.ctx().clone();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    app.ui.view.extras = true;
    app.ui.view.show.edit_pins = false;
    assert!(!app.ui.view.shows(app.ui.view.show.edit_pins));
    // Gate returns before drawing; the dialog stays open with its fields untouched.
    ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| blur_pins::overlay(&mut app, ui, rect)).textures_delta.clear();
    assert!(app.framework.dialogs.get::<HostedParamDialog>().is_some());

    app.ui.view.show.edit_pins = true;
    assert!(app.ui.view.shows(app.ui.view.show.edit_pins));
}
