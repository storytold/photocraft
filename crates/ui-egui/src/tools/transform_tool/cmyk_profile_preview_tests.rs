//! #28956: the open box shows a CMYK layer through the document's own profile, as the canvas does.

use serde_json::json;

use super::several_preview_stack_order_tests::{document_at, move_box, open_box, preview_points};
use crate::PhotocraftApp;

/// A point in each of the two colours, at least 8 px from every edge.
const POINTS: [(i32, i32); 2] = [(180, 100), (260, 180)];

/// The issue's document (`depth` bits, a red layer with a blue square) in `mode`, `profile` assigned.
fn document(mode: &str, depth: u32, profile: Option<&str>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut run = |command: &str, params| app.session.execute(command, params).unwrap();
    run("file.new", json!({"width": 400, "height": 300, "mode": mode, "depth": depth, "background": "transparent"}));
    run("select.rect", json!({"x": 100, "y": 75, "width": 200, "height": 150}));
    run("edit.fill", json!({"contents": "color", "color": "#c83c28"}));
    run("select.rect", json!({"x": 150, "y": 75, "width": 60, "height": 60}));
    run("edit.fill", json!({"contents": "color", "color": "#1e5adc"}));
    run("select.deselect", json!({}));
    if let Some(profile) = profile {
        run("edit.assignProfile", json!({ "profile": profile }));
    }
    app.sync_views();
    app
}

/// The box shows the document's colours, untouched and moved by 8 px.
fn assert_box_keeps_colours(app: &mut PhotocraftApp, what: &str) {
    let before = POINTS.map(|(x, y)| document_at(app, x, y));
    let close = |shown: &[[u8; 4]], when: &str| {
        for (a, b) in shown.iter().zip(&before) {
            assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 2), "{what}, {when}: {shown:?}, the canvas showed {before:?}");
        }
    };
    open_box(app);
    close(&preview_points(app, 1.0, &POINTS), "box open");
    move_box(app, 8.0, 0.0);
    close(&preview_points(app, 1.0, &POINTS.map(|(x, y)| (x + 8, y))), "moved");
}

#[test]
fn the_box_shows_a_layer_through_the_document_profile() {
    for depth in [8, 16] {
        let mut app = document("cmyk", depth, Some("coated-fogra39"));
        assert_box_keeps_colours(&mut app, &format!("CMYK/{depth} with a profile"));
    }
    for (mode, profile) in [("cmyk", None), ("rgb", Some("adobe-rgb-compat")), ("grayscale", Some("dot-gain-20-compat")), ("lab", None)] {
        assert_box_keeps_colours(&mut document(mode, 8, profile), &format!("{mode}, profile {profile:?}"));
    }
}

/// Selected pixels are lifted out of the layer into a surface of their own before they are read.
#[test]
fn the_box_shows_selected_pixels_through_the_document_profile() {
    let mut app = document("cmyk", 8, Some("coated-fogra39"));
    app.session.execute("select.rect", json!({"x": 160, "y": 80, "width": 120, "height": 120})).unwrap();
    assert_box_keeps_colours(&mut app, "selected pixels");
}
