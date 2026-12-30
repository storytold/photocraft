//! #29294: opening Warp on a smart object whose stored warp bounds have fractional corners
//! reads the unwarped source over those exact fractional bounds rather than rounding them to
//! whole pixels, so the preview texture matches `t.session.rect()` without a half-pixel offset.

use serde_json::json;

use super::super::*;

/// Smart object square translated by `(0.5, 0.5)` with a stored warp covering `[10.5, 10.5, 30.5, 30.5]`.
fn half_shifted_warped_app() -> (Box<PhotocraftApp>, [f64; 4]) {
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
    (app, rect)
}

#[test]
fn stored_warp_fractional_bounds_sample_symmetrically_without_half_pixel_shift() {
    let ctx = egui::Context::default();
    let (mut app, warp_rect) = half_shifted_warped_app();
    let st = app.session.active().unwrap();
    let before = photocraft_compose::flatten_to_surface(&st.doc, photocraft_color::PixelFormat::RGBA8, None).read_region(st.doc.bounds());

    begin_warp(&mut app, &ctx).unwrap();

    let session_rect = app.ui.transform.as_ref().unwrap().session.rect();
    let rect = [session_rect.x0, session_rect.y0, session_rect.x1, session_rect.y1];
    assert!(rect.iter().zip(warp_rect).all(|(a, b)| (a - b).abs() < 1e-6), "session rect {rect:?} should be the stored warp's {warp_rect:?}");

    let pv = app.transform_preview.as_ref().unwrap();
    let (image, _) = pv.textures.level_image(0).unwrap();
    let [tw, th] = image.size;
    let (aspect, rect_aspect) = (tw as f64 / th as f64, session_rect.width() / session_rect.height());
    assert!((aspect - rect_aspect).abs() < 0.1 * rect_aspect, "texture {tw}x{th} should match the session rect's aspect {rect_aspect}");
    // One texel per source pixel while the box fits the texture limit, so the edges stay apart from the interior.
    let max_side = ctx.input(|i| i.max_texture_side).max(1);
    let (w, h) = (session_rect.width().ceil() as usize, session_rect.height().ceil() as usize);
    let k = w.max(h).div_ceil(max_side).max(1);
    assert_eq!([tw, th], [w.div_ceil(k), h.div_ceil(k)], "texture {tw}x{th} should keep one texel per {k} source pixels of the {w}x{h} box");
    assert!(tw >= 3 && th >= 3, "texture {tw}x{th} has no texels between its edges");

    // The box is uniformly filled and every texel centre lies inside it: each texel reads the fill
    // colour, and the edge texels, though blended with the rim of the render, stay mostly covered
    // and match their opposite edge, so a half-pixel shift would show as one side fading out.
    let interior = image.pixels[(th / 2) * tw + tw / 2];
    assert!(interior.a() > 0, "the preview should show the layer");
    let (left, right) = (image.pixels[(th / 2) * tw].a(), image.pixels[(th / 2) * tw + (tw - 1)].a());
    let (top, bottom) = (image.pixels[tw / 2].a(), image.pixels[(th - 1) * tw + tw / 2].a());
    assert!(
        [left, right, top, bottom].iter().all(|a| u16::from(*a) * 2 > u16::from(interior.a())),
        "edge texels (left={left}, right={right}, top={top}, bottom={bottom}) should stay mostly covered, as the interior ({}) is",
        interior.a()
    );
    assert!(
        left.abs_diff(right) <= 1 && top.abs_diff(bottom) <= 1,
        "fractional box edges should align symmetrically (left={left}, right={right}, top={top}, bottom={bottom})"
    );
    let fill = interior.to_srgba_unmultiplied();
    assert!(
        image.pixels.iter().all(|p| p.to_srgba_unmultiplied().iter().zip(fill).take(3).all(|(a, b)| a.abs_diff(b) <= 4)),
        "every texel should read the uniform fill colour"
    );

    commit(&mut app);
    let st = app.session.active().unwrap();
    let after = photocraft_compose::flatten_to_surface(&st.doc, photocraft_color::PixelFormat::RGBA8, None).read_region(st.doc.bounds());
    assert_eq!(after, before, "confirming untouched fractional warp preserves rendered pixels");
}
