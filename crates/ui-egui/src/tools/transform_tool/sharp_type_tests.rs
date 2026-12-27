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
    h.run_steps(2);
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
    h.run_steps(2);
    assert_eq!(h.state().transform_preview.as_ref().unwrap().textures.size(), before);
}
