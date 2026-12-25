use super::{app_with_square, begin, cancel, commit, move_box, open, quad_of};
use crate::PhotocraftApp;
use photocraft_doc::{LayerContent, LayerId, SmartObject};
use photocraft_geom::Rect;
use serde_json::json;

fn convert_and_blur(app: &mut PhotocraftApp) -> LayerId {
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("filter.blur.gaussianBlur", json!({"radius": 2.0})).unwrap();
    app.session.active().unwrap().active_layer.unwrap()
}

fn smart(app: &PhotocraftApp, id: LayerId) -> &SmartObject {
    let LayerContent::Smart(smart) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("expected a Smart Object") };
    smart
}

fn cached_alpha(app: &PhotocraftApp, id: LayerId, [x, y]: [i32; 2]) -> f32 {
    smart(app, id).cache.as_ref().unwrap().rgba(x, y)[3]
}

fn preview_color(app: &PhotocraftApp, [x, y]: [i32; 2]) -> egui::Color32 {
    let t = open(app);
    let preview = app.transform_preview.as_ref().unwrap();
    let (left, top) = match (t.placed, preview.several.as_ref()) {
        (Some(p), _) => (p.frame.x0 as i32, p.frame.y0 as i32),
        (_, Some(s)) => (s.rect.x0, s.rect.y0),
        _ => {
            let frame = t.session.rect();
            (frame.x0 as i32, frame.y0 as i32)
        }
    };
    let (image, _) = preview.textures.level_image(0).unwrap();
    let (x, y) = (x - left, y - top);
    if x < 0 || y < 0 || x as usize >= image.size[0] || y as usize >= image.size[1] {
        return egui::Color32::TRANSPARENT;
    }
    image.pixels[y as usize * image.size[0] + x as usize]
}

#[test]
fn a_filtered_smart_object_previews_sharp_and_stays_filtered_on_cancel_and_commit() {
    let mut app = app_with_square(80, Rect::new(16, 16, 40, 40));
    app.background_jobs = false;
    let id = convert_and_blur(&mut app);
    let state = app.session.active().unwrap();
    let doc = state.doc.clone();
    let original = smart(&app, id).smart_filters.clone();
    let history = state.history.past_len();
    let blur = cached_alpha(&app, id, [16, 26]);
    assert!(blur > 0.0 && blur < 0.95, "the committed edge is blurred");

    let expected_quad = photocraft_engine::smart_cmds::placed_box(&doc, doc.layer(id).unwrap()).unwrap().1;
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    assert_eq!(quad_of(open(&app)), expected_quad);
    assert_eq!(preview_color(&app, [16, 26]), egui::Color32::RED);
    assert_eq!(preview_color(&app, [15, 26]).a(), 0, "no blur extends outside the source");
    move_box(&mut app, 12.0, 0.0);
    cancel(&mut app);
    assert!(std::sync::Arc::ptr_eq(&app.session.active().unwrap().doc, &doc));
    assert_eq!(app.session.active().unwrap().history.past_len(), history);

    begin(&mut app, &ctx).unwrap();
    move_box(&mut app, 12.0, 0.0);
    commit(&mut app);
    assert!(app.ui.transform.is_none());
    assert_eq!(smart(&app, id).smart_filters, original);
    assert!((cached_alpha(&app, id, [28, 26]) - blur).abs() < 0.02, "the same blur follows the object");
    assert_eq!(app.session.active().unwrap().history.past_len(), history + 1);
}

#[test]
fn several_layers_use_unfiltered_pixels_for_each_smart_object() {
    let mut app = app_with_square(80, Rect::new(8, 12, 26, 36));
    let red = convert_and_blur(&mut app);
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(44, 12, 62, 36), &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let blue = convert_and_blur(&mut app);
    assert!(cached_alpha(&app, red, [8, 20]) < 0.95);
    assert!(cached_alpha(&app, blue, [44, 20]) < 0.95);
    app.session.execute("layer.select", json!({"layer": red.0, "mode": "add"})).unwrap();

    app.background_jobs = true;
    let ctx = app.ctx().clone();
    assert_eq!(super::begin_warp(&mut app, &ctx).unwrap_err(), super::WARP_ONE_LAYER);
    assert!(app.transform_preparing.is_none() && app.ui.transform.is_none());
    begin(&mut app, &ctx).unwrap();
    assert!(app.transform_preparing.is_some(), "filtered layers are composited on a worker");
    assert!(app.ui.transform.is_none());
    super::land_jobs(&mut app);
    assert_eq!(preview_color(&app, [8, 20]), egui::Color32::RED);
    assert_eq!(preview_color(&app, [44, 20]), egui::Color32::BLUE);
    assert_eq!(preview_color(&app, [43, 20]).a(), 0);
    cancel(&mut app);
    assert!(cached_alpha(&app, red, [8, 20]) < 0.95);
    assert!(cached_alpha(&app, blue, [44, 20]) < 0.95);
}

/// A Frame press over several filtered Smart Objects renders every source unfiltered: with workers
/// it waits for one, as the command does, rather than compositing them on the UI thread.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_frame_press_over_several_filtered_layers_prepares_on_a_worker() {
    let mut app = app_with_square(80, Rect::new(8, 12, 26, 36));
    let red = convert_and_blur(&mut app);
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(44, 12, 62, 36), &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    convert_and_blur(&mut app);
    app.session.execute("layer.select", json!({"layer": red.0, "mode": "add"})).unwrap();
    app.background_jobs = true;
    app.ui.tool = crate::state::Tool::Frame;
    let ctx = app.ctx().clone();
    super::super::begin_from_frame(&mut app, &ctx).unwrap();
    assert!(app.transform_preparing.is_some(), "the unfiltered sources are composited on a worker");
    assert!(app.ui.transform.is_none() && !app.ui.frame_tool.auto_transform, "no box during the press, so none commits on release");
    super::land_jobs(&mut app);
    assert!(app.ui.transform.is_some(), "the box opens when the worker lands");
    cancel(&mut app);
}

#[test]
fn several_layers_with_empty_filtered_caches_open_on_their_sources() {
    let mut app = app_with_square(80, Rect::new(8, 12, 26, 36));
    let red = convert_and_blur(&mut app);
    app.session.execute("filter.other.offset", json!({"horizontal": 80, "undefinedAreas": "transparent"})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(44, 12, 62, 36), &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let blue = convert_and_blur(&mut app);
    app.session.execute("filter.other.offset", json!({"horizontal": 80, "undefinedAreas": "transparent"})).unwrap();
    assert!([red, blue].iter().all(|id| smart(&app, *id).cache.as_ref().unwrap().content_bounds().is_empty()));
    app.session.execute("layer.select", json!({"layer": red.0, "mode": "add"})).unwrap();

    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    assert!(open(&app).session.homography().is_some());
    assert_eq!(preview_color(&app, [8, 20]), egui::Color32::RED);
    assert_eq!(preview_color(&app, [44, 20]), egui::Color32::BLUE);
}

#[test]
fn a_frame_content_press_uses_the_cached_preview() {
    let mut app = app_with_square(80, Rect::new(16, 16, 40, 40));
    let id = convert_and_blur(&mut app);
    let blur = cached_alpha(&app, id, [16, 26]);
    assert!(blur > 0.0 && blur < 0.95);
    app.ui.tool = crate::state::Tool::Frame;
    let ctx = app.ctx().clone();
    super::super::begin_from_frame(&mut app, &ctx).unwrap();

    assert!(app.ui.transform.is_some(), "the press has a box before returning");
    assert!((f32::from(preview_color(&app, [16, 26]).a()) / 255.0 - blur).abs() < 0.02);
}

#[test]
fn a_filter_that_offsets_the_layer_does_not_crop_the_source_preview() {
    let mut app = app_with_square(128, Rect::new(16, 16, 36, 36));
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("filter.other.offset", json!({"horizontal": 40, "undefinedAreas": "transparent"})).unwrap();
    assert_eq!(cached_alpha(&app, id, [20, 26]), 0.0, "the filter moved the source away");

    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    assert_eq!(preview_color(&app, [20, 26]), egui::Color32::RED);
    assert_eq!(preview_color(&app, [60, 26]).a(), 0, "the preview skips the offset");
}

#[test]
fn a_missing_link_retains_its_last_rendering_during_preview() {
    let mut app = app_with_square(80, Rect::new(16, 16, 40, 40));
    let id = convert_and_blur(&mut app);
    app.session
        .edit("missing source fixture", |doc, _| {
            let LayerContent::Smart(smart) = &mut doc.layer_mut(id).unwrap().content else { panic!("expected a Smart Object") };
            smart.source = photocraft_doc::SmartSource::Linked { path: "unavailable-transform-preview-source.psd".into() };
            Ok(())
        })
        .unwrap();
    let blur = cached_alpha(&app, id, [16, 26]);
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    assert!((f32::from(preview_color(&app, [16, 26]).a()) / 255.0 - blur).abs() < 0.02);
    cancel(&mut app);
    assert!(!smart(&app, id).smart_filters.is_empty());
}

#[test]
fn a_filter_that_moves_all_pixels_off_canvas_still_has_a_preview() {
    let mut app = app_with_square(80, Rect::new(16, 16, 36, 36));
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("filter.other.offset", json!({"horizontal": 80, "undefinedAreas": "transparent"})).unwrap();
    assert!(smart(&app, id).cache.as_ref().unwrap().content_bounds().is_empty());

    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    assert_eq!(preview_color(&app, [20, 26]), egui::Color32::RED);
}

#[test]
fn a_framed_smart_object_keeps_its_box_when_the_preview_uses_smaller_bounds() {
    let mut app = app_with_square(80, Rect::new(16, 16, 40, 40));
    let id = convert_and_blur(&mut app);
    let frame = photocraft_doc::Frame {
        path: photocraft_doc::Path::new(vec![photocraft_doc::Subpath::polygon(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)])]),
        transform: photocraft_geom::Affine { m: [48.0, 0.0, 0.0, 48.0, 8.0, 8.0] },
        stroke: None,
    };
    app.session
        .edit("frame fixture", |doc, _| {
            doc.layer_mut(id).unwrap().frame = Some(Box::new(frame));
            Ok(())
        })
        .unwrap();

    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    let texture_quad =
        |app: &PhotocraftApp| super::super::draw::texture_quad(open(app), app.transform_preview.as_ref().unwrap()).map(|p| [p.x.round(), p.y.round()]);
    assert_eq!(quad_of(open(&app)), [[8.0, 8.0], [56.0, 8.0], [56.0, 56.0], [8.0, 56.0]]);
    assert_eq!(texture_quad(&app), [[16.0, 16.0], [40.0, 16.0], [40.0, 40.0], [16.0, 40.0]]);
    move_box(&mut app, 10.0, 5.0);
    assert_eq!(texture_quad(&app), [[26.0, 21.0], [50.0, 21.0], [50.0, 45.0], [26.0, 45.0]]);
    cancel(&mut app);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_large_source_with_a_small_filtered_cache_prepares_in_background() {
    let mut app = app_with_square(80, Rect::new(16, 16, 40, 40));
    let id = convert_and_blur(&mut app);
    app.session
        .edit("small filtered cache fixture", |doc, _| {
            let LayerContent::Smart(smart) = &mut doc.layer_mut(id).unwrap().content else { panic!("expected a Smart Object") };
            smart.transform = smart.transform.mul(&photocraft_geom::Affine::scale(192.0));
            Ok(())
        })
        .unwrap();
    app.background_jobs = true;

    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    assert!(app.ui.transform.is_none(), "the large preview opens when its worker completes");
    let job = app.transform_preparing.as_ref().expect("preparing the moving pixels").job;
    app.session.cancel_job(job);
    super::land_jobs(&mut app);
    assert!(app.transform_preparing.is_none());
}

#[test]
fn warp_started_from_controls_uses_the_unfiltered_texture_frame() {
    let mut app = app_with_square(128, Rect::new(16, 16, 36, 36));
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("filter.other.offset", json!({"horizontal": 40, "undefinedAreas": "transparent"})).unwrap();
    let ctx = app.ctx().clone();
    super::begin_from_controls(&mut app, &ctx).unwrap();
    super::begin_warp(&mut app, &ctx).unwrap();
    super::super::preview::finish_preview(&mut app, &ctx, true);
    let frame = open(&app).placed.unwrap().frame;
    assert_eq!(super::session_warp(&app).warp.bounds, [frame.x0, frame.y0, frame.x1, frame.y1]);
    assert_eq!(preview_color(&app, [20, 26]), egui::Color32::RED);
}

/// Warp's texels of a filtered smart object with an unlinked mask are the box's unfiltered ones with the mask applied,
/// over the same frame: not the filtered result read again.
#[test]
fn warp_keeps_the_unfiltered_pixels_of_a_smart_object_with_an_unlinked_mask() {
    let mut app = app_with_square(128, Rect::new(16, 16, 36, 36));
    app.background_jobs = false;
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("filter.other.offset", json!({"horizontal": 40, "undefinedAreas": "transparent"})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("mask", |doc, _| {
            let mut mask = photocraft_doc::LayerMask::reveal_all();
            mask.surface.fill_rect(Rect::new(0, 0, 18, 128), &[0.0]);
            mask.linked = false;
            doc.layer_mut(id).unwrap().mask = Some(mask);
            Ok(())
        })
        .unwrap();
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    assert_eq!(preview_color(&app, [20, 26]), egui::Color32::RED, "the box shows the unfiltered source");
    crate::transform_tool::enter_warp(&mut app, &ctx).unwrap();
    assert!(open(&app).session.warp().is_some(), "in Warp");
    assert_eq!(preview_color(&app, [20, 26]), egui::Color32::RED, "so does Warp");
    assert_eq!(preview_color(&app, [17, 26]).a(), 0, "with the mask where it is");
    cancel(&mut app);
}

/// A blurred smart object with an unlinked mask: Warp keeps the box's texels (their size and frame), not the filtered
/// result squeezed into the unfiltered frame.
#[test]
fn warp_keeps_the_texels_of_a_blurred_smart_object_with_an_unlinked_mask() {
    let mut app = app_with_square(128, Rect::new(16, 16, 40, 40));
    app.background_jobs = false;
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("filter.blur.gaussianBlur", json!({"radius": 2.0})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("mask", |doc, _| {
            let mut mask = photocraft_doc::LayerMask::reveal_all();
            mask.surface.fill_rect(Rect::new(100, 100, 128, 128), &[0.0]);
            mask.linked = false;
            doc.layer_mut(id).unwrap().mask = Some(mask);
            Ok(())
        })
        .unwrap();
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    crate::transform_tool::enter_warp(&mut app, &ctx).unwrap();
    assert!(open(&app).session.warp().is_some(), "in Warp");
    let size_in_warp = app.transform_preview.as_ref().unwrap().textures.level_image(0).unwrap().0.size;
    crate::transform_tool::leave_warp(&mut app);
    let size_in_box = app.transform_preview.as_ref().unwrap().textures.level_image(0).unwrap().0.size;
    assert_eq!(size_in_warp, size_in_box, "Warp's texels cover what the box's do");
    cancel(&mut app);
}

#[test]
fn an_empty_filtered_warped_object_uses_its_visible_source_as_the_box() {
    for background in [false, true] {
        let mut app = app_with_square(80, Rect::new(16, 16, 36, 36));
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.run("layer.smartObjects.warp", json!({"style":"cylinder", "values":[16,36,36,16,0.3,0.3,0.5], "rect":[16,16,36,36]})).unwrap();
        app.run("filter.other.offset", json!({"horizontal":80, "undefinedAreas":"transparent"})).unwrap();
        let id = app.session.active().unwrap().active_layer.unwrap();
        assert!(smart(&app, id).cache.as_ref().unwrap().content_bounds().is_empty());
        app.background_jobs = background;
        let ctx = app.ctx().clone();
        begin(&mut app, &ctx).unwrap();
        if background {
            super::land_jobs(&mut app);
        }
        let t = open(&app);
        assert!(t.placed.is_none());
        assert!(t.session.homography().is_some(), "the box must be usable");
        let rect = t.session.rect();
        assert!(rect.width() > 0.0 && rect.height() > 0.0);
        let preview = app.transform_preview.as_ref().unwrap();
        assert_eq!(Some(rect), preview.texture_frame);
        let quad = super::super::draw::texture_quad(t, preview);
        assert_eq!(quad, t.session.quad());
        cancel(&mut app);
    }
}

/// The selected layers in a new group, nested `depth` groups deep: the outermost group.
fn group_selected(app: &mut PhotocraftApp, depth: usize) -> LayerId {
    for _ in 0..depth {
        app.session.execute("layer.groupLayers", json!({})).unwrap();
    }
    app.session.active().unwrap().active_layer.unwrap()
}

/// The moving texel at `p`, over whatever area the texture covers.
fn texel(app: &PhotocraftApp, p: [i32; 2]) -> egui::Color32 {
    super::super::moving_texel(app, p).0.unwrap_or(egui::Color32::TRANSPARENT)
}

/// A group, also a nested one, previews the filtered smart object in it sharp, in the box over the
/// filtered result, and the filters stay on cancel and come back on commit (#25570).
#[test]
fn a_group_previews_its_smart_object_without_filters() {
    for (depth, background) in [(1, false), (2, false), (1, true)] {
        let mut app = app_with_square(80, Rect::new(16, 16, 40, 40));
        let id = convert_and_blur(&mut app);
        let filters = smart(&app, id).smart_filters.clone();
        let blur = cached_alpha(&app, id, [16, 26]);
        let group = group_selected(&mut app, depth);
        let doc = app.session.active().unwrap().doc.clone();
        let framed = photocraft_engine::transform_cmds::transform_frame_of(&doc, &[group]);
        assert!(framed.x0 < 16, "the filtered result reaches past the source");
        app.background_jobs = background;
        let ctx = app.ctx().clone();
        begin(&mut app, &ctx).unwrap();
        if background {
            assert!(app.transform_preparing.is_some(), "the source renders on a worker");
            super::land_jobs(&mut app);
            app.background_jobs = false;
        }
        assert_eq!(super::rect_of(open(&app)), [framed.x0, framed.y0, framed.x1, framed.y1].map(f64::from), "the box stays on the filtered extent");
        assert_eq!(texel(&app, [16, 26]), egui::Color32::RED, "sharp up to the edge, {depth} deep");
        assert_eq!(texel(&app, [15, 26]).a(), 0, "no blur outside the source");
        move_box(&mut app, 12.0, 0.0);
        cancel(&mut app);
        assert!(std::sync::Arc::ptr_eq(&app.session.active().unwrap().doc, &doc), "Cancel changes nothing");

        begin(&mut app, &ctx).unwrap();
        move_box(&mut app, 12.0, 0.0);
        commit(&mut app);
        assert!(app.ui.transform.is_none(), "{}", app.ui.status);
        assert_eq!(smart(&app, id).smart_filters, filters);
        assert!((cached_alpha(&app, id, [28, 26]) - blur).abs() < 0.02, "the blur is applied to the moved object");
    }
}

/// A group selected together with another layer previews its smart object without the filters too.
#[test]
fn a_group_among_several_layers_previews_its_smart_object_without_filters() {
    let mut app = app_with_square(80, Rect::new(8, 12, 26, 36));
    let red = convert_and_blur(&mut app);
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(44, 12, 62, 36), &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let blue = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("layer.select", json!({"layer": red.0})).unwrap();
    group_selected(&mut app, 2);
    app.session.execute("layer.select", json!({"layer": blue.0, "mode": "add"})).unwrap();
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    assert_eq!(open(&app).layers.len(), 2, "one box over the group and the layer");
    assert_eq!(texel(&app, [8, 20]), egui::Color32::RED);
    assert_eq!(texel(&app, [7, 20]).a(), 0);
    assert_eq!(texel(&app, [44, 20]), egui::Color32::BLUE);
    cancel(&mut app);
    assert!(cached_alpha(&app, red, [8, 20]) < 0.95, "still filtered");
}

/// A filter that moved the pixels away: the group's texture covers the source outside the box, or the box
/// opens on the source when nothing filtered is left to frame.
#[test]
fn a_group_shows_a_source_its_filter_moved_away() {
    for by in [40, 160] {
        let mut app = app_with_square(128, Rect::new(16, 16, 36, 36));
        app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.session.execute("filter.other.offset", json!({"horizontal": by, "undefinedAreas": "transparent"})).unwrap();
        group_selected(&mut app, 1);
        let ctx = app.ctx().clone();
        begin(&mut app, &ctx).unwrap();
        assert!(open(&app).session.homography().is_some(), "offset {by}: the box is usable");
        assert!(!open(&app).session.allows().warp, "offset {by}: a group does not warp, whatever its box opened on");
        if by == 40 {
            assert_eq!(texel(&app, [20, 26]), egui::Color32::RED);
            assert_eq!(texel(&app, [60, 26]).a(), 0, "the preview skips the offset");
            let quad = super::super::draw::texture_quad(open(&app), app.transform_preview.as_ref().unwrap());
            assert_eq!([quad[0].x, quad[0].y], [16.0, 16.0], "the texture is drawn where the source is");
        } else {
            assert_eq!(super::rect_of(open(&app)), [16.0, 16.0, 36.0, 36.0]);
            assert_eq!(texel(&app, [20, 26]), egui::Color32::RED);
        }
        cancel(&mut app);
    }
}

/// A hidden smart object in the group draws nothing, so its filters neither move the texture nor cost a render.
#[test]
fn a_hidden_filtered_smart_object_leaves_the_group_as_it_is() {
    let mut app = app_with_square(80, Rect::new(16, 16, 40, 40));
    let id = convert_and_blur(&mut app);
    group_selected(&mut app, 1);
    app.session
        .edit("hide", |doc, _| {
            doc.layer_mut(id).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    assert!(app.transform_preview.as_ref().unwrap().unfiltered.is_empty());
    assert_eq!(texel(&app, [26, 26]).a(), 0);
}

/// An edit that gives the open box's group a composite of its own reads its texels again, still without the filters.
#[test]
fn a_group_stays_without_filters_when_a_blend_mode_is_set_while_the_box_is_open() {
    let mut app = app_with_square(80, Rect::new(16, 16, 40, 40));
    convert_and_blur(&mut app);
    let group = group_selected(&mut app, 1);
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    app.session
        .edit("blend", |doc, _| {
            doc.layer_mut(group).unwrap().blend = photocraft_color::BlendMode::Multiply;
            Ok(())
        })
        .unwrap();
    super::follow_edits(&mut app);
    assert!(app.transform_preview.as_ref().unwrap().bare, "the texels were read again");
    assert_eq!(texel(&app, [16, 26]), egui::Color32::RED);
    assert_eq!(texel(&app, [15, 26]).a(), 0);
}

/// An edit elsewhere reuses the source pixels of a several-layer box; an edit to the smart object renders them again.
#[test]
fn an_edit_under_a_box_over_several_layers_renders_only_a_changed_source_again() {
    let mut app = app_with_square(80, Rect::new(8, 12, 26, 36));
    let red = convert_and_blur(&mut app);
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(44, 12, 62, 36), &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let blue = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("layer.select", json!({"layer": red.0, "mode": "add"})).unwrap();
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    // Pixels no render gives, so the texels tell whether they were used again.
    let several = app.transform_preview.as_mut().unwrap().several.as_mut().unwrap();
    several.unfiltered[0].pixels.fill_rect(Rect::new(8, 12, 26, 36), &[0.0, 1.0, 0.0, 1.0]);
    app.session
        .edit("fade", |doc, _| {
            doc.layer_mut(blue).unwrap().opacity = 0.5;
            Ok(())
        })
        .unwrap();
    super::follow_edits(&mut app);
    assert!(texel(&app, [44, 20]).a() < 255, "the edit shows");
    assert_eq!(texel(&app, [8, 20]), egui::Color32::GREEN, "the kept pixels are used again");
    app.session
        .edit("filter", |doc, _| {
            let LayerContent::Smart(smart) = &mut doc.layer_mut(red).unwrap().content else { panic!("expected a Smart Object") };
            smart.smart_filters[0].opacity = 0.5;
            Ok(())
        })
        .unwrap();
    super::follow_edits(&mut app);
    assert_eq!(texel(&app, [8, 20]), egui::Color32::RED, "the changed object is rendered again, still without its filters");
}

/// A style inside the group is drawn around the unfiltered source, past the source's own pixels, whether the box is
/// on the filtered pixels or, with none left, on the source.
#[test]
fn a_group_keeps_the_style_around_a_source_its_filter_moved_away() {
    for (by, left) in [(40, 56.0), (160, 16.0)] {
        style_around_a_moved_source(by, left);
    }
}

fn style_around_a_moved_source(by: i32, left: f64) {
    let mut app = app_with_square(128, Rect::new(16, 16, 36, 36));
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("filter.other.offset", json!({"horizontal": by, "undefinedAreas": "transparent"})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("shadow", |doc, _| {
            let mut shadow = photocraft_doc::Effect::default_drop_shadow();
            if let photocraft_doc::Effect::DropShadow(s) = &mut shadow {
                // A copy of the square 8 px to the left.
                (s.distance, s.spread, s.size, s.angle, s.use_global_light) = (8.0, 1.0, 0.0, 0.0, false);
            }
            let effects = &mut doc.layer_mut(id).unwrap().effects;
            (effects.enabled, effects.items) = (true, vec![shadow]);
            Ok(())
        })
        .unwrap();
    group_selected(&mut app, 1);
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    assert_eq!(super::rect_of(open(&app))[0], left, "offset {by}: the box is on what it frames, without the style");
    assert_eq!(texel(&app, [20, 26]), egui::Color32::RED);
    assert!(texel(&app, [11, 26]).a() > 0, "offset {by}: the shadow left of the source");
    let quad = super::super::draw::texture_quad(open(&app), app.transform_preview.as_ref().unwrap());
    assert!(quad[0].x < 16.0, "offset {by}: the texture is drawn where its pixels are");
}
