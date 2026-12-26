//! #29243: Undo in a session the Warp command opened never ends Warp mode.

use super::*;
use crate::menus::invoke;

const WARP: &str = "edit.transform.warp";

fn undo(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let _ = invoke(app, &ctx, "edit.undo", json!({}));
    settle(app);
}

fn bend(app: &mut PhotocraftApp) {
    let b = session_warp(app).warp.bounds;
    set_warp(app, Warp::preset(WarpStyle::Arc, 50.0, b));
    settle(app);
}

fn undo_enabled(app: &PhotocraftApp) -> Option<bool> {
    super::is_enabled(app, "edit.undo")
}

/// Opens Warp from the menu on the active layer and undoes one edit, then more often than there are steps.
fn check_undo_stays_in_warp(mut app: Box<PhotocraftApp>) {
    let ctx = app.ctx().clone();
    let steps = app.session.active().unwrap().history.past_len();
    invoke(&mut app, &ctx, WARP, json!({})).unwrap();
    // Before the first pass records the opening step, and after.
    undo(&mut app);
    let opened = session_warp(&app).warp.clone();
    assert_eq!(undo_enabled(&app), Some(false), "nothing to undo in the untouched Warp");
    bend(&mut app);
    assert_ne!(session_warp(&app).warp, opened);
    assert_eq!(undo_enabled(&app), Some(true));
    for _ in 0..3 {
        undo(&mut app);
        assert_eq!(session_warp(&app).warp, opened, "the untouched Warp stays open");
    }
    assert_eq!(undo_enabled(&app), Some(false));
    assert_eq!(app.session.active().unwrap().history.past_len(), steps, "the document's history is left alone");
    let _ = invoke(&mut app, &ctx, "edit.redo", json!({}));
    assert_ne!(session_warp(&app).warp, opened, "Redo still brings the edit back");
}

#[test]
fn undo_keeps_the_warp_the_menu_opened_on_a_pixel_layer() {
    check_undo_stays_in_warp(app_with_square(64, photocraft_geom::Rect::new(8, 8, 32, 32)));
}

#[test]
fn undo_keeps_the_stored_warp_the_menu_opened_on_a_smart_object() {
    let mut app = app_with_square(64, photocraft_geom::Rect::new(8, 8, 32, 32));
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("layer.smartObjects.warp", json!({"style": "cylinder", "values": [8, 32, 32, 8, 0.5, 0.5, 0.85], "rect": [8, 8, 32, 32]})).unwrap();
    check_undo_stays_in_warp(app);
}

/// Leaving Warp mode for the box is an edit of its own: Undo takes it back, and stops at the opened Warp again.
#[test]
fn undo_after_leaving_the_opened_warp_returns_to_it() {
    let mut app = app_with_square(64, photocraft_geom::Rect::new(8, 8, 32, 32));
    let ctx = app.ctx().clone();
    invoke(&mut app, &ctx, WARP, json!({})).unwrap();
    settle(&mut app);
    let (warp, quad) = (session_warp(&app).clone(), quad_of(open(&app)));
    leave_warp(&mut app);
    settle(&mut app);
    move_box(&mut app, 4.0, 0.0);
    settle(&mut app);
    for _ in 0..4 {
        undo(&mut app);
    }
    assert_eq!(session_warp(&app), &warp, "back in the opened Warp");
    assert_eq!(quad_of(open(&app)), quad, "the move of the box is undone");
}

/// Warp picked while a Free Transform box is open is a step of that session: Undo goes back to the box.
#[test]
fn undo_of_warp_switched_on_in_an_open_box_returns_to_the_box() {
    let mut app = app_with_square(64, photocraft_geom::Rect::new(8, 8, 32, 32));
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    invoke(&mut app, &ctx, WARP, json!({})).unwrap();
    settle(&mut app);
    assert_eq!(undo_enabled(&app), Some(true));
    undo(&mut app);
    assert!(open(&app).session.warp().is_none(), "the box is back");
}

/// An edit that comes before any settling pass is a step after the opening one: Undo takes back the edit only.
#[test]
fn undo_of_an_edit_made_before_the_first_pass_stays_in_the_opened_warp() {
    let mut app = app_with_square(64, photocraft_geom::Rect::new(8, 8, 32, 32));
    let ctx = app.ctx().clone();
    invoke(&mut app, &ctx, WARP, json!({})).unwrap();
    let opened = session_warp(&app).warp.clone();
    let b = opened.bounds;
    set_warp(&mut app, Warp::preset(WarpStyle::Arc, 50.0, b));
    assert_eq!(undo_enabled(&app), Some(true), "the edit can be undone");
    undo(&mut app);
    assert_eq!(session_warp(&app).warp, opened, "the edit is undone, the Warp stays open");
    assert_eq!(undo_enabled(&app), Some(false));
    undo(&mut app);
    assert_eq!(session_warp(&app).warp, opened, "the untouched Warp stays open");
}

/// A large layer's box is prepared in the background: the Warp it opens in is the menu's too.
#[test]
fn undo_keeps_the_warp_the_menu_opened_on_a_large_layer_prepared_in_the_background() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 4097, "height": 4096, "background": "transparent"})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint opposite corners", |doc, active| {
            let pixels = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for pixel in [photocraft_geom::Rect::new(0, 0, 1, 1), photocraft_geom::Rect::new(4096, 4095, 4097, 4096)] {
                pixels.fill_rect(pixel, &[1.0, 0.0, 0.0, 1.0]);
            }
            Ok(())
        })
        .unwrap();
    let ctx = app.ctx().clone();
    let mut out = ctx.run_ui(egui::RawInput { max_texture_side: Some(1024), ..Default::default() }, |_| {});
    out.textures_delta.clear();
    app.background_jobs = true;
    invoke(&mut app, &ctx, WARP, json!({})).unwrap();
    assert!(app.transform_preparing.is_some(), "the preview must be prepared asynchronously");
    land_jobs(&mut app);
    let opened = session_warp(&app).warp.clone();
    assert_eq!(undo_enabled(&app), Some(false), "nothing to undo in the untouched Warp");
    bend(&mut app);
    assert_eq!(undo_enabled(&app), Some(true));
    undo(&mut app);
    undo(&mut app);
    assert_eq!(session_warp(&app).warp, opened, "the untouched Warp stays open");
    assert_eq!(undo_enabled(&app), Some(false));
}
