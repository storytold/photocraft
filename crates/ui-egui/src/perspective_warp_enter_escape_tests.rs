//! #31072: Enter and Escape work in Perspective Warp from the moment it opens, before a corner was clicked.

use egui::{Key, Modifiers};
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;

/// Perspective Warp just opened on a painted layer of a 200 x 120 document.
fn warping() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 190, 110), &[0.2, 0.6, 0.9, 1.0]);
            Ok(())
        })
        .unwrap();
    testing::shown(&mut app);
    let ctx = app.ctx().clone();
    crate::distort_ui::menu(&mut app, &ctx, "edit.perspectiveWarp", &json!({})).unwrap().unwrap();
    testing::frame(&mut app);
    app
}

fn draw_plane(app: &mut PhotocraftApp) {
    testing::press(app, [40.0, 30.0], Modifiers::NONE);
    testing::move_to(app, [140.0, 90.0], Modifiers::NONE);
    testing::release(app, [140.0, 90.0], Modifiers::NONE);
    assert_eq!(planes(app), Some(1));
}

/// The planes of the open session; `None` once it ended.
fn planes(app: &PhotocraftApp) -> Option<usize> {
    app.distort.perspective.as_ref().map(|session| session.warp.planes().len())
}

/// The history steps and the layer's pixels.
fn document(app: &PhotocraftApp) -> (usize, Vec<f32>) {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let mut pixels = Vec::new();
    layer.surface().unwrap().read_region_into(st.doc.bounds(), &mut pixels);
    (st.history.past_len(), pixels)
}

#[test]
fn enter_and_escape_end_the_session_before_a_corner_was_clicked() {
    for key in [Key::Escape, Key::Enter] {
        for drawn in [false, true] {
            let mut app = warping();
            let before = document(&app);
            if drawn {
                draw_plane(&mut app);
            }
            testing::key(&mut app, key, Modifiers::NONE);
            assert_eq!(planes(&app), None, "{key:?}, a plane drawn: {drawn}");
            assert!(document(&app) == before, "{key:?}, a plane drawn: {drawn}: the layer and the history stay");
        }
    }
}

#[test]
fn escape_during_a_corner_drag_ends_the_drag_alone() {
    let mut app = warping();
    draw_plane(&mut app);
    let drawn = app.distort.perspective.as_ref().unwrap().warp.planes().to_vec();
    testing::press(&mut app, [40.0, 30.0], Modifiers::NONE);
    testing::move_to(&mut app, [60.0, 50.0], Modifiers::NONE);
    testing::key(&mut app, Key::Escape, Modifiers::NONE);
    testing::release(&mut app, [60.0, 50.0], Modifiers::NONE);
    assert_eq!(app.distort.perspective.as_ref().map(|session| session.warp.planes()), Some(&drawn[..]));
}
