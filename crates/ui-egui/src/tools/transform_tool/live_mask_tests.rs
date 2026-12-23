//! The live preview of a lone layer mask through its layer (#9650, #27065).

use super::*;

#[test]
fn a_disabled_lone_mask_keeps_the_grey_preview() {
    let mut app = masked_app(false);
    app.session
        .edit("Disable mask", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap().enabled = false;
            Ok(())
        })
        .unwrap();
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();

    assert_eq!(app.ui.transform.as_ref().unwrap().target, Some(json!("mask")));
    assert!(app.transform_preview.as_ref().unwrap().live_mask.is_none());
    assert!(live_mask_doc(&mut app).is_none());
}

/// #9650: the canvas shows the layer masked by the mask where the box puts it, rebuilt only
/// when the box changes, and recomposites only where the mask moves.
#[test]
fn a_lone_mask_previews_live_through_its_layer() {
    let mut app = masked_app(false);
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    let (id, revision) = {
        let st = app.session.active().unwrap();
        (st.doc.id, st.revision)
    };
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let mask_at = |d: &Document, x, y| d.layer(layer).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, y, 0);
    // Green over the white Background where the mask hides the red square, none where it shows.
    let shows = |d: &Document, x, y| photocraft_compose::render(d, photocraft_geom::Rect::new(x, y, x + 1, y + 1)).px[0][1] < 0.01;
    // Untouched, the canvas shows the mask where it is, not vacated.
    let (first, k0) = crate::canvas::display_doc(&mut app, 0);
    assert!(mask_at(&first, 4, 4) < 0.01 && mask_at(&first, 30, 4) > 0.99);
    assert!(!shows(&first, 12, 12) && shows(&first, 20, 12), "x < 16 of the square is hidden");
    assert!(live_mask_drawn(&app), "no grey mesh over the layer");
    // 6 px right: the hidden part follows the box, the pixels stay.
    move_box(&mut app, 6.0, 0.0);
    let (moved, k1) = crate::canvas::display_doc(&mut app, 0);
    assert_ne!(k0, k1);
    assert!(!shows(&moved, 20, 12) && shows(&moved, 23, 12), "hidden up to x 22 now");
    assert!(mask_at(&moved, 2, 4) > 0.99, "the vacated strip reveals");
    assert_eq!(moved.layer(layer).unwrap().surface().unwrap().content_bounds(), photocraft_geom::Rect::new(8, 8, 24, 24), "pixels untouched");
    // The same box again builds nothing.
    let (again, k2) = crate::canvas::display_doc(&mut app, 0);
    assert_eq!(k1, k2);
    assert!(Arc::ptr_eq(&moved, &again));
    // Damage: where the mask's values are in either frame, not the whole canvas.
    assert_eq!(live_mask_damage(&app, id, revision, k0, k1), Some(photocraft_geom::Rect::new(0, 0, 24, 64)));
    let vacated = preview_key(open(&app).id);
    assert_eq!(live_mask_damage(&app, id, revision, vacated, k1), Some(photocraft_geom::Rect::new(4, 0, 24, 64)));
    assert_eq!(live_mask_damage(&app, id, revision + 1, k0, k1), None, "another revision");
    assert_eq!(live_mask_damage(&app, id, revision, 12345, k1), None, "a key of no frame");
    // A box the engine refuses falls back to the grey values over the vacated mask.
    set_quad(&mut app, [[0.0, 0.0], [1e7, 0.0], [1e7, 1e7], [0.0, 1e7]]);
    let (_, k3) = settled_live_mask(&mut app);
    assert_eq!(k3, vacated);
    assert!(!live_mask_drawn(&app), "the grey values show instead");
    // The commit leaves the mask the preview showed.
    let shifted = corners(rect_of(open(&app))).map(|[x, y]| [x + 6.0, y]);
    set_quad(&mut app, shifted);
    commit(&mut app);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let st = app.session.active().unwrap();
    for x in [2, 20, 23, 40] {
        assert!((mask_at(&st.doc, x, 4) - mask_at(&moved, x, 4)).abs() < 0.01, "x {x}");
    }
}

/// The canvas document once no live mask frame is on its way.
fn settled_live_mask(app: &mut PhotocraftApp) -> (Arc<Document>, u64) {
    let ctx = app.ctx().clone();
    loop {
        let shown = crate::canvas::display_doc(app, 0);
        if !running(app) {
            return shown;
        }
        live_mask::land(app, &ctx, true);
    }
}

fn running(app: &PhotocraftApp) -> bool {
    app.transform_preview.as_ref().and_then(|pv| pv.live_mask.as_ref()).is_some_and(|live| live.running.is_some())
}

/// Makes every frame of the open box count as large, so each is built in the background.
fn all_in_background(app: &mut PhotocraftApp) {
    app.transform_preview.as_mut().unwrap().live_mask.as_mut().unwrap().sync_limit = 0;
}

/// #9691: a large mask's frame builds in the background, so a box change never stalls the UI
/// (about 250 ms a frame at 24 MP). The frame before it shows meanwhile, and the latest box wins.
#[test]
fn a_large_lone_mask_builds_its_frames_off_the_ui_thread() {
    let mut app = masked_app(false);
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let mask_at = |d: &Document, x, y| d.layer(layer).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, y, 0);
    all_in_background(&mut app);
    let vacated = preview_key(open(&app).id);
    let (_, k) = crate::canvas::display_doc(&mut app, 0);
    assert_eq!(k, vacated, "nothing built on this thread");
    assert!(running(&app));
    let (first, k0) = settled_live_mask(&mut app);
    assert_ne!(k0, vacated);
    assert!(mask_at(&first, 4, 4) < 0.01 && mask_at(&first, 30, 4) > 0.99, "the mask where it is");
    // The box moves twice while the first move builds: the frame before stays on screen.
    for _ in 0..2 {
        move_box(&mut app, 6.0, 0.0);
        let (stale, k1) = crate::canvas::display_doc(&mut app, 0);
        assert!(k1 == k0 && Arc::ptr_eq(&stale, &first) && running(&app));
    }
    let (moved, k3) = settled_live_mask(&mut app);
    assert_ne!(k3, k0);
    assert!(mask_at(&moved, 26, 4) < 0.01 && mask_at(&moved, 30, 4) > 0.99 && mask_at(&moved, 2, 4) > 0.99, "moved 12 px");
    assert!(live_mask_drawn(&app), "no grey mesh over the layer");
}

/// A background frame that lands redraws the canvas by itself, without further input, until the latest box shows.
#[test]
fn a_landed_background_frame_redraws_the_canvas() {
    let mut app = masked_app(false);
    app.ui.mask_target = true;
    app.sync_views();
    let mut h = harness(app, egui::vec2(1200.0, 800.0));
    h.run_steps(4);
    let ctx = h.ctx.clone();
    begin(h.state_mut(), &ctx).unwrap();
    h.run_steps(4);
    all_in_background(h.state_mut());
    move_box(h.state_mut(), 6.0, 0.0);
    h.step();
    assert!(running(h.state()), "the first move builds");
    move_box(h.state_mut(), 6.0, 0.0);
    let latest = quad_of(open(h.state()));
    let shows_latest = |app: &PhotocraftApp| {
        let live = app.transform_preview.as_ref().unwrap().live_mask.as_ref().unwrap();
        live.built.is_some_and(|(quad, _)| quad == latest) && live.running.is_none()
    };
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !shows_latest(h.state()) && std::time::Instant::now() < until {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(shows_latest(h.state()), "the canvas asked for the latest box once the first frame landed");
}

/// #27065: the box over a selected part of a linked mask of a layer without pixels shows the
/// picture the commit leaves, at every step, and Cancel leaves the mask as it was.
#[test]
fn a_selected_part_of_a_linked_mask_previews_the_committed_picture() {
    let layers = [("layer.newAdjustmentLayer.invert", json!({})), ("layer.newFillLayer.solidColor", json!({"color": "#2060c0"}))];
    for (command, params) in layers {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 80, "height": 80, "background": "white"})).unwrap();
        app.run(command, params).unwrap();
        let layer = app.session.active().unwrap().active_layer.unwrap();
        if app.session.active().unwrap().doc.layer(layer).unwrap().mask.is_none() {
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
        }
        // Two hidden squares; the selection takes only the upper one.
        app.session
            .edit("paint mask", |doc, _| {
                let m = doc.layer_mut(layer).unwrap().mask.as_mut().unwrap();
                assert!(m.linked);
                m.surface.fill_rect(photocraft_geom::Rect::new(10, 10, 30, 30), &[0.0]);
                m.surface.fill_rect(photocraft_geom::Rect::new(10, 50, 30, 70), &[0.0]);
                Ok(())
            })
            .unwrap();
        app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
        app.sync_views();
        app.ui.mask_target = true;
        let picture = |d: &Document| photocraft_compose::render(d, photocraft_geom::Rect::new(0, 0, 80, 80)).px.clone();
        let before = picture(&app.session.active().unwrap().doc);
        let ctx = app.ctx().clone();

        crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
        assert_eq!(open(&app).target, Some(json!("mask")), "{command}");
        assert!(picture(&crate::canvas::display_doc(&mut app, 0).0) == before, "{command}: the untouched box changes nothing");
        move_box(&mut app, 30.0, 5.0);
        assert!(picture(&crate::canvas::display_doc(&mut app, 0).0) != before, "{command}: the picture follows the box");
        cancel(&mut app);
        assert!(picture(&app.session.active().unwrap().doc) == before, "{command}: Cancel leaves the mask");

        crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
        move_box(&mut app, 30.0, 5.0);
        let preview = picture(&crate::canvas::display_doc(&mut app, 0).0);
        assert!(live_mask_drawn(&app), "{command}: no grey values over it");
        commit(&mut app);
        assert!(!app.ui.status_error, "{}", app.ui.status);
        assert!(preview == picture(&app.session.active().unwrap().doc), "{command}: the preview is the committed picture");
    }
}

/// #9691 review: a feathered mask blurs its moved values past the box, so the canvas redraws
/// as far as the feather reaches (3 sigmas and 2 px), not just the box.
#[test]
fn a_feathered_lone_mask_damages_its_feather_reach() {
    let mut app = masked_app(false);
    app.session
        .edit("feather", |doc, a| {
            doc.layer_mut(a.unwrap()).unwrap().mask.as_mut().unwrap().feather = 3.0;
            Ok(())
        })
        .unwrap();
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    let (id, revision) = {
        let st = app.session.active().unwrap();
        (st.doc.id, st.revision)
    };
    move_box(&mut app, 6.0, 0.0);
    let (_, k1) = crate::canvas::display_doc(&mut app, 0);
    let vacated = preview_key(open(&app).id);
    // Unfeathered this is 4..24. Three sigmas of sqrt(3² + 1/6), rounded up, plus 2 px gives 12 px on each side.
    assert_eq!(live_mask_damage(&app, id, revision, vacated, k1), Some(photocraft_geom::Rect::new(0, 0, 36, 64)));
}

/// An alpha channel keeps the grey preview: it masks no layer.
#[test]
fn a_lone_alpha_channel_keeps_the_grey_preview() {
    let mut app = app_with_square(64, photocraft_geom::Rect::new(8, 8, 24, 24));
    app.run("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
    app.session
        .edit("Fixture", |doc, _| {
            doc.channels[0].surface.fill_rect(photocraft_geom::Rect::new(4, 4, 20, 20), &[1.0]);
            Ok(())
        })
        .unwrap();
    app.session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::Alpha(0);
    begin(&mut app, &gpu_ctx()).unwrap();
    assert_eq!(app.ui.transform.as_ref().unwrap().target, Some(json!({"channel": 0})));
    assert!(app.transform_preview.as_ref().unwrap().live_mask.is_none());
    assert!(live_mask_doc(&mut app).is_none());
}

/// #9691 review: switching Nearest Neighbor on with the box still builds the lone mask's frame
/// again, so the canvas shows the interpolation the commit uses.
#[test]
fn a_lone_mask_frame_follows_the_interpolation() {
    let mut app = masked_app(false);
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    move_box(&mut app, 2.5, 0.0);
    let (smooth, k0) = crate::canvas::display_doc(&mut app, 0);
    app.ui.transform.as_mut().unwrap().session.apply(TransformEdit::Interpolation(Interpolation::NearestNeighbor), 0.0);
    let (sharp, k1) = crate::canvas::display_doc(&mut app, 0);
    assert_ne!(k0, k1, "a new frame for Nearest Neighbor");
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let edge = |d: &Document| d.layer(layer).unwrap().mask.as_ref().unwrap().surface.sample_channel(18, 4, 0);
    assert!((edge(&smooth) - edge(&sharp)).abs() > 0.1, "the mask's edge pixel differs: {} vs {}", edge(&smooth), edge(&sharp));
}

/// #9691 review: a blend mode hovered in the Layers panel takes the canvas over from the lone
/// mask's frame; the grey values then show the moving mask again.
#[test]
fn a_lone_mask_shows_its_grey_values_under_a_blend_mode_hover() {
    let mut app = masked_app(false);
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    let (_, live) = crate::canvas::display_doc(&mut app, 0);
    assert!(live_mask_drawn(&app), "the frame shows the mask");
    app.frame += 1;
    let layer = app.session.active().unwrap().active_layer.unwrap();
    crate::blend_preview::hover(&mut app, &[layer], Some(photocraft_color::BlendMode::Multiply));
    let (_, hovered) = crate::canvas::display_doc(&mut app, 0);
    assert_ne!(hovered, live, "the blend preview is shown");
    assert!(!live_mask_drawn(&app), "the grey values show the moving mask");
}
