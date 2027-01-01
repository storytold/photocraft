//! Regression tests for #29004: a Duotone document shows its ink colours on the canvas on both
//! sRGB and non-sRGB monitors, while keeping adjustment layers under the inks on the gray transfer
//! and leaving the stored document, Grayscale and Bitmap unchanged.

use super::*;
use craft::cms::{Builtin, Transform};
use photocraft_color::ColorMode;
use photocraft_engine::display_color::{DISPLAY_BPC, DISPLAY_INTENT};
use serde_json::json;

const RAMP: [u8; 5] = [0, 64, 128, 192, 255];

fn ramp_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": RAMP.len(), "height": 1, "mode": "gray"})).unwrap();
    app.session
        .edit("fill ramp", |doc, _| {
            let surf = doc.layers[0].surface_mut().unwrap();
            let fmt = surf.format();
            for (x, &v) in RAMP.iter().enumerate() {
                let g = f32::from(v) / 255.0;
                let px = photocraft_raster::from_rgba(&fmt, [g, g, g, 1.0]);
                surf.fill_rect(photocraft_geom::Rect::from_xywh(x as i32, 0, 1, 1), &px);
            }
            Ok(())
        })
        .unwrap();
    app
}

fn png_rgb_pixels(doc: &Document) -> Vec<[u8; 3]> {
    let out = photocraft_io::export_flat(doc, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let decoded = photocraft_codecs::decode(&out.bytes).unwrap().convert(photocraft_codecs::ChannelLayout::Rgb, photocraft_codecs::SampleType::U8);
    decoded.data().as_chunks::<3>().0.to_vec()
}

fn srgb_to_p3(pixels: &[[u8; 3]]) -> Vec<[u8; 3]> {
    let t = Transform::new(Builtin::Srgb.profile(), Builtin::DisplayP3.profile(), DISPLAY_INTENT, DISPLAY_BPC).unwrap();
    let flat: Vec<u8> = pixels.iter().flat_map(|p| *p).collect();
    let mut out = vec![0u8; flat.len()];
    t.convert_u8(&flat, 3, &mut out, 3, false).unwrap();
    out.as_chunks::<3>().0.to_vec()
}

fn canvas_rgb_pixels(app: &mut PhotocraftApp) -> Vec<[u8; 3]> {
    let (shown, _) = display_doc(app, 0);
    let (display, _) = canvas_display(app, &shown, None);
    let buf = photocraft_compose::flatten(&shown);
    let img = display_image(display.as_deref(), &buf);
    img.pixels.iter().map(|c| [c.r(), c.g(), c.b()]).collect()
}

fn assert_rgb_close(got: &[[u8; 3]], want: &[[u8; 3]], tol: i16, label: &str) {
    assert_eq!(got.len(), want.len(), "{label}: length");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        for c in 0..3 {
            assert!((i16::from(g[c]) - i16::from(w[c])).abs() <= tol, "{label} px[{i}]: got {g:?}, want {w:?}");
        }
    }
}

#[test]
fn monotone_orange_shows_ink_colours_on_non_srgb_and_srgb_monitors() {
    let mut app = ramp_app();
    app.run("image.mode.duotone", json!({"type": "monotone", "inks": [{"name": "Orange", "color": "#ff8000", "curve": [[0, 0], [100, 100]]}]})).unwrap();
    let before_duotone = app.session.documents()[0].doc.duotone.clone();
    let exported = png_rgb_pixels(&app.session.documents()[0].doc);
    let exported_p3 = srgb_to_p3(&exported);

    // Non-sRGB monitor + non-sRGB RGB working space: the ink colours are sRGB, so the canvas must
    // convert from sRGB to the monitor (not gray_as_rgb, and not Adobe RGB working space).
    app.run("edit.colorSettings", json!({"monitorProfile": "display-p3", "workingRgb": "adobe-rgb"})).unwrap();
    let p3_canvas = canvas_rgb_pixels(&mut app);
    assert_rgb_close(&p3_canvas, &exported_p3, 1, "monotone orange on Display P3");
    assert!(p3_canvas[0][0] > p3_canvas[0][1] + 50 && p3_canvas[0][1] > p3_canvas[0][2] + 50, "dark end stays orange on P3: {:?}", p3_canvas[0]);
    assert_eq!(p3_canvas[4], [255, 255, 255], "light end stays white");

    // The GPU / stroke display path passes the stored Duotone document to `canvas_display`; it
    // must resolve the same sRGB -> monitor display transform as `display_doc`'s copy.
    let stored = app.session.documents()[0].doc.clone();
    let (shown, _) = display_doc(&mut app, 0);
    let (d_stored, k_stored) = canvas_display(&app, &stored, None);
    let (d_shown, k_shown) = canvas_display(&app, &shown, None);
    assert_eq!(k_stored, k_shown, "stored doc and display_doc agree on display key");
    assert_eq!(d_stored.as_ref().map(|d| d.source.content_hash()), d_shown.as_ref().map(|d| d.source.content_hash()), "stored doc uses sRGB display source");

    // sRGB monitor: matches the PNG export directly.
    app.run("edit.colorSettings", json!({"monitorProfile": "srgb", "workingRgb": "adobe-rgb"})).unwrap();
    let srgb_canvas = canvas_rgb_pixels(&mut app);
    assert_rgb_close(&srgb_canvas, &exported, 1, "monotone orange on sRGB");

    // Stored document, mode, inks and gray pixels are untouched.
    let st = &app.session.documents()[0];
    assert_eq!(st.doc.mode, ColorMode::Duotone);
    assert_eq!(st.doc.duotone, before_duotone);
    let surf = st.doc.layers[0].surface().unwrap();
    for (x, &want) in RAMP.iter().enumerate() {
        let got = (surf.pixel(x as i32, 0)[0] * 255.0).round() as u8;
        assert_eq!(got, want, "stored gray pixel[{x}] unchanged");
    }
}

#[test]
fn two_three_and_four_inks_show_mixed_colours_on_non_srgb_monitor() {
    let configs = [
        (
            "duotone",
            json!({"type": "duotone", "inks": [
                {"name": "Black", "color": "#000000", "curve": [[0, 0], [100, 100]]},
                {"name": "Orange", "color": "#ff8000", "curve": [[0, 0], [100, 100]]}
            ]}),
        ),
        (
            "tritone",
            json!({"type": "tritone", "inks": [
                {"name": "Black", "color": "#000000", "curve": [[0, 0], [100, 100]]},
                {"name": "Orange", "color": "#ff8000", "curve": [[0, 0], [50, 70], [100, 100]]},
                {"name": "Teal", "color": "#0080a0", "curve": [[0, 0], [50, 30], [100, 100]]}
            ]}),
        ),
        (
            "quadtone",
            json!({"type": "quadtone", "inks": [
                {"name": "Black", "color": "#000000", "curve": [[0, 0], [100, 100]]},
                {"name": "Orange", "color": "#ff8000", "curve": [[0, 0], [50, 65], [100, 100]]},
                {"name": "Violet", "color": "#7030a0", "curve": [[0, 0], [50, 45], [100, 100]]},
                {"name": "Warm", "color": "#d8b060", "curve": [[0, 0], [50, 35], [100, 100]]}
            ]}),
        ),
    ];
    for (name, params) in configs {
        let mut app = ramp_app();
        app.run("image.mode.duotone", params).unwrap();
        let exported_p3 = srgb_to_p3(&png_rgb_pixels(&app.session.documents()[0].doc));
        app.run("edit.colorSettings", json!({"monitorProfile": "display-p3", "workingRgb": "adobe-rgb"})).unwrap();
        let got = canvas_rgb_pixels(&mut app);
        assert_rgb_close(&got, &exported_p3, 1, name);
        // Midtone must be chromatic, not neutral grey.
        let mid = got[2];
        assert!(mid[0].max(mid[1]).max(mid[2]) - mid[0].min(mid[1]).min(mid[2]) > 10, "{name} midtone not neutral: {mid:?}");
    }
}

#[test]
fn monotone_black_stays_neutral_on_non_srgb_monitor() {
    let mut app = ramp_app();
    app.run("image.mode.duotone", json!({"type": "monotone", "inks": [{"name": "Black", "color": "#000000", "curve": [[0, 0], [100, 100]]}]})).unwrap();
    app.run("edit.colorSettings", json!({"monitorProfile": "display-p3", "workingRgb": "adobe-rgb"})).unwrap();
    let got = canvas_rgb_pixels(&mut app);
    for (i, px) in got.iter().enumerate() {
        let spread = px[0].max(px[1]).max(px[2]) - px[0].min(px[1]).min(px[2]);
        assert!(spread <= 1, "monotone black px[{i}] stays neutral: {px:?}");
    }
}

#[test]
fn display_document_previews_show_ink_colours_on_non_srgb_monitor() {
    let mut app = ramp_app();
    app.run("image.mode.duotone", json!({"type": "monotone", "inks": [{"name": "Orange", "color": "#ff8000", "curve": [[0, 0], [100, 100]]}]})).unwrap();
    let exported_p3 = srgb_to_p3(&png_rgb_pixels(&app.session.documents()[0].doc));
    app.run("edit.colorSettings", json!({"monitorProfile": "display-p3", "workingRgb": "adobe-rgb"})).unwrap();

    // Previews (Move, Patch, blend mode, adjustments) build on `mode_cmds::display_document`.
    let preview = photocraft_engine::mode_cmds::display_document(&app.session.documents()[0].doc).expect("duotone preview");
    let (display, _) = canvas_display(&app, &preview, None);
    let buf = photocraft_compose::flatten(&preview);
    let img = display_image(display.as_deref(), &buf);
    let got: Vec<[u8; 3]> = img.pixels.iter().map(|c| [c.r(), c.g(), c.b()]).collect();
    assert_rgb_close(&got, &exported_p3, 1, "display_document preview on Display P3");
}

#[test]
fn adjustment_layer_under_inks_keeps_gray_transfer() {
    let mut app = ramp_app();
    app.run("layer.newAdjustmentLayer.exposure", json!({"exposure": 1.0, "offset": 0.0, "gamma": 1.0})).unwrap();
    app.run("image.mode.duotone", json!({"type": "monotone", "inks": [{"name": "Orange", "color": "#ff8000", "curve": [[0, 0], [100, 100]]}]})).unwrap();
    app.run("edit.colorSettings", json!({"monitorProfile": "display-p3", "workingRgb": "adobe-rgb"})).unwrap();

    let doc = app.session.documents()[0].doc.clone();
    let duotone = doc.duotone.as_ref().unwrap();

    // Expected: gray stack composited in Duotone mode (Transfer::Gamma(1.732)), then Duotone inks.
    let mut gray_buf = photocraft_compose::flatten(&doc);
    photocraft_compose::adjust::apply(&duotone.display_adjustment(), &mut gray_buf);
    let want_srgb: Vec<[u8; 3]> = gray_buf.to_rgba8().pixels.as_chunks::<4>().0.iter().map(|&[r, g, b, _]| [r, g, b]).collect();
    let want_p3 = srgb_to_p3(&want_srgb);

    // Counterfactual: if Exposure ran in RGB mode (Transfer::Gamma(2.2)), mid-grey shifts noticeably.
    let mut wrong_doc = (*doc).clone();
    wrong_doc.mode = ColorMode::Rgb;
    wrong_doc.layers.push(photocraft_engine::mode_cmds::duotone_display_layer(duotone));
    let wrong_srgb: Vec<[u8; 3]> = photocraft_compose::flatten(&wrong_doc).to_rgba8().pixels.as_chunks::<4>().0.iter().map(|&[r, g, b, _]| [r, g, b]).collect();
    let wrong_p3 = srgb_to_p3(&wrong_srgb);
    let diff = (i16::from(want_p3[2][2]) - i16::from(wrong_p3[2][2])).abs();
    assert!(diff >= 5, "gray vs RGB Exposure transfer must be distinguishable (diff={diff}, gray={:?}, rgb={:?})", want_p3[2], wrong_p3[2]);

    let got_p3 = canvas_rgb_pixels(&mut app);
    assert_rgb_close(&got_p3, &want_p3, 1, "Exposure under Duotone inks keeps gray transfer");
}

#[test]
fn grayscale_and_bitmap_documents_stay_neutral_and_unchanged() {
    for mode in ["gray", "bitmap"] {
        let mut app = ramp_app();
        if mode == "bitmap" {
            app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
        }
        assert!(photocraft_engine::mode_cmds::display_document(&app.session.documents()[0].doc).is_none(), "{mode}: no display_document");
        app.run("edit.colorSettings", json!({"monitorProfile": "display-p3", "workingRgb": "adobe-rgb"})).unwrap();
        let got = canvas_rgb_pixels(&mut app);
        for (i, px) in got.iter().enumerate() {
            let spread = px[0].max(px[1]).max(px[2]) - px[0].min(px[1]).min(px[2]);
            assert!(spread <= 1, "{mode} px[{i}] stays neutral: {px:?}");
        }
    }
}

#[test]
fn active_layer_only_isolates_layer_on_duotone_with_adjustment_layer() {
    let mut app = ramp_app();
    let bg_id = app.session.documents()[0].doc.layers[0].id;
    app.run("layer.newAdjustmentLayer.exposure", json!({"exposure": 1.0, "offset": 0.0, "gamma": 1.0})).unwrap();
    app.run("image.mode.duotone", json!({"type": "monotone", "inks": [{"name": "Orange", "color": "#ff8000", "curve": [[0, 0], [100, 100]]}]})).unwrap();
    app.run("edit.colorSettings", json!({"monitorProfile": "display-p3", "workingRgb": "adobe-rgb"})).unwrap();

    let with_exposure = canvas_rgb_pixels(&mut app);

    // Select the Background layer and enable View › Show Active Layer Only: the Exposure adjustment
    // layer above it must be hidden, showing only the unadjusted Background through the inks.
    app.run("layer.select", json!({"layer": bg_id.0})).unwrap();
    app.run("view.showActiveLayerOnly", json!({})).unwrap();
    let isolated = canvas_rgb_pixels(&mut app);

    // Expected: Background alone (without Exposure) rendered through the #ff8000 ink onto Display P3.
    let mut bg_only = ramp_app();
    bg_only.run("image.mode.duotone", json!({"type": "monotone", "inks": [{"name": "Orange", "color": "#ff8000", "curve": [[0, 0], [100, 100]]}]})).unwrap();
    let want_p3 = srgb_to_p3(&png_rgb_pixels(&bg_only.session.documents()[0].doc));

    assert_ne!(with_exposure[2], want_p3[2], "Exposure changes mid-grey when not isolated");
    assert_rgb_close(&isolated, &want_p3, 1, "active_only hides Exposure on Duotone with adjustment layer");
}

#[test]
fn display_document_preserves_duotone_mode_and_layer_ids_for_tiled_rendering() {
    let mut app = ramp_app();
    let bg_id = app.session.documents()[0].doc.layers[0].id;
    app.run("layer.newAdjustmentLayer.exposure", json!({"exposure": 1.0, "offset": 0.0, "gamma": 1.0})).unwrap();
    let adj_id = app.session.documents()[0].doc.layers[1].id;
    app.run("image.mode.duotone", json!({"type": "monotone", "inks": [{"name": "Orange", "color": "#ff8000", "curve": [[0, 0], [100, 100]]}]})).unwrap();

    let doc = &app.session.documents()[0].doc;
    let shown = photocraft_engine::mode_cmds::display_document(doc).expect("duotone display_document");
    assert_eq!(shown.mode, ColorMode::Duotone, "display_document keeps Duotone mode for tiled gray composition");
    assert_eq!(shown.layers.len(), doc.layers.len() + 1, "original layers preserved without pre-flattening");
    assert_eq!(shown.layers[0].id, bg_id);
    assert_eq!(shown.layers[1].id, adj_id);
}

#[test]
fn pattern_stroke_and_glow_with_color_dodge_keep_duotone_pattern_projection() {
    use photocraft_color::{BlendMode, PixelFormat};
    use photocraft_doc::{Effect, FxCommon, FxPaint, Glow, GlowSource, GlowTechnique, Pattern, StrokeFx, StrokePosition};
    use photocraft_geom::Rect;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "gray"})).unwrap();
    app.session
        .edit("setup pattern stroke and glow", |doc, _| {
            // Fill Background with mid-grey so Color Dodge has room to brighten nonlinearly.
            let fmt = doc.pixel_format();
            let mid = photocraft_raster::from_rgba(&fmt, [0.4, 0.4, 0.4, 1.0]);
            doc.layers[0].surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, 8, 8), &mid);

            // Colored pattern: bright red (projects to ~0.284 luma in Duotone, vs [0.95, 0.0, 0.0] in RGB).
            let mut pat_surf = photocraft_raster::Surface::new(PixelFormat::RGBA8);
            pat_surf.fill_rect(Rect::from_xywh(0, 0, 4, 4), &[0.95, 0.0, 0.0, 1.0]);
            let pat = Pattern::new("red", pat_surf, 4, 4);
            let paint = FxPaint::Pattern { name: pat.name.clone(), id: pat.id.clone(), scale: 1.0 };
            doc.patterns.push(pat);

            // Layer covering the inner 4x4 with a Color Dodge pattern Stroke and pattern Outer Glow.
            let mut fx_layer = photocraft_doc::Layer::raster("box", fmt);
            fx_layer.surface_mut().unwrap().fill_rect(Rect::from_xywh(2, 2, 4, 4), &mid);
            fx_layer.effects.enabled = true;
            fx_layer.effects.items.push(Effect::Stroke(StrokeFx {
                common: FxCommon::new(BlendMode::ColorDodge, 1.0),
                size: 2.0,
                position: StrokePosition::Inside,
                paint: paint.clone(),
                overprint: false,
                fill: Default::default(),
            }));
            fx_layer.effects.items.push(Effect::OuterGlow(Glow {
                common: FxCommon::new(BlendMode::ColorDodge, 1.0),
                paint,
                technique: GlowTechnique::Softer,
                spread: 0.0,
                size: 2.0,
                contour: Default::default(),
                anti_alias: false,
                range: 0.5,
                jitter: 0.0,
                noise: 0.0,
                source: GlowSource::Edge,
            }));
            doc.layers.push(fx_layer);
            Ok(())
        })
        .unwrap();
    app.run("image.mode.duotone", json!({"type": "monotone", "inks": [{"name": "Orange", "color": "#ff8000", "curve": [[0, 0], [100, 100]]}]})).unwrap();
    app.run("edit.colorSettings", json!({"monitorProfile": "display-p3", "workingRgb": "adobe-rgb"})).unwrap();

    let doc = app.session.documents()[0].doc.clone();
    let duotone = doc.duotone.as_ref().unwrap();

    // Expected: composited in Duotone mode (pattern projected to gray before Color Dodge), then inks.
    let mut gray_buf = photocraft_compose::flatten(&doc);
    photocraft_compose::adjust::apply(&duotone.display_adjustment(), &mut gray_buf);
    let want_srgb: Vec<[u8; 3]> = gray_buf.to_rgba8().pixels.as_chunks::<4>().0.iter().map(|&[r, g, b, _]| [r, g, b]).collect();
    let want_p3 = srgb_to_p3(&want_srgb);

    // Counterfactual: if the mode were switched to RGB before compositing, the red pattern blends in RGB first.
    let mut wrong_doc = (*doc).clone();
    wrong_doc.mode = ColorMode::Rgb;
    wrong_doc.layers.push(photocraft_engine::mode_cmds::duotone_display_layer(duotone));
    let wrong_srgb: Vec<[u8; 3]> = photocraft_compose::flatten(&wrong_doc).to_rgba8().pixels.as_chunks::<4>().0.iter().map(|&[r, g, b, _]| [r, g, b]).collect();
    let wrong_p3 = srgb_to_p3(&wrong_srgb);
    let max_diff = want_p3.iter().zip(&wrong_p3).flat_map(|(a, b)| (0..3).map(move |c| (i16::from(a[c]) - i16::from(b[c])).abs())).max().unwrap_or(0);
    assert!(max_diff >= 5, "Duotone vs RGB Color Dodge pattern stroke/glow must be distinguishable (max_diff={max_diff})");

    let got_p3 = canvas_rgb_pixels(&mut app);
    assert_rgb_close(&got_p3, &want_p3, 1, "pattern Stroke & Glow with Color Dodge keep Duotone projection");
}

#[test]
fn active_layer_only_preserves_move_preview_offset_on_duotone_with_adjustment_layer() {
    use photocraft_engine::layer_multi_cmds::{MoveAim, moved_wrapping};
    use photocraft_geom::Rect;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 5, "height": 1, "mode": "gray"})).unwrap();
    let moved_id = app
        .session
        .edit("add movable dot layer", |doc, _| {
            let fmt = doc.pixel_format();
            let mut dot = photocraft_doc::Layer::raster("dot", fmt);
            let black = photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 0.0, 1.0]);
            dot.surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, 1, 1), &black);
            let id = dot.id;
            doc.layers.push(dot);
            Ok(id)
        })
        .unwrap();
    app.run("layer.newAdjustmentLayer.exposure", json!({"exposure": 1.0, "offset": 0.0, "gamma": 1.0})).unwrap();
    app.run("image.mode.duotone", json!({"type": "monotone", "inks": [{"name": "Orange", "color": "#ff8000", "curve": [[0, 0], [100, 100]]}]})).unwrap();
    app.run("edit.colorSettings", json!({"monitorProfile": "display-p3", "workingRgb": "adobe-rgb"})).unwrap();

    // Select the movable raster layer and enable View › Show Active Layer Only.
    app.run("layer.select", json!({"layer": moved_id.0})).unwrap();
    app.run("view.showActiveLayerOnly", json!({})).unwrap();

    // Build a Move preview shifted by (+2, 0), just like `move_ui.rs` does.
    let committed = app.session.documents()[0].doc.clone();
    let shifted = moved_wrapping(&committed, &[moved_id], 2, 0, MoveAim::Layer, None).unwrap();
    let preview = photocraft_engine::mode_cmds::display_document(&shifted).expect("duotone preview");
    let isolated = active_only(&mut app, 0, std::sync::Arc::new(preview));

    let (display, _) = canvas_display(&app, &isolated, None);
    let buf = photocraft_compose::flatten(&isolated);
    let img = display_image(display.as_deref(), &buf);
    let pixels: Vec<[u8; 4]> = img.pixels.iter().map(|c| [c.r(), c.g(), c.b(), c.a()]).collect();

    // The dot moved from x=0 to x=2: x=0 must be transparent, x=2 must be opaque orange (ink).
    assert_eq!(pixels[0][3], 0, "committed position x=0 must be empty in moved preview: {:?}", pixels[0]);
    assert_eq!(pixels[2][3], 255, "shifted position x=2 must be opaque in moved preview: {:?}", pixels[2]);
    assert!(pixels[2][0] > pixels[2][1] + 50 && pixels[2][1] > pixels[2][2] + 50, "shifted dot stays orange ink on P3: {:?}", pixels[2]);
}
