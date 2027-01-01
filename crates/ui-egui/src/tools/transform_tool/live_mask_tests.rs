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
    move_box(&mut app, 6.0, 0.0);
    crate::canvas::display_doc(&mut app, 0);
    assert!(!live_mask_drawn(&app), "the grey values show");

    // #29102 review: enabled while the box is open, the mask previews live.
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("Enable mask", |doc, _| {
            doc.layer_mut(layer).unwrap().mask.as_mut().unwrap().enabled = true;
            Ok(())
        })
        .unwrap();
    crate::canvas::display_doc(&mut app, 0);
    assert!(live_mask_drawn(&app), "live once it shows");
}

/// #29102 review: an edit made while the box is open (another layer hidden) shows in the live frame, the
/// frames after it, and the committed picture.
#[test]
fn a_lone_mask_frame_follows_edits_made_while_its_box_is_open() {
    let mut app = masked_app(false);
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let other = app.session.active().unwrap().doc.layers.iter().find(|l| l.id != layer).unwrap().id;
    let picture = |d: &Document| photocraft_compose::render(d, d.bounds()).px.clone();
    move_box(&mut app, 6.0, 0.0);
    let (before, _) = crate::canvas::display_doc(&mut app, 0);
    assert!(live_mask_drawn(&app));
    app.session
        .edit("Hide", |doc, _| {
            doc.layer_mut(other).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
    let (hidden, _) = crate::canvas::display_doc(&mut app, 0);
    assert!(live_mask_drawn(&app), "still live");
    assert!(!hidden.layer(other).unwrap().visible);
    assert!(picture(&hidden) != picture(&before), "the hidden layer is gone from the frame");
    // The next box position builds from the document as it is now.
    move_box(&mut app, 2.0, 0.0);
    let (moved, _) = crate::canvas::display_doc(&mut app, 0);
    assert!(live_mask_drawn(&app));
    assert!(!moved.layer(other).unwrap().visible);
    let preview = picture(&moved);
    commit(&mut app);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(preview == picture(&app.session.active().unwrap().doc), "the preview is the committed picture");
}

/// #29102 review: a layer that isn't drawn shows nothing through its mask, so the grey values show
/// what the box moves.
#[test]
fn a_lone_mask_of_a_layer_that_is_not_drawn_keeps_the_grey_preview() {
    for hidden in ["nothing", "layer", "group", "clip base"] {
        let mut app = masked_app(false);
        app.session
            .edit("Arrange", |doc, active| {
                let id = active.unwrap();
                let i = doc.path_of(id).unwrap()[0];
                let mut layer = doc.layers.remove(i);
                layer.visible = hidden != "layer";
                layer.clipped = true;
                let mut base = photocraft_doc::Layer::group("base", Vec::new());
                base.visible = hidden != "clip base";
                let mut group = photocraft_doc::Layer::group("group", vec![base, layer]);
                group.visible = hidden != "group";
                doc.layers.push(group);
                Ok(())
            })
            .unwrap();
        app.sync_views();
        app.ui.mask_target = true;
        begin(&mut app, &gpu_ctx()).unwrap();
        move_box(&mut app, 6.0, 0.0);
        crate::canvas::display_doc(&mut app, 0);
        assert_eq!(live_mask_drawn(&app), hidden == "nothing", "hidden: {hidden}");
    }
}

/// #29102 review: a mask disabled, or its layer hidden, while the box is open changes nothing in the
/// picture, so the grey values show over the document as it is now; undone, the live frame returns.
#[test]
fn a_lone_mask_that_stops_showing_while_its_box_is_open_falls_back_to_grey() {
    for (moved, hide_layer) in [(false, false), (true, false), (true, true)] {
        let mut app = masked_app(false);
        app.ui.mask_target = true;
        begin(&mut app, &gpu_ctx()).unwrap();
        let layer = app.session.active().unwrap().active_layer.unwrap();
        if moved {
            move_box(&mut app, 6.0, 0.0);
        }
        let (before, _) = crate::canvas::display_doc(&mut app, 0);
        assert!(live_mask_drawn(&app));
        let set = |app: &mut PhotocraftApp, on: bool| {
            app.session
                .edit("Toggle", |doc, _| {
                    let l = doc.layer_mut(layer).unwrap();
                    if hide_layer {
                        l.visible = on;
                    } else {
                        l.mask.as_mut().unwrap().enabled = on;
                    }
                    Ok(())
                })
                .unwrap();
        };
        let picture = |d: &Document| photocraft_compose::render(d, d.bounds()).px.clone();

        set(&mut app, false);
        let (shown, _) = crate::canvas::display_doc(&mut app, 0);
        assert!(!live_mask_drawn(&app), "the grey values show");
        assert!(picture(&shown) == picture(&app.session.active().unwrap().doc), "the document as it is now");

        set(&mut app, true);
        let (again, _) = crate::canvas::display_doc(&mut app, 0);
        assert!(live_mask_drawn(&app), "live again");
        assert!(picture(&again) == picture(&before), "the frame from before");
    }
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
    let on_canvas = |r: Option<photocraft_geom::Rect>| r.map(|r| r.intersect(&moved.bounds()));
    assert_eq!(on_canvas(live_mask_damage(&app, id, revision, k0, k1)), Some(photocraft_geom::Rect::new(0, 0, 24, 64)));
    let vacated = preview_key(open(&app).id);
    assert_eq!(on_canvas(live_mask_damage(&app, id, revision, vacated, k1)), Some(photocraft_geom::Rect::new(4, 0, 24, 64)));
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

#[test]
fn undoing_the_mask_transform_keeps_layer_eye_edits_made_in_the_open_box() {
    let mut app = masked_app(false);
    let host = app.session.active().unwrap().active_layer.unwrap();
    let other = app.session.active().unwrap().doc.layers.iter().find(|l| l.id != host).unwrap().id;
    app.run("channel.target", json!({"channel":"mask"})).unwrap();
    app.run("view.layerMask", json!({"mode":"off"})).unwrap();
    app.run("layer.layerMask.enabled", json!({"enabled":false})).unwrap();
    let ctx = gpu_ctx();
    let eyes = app.session.active().unwrap().channel_view.clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().channel_view, eyes);
    move_box(&mut app, 6.0, 0.0);
    let geometry = open(&app).quad_array();
    app.run("layer.layerMask.enabled", json!({"enabled":true})).unwrap();
    let (shown, _) = crate::canvas::display_doc(&mut app, 0);
    assert!(live_mask_drawn(&app));
    app.run("layer.setProps", json!({"layer":other.0,"visible":false})).unwrap();
    let (hidden, _) = crate::canvas::display_doc(&mut app, 0);
    assert!(live_mask_drawn(&app));
    assert!(shown.layer(other).unwrap().visible && !hidden.layer(other).unwrap().visible);
    assert_eq!(open(&app).target, Some(json!("mask")));
    assert_eq!(open(&app).quad_array(), geometry);
    let before = app.session.active().unwrap().doc.clone();
    commit(&mut app);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(app.session.active().unwrap().doc.layers, hidden.layers);
    assert!(app.session.undo());
    assert_eq!(app.session.active().unwrap().doc.layers, before.layers);
}

#[test]
fn a_lone_mask_switches_previews_when_a_colour_eye_changes() {
    let mut app = masked_app(false);
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    move_box(&mut app, 6.0, 0.0);
    let target = open(&app).target.clone();
    let geometry = open(&app).quad_array();
    let (shown, _) = crate::canvas::display_doc(&mut app, 0);
    assert!(uses_live_mask(&app));

    app.run("channel.setVisible", json!({"channel":"red","visible":false})).unwrap();
    assert!(!uses_live_mask(&app));
    assert_eq!(open(&app).target, target);
    assert_eq!(open(&app).quad_array(), geometry);
    assert!(app.transform_preview.as_ref().unwrap().channel.is_some());

    app.run("channel.setVisible", json!({"channel":"red","visible":true})).unwrap();
    let (again, _) = crate::canvas::display_doc(&mut app, 0);
    assert!(uses_live_mask(&app));
    let render = |d: &Document| photocraft_compose::render(d, d.bounds()).px.clone();
    assert_eq!(render(&shown), render(&again));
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
    let (first, k0) = crate::canvas::display_doc(&mut app, 0);
    assert_ne!(k0, vacated);
    assert!(!running(&app), "an untouched box has nothing to build");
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

/// #29102 review: while a large mask's frame is on its way, or can't be built, the grey values show over
/// the document as an edit made while the box is open left it, not as it was at open.
#[test]
fn a_lone_mask_without_a_frame_shows_the_document_after_an_edit_made_while_its_box_is_open() {
    for background in [true, false] {
        let mut app = masked_app(false);
        app.ui.mask_target = true;
        begin(&mut app, &gpu_ctx()).unwrap();
        let layer = app.session.active().unwrap().active_layer.unwrap();
        let other = app.session.active().unwrap().doc.layers.iter().find(|l| l.id != layer).unwrap().id;
        all_in_background(&mut app);
        move_box(&mut app, 6.0, 0.0);
        crate::canvas::display_doc(&mut app, 0);
        app.session
            .edit("Hide", |doc, _| {
                doc.layer_mut(other).unwrap().visible = false;
                Ok(())
            })
            .unwrap();
        if !background {
            // A box the engine refuses has no frame at all.
            set_quad(&mut app, [[0.0, 0.0], [1e7, 0.0], [1e7, 1e7], [0.0, 1e7]]);
        }
        let (fallback, _) = crate::canvas::display_doc(&mut app, 0);
        assert!(!fallback.layer(other).unwrap().visible, "background: {background}");
        assert!(!live_mask_drawn(&app), "no frame yet, background: {background}");
        if background {
            let (landed, _) = settled_live_mask(&mut app);
            assert!(live_mask_drawn(&app) && !landed.layer(other).unwrap().visible);
        } else {
            let (settled, key) = settled_live_mask(&mut app);
            assert!(!settled.layer(other).unwrap().visible && !live_mask_drawn(&app));
            assert_eq!(key, preview_key(open(&app).id));
        }
    }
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
    let (moved, k1) = crate::canvas::display_doc(&mut app, 0);
    let vacated = preview_key(open(&app).id);
    // Unfeathered this is 4..24. Three sigmas of sqrt(3² + 1/6), rounded up, plus 2 px gives 12 px on each side.
    let damage = live_mask_damage(&app, id, revision, vacated, k1).map(|r| r.intersect(&moved.bounds()));
    assert_eq!(damage, Some(photocraft_geom::Rect::new(0, 0, 36, 64)));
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

/// #27065: a selected part of a pixel layer's linked mask uses the isolated channel compositor.
#[test]
fn a_selected_part_of_a_pixel_layers_linked_mask_uses_the_isolated_preview() {
    for linked in [true, false] {
        let mut app = masked_app(linked);
        app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 24, "height": 24})).unwrap();
        app.ui.mask_target = true;
        begin(&mut app, &gpu_ctx()).unwrap();
        assert_eq!(app.ui.transform.as_ref().unwrap().target, Some(json!("mask")), "linked={linked}");
        move_box(&mut app, 6.0, 0.0);
        crate::canvas::display_doc(&mut app, 0);
        assert_eq!(live_mask_drawn(&app), !linked, "linked={linked}");
        assert_eq!(live_mask_doc(&mut app).is_some(), !linked, "linked={linked}");
        assert!(app.transform_preview.as_ref().unwrap().channel.is_some(), "linked={linked}");
    }
}

/// #28955: a plain move lands on whole pixels in both the preview and the commit.
#[test]
fn a_lone_mask_move_rounds_to_the_same_pixel_as_the_commit() {
    let mut app = masked_app(false);
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    move_box(&mut app, 2.5, 0.0);
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let (moved, _) = crate::canvas::display_doc(&mut app, 0);
    commit(&mut app);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let mask = |d: &Document| d.layer(layer).unwrap().mask.as_ref().unwrap().surface.clone();
    assert_eq!(mask(&moved), mask(&app.session.active().unwrap().doc));
    assert_eq!(mask(&moved).sample_channel(18, 4, 0), 0.0);
    assert_eq!(mask(&moved).sample_channel(19, 4, 0), 1.0);
}

/// #9691 review: switching Nearest Neighbor on with the box still builds the lone mask's frame
/// again, so the canvas shows the interpolation the commit uses.
#[test]
fn a_lone_mask_frame_follows_the_interpolation() {
    let mut app = masked_app(false);
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    move_box(&mut app, 2.5, 0.0);
    // A plain move lands on whole pixels. Tilt the edge so interpolation has a fractional sample.
    turn_box(&mut app, 0.005);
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

/// #29102 review: with a partly selected mask, laying the values back where they were does not give
/// the mask again. An untouched box commits nothing, so it shows the mask itself, also once it is back.
#[test]
fn an_untouched_box_shows_the_mask_itself_under_a_partial_selection() {
    let mut app = masked_app(false);
    app.session
        .edit("half selection", |doc, _| {
            let mut sel = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
            sel.fill_rect(photocraft_geom::Rect::new(0, 0, 16, 64), &[0.5]);
            doc.selection = Some(sel);
            Ok(())
        })
        .unwrap();
    app.ui.mask_target = true;
    let before = photocraft_compose::flatten(&app.session.active().unwrap().doc).to_rgba8().pixels;
    let shown = |app: &mut PhotocraftApp| photocraft_compose::flatten(&crate::canvas::display_doc(app, 0).0).to_rgba8().pixels;
    begin(&mut app, &gpu_ctx()).unwrap();
    assert!(shown(&mut app) == before, "opening the box changes nothing");
    move_box(&mut app, 6.0, 0.0);
    assert!(shown(&mut app) != before, "the picture follows the box");
    move_box(&mut app, -6.0, 0.0);
    assert!(shown(&mut app) == before, "back at its start it changes nothing");
}

/// Moves the box twice by the given steps and checks that the canvas redraws every pixel the second
/// step changes; `at` is one that changes away from the box.
fn redraws_all_that_changes(app: &mut PhotocraftApp, first: (f64, f64), second: (f64, f64), at: (i32, i32)) {
    move_box(app, first.0, first.1);
    let (a, k0) = settled_live_mask(app);
    move_box(app, second.0, second.1);
    let (b, k1) = settled_live_mask(app);
    let revision = app.session.active().unwrap().revision;
    let damage = crate::canvas::damage_since(app, 0, (revision, k0), (revision, k1), 0, (revision, None)).expect("this session's frames");
    let r = a.bounds();
    let (pa, pb) = (photocraft_compose::render(&a, r), photocraft_compose::render(&b, r));
    let changed = |x: i32, y: i32| {
        let i = (y * r.width() as i32 + x) as usize;
        pa.px[i] != pb.px[i]
    };
    assert!(changed(at.0, at.1), "{at:?} changes");
    for (x, y) in (r.y0..r.y1).flat_map(|y| (r.x0..r.x1).map(move |x| (x, y))) {
        assert!(!changed(x, y) || damage.contains(x, y), "({x}, {y}) changes outside {damage:?}");
    }
}

/// #29102 review: a gradient fill is laid out in its mask's bounds, so moving one part of the mask
/// changes the gradient in the parts that stay.
#[test]
fn moving_a_part_of_a_gradient_fills_mask_redraws_the_other_parts() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 0, "width": 20, "height": 20})).unwrap();
    app.run("layer.newFillLayer.gradient", json!({})).unwrap();
    app.session
        .edit("second part", |doc, a| {
            let m = doc.layer_mut(a.unwrap()).unwrap().mask.as_mut().unwrap();
            m.surface.fill_rect(photocraft_geom::Rect::new(10, 50, 30, 70), &[1.0]);
            Ok(())
        })
        .unwrap();
    app.run("select.rect", json!({"x": 10, "y": 50, "width": 20, "height": 20})).unwrap();
    app.sync_views();
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    redraws_all_that_changes(&mut app, (0.0, -5.0), (0.0, -15.0), (20, 15));
}

/// #29102 review: a mask moving outside the canvas still changes the shadow its layer casts into it.
#[test]
fn a_mask_moving_past_the_canvas_redraws_the_shadow_inside_it() {
    let mut app = masked_app(false);
    app.session
        .edit("shadow from outside", |doc, a| {
            let l = doc.layer_mut(a.unwrap()).unwrap();
            let LayerContent::Raster(s) = &mut l.content else { panic!("a pixel layer") };
            s.fill_rect(photocraft_geom::Rect::new(-40, 0, 24, 64), &[1.0, 0.0, 0.0, 1.0]);
            let mut shadow = photocraft_doc::Effect::default_drop_shadow();
            let photocraft_doc::Effect::DropShadow(d) = &mut shadow else { panic!("a drop shadow") };
            d.distance = 45.0;
            d.use_global_light = false;
            d.angle = 180.0;
            d.size = 0.0;
            l.effects.items.push(shadow);
            let m = l.mask.as_mut().unwrap();
            m.surface = photocraft_doc::LayerMask::reveal_all().surface;
            m.surface.fill_rect(photocraft_geom::Rect::new(0, 0, 16, 16), &[0.0]);
            Ok(())
        })
        .unwrap();
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    redraws_all_that_changes(&mut app, (-20.0, 10.0), (0.0, 20.0), (34, 16));
}

/// #29102 review: without workers (the web build) a large mask's frames would stall every drag step,
/// so its moved box keeps the grey preview and builds nothing.
#[test]
fn a_large_lone_mask_keeps_the_grey_preview_without_workers() {
    let mut app = masked_app(false);
    app.session.set_cooperative_jobs(true);
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    all_in_background(&mut app);
    move_box(&mut app, 6.0, 0.0);
    let vacated = preview_key(open(&app).id);
    let (_, key) = crate::canvas::display_doc(&mut app, 0);
    assert_eq!(key, vacated, "no live frame");
    assert!(!running(&app) && !live_mask_drawn(&app), "the grey values show instead");
}

/// #29102 review: a blur layer above spreads what the moving mask changes past the box.
#[test]
fn a_mask_moving_beneath_a_blur_layer_redraws_the_blurs_reach() {
    let mut app = masked_app(false);
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.newFilterLayer.blur.gaussianBlur", json!({"radius": 4})).unwrap();
    app.run("layer.select", json!({"layer": layer.0})).unwrap();
    app.sync_views();
    app.ui.mask_target = true;
    begin(&mut app, &gpu_ctx()).unwrap();
    redraws_all_that_changes(&mut app, (6.0, 0.0), (2.0, 0.0), (28, 16));
}
