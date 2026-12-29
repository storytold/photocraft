//! #29294: opening Warp on a smart object whose stored warp bounds have fractional corners
//! reads the unwarped source over those exact fractional bounds rather than rounding them to
//! whole pixels, so the preview texture matches `t.session.rect()` without a half-pixel offset.

use serde_json::json;

use super::super::*;

/// Smart object square translated by `(0.5, 0.5)` with a stored warp covering `[10.5, 10.5, 30.5, 30.5]`.
fn half_shifted_warped_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#e04020"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("edit.transform", json!({"dx": 0.5, "dy": 0.5})).unwrap();
    let rect = [10.5, 10.5, 30.5, 30.5];
    let mut mesh = BezierMesh::identity(rect, 1, 1);
    mesh.points[5] = [mesh.points[5][0] - 0.5, mesh.points[5][1] - 0.5];
    mesh.points[6] = [mesh.points[6][0] + 0.5, mesh.points[6][1] - 0.5];
    mesh.points[9] = [mesh.points[9][0] - 0.5, mesh.points[9][1] + 0.5];
    mesh.points[10] = [mesh.points[10][0] + 0.5, mesh.points[10][1] + 0.5];
    app.run("edit.transform.warp", json!({"warp": Warp::custom(mesh, rect), "rect": rect})).unwrap();
    app
}

#[test]
fn stored_warp_fractional_bounds_sample_symmetrically_without_half_pixel_shift() {
    let ctx = egui::Context::default();
    let mut app = half_shifted_warped_app();
    let st = app.session.active().unwrap();
    let before = photocraft_compose::flatten_to_surface(&st.doc, photocraft_color::PixelFormat::RGBA8, None).read_region(st.doc.bounds());

    begin_warp(&mut app, &ctx).unwrap();

    let session_rect = app.ui.transform.as_ref().unwrap().session.rect();
    assert!((session_rect.x0 - 10.5).abs() < 1e-6 && (session_rect.y0 - 10.5).abs() < 1e-6, "unexpected session_rect: {session_rect:?}");

    let pv = app.transform_preview.as_ref().unwrap();
    let (image, _) = pv.textures.level_image(0).unwrap();
    let [tw, th] = image.size;
    assert_eq!((tw, th), (20, 20));
    let left_edge = image.pixels[10 * tw].a();
    let right_edge = image.pixels[10 * tw + (tw - 1)].a();
    let top_edge = image.pixels[10].a();
    let bottom_edge = image.pixels[(th - 1) * tw + 10].a();
    assert!(
        left_edge.abs_diff(right_edge) <= 1 && top_edge.abs_diff(bottom_edge) <= 1,
        "fractional box edges should align symmetrically (left={left_edge}, right={right_edge}, top={top_edge}, bottom={bottom_edge})"
    );

    commit(&mut app);
    let st = app.session.active().unwrap();
    let after = photocraft_compose::flatten_to_surface(&st.doc, photocraft_color::PixelFormat::RGBA8, None).read_region(st.doc.bounds());
    assert_eq!(after, before, "confirming untouched fractional warp preserves rendered pixels");
}
