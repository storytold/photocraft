use super::*;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 90, "height": 60})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            let s = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..60 {
                for x in 0..90 {
                    let v = ((x / 6 + y / 6) % 2) as f32;
                    s.write_pixel(x, y, &[v, 0.4, 1.0 - v, 1.0]);
                }
            }
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app
}

/// Sends one `ui` object to the open Filter Gallery, as `ui.menu.invoke {"ui": …}` does.
fn ui(app: &mut PhotocraftApp, v: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();

    crate::control::dialogs::workspace_ui(app, &ctx, KEY, &v)
}

/// The open gallery's stack as the workspace holds it.
fn effects_of(app: &PhotocraftApp) -> Vec<EffectLayer> {
    let id = app.gallery.as_ref().expect("the gallery is open").id;
    app.framework.dialogs.get_by_id::<Hosted>(id).expect("the gallery dialog").workspace().session().effects.clone()
}

fn source_of(app: &PhotocraftApp) -> Arc<PcGallerySource> {
    app.gallery.as_ref().unwrap().source.clone()
}

#[test]
fn stack_editing_and_commit_match_the_engine() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let r = crate::distort_ui::menu(&mut app, &ctx, KEY, &json!({})).unwrap().unwrap();
    assert_eq!(r["gallery"]["effects"].as_array().unwrap().len(), 1);
    ui(&mut app, json!({"filter": "cutout"})).unwrap();
    ui(&mut app, json!({"params": {"numberOfLevels": 3}})).unwrap();
    ui(&mut app, json!({"add": true})).unwrap();
    ui(&mut app, json!({"filter": "texturizer"})).unwrap();
    ui(&mut app, json!({"params": {"texture": "brick", "relief": 20}})).unwrap();
    ui(&mut app, json!({"add": true})).unwrap();
    ui(&mut app, json!({"filter": "glowingEdges"})).unwrap();
    ui(&mut app, json!({"toggle": 2})).unwrap();
    ui(&mut app, json!({"move": {"from": 1, "to": 0}})).unwrap();
    let d = describe(&app).unwrap();
    let keys: Vec<&str> = d["effects"].as_array().unwrap().iter().map(|e| e["filter"].as_str().unwrap()).collect();
    assert_eq!(keys, ["texturizer", "cutout", "glowingEdges"]);
    assert_eq!(d["effects"][2]["visible"], json!(false));
    let params = source_of(&app).command_params(&effects_of(&app));
    let before = app.session.active().unwrap().history.past_len();
    ui(&mut app, json!({"commit": true})).unwrap();
    take(&mut app, &ctx);
    assert!(app.gallery.is_none());
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
    let (id, p) = app.session.journal.last().cloned().unwrap();
    assert_eq!(id, KEY);
    assert_eq!(p["effects"], params["effects"]);
    // Re-opening starts from the last stack.
    crate::distort_ui::menu(&mut app, &ctx, KEY, &json!({})).unwrap().unwrap();
    assert_eq!(effects_of(&app).len(), 3);
    ui(&mut app, json!({"delete": true})).unwrap();
    assert_eq!(effects_of(&app).len(), 2);
    ui(&mut app, json!({"cancel": true})).unwrap();
    take(&mut app, &ctx);
    assert!(app.gallery.is_none());
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1, "cancel records nothing");
}

#[test]
fn smart_filter_double_click_edits_the_stored_gallery_stack() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let stack = json!({"effects": [{"filter": "chrome", "params": {"detail": 2, "smoothness": 9}, "visible": true}], "foreground": [1.0, 0.0, 0.0, 1.0], "background": [0.0, 0.0, 1.0, 1.0]});
    app.run(KEY, stack).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 2.0})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let smart = |app: &PhotocraftApp| match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
        photocraft_doc::LayerContent::Smart(sm) => sm.clone(),
        _ => panic!("not a smart object"),
    };
    let steps = app.session.active().unwrap().history.past_len();

    let sm = smart(&app);
    crate::smart_ui::open_editor(&mut app, &ctx, layer.0, &sm, 0);
    assert_eq!(app.framework.dialogs.stack().ids().count(), 1, "only the gallery opens, no generic parameter form");
    let g = app.gallery.as_ref().expect("the gallery dialog opens");
    assert_eq!((g.smart_filter, g.source.foreground, g.source.background), (Some(0), [1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]));
    let effects = effects_of(&app);
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0].filter, "chrome");
    assert_eq!(describe(&app).unwrap()["effects"][0]["params"]["detail"].as_f64(), Some(2.0));
    // The preview starts from the pixels below the filter (no blur, no chrome).
    let below = photocraft_engine::smart_cmds::render_below_filter(&app.session.active().unwrap().doc, &sm, 0).unwrap().unwrap();
    let source = source_of(&app);
    assert_eq!(source.src.read_region(source.canvas), below.read_region(source.canvas));

    ui(&mut app, json!({"params": {"detail": 7}})).unwrap();
    ui(&mut app, json!({"commit": true})).unwrap();
    take(&mut app, &ctx);
    assert!(app.gallery.is_none());
    let sm = smart(&app);
    assert_eq!(sm.smart_filters.len(), 2, "edited in place, not added");
    assert_eq!(sm.smart_filters[0].command, KEY);
    assert_eq!(sm.smart_filters[0].params["effects"][0]["params"]["detail"].as_f64(), Some(7.0));
    assert_eq!(sm.smart_filters[0].params["foreground"], json!([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(smart(&app).smart_filters[0].params["effects"][0]["params"]["detail"].as_f64(), Some(2.0));

    // Not a gallery filter / no such filter: an error, no dialog.
    assert!(open_smart_filter(&mut app, layer, 1).is_err());
    assert!(open_smart_filter(&mut app, layer, 9).is_err());
    assert!(app.gallery.is_none());
}

#[test]
fn preview_and_thumbnails_render() {
    let mut app = app();
    open(&mut app).unwrap();
    let source = source_of(&app);
    let effects = effects_of(&app);
    let before = source.preview().revision();
    let took = paint_preview(&source.src, source.canvas, &source.command_params(&effects), source.canvas, 1, &source.preview, &Interrupt::NONE).unwrap();
    assert!(took < Duration::from_secs(60));
    assert_ne!(source.preview().revision(), before, "the landed preview moves the picture's revision");
    let thumb = source.thumb_source();
    for f in GalleryFilter::ALL {
        let key = GalleryThumb::new(f.key());
        let ThumbRender::Ready(img) = thumb.render(&key, &ThumbRequest::for_cell(80.0, 1.0)) else { panic!("{}: not rendered at once", f.key()) };
        assert_eq!(img.size, THUMB, "{}", f.key());
    }
    // Preview equals the engine's algorithm on the sampled pixels.
    let params = source.command_params(&effects);
    let layer = app.gallery.as_ref().unwrap().layer;
    let src = sample(&source.src, source.canvas, 1);
    let a = render(&src, &params);
    let b = applied(&app, layer, &params).read_region(source.canvas);
    let worst = a.read_region(source.canvas).iter().zip(&b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
    assert!(worst < 2e-3, "preview differs from the result by {worst}");
}

#[test]
fn gallery_on_a_transparent_layer_shows_fixed_filter_samples() {
    let mut empty = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    empty.session.execute("file.new", json!({"width": 90, "height": 60})).unwrap();
    empty.session.execute("layer.new.layer", json!({})).unwrap();
    empty.sync_views();
    open(&mut empty).unwrap();
    let empty_source = source_of(&empty);
    assert!(empty_source.src.content_bounds().is_empty());
    let canvas = empty_source.canvas;
    let params = empty_source.command_params(&effects_of(&empty));
    paint_preview(&empty_source.src, canvas, &params, canvas, 1, &empty_source.preview, &Interrupt::NONE).unwrap();
    let (w, h) = (canvas.width() as usize, canvas.height() as usize);
    let mut preview = egui::ColorImage::new([w, h], vec![Color32::BLACK; w * h]);
    empty_source.preview.read(PixelRect::new(canvas.x0, canvas.y0, canvas.x1, canvas.y1), 1, &mut preview);
    assert!(preview.pixels.iter().all(|pixel| pixel.a() == 0));

    let mut painted = crate::distort_ui::component_tests::app("rgb", 16);
    painted.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    painted.session.tools.background = [0.0, 0.0, 1.0, 1.0];
    open(&mut painted).unwrap();
    let painted_source = source_of(&painted);
    let params = painted_source.command_params(&effects_of(&painted));
    assert_eq!(params["target"]["colors"], json!([0, 2]));
    assert_eq!(params["foreground"], json!([1.0, 0.0, 0.0, 1.0]));
    assert!(!painted_source.src.content_bounds().is_empty());

    let request = ThumbRequest::for_cell(80.0, 1.0);
    let category = GalleryFilter::ColoredPencil.category();
    for filter in GalleryFilter::ALL.iter().copied().filter(|filter| filter.category() == category) {
        let key = GalleryThumb::new(filter.key());
        let ThumbRender::Ready(empty_tile) = empty_source.thumb_source().render(&key, &request) else {
            panic!("{}: missing thumbnail on an empty layer", filter.key());
        };
        let ThumbRender::Ready(painted_tile) = painted_source.thumb_source().render(&key, &request) else {
            panic!("{}: missing thumbnail on a painted layer", filter.key());
        };
        assert_eq!(empty_tile.size, THUMB, "{}", filter.key());
        assert!(empty_tile.pixels.iter().any(|pixel| pixel.a() != 0), "{}: transparent thumbnail", filter.key());
        assert_eq!(empty_tile.pixels, painted_tile.pixels, "{}: thumbnail depends on the layer, swatches or channel target", filter.key());
        if filter == GalleryFilter::ColoredPencil {
            assert_ne!(empty_tile.pixels, image(&empty_source.thumb_src, THUMB[0], THUMB[1]).pixels);
        }
    }
}

#[test]
fn native_component_gallery_previews_match_commit_and_capture_the_target() {
    for mode in ["rgb", "cmyk", "lab"] {
        for depth in [8, 16, 32] {
            for alpha in [true, false] {
                let fixture = crate::distort_ui::component_tests::app(mode, depth);
                let mut app = if alpha { fixture } else { crate::distort_ui::component_tests::without_alpha(fixture) };
                let ctx = app.ctx().clone();
                open(&mut app).unwrap();
                ui(&mut app, json!({"filter": "cutout"})).unwrap();
                let source = source_of(&app);
                let params = source.command_params(&effects_of(&app));
                let before = source.src.as_ref().clone();
                let bounds = source.canvas;
                let layer = app.gallery.as_ref().unwrap().layer;
                let preview = preview_pixels(&before, bounds, &params, bounds, 1, &Interrupt::NONE).unwrap();
                crate::distort_ui::component_tests::protected(&before, &preview, bounds);
                let thumbnail = render(&before, &params);
                crate::distort_ui::component_tests::protected(&before, &thumbnail, bounds);
                app.run("channel.target", json!({"channel":{"color":1}})).unwrap();
                ui(&mut app, json!({"commit": true})).unwrap();
                take(&mut app, &ctx);
                let after = app.session.active().unwrap().doc.layer(layer).unwrap().surface().unwrap();
                assert_eq!(after.read_region(bounds), preview.read_region(bounds));
            }
        }
    }
}

/// A 240×160 layer with gradients, edges and fine detail, so every gallery filter has
/// something to draw.
fn photo_app() -> Box<PhotocraftApp> {
    let (w, h) = (240, 160);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": w, "height": h})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            let s = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..h {
                for x in 0..w {
                    let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
                    let disc = (((x - 150) * (x - 150) + (y - 70) * (y - 70)) < 45 * 45) as i32 as f32;
                    let stripes = ((x + y) / 11 % 2) as f32;
                    s.write_pixel(x, y, &[u * 0.8 + disc * 0.2, 0.25 + 0.5 * stripes * (1.0 - disc), v * (1.0 - disc) + disc * 0.9, 1.0]);
                }
            }
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app
}

/// What OK applies: `filter.filterGallery` with `params` on a copy of the document.
fn applied(app: &PhotocraftApp, layer: LayerId, params: &Value) -> Surface {
    let mut s2 = photocraft_engine::Session::new();
    s2.add_document(app.session.active().unwrap().doc.as_ref().clone(), None);
    s2.select_layer(layer).unwrap();
    s2.execute(KEY, params.clone()).unwrap();
    s2.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().clone()
}

/// Mean of `k`×`k` blocks (opaque layers), written independently of [`reduce`].
fn box_mean(surf: &Surface, r: Rect, k: i32) -> Vec<f32> {
    let mut out = Vec::new();
    let mut px = [0.0f32; 4];
    for by in (r.y0..r.y1).step_by(k as usize) {
        for bx in (r.x0..r.x1).step_by(k as usize) {
            let mut sum = [0.0f32; 4];
            let mut n = 0.0;
            for y in by..(by + k).min(r.y1) {
                for x in bx..(bx + k).min(r.x1) {
                    surf.read_pixel(x, y, &mut px);
                    sum.iter_mut().zip(px).for_each(|(s, v)| *s += v);
                    n += 1.0;
                }
            }
            out.extend(sum.map(|s| s / n));
        }
    }
    out
}

/// Mean absolute RGB difference.
fn mean_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    let (sum, n) = a.chunks(4).zip(b.chunks(4)).fold((0.0, 0.0), |(s, n), (p, q)| (s + (0..3).map(|c| (p[c] - q[c]).abs()).sum::<f32>(), n + 3.0));
    sum / n
}

#[test]
fn zoomed_out_preview_matches_the_applied_result_scaled_down() {
    // #2502: below 100 % the preview filtered every k-th pixel with the same params, so
    // strokes, grain and textures showed several times too large.
    let mut app = photo_app();
    open(&mut app).unwrap();
    let source = source_of(&app);
    let layer = app.gallery.as_ref().unwrap().layer;
    for f in ["graphicPen", "charcoal", "reticulation", "stainedGlass", "spatter", "chalkCharcoal"] {
        ui(&mut app, json!({"filter": f})).unwrap();
        let params = source.command_params(&effects_of(&app));
        // The preview stores each 4×4 average in the 8-bit document format, so the reference is rounded the same way.
        let reference: Vec<f32> = box_mean(&applied(&app, layer, &params), source.canvas, 4).iter().map(|v| (v * 255.0).round() / 255.0).collect();
        // A render request at 25 % shows the whole layer, averaged 4×4.
        let k = preview_factor(0.25);
        assert_eq!(k, 4, "{f}: at 25 % the preview averages 4×4");
        let before = source.preview().revision();
        paint_preview(&source.src, source.canvas, &params, source.canvas, k, &source.preview, &Interrupt::NONE).unwrap();
        assert_ne!(source.preview().revision(), before, "{f}: the render landed");
        let vis = source.canvas;
        let shown = preview_pixels(&source.src, source.canvas, &params, vis, k, &Interrupt::NONE).unwrap();
        let (w, h) = (reduced(vis.width(), k) as i32, reduced(vis.height(), k) as i32);
        let diff = mean_diff(&shown.read_region(Rect::new(0, 0, w, h)), &reference);
        // The old preview (every 4th pixel, filtered at that size) for comparison.
        let old = mean_diff(&render(&sample(&source.src, vis, k), &params).read_region(Rect::new(0, 0, w, h)), &reference);
        assert!(diff < 1e-3, "{f}: preview differs from the applied result by {diff}");
        assert!(old > 20.0 * diff.max(1e-3), "{f}: the old preview differed by only {old}");
    }
}

#[test]
fn a_region_renders_the_same_pixels_as_the_full_result() {
    // Zoomed in, only the visible part renders: noise, cells and textures are seeded by
    // document position, and the filters read their reach around the region.
    let mut app = photo_app();
    open(&mut app).unwrap();
    let source = source_of(&app);
    let layer = app.gallery.as_ref().unwrap().layer;
    let region = Rect::new(37, 21, 151, 117);
    for f in GalleryFilter::ALL {
        ui(&mut app, json!({"filter": f.key()})).unwrap();
        let params = source.command_params(&effects_of(&app));
        let full = applied(&app, layer, &params).read_region(region);
        let part = preview_pixels(&source.src, source.canvas, &params, region, 1, &Interrupt::NONE).unwrap();
        let part = part.read_region(Rect::new(0, 0, region.width() as i32, region.height() as i32));
        let worst = full.iter().zip(&part).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        // Both sides round to the 8-bit document, so a value on the edge may land one level apart.
        assert!(worst < 1.5 / 255.0, "{}: region differs from the full result by {worst}", f.key());
    }
}

#[test]
fn reduce_averages_blocks_weighted_by_alpha() {
    let mut s = Surface::new(photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::F32, true));
    s.write_pixel(0, 0, &[1.0, 0.0, 0.0, 1.0]);
    s.write_pixel(1, 0, &[0.0, 1.0, 0.0, 0.0]); // transparent: its colour doesn't count
    s.write_pixel(2, 0, &[0.2, 0.4, 0.6, 1.0]); // a partial block at the edge
    let r = reduce(&s, Rect::new(0, 0, 3, 2), 2).read_region(Rect::new(0, 0, 2, 1));
    assert_eq!(r, [1.0, 0.0, 0.0, 0.25, 0.2, 0.4, 0.6, 0.5]);
    assert_eq!(reduce(&s, Rect::EMPTY, 2).content_bounds(), Rect::EMPTY);
}

#[test]
fn background_preview_renders_off_the_ui_thread() {
    let mut app = photo_app();
    open(&mut app).unwrap();
    ui(&mut app, json!({"filter": "graphicPen"})).unwrap();
    let source = source_of(&app);
    let before = source.preview().revision();
    let params = source.command_params(&effects_of(&app));
    let ui_thread = std::thread::current().id();
    let worker_source = source.clone();
    let worker = std::thread::spawn(move || {
        let s = &worker_source;
        (std::thread::current().id(), paint_preview(&s.src, s.canvas, &params, s.canvas, 1, &s.preview, &Interrupt::NONE))
    });
    let (thread, done) = worker.join().unwrap();
    assert_ne!(thread, ui_thread);
    done.unwrap();
    assert_ne!(source.preview().revision(), before, "the landing bumps the preview raster's revision");
}

/// Preview cost on 24 MP: `cargo test -p photocraft-ui-egui --lib bench_gallery_preview -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_gallery_preview() {
    let (w, h) = (6000, 4000);
    let canvas = Rect::new(0, 0, w, h);
    let mut s = Surface::new(photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8, true));
    s.fill_rect(canvas, &[0.5, 0.4, 0.3, 1.0]);
    for y in (0..h).step_by(9) {
        s.fill_rect(Rect::new(0, y, w, y + 3), &[0.9, 0.8, 0.2, 1.0]);
    }
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
    let t = std::time::Instant::now();
    std::hint::black_box(reduce(&s, canvas, 8));
    println!("{:>14}: {:>7.0} ms", "reduce 1/8", ms(t));
    for f in ["graphicPen", "charcoal", "reticulation", "stainedGlass", "spatter", "roughPastels"] {
        let p = json!({"effects": [{"filter": f}]});
        let t = std::time::Instant::now();
        std::hint::black_box(render(&sample(&s, canvas, 8), &p));
        let old = ms(t);
        let t = std::time::Instant::now();
        std::hint::black_box(preview_pixels(&s, canvas, &p, canvas, 8, &Interrupt::NONE));
        let fit = ms(t);
        let t = std::time::Instant::now();
        std::hint::black_box(preview_pixels(&s, canvas, &p, Rect::new(2400, 1600, 3500, 2400), 1, &Interrupt::NONE));
        let screen = ms(t);
        println!("{f:>14}: old fit {old:>5.0} ms, new fit {fit:>6.0} ms, new 100 % (1100x800) {screen:>5.0} ms");
    }
}

/// The Glow Color swatch asks the app for a colour; the dialog's floats stay exact through OK and
/// Cancel on the opening colour and change only on a new pick. The command records the colour linear.
#[test]
fn glow_color_keeps_exact_floats_until_a_new_pick_and_stores_linear() {
    use egui_kittest::kittest::Queryable;
    let mut app = app();
    open(&mut app).unwrap();
    ui(&mut app, json!({"filter": "neonGlow"})).unwrap();
    ui(&mut app, json!({"params": {"glowColor": [0.123456, 0.234567, 0.345678]}})).unwrap();
    let ctx = app.ctx().clone();
    let mut h = egui_kittest::Harness::builder().with_context(ctx.clone()).with_size(egui::vec2(1200.0, 800.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.framework.dialogs.run(ui);
            take(app, ui.ctx());
        },
        app,
    );
    let glow = |app: &PhotocraftApp| -> Vec<f64> {
        describe(app).unwrap()["effects"][0]["params"]["glowColor"].as_array().unwrap().iter().filter_map(Value::as_f64).collect()
    };
    let exact = [0.123456, 0.234567, 0.345678];
    let near = |got: &[f64], want: &[f64], eps: f64| got.iter().zip(want).all(|(a, b)| (a - b).abs() < eps);
    h.run_steps(3);
    // OK on the opening colour keeps the floats.
    h.get_by_role_and_label(egui::accesskit::Role::ColorWell, "Glow Color").click();
    h.run_steps(3);
    assert_eq!(h.state().framework.dialogs.stack().ids().count(), 2, "the swatch opens the colour picker as a child");
    let picker = |app: &PhotocraftApp| app.framework.dialogs.stack().top().expect("the colour picker is on top");
    let id = picker(h.state());
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(near(&glow(h.state()), &exact, 1e-6), "{:?}", glow(h.state()));
    // Cancel keeps them too.
    h.get_by_role_and_label(egui::accesskit::Role::ColorWell, "Glow Color").click();
    h.run_steps(3);
    let id = picker(h.state());
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(near(&glow(h.state()), &exact, 1e-6), "{:?}", glow(h.state()));
    // A new pick stores the linear colour.
    h.get_by_role_and_label(egui::accesskit::Role::ColorWell, "Glow Color").click();
    h.run_steps(3);
    let id = picker(h.state());
    crate::color_picker_ui::testing::set_color(h.state_mut(), id, "#8040ff");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    let recorded = |app: &PhotocraftApp| -> Vec<f64> {
        let g = app.gallery.as_ref().expect("the gallery is open");
        let hosted = app.framework.dialogs.get_by_id::<Hosted>(g.id).expect("the gallery dialog");
        g.source.command_params(&hosted.workspace().session().effects)["effects"][0]["params"]["glowColor"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_f64)
            .collect()
    };
    assert!(near(&recorded(h.state())[..3], &[0.21586, 0.05127, 1.0], 1e-3), "{:?}", recorded(h.state()));
}

type GalleryHarness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

fn open_gallery(mut app: Box<PhotocraftApp>) -> GalleryHarness {
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, KEY, json!({})).unwrap();
    let mut gallery = egui_kittest::Harness::builder().with_context(ctx).with_size(egui::vec2(1500.0, 950.0)).with_pixels_per_point(1.25).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.framework.dialogs.run(ui);
        },
        app,
    );
    gallery.run_steps(4);
    gallery
}

fn drawn_thumbnail_textures(ctx: &egui::Context, output: &egui::FullOutput) -> Vec<(egui::TextureId, egui::Rect)> {
    let painted = ctx.tessellate(output.shapes.clone(), output.pixels_per_point);
    let manager = ctx.tex_manager();
    let textures = manager.read();
    let mut bounds = std::collections::HashMap::<_, egui::Rect>::new();
    for item in painted {
        if let egui::epaint::Primitive::Mesh(mesh) = item.primitive
            && textures.meta(mesh.texture_id).is_some_and(|meta| meta.name.contains("filterGallery.thumbs"))
        {
            let visible = mesh.calc_bounds().intersect(item.clip_rect);
            if visible.is_positive() {
                bounds.entry(mesh.texture_id).and_modify(|rect| *rect = rect.union(visible)).or_insert(visible);
            }
        }
    }
    let mut drawn: Vec<_> = bounds.into_iter().collect();
    // Texture ids and upload order can change. The same Artistic filters occupy the same grid slots.
    drawn.sort_by(|(_, a), (_, b)| a.min.y.total_cmp(&b.min.y).then_with(|| a.min.x.total_cmp(&b.min.x)));
    drawn
}

fn painted_thumbnails(gallery: &GalleryHarness) -> Vec<[usize; 2]> {
    let drawn = drawn_thumbnail_textures(&gallery.ctx, gallery.output());
    let manager = gallery.ctx.tex_manager();
    let textures = manager.read();
    drawn.iter().map(|(id, _)| textures.meta(*id).unwrap().size).collect()
}

fn uploaded_thumbnails(app: &mut PhotocraftApp, ctx: &egui::Context, expected: usize) -> Vec<Arc<egui::ColorImage>> {
    let mut input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1500.0, 950.0))), ..Default::default() };
    input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.25);
    // Read FullOutput directly: the harness renderer takes its texture deltas before output() sees them.
    let mut uploaded = std::collections::HashMap::new();
    for _ in 0..24 {
        let mut output = ctx.run_ui(input.clone(), |ui| {
            ui.scope_builder(egui::UiBuilder::new(), |ui| {
                egui::Frame::central_panel(ui.style()).outer_margin(8.0).inner_margin(0.0).show(ui, |ui| {
                    app.framework.dialogs.run(ui);
                });
            });
        });
        for (&id, changes) in &output.textures_delta.set {
            if let Some(change) = changes.last().filter(|change| change.pos.is_none()) {
                let egui::ImageData::Color(image) = &change.image;
                uploaded.insert(id, image.clone());
            } else {
                uploaded.remove(&id);
            }
        }
        for id in &output.textures_delta.free {
            uploaded.remove(id);
        }
        output.textures_delta.clear();
        let drawn = drawn_thumbnail_textures(ctx, &output);
        // Each open starts a new upload record. A cached stand-in from a previous open cannot satisfy it.
        if drawn.len() == expected && drawn.iter().all(|(id, _)| uploaded.contains_key(id)) {
            assert!(drawn.windows(2).all(|pair| pair[0].1.min != pair[1].1.min), "each thumbnail occupies a distinct grid slot");
            return drawn.iter().map(|(id, _)| uploaded[id].clone()).collect();
        }
    }
    panic!("expected {expected} drawn Artistic thumbnails with fresh full uploads");
}

#[test]
fn gallery_browser_paints_filter_thumbnails() {
    let mut app = app();
    app.run("edit.fill", json!({"color": "#3366cc"})).unwrap();
    let gallery = open_gallery(app);
    let artistic = GalleryFilter::ALL.iter().filter(|f| f.category() == GalleryFilter::ColoredPencil.category()).count();
    let thumbs = painted_thumbnails(&gallery);
    assert_eq!(thumbs.len(), artistic, "every filter in the open Artistic category is painted");
    assert!(thumbs.iter().all(|size| size[0] > 1 && size[1] > 1));
}

/// The sizes are fixed, so the uploaded pixels show whether a tile is painted.
#[test]
fn gallery_browser_uploads_visible_distinct_thumbnails() {
    let mut app = app();
    app.run("edit.fill", json!({"color": "#3366cc"})).unwrap();
    let ctx = app.ctx().clone();
    ctx.all_styles_mut(|style| style.animation_time = 0.0);
    crate::menus::invoke(&mut app, &ctx, KEY, json!({})).unwrap();
    let artistic = GalleryFilter::ALL.iter().filter(|f| f.category() == GalleryFilter::ColoredPencil.category()).count();
    let thumbs = uploaded_thumbnails(&mut app, &ctx, artistic);
    for (slot, image) in thumbs.iter().enumerate() {
        assert!(image.pixels.iter().any(|pixel| pixel.a() != 0), "Artistic tile {slot} is transparent");
    }
    assert!(thumbs.iter().any(|image| image.pixels != thumbs[0].pixels), "every Artistic tile shows the same picture");
}

#[test]
fn gallery_paints_fixed_thumbnails_on_empty_and_painted_layers() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    let ctx = app.ctx().clone();
    ctx.all_styles_mut(|style| style.animation_time = 0.0);
    crate::menus::invoke(&mut app, &ctx, KEY, json!({})).unwrap();
    let artistic = GalleryFilter::ALL.iter().filter(|f| f.category() == GalleryFilter::ColoredPencil.category()).count();
    let empty = uploaded_thumbnails(&mut app, &ctx, artistic);
    assert!(source_of(&app).src.content_bounds().is_empty());
    assert!(empty.iter().all(|image| image.size[0] > 1 && image.size[1] > 1), "every Artistic tile is painted on the empty layer");

    ui(&mut app, json!({"cancel": true})).unwrap();
    take(&mut app, &ctx);
    app.run("edit.fill", json!({"color": "#3366cc"})).unwrap();
    crate::menus::invoke(&mut app, &ctx, KEY, json!({})).unwrap();
    let painted = uploaded_thumbnails(&mut app, &ctx, artistic);
    assert!(!source_of(&app).src.content_bounds().is_empty());
    assert!(painted.iter().all(|image| image.size[0] > 1 && image.size[1] > 1), "every Artistic tile is painted after reopening");

    for (slot, (empty, painted)) in empty.iter().zip(&painted).enumerate() {
        assert!(empty.pixels.iter().any(|pixel| pixel.a() != 0), "Artistic tile {slot} is transparent");
        assert_eq!(empty.size, painted.size, "Artistic tile {slot} changed size on reopening");
        assert!(empty.pixels == painted.pixels, "Artistic tile {slot} changed pixels on reopening");
    }
}

/// The window opens by the menu entry, a shortcut or `ui.menu.invoke` alike, so `open` itself refuses
/// a document the command refuses: OK would be refused there and the work lost.
#[test]
fn the_gallery_does_not_open_in_a_document_it_refuses() {
    let mut app = app();
    open(&mut app).unwrap();
    app.gallery = None;
    app.run("image.mode.bits16", json!({})).unwrap();
    let why = open(&mut app).unwrap_err();
    assert!(why.contains("16-bit"), "{why}");
    assert!(app.gallery.is_none());
}

#[test]
fn a_new_gallery_picture_never_repeats_an_earlier_ones_revision() {
    // The workspace's display keeps its textures between sessions: a new session's first preview of a same-size
    // document read as already shown (photocraft#26181).
    let size = PixelSize::new(4, 4);
    let a = SharedPicture::new(size);
    a.replace(egui::ColorImage::filled([4, 4], Color32::BLACK), 1, [0, 0]);
    let b = SharedPicture::new(size);
    b.replace(egui::ColorImage::filled([4, 4], Color32::RED), 1, [0, 0]);
    assert_ne!(a.revision(), b.revision());
}

/// An adjustment layer has no pixels: the gallery shows its targeted mask in gray, and OK changes that mask alone,
/// as previewed (#30210).
#[test]
fn the_gallery_edits_an_adjustment_layers_targeted_mask() {
    let mut app = app();
    let ctx = app.ctx().clone();
    // Half of the mask is painted; the white half stores nothing.
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    app.run("channel.target.layerMask", json!({})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 45, "height": 60})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let target = json!({"target": "mask"});
    assert!(!crate::menus::is_enabled(&app, "filter.blurGallery.fieldBlur"));
    open(&mut app).unwrap();
    ui(&mut app, json!({"filter": "grain"})).unwrap();
    let source = source_of(&app);
    let preview = preview_pixels(&source.src, source.canvas, &source.command_params(&effects_of(&app)), source.canvas, 1, &Interrupt::NONE).unwrap();
    let shown = image(&preview, 90, 60);
    assert!(shown.pixels.iter().all(|p| p.r() == p.g() && p.g() == p.b()), "gray preview");
    let tone = |x0: usize| shown.pixels.iter().enumerate().filter(|(i, _)| i % 90 / 45 == x0).map(|(_, p)| u32::from(p.r())).sum::<u32>();
    assert!(tone(0) < tone(1), "the painted half is darker");
    let before = app.session.active().unwrap().doc.clone();
    let steps = app.session.active().unwrap().history.past_len();
    ui(&mut app, json!({"commit": true})).unwrap();
    take(&mut app, &ctx);
    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1);
    let id = st.active_layer.unwrap();
    let mask = crate::distort_ui::component_tests::plane(&app, &target);
    assert_eq!(mask.read_region(source.canvas), preview.read_region(source.canvas), "OK applies what the preview shows");
    assert_ne!(mask.read_region(source.canvas), source.src.read_region(source.canvas));
    let mut rest = (*st.doc).clone();
    rest.layer_mut(id).unwrap().mask = before.layer(id).unwrap().mask.clone();
    assert!(rest.layers == before.layers && rest.channels == before.channels, "only the mask changed");
    assert!(crate::menus::is_enabled(&app, "filter.lastFilter"));
}

/// A targeted alpha channel over an adjustment layer opens the same way: shown and edited itself (#30210).
#[test]
fn the_gallery_edits_an_alpha_channel_over_an_adjustment_layer() {
    let (mut app, target) = crate::distort_ui::component_tests::gray_target("alpha");
    let ctx = app.ctx().clone();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "saved"})).unwrap();
    open(&mut app).unwrap();
    ui(&mut app, json!({"filter": "grain"})).unwrap();
    let source = source_of(&app);
    let plane = |app: &PhotocraftApp| crate::distort_ui::component_tests::plane(app, &target).read_region(source.canvas);
    let before = plane(&app);
    let layers = app.session.active().unwrap().doc.layers.clone();
    assert_eq!(source.src.read_region(source.canvas), before, "the gallery shows the channel");
    ui(&mut app, json!({"commit": true})).unwrap();
    take(&mut app, &ctx);
    assert_ne!(plane(&app), before);
    assert!(app.session.active().unwrap().doc.layers == layers, "the layers are untouched");
}

/// The filters that draw a new pattern on every run (#28574, #28770).
const RANDOM: [&str; 4] = ["spatter", "sprayedStrokes", "diffuseGlow", "oceanRipple"];

fn active_pixels(app: &PhotocraftApp) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

/// Opens the gallery, draws the preview of its whole stack and returns it with the pixels OK gives.
fn previewed_and_applied(app: &mut PhotocraftApp, filter: Option<&str>) -> (egui::ColorImage, egui::ColorImage, Vec<f32>) {
    let ctx = app.ctx().clone();
    crate::distort_ui::menu(app, &ctx, KEY, &json!({})).unwrap().unwrap();
    if let Some(filter) = filter {
        ui(app, json!({"filter": filter})).unwrap();
    }
    let source = source_of(app);
    let canvas = source.canvas;
    let preview = preview_pixels(&source.src, canvas, &source.command_params(&effects_of(app)), canvas, 1, &Interrupt::NONE).unwrap();
    let preview = image(&preview, 90, 60);
    ui(app, json!({"commit": true})).unwrap();
    take(app, &ctx);
    let st = app.session.active().unwrap();
    let applied = image(st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap(), 90, 60);
    (preview, applied, active_pixels(app))
}

#[test]
fn ok_applies_the_previewed_pattern_and_the_next_window_draws_another() {
    for filter in RANDOM {
        let mut app = app();
        let (preview, applied, first) = previewed_and_applied(&mut app, Some(filter));
        assert!(preview == applied, "{filter}: OK applies what the preview showed");
        app.session.execute("edit.undo", json!({})).unwrap();
        let (preview, applied, second) = previewed_and_applied(&mut app, None);
        assert!(preview == applied, "{filter}: the second window");
        assert!(first != second, "{filter}: a second run draws another pattern");
        app.session.execute("edit.undo", json!({})).unwrap();
        app.session.execute("filter.lastFilter", json!({})).unwrap();
        assert!(active_pixels(&app) != second, "{filter}: Last Filter draws another pattern");
    }
}

#[test]
fn the_window_shows_no_seed_and_does_not_keep_a_scripts() {
    let mut app = app();
    let ctx = app.ctx().clone();
    for filter in RANDOM {
        assert!(PcCatalog.filter(filter).unwrap().params.iter().all(|param| param.key != "seed"), "{filter}");
        app.run(KEY, json!({"effects": [{"filter": filter, "params": {"seed": 5}}]})).unwrap();
        crate::distort_ui::menu(&mut app, &ctx, KEY, &json!({})).unwrap().unwrap();
        let effects = effects_of(&app);
        assert_eq!((effects[0].filter.as_str(), effects[0].fields.contains("seed")), (filter, false));
        ui(&mut app, json!({"cancel": true})).unwrap();
        take(&mut app, &ctx);
    }
}

#[test]
fn editing_a_smart_filter_keeps_its_pattern() {
    for (filter, seed) in RANDOM.iter().flat_map(|filter| [(filter, None), (filter, Some(5))]) {
        let mut app = app();
        let ctx = app.ctx().clone();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let params = seed.map_or(json!({}), |seed| json!({"seed": seed}));
        app.run(KEY, json!({"effects": [{"filter": filter, "params": params}]})).unwrap();
        let before = active_pixels(&app);
        let layer = app.session.active().unwrap().active_layer.unwrap();
        open_smart_filter(&mut app, layer, 0).unwrap();
        ui(&mut app, json!({"commit": true})).unwrap();
        take(&mut app, &ctx);
        assert!(app.session.journal.last().unwrap().0 == "layer.smartFilter.setParams");
        assert!(active_pixels(&app) == before, "{filter}, seed {seed:?}");
    }
}

/// The seed each effect of the open window's stack would run with, in list order.
fn seeds_of(app: &PhotocraftApp) -> Vec<Option<u64>> {
    let params = source_of(app).command_params(&effects_of(app));
    let seed = |e: &Value| e["params"].get("seed").or_else(|| e["params"].get(DRAWN_SEED)).and_then(Value::as_u64);
    params["effects"].as_array().unwrap().iter().map(seed).collect()
}

#[test]
fn an_effect_keeps_its_pattern_while_other_layers_move() {
    let mut app = app();
    let ctx = app.ctx().clone();
    crate::distort_ui::menu(&mut app, &ctx, KEY, &json!({})).unwrap().unwrap();
    for step in [json!({"filter": "cutout"}), json!({"add": true}), json!({"filter": "spatter"}), json!({"add": true})] {
        ui(&mut app, step).unwrap();
    }
    let of = |app: &PhotocraftApp| -> Vec<(String, Option<u64>)> {
        let mut seeds: Vec<_> = effects_of(app).into_iter().map(|e| e.filter).zip(seeds_of(app)).collect();
        seeds.sort();
        seeds
    };
    let before = of(&app);
    let random: Vec<Option<u64>> = before.iter().filter(|(filter, _)| filter == "spatter").map(|(_, seed)| *seed).collect();
    assert!(random.len() == 2 && random[0].is_some() && random[0] != random[1], "two Spatter layers have their own patterns: {before:?}");
    ui(&mut app, json!({"move": {"from": 0, "to": 2}})).unwrap();
    assert_eq!(of(&app), before);
}

/// The window opens on the last stack used: its effects draw their own patterns, as those of a new stack do.
#[test]
fn each_effect_of_a_reopened_stack_has_its_own_pattern() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.run(KEY, json!({"effects": [{"filter": "spatter", "params": {}}, {"filter": "spatter", "params": {"sprayRadius": 9}}]})).unwrap();
    crate::distort_ui::menu(&mut app, &ctx, KEY, &json!({})).unwrap().unwrap();
    let seeds = seeds_of(&app);
    assert!(seeds.len() == 2 && seeds[0].is_some() && seeds[1].is_some() && seeds[0] != seeds[1], "{seeds:?}");
    let params = source_of(&app).command_params(&effects_of(&app));
    assert_eq!(params["effects"][1]["params"]["sprayRadius"].as_f64(), Some(9.0), "the stack is the last one");
}

/// New effect layer copies the selected effect, but not the pattern that the smart filter stored for it.
#[test]
fn a_copy_of_a_stored_effect_draws_its_own_pattern() {
    for stored in [json!({}), json!({"seed": 7})] {
        let mut app = app();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let layer = app.session.active().unwrap().active_layer.unwrap();
        app.run(KEY, json!({"effects": [{"filter": "cutout"}]})).unwrap();
        let effects = json!([{"filter": "spatter", "params": stored}, {"filter": "spatter", "params": stored}]);
        app.run("layer.smartFilter.setParams", json!({"layer": layer.0, "index": 0, "params": {"effects": effects}})).unwrap();
        open_smart_filter(&mut app, layer, 0).unwrap();
        let kept = Some(stored["seed"].as_u64().unwrap_or(0));
        assert_eq!(seeds_of(&app), [kept, kept], "stored effects keep their pattern");
        ui(&mut app, json!({"select": 0})).unwrap();
        ui(&mut app, json!({"add": true})).unwrap();
        let seeds = seeds_of(&app);
        assert_eq!((seeds[0], seeds[2]), (kept, kept));
        let copy = seeds[1];
        assert!(copy.is_some() && copy != kept, "{seeds:?}");
        ui(&mut app, json!({"select": 0})).unwrap();
        ui(&mut app, json!({"delete": true})).unwrap();
        assert_eq!(seeds_of(&app), [copy, kept], "the copy's pattern stays without the original");
    }
}

#[test]
fn only_an_effect_changed_in_a_smart_filter_draws_a_new_pattern() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.run(KEY, json!({"effects": [{"filter": "cutout"}]})).unwrap();
    // As a file from before there was a seed holds it.
    app.run("layer.smartFilter.setParams", json!({"layer": layer.0, "index": 0, "params": {"effects": [{"filter": "oceanRipple", "params": {}}]}})).unwrap();
    let before = active_pixels(&app);
    open_smart_filter(&mut app, layer, 0).unwrap();
    assert_eq!(seeds_of(&app), [Some(0)], "the stored effect keeps the fixed pattern");
    ui(&mut app, json!({"filter": "spatter"})).unwrap();
    let drawn = seeds_of(&app);
    assert!(drawn[0].is_some_and(|seed| seed != 0), "{drawn:?}");
    ui(&mut app, json!({"commit": true})).unwrap();
    take(&mut app, &ctx);
    assert!(active_pixels(&app) != before);
    open_smart_filter(&mut app, layer, 0).unwrap();
    assert_eq!(seeds_of(&app), drawn, "the smart filter stored the seed");
}
