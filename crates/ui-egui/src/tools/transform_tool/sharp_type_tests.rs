//! #5901: editable type scaled up in the Free Transform box previews as sharp as the commit sets it,
//! not as its document-scale texels stretched.

use super::*;

type Harness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// An app inside a window, run frame by frame as the desktop app is.
fn harness(app: Box<PhotocraftApp>) -> Harness {
    egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 800.0))
        .with_max_steps(64)
        .with_step_dt(1.0 / 60.0)
        .build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            app
        })
}

/// A document with one line of type at `size` points.
fn type_app(size: f64) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
    app.sync_views();
    app.run("type.create", json!({"x": 10, "y": 30, "text": "Hello", "size": size})).unwrap();
    app.ui.tool = Tool::Move;
    app
}

/// Of the inked texels, the share only partly covered. Letters set at their size have a soft edge
/// about one texel wide; stretched texels have soft edges as wide as the stretch.
fn soft_share(alpha: impl Iterator<Item = f32>) -> f64 {
    let (mut inked, mut soft) = (0usize, 0usize);
    for a in alpha.filter(|a| *a > 0.02) {
        inked += 1;
        soft += usize::from(a < 0.98);
    }
    soft as f64 / inked.max(1) as f64
}

/// The moving texels' alpha, and their size.
fn moving_alpha(app: &PhotocraftApp) -> (Vec<f32>, [usize; 2]) {
    let (image, _) = app.transform_preview.as_ref().unwrap().textures.level_image(0).expect("the moving pixels");
    (image.pixels.iter().map(|c| f32::from(c.a()) / 255.0).collect(), image.size)
}

/// The inked texels' centre, as a share of the texture's width and height.
fn ink_centre(alpha: &[f32], [w, h]: [usize; 2]) -> [f64; 2] {
    let (mut sx, mut sy, mut n) = (0.0, 0.0, 0.0);
    for (i, a) in alpha.iter().enumerate() {
        let a = f64::from(*a);
        sx += a * ((i % w) as f64 + 0.5);
        sy += a * ((i / w) as f64 + 0.5);
        n += a;
    }
    [sx / n / w as f64, sy / n / h as f64]
}

/// Runs the frame after a gesture, waits for the type being set again in the background, and runs
/// the frame that shows it.
fn settle(h: &mut Harness) {
    h.run_steps(1);
    sharp_type::land(h.state_mut());
    h.run_steps(1);
}

#[test]
fn scaled_up_type_previews_as_sharp_as_type_set_at_that_size() {
    // The reference: the same line set at eight times the size.
    let large = type_app(80.0);
    let st = large.session.active().unwrap();
    let set = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let b = set.content_bounds();
    let set_soft = soft_share((b.y0..b.y1).flat_map(|y| (b.x0..b.x1).map(move |x| (x, y))).map(|(x, y)| set.pixel(x, y).last().copied().unwrap_or(0.0)));

    let mut h = harness(type_app(10.0));
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(preview_ready(h.state()));
    let (before, before_size) = moving_alpha(h.state());
    let stretched_soft = soft_share(before.iter().copied());

    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(8.0, 8.0));
    settle(&mut h);
    let (after, after_size) = moving_alpha(h.state());

    assert!(after_size[0] * after_size[1] > 16 * before_size[0] * before_size[1], "the texels follow the box's scale: {before_size:?} -> {after_size:?}");
    let after_soft = soft_share(after.iter().copied());
    assert!(
        (after_soft - set_soft).abs() < (stretched_soft - set_soft).abs() / 2.0,
        "as sharp as type set at that size: soft share {after_soft:.3}, set {set_soft:.3}, at the document's scale {stretched_soft:.3}"
    );
    // The texels still cover the same area of the box.
    let ([bx, by], [ax, ay]) = (ink_centre(&before, before_size), ink_centre(&after, after_size));
    assert!((bx - ax).abs() < 0.02 && (by - ay).abs() < 0.02, "the letters stay where they were in the box: {:?} -> {:?}", [bx, by], [ax, ay]);

    commit(h.state_mut());
    let st = h.state().session.active().unwrap();
    assert!(matches!(st.doc.layer(st.active_layer.unwrap()).unwrap().content, LayerContent::Text(_)), "the commit keeps the type editable");
}

#[test]
fn type_with_a_mask_keeps_its_texels() {
    // A mask stays at the document's scale: the stretched texels keep it where the commit puts it.
    let mut app = type_app(10.0);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let mut h = harness(app);
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    let before = h.state().transform_preview.as_ref().unwrap().textures.size();
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(8.0, 8.0));
    settle(&mut h);
    assert_eq!(h.state().transform_preview.as_ref().unwrap().textures.size(), before);
}

#[test]
fn large_type_is_set_again_off_the_ui_frame() {
    // #25135: setting the type again at a large scale takes long. The frame that sees the scaled
    // box starts it in the background and keeps the stretched texels; they are replaced once it lands.
    let mut h = harness(type_app(10.0));
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(preview_ready(h.state()));
    let before = h.state().transform_preview.as_ref().unwrap().textures.size();

    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(8.0, 8.0));
    h.run_steps(1);
    assert_eq!(h.state().transform_preview.as_ref().unwrap().textures.size(), before, "the frame keeps the stretched texels");
    assert!(sharp_type::running(h.state()), "the type is being set again in the background");

    // Frames as the app runs them install the result once the job is done: no test helper takes it.
    let (mut after, mut drawn) = (before, true);
    for _ in 0..1000 {
        let version = crate::panels::region_versions::canvas(h.state());
        h.run_steps(1);
        after = h.state().transform_preview.as_ref().unwrap().textures.size();
        if after != before {
            drawn = crate::panels::region_versions::canvas(h.state()) != version;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(after[0] > before[0] && after[1] > before[1], "the landed texels follow the box's scale: {before:?} -> {after:?}");
    assert!(drawn, "the canvas is drawn again to show them");
    assert!(!sharp_type::running(h.state()), "nothing is set again once the texels match the box");
    h.run_steps(2);
    assert_eq!(h.state().transform_preview.as_ref().unwrap().textures.size(), after);
}

#[test]
fn a_gesture_drops_the_type_being_set_again() {
    // A new gesture changes the scale the type is wanted at: the job's texels are not shown.
    let mut h = harness(type_app(10.0));
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    let before = h.state().transform_preview.as_ref().unwrap().textures.size();
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(8.0, 8.0));
    h.run_steps(1);
    assert!(sharp_type::running(h.state()));
    // Back to the size the texels hold: the running job is no longer wanted.
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(0.125, 0.125));
    h.run_steps(1);
    assert!(!sharp_type::running(h.state()), "the job is dropped");
    h.run_steps(2);
    assert_eq!(h.state().transform_preview.as_ref().unwrap().textures.size(), before, "its texels never replace the moving ones");
}

#[test]
fn a_frame_does_not_wait_for_the_text_engine_while_type_is_set_again() {
    // #25135: setting the type again holds the shared text engine for as long as it takes. The
    // frames that run meanwhile must not wait for it.
    let mut h = harness(type_app(10.0));
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);

    // Another thread holds the text engine, as a long render does, until the frames have run or a
    // while has passed.
    let frame_done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let holder = {
        let frame_done = frame_done.clone();
        std::thread::spawn(move || {
            let _engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
            held_tx.send(()).unwrap();
            for _ in 0..500 {
                if frame_done.load(std::sync::atomic::Ordering::SeqCst) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        })
    };
    held_rx.recv().unwrap();
    // The frame that sees the scaled box starts the job; the job cannot finish while the engine is
    // held, so it is still running.
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(8.0, 8.0));
    h.run_steps(1);
    assert!(sharp_type::running(h.state()));
    // A later frame, which polls the job, and the canvas drawn again in it (a pointer moving over it).
    h.run_steps(1);
    crate::transform_tool::sharpen_type(h.state_mut());
    frame_done.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(holder.join().unwrap(), "the frames ran while the text engine was held");
    sharp_type::land(h.state_mut());
}

#[test]
fn a_dropped_job_stops_before_it_sets_the_type_again() {
    // A job can wait for the text engine in its font checks while a gesture drops it; it must not
    // then copy the document and set the type again only to throw the result away.
    let mut h = harness(type_app(10.0));
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(8.0, 8.0));
    h.run_steps(1);

    // A job that is never dropped asks once before it sets the type and once after.
    let asked = std::cell::Cell::new(0);
    let kept = sharp_type::render_now(h.state(), &|| {
        asked.set(asked.get() + 1);
        false
    });
    assert!(kept.expect("the scaled box wants the type set again").is_ok());
    assert_eq!(asked.get(), 2, "the job asks whether it was dropped before setting the type again");

    // A dropped job stops at the first question.
    asked.set(0);
    let dropped = sharp_type::render_now(h.state(), &|| {
        asked.set(asked.get() + 1);
        true
    });
    assert_eq!(dropped.expect("the scaled box wants the type set again").err().as_deref(), Some("canceled"));
    assert_eq!(asked.get(), 1, "a dropped job sets nothing again");
}

/// Adds a layer over the type that covers the document, in `blend`, and selects the type again.
fn add_layer_over_the_type(app: &mut PhotocraftApp, blend: photocraft_color::BlendMode) -> LayerId {
    let type_layer = app.session.active().unwrap().active_layer.unwrap();
    let mut band = photocraft_doc::Layer::raster("band", photocraft_color::PixelFormat::RGBA8);
    band.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 800, 400), &[0.5, 0.9, 0.4, 1.0]);
    band.blend = blend;
    let id = band.id;
    app.session
        .edit("add", |doc: &mut Document, _| {
            doc.layers.push(band);
            Ok(())
        })
        .unwrap();
    app.session.execute("layer.select", json!({ "layer": type_layer.0 })).unwrap();
    id
}

/// The tallest alpha among the moving texels: the type's own opacity is not in them while a composite lays it on.
fn most_opaque(app: &PhotocraftApp) -> f32 {
    moving_alpha(app).0.into_iter().fold(0.0, f32::max)
}

/// Free Transform on the type, under a layer that blends with it at half the type's opacity, with its preview ready.
fn open_under_a_blended_layer() -> (Harness, LayerId) {
    let mut app = type_app(10.0);
    let above = add_layer_over_the_type(&mut app, photocraft_color::BlendMode::Multiply);
    let type_layer = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("half", |doc: &mut Document, _| {
            doc.layer_mut(type_layer).unwrap().opacity = 0.5;
            Ok(())
        })
        .unwrap();
    let mut h = harness(app);
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(preview_ready(h.state()));
    (h, above)
}

/// #27067: a layer over the type that blends with it composites the type in its place, which takes the texels at any
/// size: scaled up, the type is set again as it is under a Normal layer, and its texels are read as the composite takes
/// them, without the opacity it lays on itself.
#[test]
fn type_under_a_blended_layer_is_set_again_when_scaled_up() {
    let (mut h, _) = open_under_a_blended_layer();
    assert!(h.state().transform_preview.as_ref().unwrap().bare, "the composite lays the opacity on");
    let before = h.state().transform_preview.as_ref().unwrap().textures.size();
    assert!(most_opaque(h.state()) > 0.9, "the texels are read bare");

    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(8.0, 8.0));
    settle(&mut h);
    let after = h.state().transform_preview.as_ref().unwrap().textures.size();
    assert!(after[0] * after[1] > 16 * before[0] * before[1], "the texels follow the box's scale: {before:?} -> {after:?}");
    assert!(most_opaque(h.state()) > 0.9, "still read bare: the composite applies the opacity once");
    let (composite, _) = crate::tools::transform_tool::styled_composite(h.state(), 1.0).expect("composited in its place");
    // Half of the type's colour over what is under it: the darkest pixel keeps about half of the white Background.
    let darkest = composite.pixels.iter().filter(|p| p.a() == 255).map(|p| p.r().max(p.g()).max(p.b())).min().expect("opaque pixels");
    assert!((100..=155).contains(&darkest), "the type's opacity applies once in the composite: {darkest}");
}

/// The layer over the type goes back to Normal while the box is open: the type is set again at the box's scale too,
/// and the canvas tints its texels with the opacity, so they don't hold it as well.
#[test]
fn type_is_set_again_once_the_layer_over_it_is_normal_again() {
    let (mut h, above) = open_under_a_blended_layer();
    let before = h.state().transform_preview.as_ref().unwrap().textures.size();
    h.state_mut()
        .session
        .edit("normal", |doc: &mut Document, _| {
            doc.layer_mut(above).unwrap().blend = photocraft_color::BlendMode::Normal;
            Ok(())
        })
        .unwrap();
    h.run_steps(2);
    assert!(!h.state().transform_preview.as_ref().unwrap().bare, "nothing composites the type any more");
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(8.0, 8.0));
    settle(&mut h);
    let after = h.state().transform_preview.as_ref().unwrap().textures.size();
    assert!(after[0] * after[1] > 16 * before[0] * before[1], "set again: {before:?} -> {after:?}");
    assert!(most_opaque(h.state()) > 0.9, "the texels leave the opacity to the tint: it applies once");
    let tint = h.state().transform_preview.as_ref().unwrap().opacity;
    assert!(tint < 0.6, "the canvas tints them with the type's opacity: {tint}");
}
