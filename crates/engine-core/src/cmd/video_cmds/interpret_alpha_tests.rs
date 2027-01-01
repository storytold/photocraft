//! #27141: Interpret Footage — Alpha Channel (Ignore, Straight - Unmatted, Premultiplied - Matte).

use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image};
use photocraft_doc::LayerId;
use photocraft_doc::video::VideoAlpha;
use photocraft_geom::Rect;
use serde_json::json;

use super::*;

fn tmpdir(tag: &str) -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("pc-interpret-alpha-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().into_owned()
}

/// Write an 8-bit RGBA PNG of `w x h` whose left half has `left` and right half is clear `[0, 0, 0, 0]`.
fn write_half_rgba_png(path: &str, w: u32, h: u32, left: [u8; 4]) {
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for _y in 0..h {
        for x in 0..w {
            data.extend_from_slice(if x < w / 2 { &left } else { &[0, 0, 0, 0] });
        }
    }
    let img = Image::from_u8(w, h, ChannelLayout::Rgba, data).unwrap();
    let bytes = photocraft_codecs::encode(&img, Format::Png, &EncodeOptions::default()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// Write an opaque 8-bit RGB PNG (no alpha channel).
fn write_opaque_rgb_png(path: &str, w: u32, h: u32, rgb: [u8; 3]) {
    let img = Image::from_u8(w, h, ChannelLayout::Rgb, rgb.repeat((w * h) as usize)).unwrap();
    let bytes = photocraft_codecs::encode(&img, Format::Png, &EncodeOptions::default()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// Composite the active document and return the 8-bit RGB pixel at `(x, y)`.
fn composite_rgb(s: &Session, x: i32, y: i32) -> [u8; 3] {
    let doc = &s.active().unwrap().doc;
    let flat = crate::file_cmds::flattened(doc, doc.pixel_format());
    let p = flat.rgba(x, y);
    [(p[0] * 255.0).round() as u8, (p[1] * 255.0).round() as u8, (p[2] * 255.0).round() as u8]
}

fn assert_rgb_within_1(got: [u8; 3], want: [u8; 3], label: &str) {
    for c in 0..3 {
        assert!(got[c].abs_diff(want[c]) <= 1, "{label}: channel {c} got {got:?}, want {want:?}");
    }
}

/// Reference table: left half `(100, 0, 0)` at `alpha = 128`, right half clear, over white Background.
#[test]
fn measured_demultiply_table_matches_reference_within_one_level() {
    let dir = tmpdir("table");
    write_half_rgba_png(&format!("{dir}/frame_001.png"), 4, 2, [100, 0, 0, 128]);
    write_half_rgba_png(&format!("{dir}/frame_002.png"), 4, 2, [100, 0, 0, 128]);

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "background": "white"})).unwrap();
    let id = LayerId(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": dir})).unwrap()["layer"].as_u64().unwrap());

    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert!(video.has_alpha);
    assert_eq!(video.alpha, VideoAlpha::Straight);
    assert_eq!(video.matte, [0, 0, 0]);

    // Straight - Unmatted
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [177, 127, 127], "Straight left");
    assert_eq!(composite_rgb(&s, 3, 0), [255, 255, 255], "Straight right");

    // Premultiplied, matte black
    s.execute("layer.videoLayers.interpretFootage", json!({"alpha": "premultiplied", "matte": "#000000"})).unwrap();
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [227, 127, 127], "Premultiplied black left");
    assert_eq!(composite_rgb(&s, 3, 0), [255, 255, 255], "Premultiplied black right");

    // Premultiplied, matte white
    s.execute("layer.videoLayers.interpretFootage", json!({"alpha": "premultiplied", "matte": "#ffffff"})).unwrap();
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [127, 127, 127], "Premultiplied white left");
    assert_eq!(composite_rgb(&s, 3, 0), [255, 255, 255], "Premultiplied white right");

    // Premultiplied, matte #808080
    s.execute("layer.videoLayers.interpretFootage", json!({"alpha": "premultiplied", "matte": "#808080"})).unwrap();
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [163, 127, 127], "Premultiplied #808080 left");
    assert_eq!(composite_rgb(&s, 3, 0), [255, 255, 255], "Premultiplied #808080 right");

    // Ignore keeps today's picture (same as Straight)
    s.execute("layer.videoLayers.interpretFootage", json!({"alpha": "ignore"})).unwrap();
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [177, 127, 127], "Ignore left");
    assert_eq!(composite_rgb(&s, 3, 0), [255, 255, 255], "Ignore right");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Switching Premultiplied -> save .pcraft -> reopen -> Straight brings back the exact original footage.
#[test]
fn premultiplied_round_trips_through_pcraft_and_returns_exact_original_on_straight() {
    let dir = tmpdir("pcraft");
    write_half_rgba_png(&format!("{dir}/frame_001.png"), 4, 2, [100, 0, 0, 128]);
    let pcraft = format!("{dir}/clip.pcraft");

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "background": "white"})).unwrap();
    let id = LayerId(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": format!("{dir}/frame_001.png")})).unwrap()["layer"].as_u64().unwrap());
    let original_px = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(0, 0);

    s.execute("layer.videoLayers.interpretFootage", json!({"alpha": "premultiplied", "matte": "#808080"})).unwrap();
    assert_ne!(s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(0, 0), original_px);
    s.execute("file.saveACopy", json!({"path": pcraft})).unwrap();

    // Reopen in a fresh session.
    let mut s2 = crate::session();
    s2.execute("file.openAs", json!({"path": pcraft})).unwrap();
    let id2 = s2.active().unwrap().doc.layers.iter().find(|l| l.video.is_some()).unwrap().id;
    s2.execute("layer.select", json!({"layer": id2.0})).unwrap();
    let v = s2.active().unwrap().doc.layer(id2).unwrap().video.as_ref().unwrap();
    assert!(v.has_alpha);
    assert_eq!(v.alpha, VideoAlpha::Premultiplied);
    assert_eq!(v.matte, [0x80, 0x80, 0x80]);
    assert_rgb_within_1(composite_rgb(&s2, 0, 0), [163, 127, 127], "reopened premultiplied");

    // Switch back to Straight: exact original pixels return.
    s2.execute("layer.videoLayers.interpretFootage", json!({"alpha": "straight"})).unwrap();
    let restored_px = s2.active().unwrap().doc.layer(id2).unwrap().surface().unwrap().rgba(0, 0);
    assert_eq!(restored_px, original_px, "switching back to Straight restores exact original footage pixels");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn painted_comparison_uses_the_current_alpha_mode_and_matte() {
    let fmt = Document::pixel_format_for(ColorMode::Rgb, photocraft_color::SampleType::U8);
    let mut raw = Surface::new(fmt);
    raw.fill_rect(Rect::new(0, 0, 2, 1), &[0.4, 0.0, 0.0, 0.5]);
    let frame = interpret_frame(&raw, VideoAlpha::Premultiplied, [0; 3]);

    assert!(!differs_from_footage(&frame, &raw, VideoAlpha::Premultiplied, [0; 3]));
    assert!(differs_from_footage(&frame, &raw, VideoAlpha::Premultiplied, [255; 3]));
    assert!(differs_from_footage(&frame, &raw, VideoAlpha::Straight, [0; 3]));
    assert!(!differs_from_footage(&frame, &raw, VideoAlpha::Premultiplied, [0; 3]));
}

/// A document whose Background is hidden flattens with transparency, so its footage has alpha.
#[test]
fn a_hidden_background_does_not_make_the_footage_opaque() {
    let dir = tmpdir("hidden-background");
    let mut maker = crate::session();
    maker.execute("file.new", json!({"width": 4, "height": 2, "background": "white"})).unwrap();
    maker.execute("file.saveACopy", json!({"path": format!("{dir}/shown_001.pcraft")})).unwrap();
    maker.execute("layer.hideLayers", json!({"layer": {"background": true}})).unwrap();
    maker.execute("file.saveACopy", json!({"path": format!("{dir}/hidden_001.pcraft")})).unwrap();

    for (name, has_alpha) in [("shown_001.pcraft", false), ("hidden_001.pcraft", true)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 2, "background": "white"})).unwrap();
        let id = LayerId(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": format!("{dir}/{name}")})).unwrap()["layer"].as_u64().unwrap());
        let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
        assert_eq!(video.has_alpha, has_alpha, "{name}");
        assert_eq!(video.alpha, if has_alpha { VideoAlpha::Straight } else { VideoAlpha::Ignore }, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// With altered video hidden, moving back to a frame shows the demultiplied surface kept for that raw frame and matte.
#[test]
fn shown_original_reuses_the_demultiplied_frame_per_raw_generation_and_matte() {
    let fmt = Document::pixel_format_for(ColorMode::Rgb, photocraft_color::SampleType::U8);
    let mut raw = Surface::new(fmt);
    raw.fill_rect(Rect::new(0, 0, 2, 1), &[0.4, 0.0, 0.0, 0.5]);

    let first = interpreted_for_display(&raw, VideoAlpha::Premultiplied, [0; 3]);
    assert!(first.same_pixels(&interpret_frame(&raw, VideoAlpha::Premultiplied, [0; 3])));
    let again = interpreted_for_display(&raw, VideoAlpha::Premultiplied, [0; 3]);
    assert_eq!(again.generation(), first.generation(), "the same raw frame and matte reuse the kept surface");

    let white = interpreted_for_display(&raw, VideoAlpha::Premultiplied, [255; 3]);
    assert_ne!(white.generation(), first.generation());
    assert!(!white.same_pixels(&first));

    let mut edited = raw.clone();
    edited.fill_rect(Rect::new(0, 0, 2, 1), &[0.8, 0.0, 0.0, 0.5]);
    let after_edit = interpreted_for_display(&edited, VideoAlpha::Premultiplied, [0; 3]);
    assert!(after_edit.same_pixels(&interpret_frame(&edited, VideoAlpha::Premultiplied, [0; 3])));
    assert!(!after_edit.same_pixels(&first), "a changed raw frame is demultiplied again");

    let straight = interpreted_for_display(&raw, VideoAlpha::Straight, [0; 3]);
    assert!(straight.same_pixels(&raw));
}

/// Painted frames keep their pixels; Restore Frame, Restore All Frames, and Reload Frame apply the current alpha setting.
#[test]
fn painted_frames_stay_untouched_while_restore_and_reload_apply_current_alpha() {
    let dir = tmpdir("painted");
    let f1 = format!("{dir}/frame_001.png");
    let f2 = format!("{dir}/frame_002.png");
    write_half_rgba_png(&f1, 4, 2, [100, 0, 0, 128]);
    write_half_rgba_png(&f2, 4, 2, [100, 0, 0, 128]);

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "background": "white"})).unwrap();
    let id = LayerId(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": dir})).unwrap()["layer"].as_u64().unwrap());

    // Paint frame 0 green; leave frame 1 unpainted.
    s.edit("paint", |doc, _| {
        let surf = crate::pixels_mut(doc.layer_mut(id).unwrap())?;
        let green = photocraft_raster::from_rgba(&surf.format(), [0.0, 1.0, 0.0, 1.0]);
        surf.fill_rect(Rect::new(0, 0, 4, 2), &green);
        Ok(())
    })
    .unwrap();

    // Switch to Premultiplied (black matte): painted frame 0 keeps green, unpainted frame 1 demultiplies.
    s.execute("layer.videoLayers.interpretFootage", json!({"alpha": "premultiplied", "matte": "#000000"})).unwrap();
    assert_eq!(composite_rgb(&s, 0, 0), [0, 255, 0], "painted frame 0 keeps its pixels");

    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [227, 127, 127], "unpainted frame 1 is demultiplied");

    // Restore Frame on frame 0 brings back footage with Premultiplied (black matte).
    s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    assert!(s.is_enabled("layer.videoLayers.restoreFrame"));
    s.execute("layer.videoLayers.restoreFrame", json!({})).unwrap();
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [227, 127, 127], "Restore Frame uses current alpha");
    assert!(!s.is_enabled("layer.videoLayers.restoreFrame"), "restored frame is no longer painted");

    // Paint frame 0 again, then Restore All Frames brings back Premultiplied footage.
    s.edit("paint2", |doc, _| {
        let surf = crate::pixels_mut(doc.layer_mut(id).unwrap())?;
        let blue = photocraft_raster::from_rgba(&surf.format(), [0.0, 0.0, 1.0, 1.0]);
        surf.fill_rect(Rect::new(0, 0, 4, 2), &blue);
        Ok(())
    })
    .unwrap();
    s.execute("layer.videoLayers.restoreAllFrames", json!({})).unwrap();
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [227, 127, 127], "Restore All Frames uses current alpha");

    // Modify frame_001.png on disk to (80, 0, 0, 128) and Reload Frame: demultiplied with black matte.
    // (80/128) * (128/255) + 127/255 = (80 + 127)/255 = 207 -> wait: raw (80/255) / (128/255) = 159/255,
    // over white: 159/255 * 128/255 + 127/255 = 207.
    write_half_rgba_png(&f1, 4, 2, [80, 0, 0, 128]);
    s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap();
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [207, 127, 127], "Reload Frame applies current alpha");

    // Switching back to Straight after Reload Frame shows the reloaded raw pixels (80/255 * 128/255 + 127/255 = 167).
    s.execute("layer.videoLayers.interpretFootage", json!({"alpha": "straight"})).unwrap();
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [167, 127, 127], "Straight after reload shows reloaded raw footage");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Opaque footage has `has_alpha == false` and defaults to `Ignore`.
#[test]
fn opaque_footage_sets_has_alpha_false_and_defaults_to_ignore() {
    let dir = tmpdir("opaque");
    let f = format!("{dir}/frame_001.png");
    write_opaque_rgb_png(&f, 4, 2, [100, 50, 25]);

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "background": "white"})).unwrap();
    let id = LayerId(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": f})).unwrap()["layer"].as_u64().unwrap());
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert!(!video.has_alpha);
    assert_eq!(video.alpha, VideoAlpha::Ignore);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gif_alpha_is_detected_from_composited_frames_on_import_and_replacement() {
    let dir = tmpdir("opaque-gif");
    let gif = format!("{dir}/clip.gif");
    let png = format!("{dir}/frame_001.png");
    let frames = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]].map(|pixel| gif_frame(vec![pixel; 8], 4, 4).unwrap());
    std::fs::write(&gif, photocraft_codecs::web::encode_gif_animated(4, 2, &frames, true).unwrap()).unwrap();
    write_half_rgba_png(&png, 4, 2, [100, 0, 0, 128]);

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "background": "white"})).unwrap();
    let id = LayerId(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": gif})).unwrap()["layer"].as_u64().unwrap());
    let video = |s: &Session| {
        let v = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
        (v.has_alpha, v.alpha)
    };
    assert_eq!(video(&s), (false, VideoAlpha::Ignore));

    s.execute("layer.videoLayers.replaceFootage", json!({"path": png})).unwrap();
    assert_eq!(video(&s), (true, VideoAlpha::Straight));
    s.execute("layer.videoLayers.replaceFootage", json!({"path": gif})).unwrap();
    assert_eq!(video(&s), (false, VideoAlpha::Ignore));

    let transparent = gif_frame([[1.0, 0.0, 0.0, 1.0], [0.0; 4]].repeat(4), 4, 4).unwrap();
    let [_, opaque] = frames;
    std::fs::write(&gif, photocraft_codecs::web::encode_gif_animated(4, 2, &[transparent, opaque], true).unwrap()).unwrap();
    s.execute("layer.videoLayers.replaceFootage", json!({"path": gif})).unwrap();
    assert_eq!(video(&s), (true, VideoAlpha::Straight));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reload_discovers_alpha_and_keeps_the_interpretation() {
    let dir = tmpdir("reload-alpha");
    let path = format!("{dir}/frame_001.png");
    write_opaque_rgb_png(&path, 4, 2, [100, 0, 0]);

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "background": "white"})).unwrap();
    let id = LayerId(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": path})).unwrap()["layer"].as_u64().unwrap());
    let video = |s: &Session| {
        let v = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
        (v.has_alpha, v.alpha)
    };
    assert_eq!(video(&s), (false, VideoAlpha::Ignore));

    std::fs::remove_file(&path).unwrap();
    assert!(s.execute("layer.videoLayers.reloadFrame", json!({})).is_err());
    assert_eq!(video(&s), (false, VideoAlpha::Ignore));

    write_half_rgba_png(&path, 4, 2, [100, 0, 0, 128]);
    s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap();
    assert_eq!(video(&s), (true, VideoAlpha::Ignore));
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [177, 127, 127], "Ignore displays the reloaded alpha like Straight");

    write_opaque_rgb_png(&path, 4, 2, [100, 0, 0]);
    s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap();
    assert_eq!(video(&s), (true, VideoAlpha::Ignore));

    let _ = std::fs::remove_dir_all(&dir);
}

/// Command validation, omitted params, array matte, and single-step Undo ("Interpret Footage").
#[test]
fn params_validation_omitted_values_and_single_undo_step() {
    let dir = tmpdir("params");
    let f = format!("{dir}/frame_001.png");
    write_half_rgba_png(&f, 4, 2, [100, 0, 0, 128]);

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "background": "white"})).unwrap();
    let id = LayerId(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": f})).unwrap()["layer"].as_u64().unwrap());

    let before_doc = s.active().unwrap().doc.clone();
    let before_hist = s.active().unwrap().history.past_len();

    // Invalid alpha and matte values are rejected without editing or adding history.
    for bad in [
        json!({"alpha": "bogus"}),
        json!({"alpha": 42}),
        json!({"matte": "red"}),
        json!({"matte": "#123"}),
        json!({"matte": "#12345678"}),
        json!({"matte": [1.0, 0.0]}),
        json!({"matte": [2.0, 0.0, 0.0]}),
        json!({"matte": [-0.1, 0.0, 0.0]}),
        json!({"matte": 123}),
    ] {
        assert!(s.execute("layer.videoLayers.interpretFootage", bad.clone()).is_err(), "expected error for {bad}");
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before_doc), "rejected {bad} must not edit");
        assert_eq!(s.active().unwrap().history.past_len(), before_hist);
    }

    // Set alpha + array matte in one command -> one history step named "Interpret Footage".
    s.execute("layer.videoLayers.interpretFootage", json!({"alpha": "premultiplied", "matte": [1.0, 1.0, 1.0]})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), before_hist + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Interpret Footage"));
    let v = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(v.alpha, VideoAlpha::Premultiplied);
    assert_eq!(v.matte, [255, 255, 255]);
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [127, 127, 127], "white matte via array");

    // Omitting alpha/matte keeps the current values.
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 24})).unwrap();
    let v = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(v.fps, 24.0);
    assert_eq!(v.alpha, VideoAlpha::Premultiplied);
    assert_eq!(v.matte, [255, 255, 255]);

    // Undo fps change, then undo alpha change -> restores Straight and original pixels.
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let v = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(v.alpha, VideoAlpha::Straight);
    assert_eq!(v.matte, [0, 0, 0]);
    assert_rgb_within_1(composite_rgb(&s, 0, 0), [177, 127, 127], "undo restores Straight pixels");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Parameter description lists alpha and matte.
#[test]
fn spec_lists_alpha_and_matte_parameters() {
    let spec = specs().into_iter().find(|s| s.id == "layer.videoLayers.interpretFootage").unwrap();
    assert!(spec.params.contains("alpha"), "params: {}", spec.params);
    assert!(spec.params.contains("matte"), "params: {}", spec.params);
    assert!(spec.params.contains("premultiplied"), "params: {}", spec.params);
}
