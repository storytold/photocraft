use super::*;
use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerMask, Size};
use serde_json::json;

fn set_preference(app: &mut crate::PhotocraftApp, enabled: bool) {
    app.run("prefs.set", json!({"path": "performance.foregroundCompositeCaching", "value": enabled})).unwrap();
    let ctx = app.ctx().clone();
    crate::prefs_ui::tick(app, &ctx, web_time::Instant::now());
}

fn cached_bytes(gpu: &GpuCanvas) -> u64 {
    let r = gpu.rs.renderer.read();
    r.callback_resources.get::<Resources>().unwrap().compositor.as_ref().unwrap().composite_cache_bytes()
}

#[test]
fn foreground_cache_preference_reaches_lazy_and_existing_canvas_compositors() {
    let _gpu = photocraft_testkit::gpu_lock();
    let rs = std::panic::catch_unwind(|| egui_kittest::wgpu::create_render_state(wgpu_setup(), Default::default()));
    let Ok(rs) = rs else {
        assert!(std::env::var_os("WGPU_BACKEND").is_none(), "the requested GPU backend could not initialize");
        eprintln!("skipping foreground cache: no GPU adapter");
        return;
    };
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.set_wgpu(rs);
    let gpu = app.gpu.clone().expect("GPU canvas");

    // Alternate affine blend modes over a background. Editing the lower middle of this stack
    // repeatedly provides enough passes on each side to populate both caches. Reveal-all masks
    // keep the layers in their own passes, so the prefix boundary survives a change in batching
    // when the foreground cache takes over.
    let mut doc = Document::new("foreground cache", Size::new(160, 96), ColorMode::Rgb, SampleType::U8);
    for i in 0..15 {
        let mut layer = Layer::raster("swatch", doc.pixel_format());
        layer.blend = [BlendMode::Normal, BlendMode::Multiply, BlendMode::Screen][i % 3];
        layer.mask = Some(LayerMask::reveal_all());
        let color = photocraft_raster::from_rgba(&doc.pixel_format(), [0.2, 0.6, 0.4, if i == 0 { 1.0 } else { 0.2 }]);
        layer.surface_mut().unwrap().fill_rect(doc.bounds(), &color);
        doc.layers.push(layer);
    }
    let idx = app.session.add_document(doc, None);
    app.sync_views();
    let layer = app.session.documents()[idx].doc.layers[3].id;
    let redraw = |app: &mut crate::PhotocraftApp, values: &[f32]| {
        for &opacity in values {
            app.run("layer.setProps", json!({"layer": layer.0, "opacity": opacity})).unwrap();
            let doc = &app.session.documents()[idx].doc;
            let result = gpu.refresh(doc.id.0, doc, None, None);
            assert!(result.kind.starts_with("gpu"), "canvas did not composite on the GPU: {result:?}");
        }
    };

    // Disable before the lazily created compositor exists; the prefix should still be populated.
    set_preference(&mut app, false);
    redraw(&mut app, &[0.5, 0.8, 0.4, 0.9]);
    let prefix = cached_bytes(&gpu);
    assert!(prefix > 0);

    set_preference(&mut app, true);
    redraw(&mut app, &[0.5, 0.8, 0.4, 0.9]);
    let both = cached_bytes(&gpu);
    assert!(both > prefix, "enabling builds the foreground cache: {prefix} -> {both}");

    // This Preference tick runs with no additional rendering, like an idle canvas after Apply.
    set_preference(&mut app, false);
    let remaining = cached_bytes(&gpu);
    assert!(remaining > 0 && remaining < both, "disabling releases the foreground cache before another render: {both} -> {remaining}");
    redraw(&mut app, &[0.7, 0.4, 0.6]);
    let after = cached_bytes(&gpu);
    assert!(after > 0 && after < both, "subsequent edits reuse only the lower-stack cache: {after}");
}
