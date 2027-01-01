//! #31111: The Perspective Warp preview respects a linked layer mask, as the result does: the
//! preview hides what the mask hides (soft edges included), and layers without a mask look as
//! before.

use serde_json::json;

use crate::PhotocraftApp;

const W: i32 = 800;
const H: i32 = 600;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": W, "height": H, "background": "transparent"})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(200, 150, 600, 450), &[0.8, 0.2, 0.1, 1.0]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app
}

/// The active layer's id and its content bounds (the layer's pixels 200,150–600,450).
fn layer_info(app: &PhotocraftApp) -> (photocraft_doc::LayerId, photocraft_geom::Rect) {
    let st = app.session.active().unwrap();
    let id = st.active_layer.unwrap();
    let layer = st.doc.layer(id).unwrap();
    (id, layer.surface().unwrap().content_bounds())
}

/// Opens the Perspective Warp session with `begin` (the menu route).
fn begin(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::distort_ui::menu(app, &ctx, "edit.perspectiveWarp", &json!({})).unwrap().unwrap();
}

/// The texture `begin` put on the open session: its level-0 image and the session's layer id.
fn session_preview(app: &PhotocraftApp) -> (egui::ColorImage, photocraft_doc::LayerId) {
    let s = app.distort.perspective.as_ref().expect("the session opened with begin");
    let (image, _) = s.textures.level_image(0).expect("the preview texture of begin");
    (image.as_ref().clone(), s.layer)
}

/// Adds a linked pixel mask over the active layer, revealed in `x0..x1` rows 150..450 (with soft
/// 20 px edges at both sides when `soft`).
fn add_mask(app: &mut PhotocraftApp, x0: i32, x1: i32, soft: bool) {
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("mask", |doc, _| {
            let mask = doc.layer_mut(id).unwrap().mask.as_mut().unwrap();
            mask.linked = true;
            for y in 0..H {
                for x in 0..W {
                    let v = if x < x0 || x >= x1 {
                        0.0
                    } else if soft && x < x0 + 20 {
                        (x - x0) as f32 / 20.0
                    } else if soft && x >= x1 - 20 {
                        (x1 - 1 - x) as f32 / 20.0
                    } else {
                        1.0
                    };
                    mask.surface.write_pixel(x, y, &[v]);
                }
            }
            Ok(())
        })
        .unwrap();
}

/// The preview's alpha at document pixel `(x, y)`.
fn alpha(image: &egui::ColorImage, x: i32, y: i32, origin: (i32, i32)) -> u8 {
    let (ox, oy) = (x - origin.0, y - origin.1);
    let [w, h] = image.size;
    assert!(ox >= 0 && oy >= 0 && ox < w as i32 && oy < h as i32, "({x},{y}) outside the preview {w}x{h}");
    image.pixels[(oy as usize) * w + ox as usize].a()
}

/// The committed result's alpha at `(x, y)`, via the compositor's render of the layer alone.
fn result_alpha(app: &PhotocraftApp, id: photocraft_doc::LayerId, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(id).unwrap();
    let buf = photocraft_compose::render_layer_in(&st.doc, layer, photocraft_geom::Rect::new(x, y, x + 1, y + 1));
    buf.px.first().map_or(0.0, |p| p[3])
}

#[test]
fn the_preview_hides_what_a_linked_mask_hides_as_the_committed_result_does() {
    let mut app = app();
    add_mask(&mut app, 200, 400, false);
    let (id, bounds) = layer_info(&app);
    begin(&mut app);
    let (image, preview_id) = session_preview(&app);
    let origin = (bounds.x0, bounds.y0);
    assert_eq!(preview_id, id);
    assert!(alpha(&image, 250, 200, origin) > 200, "shown inside the mask");
    assert_eq!(alpha(&image, 450, 200, origin), 0, "the mask hides x 400..600 in the preview");
    assert_eq!(alpha(&image, 599, 449, origin), 0, "and up to the layer's right edge");

    // The committed result with the same mask hides the same part (it's the compositor's render
    // of the layer; an identity plane keeps the layer as it is).
    assert!(result_alpha(&app, id, 250, 200) > 0.7, "the result shows inside the mask");
    assert_eq!(result_alpha(&app, id, 450, 200), 0.0, "the result hides x 400..600");
}

#[test]
fn soft_mask_edges_stay_soft_in_the_preview() {
    let mut app = app();
    add_mask(&mut app, 200, 400, true);
    let (_, bounds) = layer_info(&app);
    begin(&mut app);
    let (image, _) = session_preview(&app);
    let origin = (bounds.x0, bounds.y0);
    let edge = alpha(&image, 210, 200, origin);
    let inside = alpha(&image, 300, 200, origin);
    assert!(edge > 0 && edge < inside, "a soft mask edge gives a partial alpha in the preview: {edge} vs {inside}");
}

#[test]
fn a_feather_at_the_layers_edge_is_blurred_with_the_mask_outside_it_as_in_the_result() {
    let mut app = app();
    // The mask hides everything left of the layer's pixels (x 200), which it shows.
    add_mask(&mut app, 200, W, false);
    let (id, bounds) = layer_info(&app);
    app.session
        .edit("feather", |doc, _| {
            doc.layer_mut(id).unwrap().mask.as_mut().unwrap().feather = 20.0;
            Ok(())
        })
        .unwrap();
    begin(&mut app);
    let (image, _) = session_preview(&app);
    let origin = (bounds.x0, bounds.y0);
    let edge = alpha(&image, 200, 300, origin);
    let inside = alpha(&image, 300, 300, origin);
    assert!(edge < inside, "the feather fades the layer in at its edge, as the result does: {edge} vs {inside}");
    let want = result_alpha(&app, id, 200, 300) * 255.0;
    assert!((f32::from(edge) - want).abs() <= 2.0, "the preview edge {edge} matches the result {want}");
}

#[test]
fn a_smart_objects_preview_keeps_its_mask_out_as_the_commit_leaves_the_mask_in_place() {
    let mut app = app();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    add_mask(&mut app, 200, 400, false);
    let (_, bounds) = layer_info(&app);
    let origin = (bounds.x0, bounds.y0);
    let ctx = app.ctx().clone();
    crate::distort_ui::menu(&mut app, &ctx, "layer.smartObjects.perspectiveWarp", &json!({})).unwrap().unwrap();
    // Layout leaves the picture where it is: the mask hides x 400..600 at its own place.
    let (image, _) = session_preview(&app);
    assert_eq!(alpha(&image, 250, 200, origin), 255, "shown where the mask shows");
    assert_eq!(alpha(&image, 450, 200, origin), 0, "hidden where the mask hides, in Layout");

    // Warp moves the picture 100 px left under the stationary mask (x 200..400).
    let src = json!([[200.0, 150.0], [600.0, 150.0], [600.0, 450.0], [200.0, 450.0]]);
    let dst = json!([[100.0, 150.0], [500.0, 150.0], [500.0, 450.0], [100.0, 450.0]]);
    crate::tools::perspective_ui::control(&mut app, &json!({"planes": [{"src": src, "dst": dst}]})).unwrap();
    crate::tools::perspective_ui::control(&mut app, &json!({"mode": "warp"})).unwrap();
    crate::tools::perspective_ui::refresh_stationary(&mut app);
    let (image, _) = session_preview(&app);
    assert_eq!(alpha(&image, 450, 200, origin), 255, "source 450 lands at 350, where the mask shows");
    assert_eq!(alpha(&image, 350, 200, origin), 255, "source 350 lands at 250, where the mask shows");
    assert_eq!(alpha(&image, 520, 200, origin), 0, "source 520 lands at 420, where the mask hides");
    assert_eq!(alpha(&image, 250, 200, origin), 0, "source 250 lands at 150, outside the mask");

    // Back in Layout the picture is where it was, hidden as before.
    crate::tools::perspective_ui::control(&mut app, &json!({"mode": "layout"})).unwrap();
    crate::tools::perspective_ui::refresh_stationary(&mut app);
    let (image, _) = session_preview(&app);
    assert_eq!(alpha(&image, 450, 200, origin), 0, "hidden again in Layout");
    assert_eq!(alpha(&image, 250, 200, origin), 255);
}

#[test]
fn a_smart_objects_last_texel_of_an_odd_wide_layer_is_masked_inside_its_own_frame() {
    // 2049 px wide: the preview takes every 2nd pixel, so its last texel covers only x=2048.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 2100, "height": 64, "background": "transparent"})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 2049, 8), &[0.8, 0.2, 0.1, 1.0]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("mask", |doc, _| {
            let mask = doc.layer_mut(id).unwrap().mask.as_mut().unwrap();
            for y in 0..8 {
                for x in 2049..2100 {
                    mask.surface.write_pixel(x, y, &[0.0]);
                }
            }
            Ok(())
        })
        .unwrap();
    let (_, bounds) = layer_info(&app);
    assert_eq!((bounds.width(), bounds.x0), (2049, 0));
    let ctx = app.ctx().clone();
    crate::distort_ui::menu(&mut app, &ctx, "layer.smartObjects.perspectiveWarp", &json!({})).unwrap().unwrap();
    let (image, _) = session_preview(&app);
    assert_eq!(image.size[0], 1025, "the preview has a partial last texel");
    assert_eq!(image.pixels[image.size[0] - 1].a(), 255, "the last texel shows x=2048, which the mask shows");
    assert_eq!(image.pixels[0].a(), 255);
}

#[test]
fn a_smart_object_without_a_mask_keeps_the_plain_preview() {
    let mut app = app();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let (_, bounds) = layer_info(&app);
    let ctx = app.ctx().clone();
    crate::distort_ui::menu(&mut app, &ctx, "layer.smartObjects.perspectiveWarp", &json!({})).unwrap().unwrap();
    let (image, _) = session_preview(&app);
    assert_eq!(alpha(&image, 450, 200, (bounds.x0, bounds.y0)), 255);
}

#[test]
fn a_feather_blurs_only_the_mask_inside_the_document_where_the_layer_crosses_its_edge() {
    let mut app = app();
    // The layer reaches 64 px left of the document; the mask hides the document and shows what is left of it.
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(-64, 150, 64, 450), &[0.8, 0.2, 0.1, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("mask", |doc, _| {
            let mask = doc.layer_mut(id).unwrap().mask.as_mut().unwrap();
            mask.linked = true;
            mask.feather = 20.0;
            for y in 100..500 {
                for x in 0..W {
                    mask.surface.write_pixel(x, y, &[0.0]);
                }
            }
            Ok(())
        })
        .unwrap();
    let bounds = app.session.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds();
    assert!(bounds.x0 < 0, "the layer reaches past the document's left edge");
    begin(&mut app);
    let (image, _) = session_preview(&app);
    let origin = (bounds.x0, bounds.y0);
    for x in [0, 5, 30] {
        let want = result_alpha(&app, id, x, 300) * 255.0;
        let got = alpha(&image, x, 300, origin);
        assert!((f32::from(got) - want).abs() <= 2.0, "the visible edge at x={x}: the preview {got} matches the result {want}");
    }
    assert_eq!(alpha(&image, 5, 300, origin), 0, "the mask hides the document's edge; the white beyond it is not blurred in");
}

#[test]
fn a_layer_without_a_mask_looks_as_before() {
    let mut app = app();
    let (id, bounds) = layer_info(&app);
    begin(&mut app);
    let (image, preview_id) = session_preview(&app);
    assert_eq!(preview_id, id);
    assert_eq!(alpha(&image, 250, 200, (bounds.x0, bounds.y0)), 255, "no mask, no hiding");
    assert_eq!(alpha(&image, 599, 449, (bounds.x0, bounds.y0)), 255);
    let layer = app.session.active().unwrap().doc.layer(id).unwrap();
    let plain = crate::distort_ui::surface_image(layer.surface().unwrap(), bounds, 2048);
    assert_eq!(plain.size, image.size);
    assert!(plain.pixels == image.pixels, "the masked variant with no mask is the old surface_image");
}

#[test]
fn an_unlinked_or_disabled_mask_is_not_applied_to_the_preview() {
    let mut app = app();
    add_mask(&mut app, 200, 400, false);
    let (id, bounds) = layer_info(&app);
    let origin = (bounds.x0, bounds.y0);
    app.session
        .edit("unlinked", |doc, _| {
            doc.layer_mut(id).unwrap().mask.as_mut().unwrap().linked = false;
            Ok(())
        })
        .unwrap();
    begin(&mut app);
    let (image, _) = session_preview(&app);
    assert_eq!(alpha(&image, 450, 200, origin), 255, "an unlinked mask stays in place, not on the moved pixels");
    app.distort.perspective = None;
    app.session
        .edit("disabled", |doc, _| {
            doc.layer_mut(id).unwrap().mask.as_mut().unwrap().enabled = false;
            Ok(())
        })
        .unwrap();
    begin(&mut app);
    let (image, _) = session_preview(&app);
    assert_eq!(alpha(&image, 450, 200, origin), 255, "a disabled mask hides nothing");
}

#[test]
fn a_warped_masked_preview_matches_the_committed_result_where_the_mask_hides() {
    let mut app = app();
    add_mask(&mut app, 200, 400, false);
    let (id, bounds) = layer_info(&app);
    begin(&mut app);
    let (image, preview_id) = session_preview(&app);
    assert_eq!(preview_id, id);
    let src = json!([[200.0, 150.0], [600.0, 150.0], [600.0, 450.0], [200.0, 450.0]]);
    // A translation of the whole layer by (-25, -15) through Perspective Warp.
    let dst = json!([[175.0, 135.0], [575.0, 135.0], [575.0, 435.0], [175.0, 435.0]]);
    crate::tools::perspective_ui::control(&mut app, &json!({"planes": [{"src": src, "dst": dst}], "mode": "warp"})).unwrap();
    crate::tools::perspective_ui::commit(&mut app);
    assert!(app.distort.perspective.is_none(), "the commit ended the session");
    // The visible part moved by (-25, -15): source 250,200 -> 225,185.
    assert!(result_alpha(&app, id, 225, 185) > 0.7, "the visible part is warped in the result");
    // The hidden part (source x >= 400 -> target x >= 375) stays hidden in the result.
    assert_eq!(result_alpha(&app, id, 450, 185), 0.0, "the hidden part stays hidden after the commit");
    // And the preview texture had no alpha there either.
    assert_eq!(alpha(&image, 450, 200, (bounds.x0, bounds.y0)), 0, "the preview hides it too");
}

#[test]
fn a_corner_drag_on_a_large_masked_smart_object_builds_the_coarse_texture_and_the_full_one_when_it_holds_still() {
    // 1200 px wide: the full preview is 1200 texels, the coarse one every 3rd pixel (400 texels).
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 1300, "height": 64, "background": "transparent"})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 1200, 8), &[0.8, 0.2, 0.1, 1.0]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("mask", |doc, _| {
            let mask = doc.layer_mut(id).unwrap().mask.as_mut().unwrap();
            for y in 0..8 {
                for x in 600..1300 {
                    mask.surface.write_pixel(x, y, &[0.0]);
                }
            }
            Ok(())
        })
        .unwrap();
    let ctx = app.ctx().clone();
    crate::distort_ui::menu(&mut app, &ctx, "layer.smartObjects.perspectiveWarp", &json!({})).unwrap().unwrap();
    assert_eq!(session_preview(&app).0.size[0], 1200, "begin builds the full texture");
    assert!(!crate::tools::perspective_ui::refresh_stationary(&mut app), "nothing changed, nothing to rebuild");

    // The picture moves 100 px right under the stationary mask (x 0..600).
    let plane = |dx: f64| {
        let src = json!([[0.0, 0.0], [1200.0, 0.0], [1200.0, 8.0], [0.0, 8.0]]);
        let dst = json!([[dx, 0.0], [1200.0 + dx, 0.0], [1200.0 + dx, 8.0], [dx, 8.0]]);
        json!({"planes": [{"src": src, "dst": dst}]})
    };
    let warp = json!({"mode": "warp"});
    crate::tools::perspective_ui::control(&mut app, &plane(100.0)).unwrap();
    crate::tools::perspective_ui::control(&mut app, &warp).unwrap();
    assert!(crate::tools::perspective_ui::refresh_stationary(&mut app), "the frame the planes changed: coarse, the full texture is still to come");
    assert_eq!(session_preview(&app).0.size[0], 400, "the drag frame uploads the coarse texture");
    // The drag goes on: the next change is coarse again.
    crate::tools::perspective_ui::control(&mut app, &plane(120.0)).unwrap();
    assert!(crate::tools::perspective_ui::refresh_stationary(&mut app));
    assert_eq!(session_preview(&app).0.size[0], 400);
    // It holds still: the full texture, masked where the pixels land.
    crate::tools::perspective_ui::control(&mut app, &plane(100.0)).unwrap();
    assert!(crate::tools::perspective_ui::refresh_stationary(&mut app));
    assert!(!crate::tools::perspective_ui::refresh_stationary(&mut app), "the full texture is built");
    let (image, _) = session_preview(&app);
    assert_eq!(image.size[0], 1200);
    assert_eq!(alpha(&image, 450, 4, (0, 0)), 255, "source 450 lands at 550, where the mask shows");
    assert_eq!(alpha(&image, 520, 4, (0, 0)), 0, "source 520 lands at 620, where the mask hides");
    assert!(!crate::tools::perspective_ui::refresh_stationary(&mut app), "and it stays built");
}
