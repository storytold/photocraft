//! #27144: Interpret Footage De-Interlace (pixels, storage, persistence, restore/reload, command params).

use photocraft_doc::LayerId;
use photocraft_doc::video::{DeinterlaceField, DeinterlaceMethod, VideoDeinterlace};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use crate::Session;

const INTERPRET: &str = "layer.videoLayers.interpretFootage";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s
}

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("photocraft-27144-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The samples of an 8×8 image whose rows each have one of `rows`' colours.
fn rows_pixels(rows: &[[u8; 4]; 8]) -> Vec<f32> {
    let mut px = Vec::with_capacity(8 * 8 * 4);
    for row in rows {
        for _ in 0..8 {
            px.extend(row.iter().map(|&c| f32::from(c) / 255.0));
        }
    }
    px
}

/// Write an 8×8 PNG whose rows each have a distinct colour so Upper/Lower and Duplication/Interpolation
/// produce clearly distinct pixels.
fn write_striped_png(path: &std::path::Path, rows: &[[u8; 4]; 8]) {
    let mut doc = photocraft_doc::Document::new("frame", photocraft_doc::Size::new(8, 8), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let mut surf = Surface::new(doc.pixel_format());
    let px = rows_pixels(rows);
    surf.write_region(Rect::new(0, 0, 8, 8), &px);
    doc.layers.push(photocraft_doc::Layer::new("frame", photocraft_doc::LayerContent::Raster(surf)));
    let bytes = photocraft_io::export(&doc, "png", &photocraft_io::ExportOptions::default()).unwrap().bytes;
    std::fs::write(path, bytes).unwrap();
}

fn frame0_rows() -> [[u8; 4]; 8] {
    [
        [240, 20, 10, 255],
        [10, 200, 30, 255],
        [20, 40, 230, 255],
        [220, 180, 15, 255],
        [30, 210, 200, 255],
        [190, 25, 195, 255],
        [120, 90, 45, 255],
        [60, 150, 245, 255],
    ]
}

fn frame1_rows() -> [[u8; 4]; 8] {
    [
        [50, 220, 90, 255],
        [230, 40, 120, 255],
        [80, 100, 250, 255],
        [200, 210, 20, 255],
        [15, 160, 180, 255],
        [245, 85, 35, 255],
        [110, 45, 215, 255],
        [175, 235, 130, 255],
    ]
}

fn load_two_frame_footage(s: &mut Session, tag: &str) -> (std::path::PathBuf, LayerId) {
    let dir = tmpdir(tag);
    write_striped_png(&dir.join("f01.png"), &frame0_rows());
    write_striped_png(&dir.join("f02.png"), &frame1_rows());
    let r = s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": dir.to_string_lossy()})).unwrap();
    (dir, LayerId(r["layer"].as_u64().unwrap()))
}

fn layer_pixels(s: &Session, id: LayerId) -> Vec<f32> {
    let st = s.active().unwrap();
    let photocraft_doc::LayerContent::Raster(surf) = &st.doc.layer(id).unwrap().content else {
        panic!("expected raster layer");
    };
    surf.read_region(st.doc.bounds())
}

/// Run `filter.video.deInterlace` on a standalone document holding `orig` so we can assert
/// bit-for-bit equality with Interpret Footage.
fn filter_deinterlace(orig: &Surface, eliminate: &str, create_by: &str) -> Vec<f32> {
    let mut s = crate::session();
    let mut doc =
        photocraft_doc::Document::new("filter-check", photocraft_doc::Size::new(8, 8), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let layer = photocraft_doc::Layer::new("f", photocraft_doc::LayerContent::Raster(orig.clone()));
    let id = layer.id;
    doc.layers.push(layer);
    s.add_unsaved_document(doc);
    s.active_mut().unwrap().set_active_layer(Some(id));
    s.execute("filter.video.deInterlace", json!({"eliminate": eliminate, "createBy": create_by})).unwrap();
    layer_pixels(&s, id)
}

#[test]
fn deinterlace_matches_filter_for_every_field_and_method_on_every_frame() {
    let mut s = session();
    let (_dir, id) = load_two_frame_footage(&mut s, "match-filter");
    let originals = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().original_frames.clone().unwrap();
    assert_eq!(originals.len(), 2);

    for (field, eliminate, kept_parity) in [("upper", "evenFields", 0usize), ("lower", "oddFields", 1usize)] {
        for method in ["duplication", "interpolation"] {
            s.execute(INTERPRET, json!({"deinterlace": true, "field": field, "method": method})).unwrap();
            for (frame_idx, orig) in originals.iter().enumerate() {
                s.execute("timeline.setFrame", json!({"frame": frame_idx})).unwrap();
                let got = layer_pixels(&s, id);
                let expected = filter_deinterlace(orig, eliminate, method);
                assert_eq!(got, expected, "frame {frame_idx} with {field}/{method} must match filter.video.deInterlace");
                let raw = orig.read_region(Rect::new(0, 0, 8, 8));
                for y in (kept_parity..8).step_by(2) {
                    let row = (y * 8 * 4)..((y + 1) * 8 * 4);
                    // Interpolation recomputes the last row even when kept (see algo::video::interpolate_field).
                    if method == "interpolation" && y == 7 {
                        continue;
                    }
                    assert_eq!(&got[row.clone()], &raw[row], "kept row {y} of frame {frame_idx} with {field}/{method}");
                }
            }
        }
    }
}

#[test]
fn turning_off_restores_exact_original_including_after_pcraft_round_trip() {
    let mut s = session();
    let (_dir, id) = load_two_frame_footage(&mut s, "roundtrip");
    let originals: Vec<Vec<f32>> = s
        .active()
        .unwrap()
        .doc
        .layer(id)
        .unwrap()
        .video
        .as_ref()
        .unwrap()
        .original_frames
        .as_ref()
        .unwrap()
        .iter()
        .map(|f| f.read_region(Rect::new(0, 0, 8, 8)))
        .collect();

    s.execute(INTERPRET, json!({"deinterlace": true, "field": "upper", "method": "duplication"})).unwrap();
    s.execute(INTERPRET, json!({"deinterlace": true, "field": "lower", "method": "interpolation"})).unwrap();
    assert_ne!(layer_pixels(&s, id), originals[0]);

    // Turning off brings back the exact original pixels.
    s.execute(INTERPRET, json!({"deinterlace": false})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().deinterlace, None);
    for (idx, raw) in originals.iter().enumerate() {
        s.execute("timeline.setFrame", json!({"frame": idx})).unwrap();
        assert_eq!(&layer_pixels(&s, id), raw, "frame {idx} restored identically when off");
    }

    // Turn back on, save as native .pcraft, reload, verify setting survived, then turn off and check exact original.
    s.execute(INTERPRET, json!({"deinterlace": true, "field": "lower", "method": "duplication"})).unwrap();
    let saved = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &photocraft_format::SaveOptions::default()).unwrap();
    let loaded = photocraft_format::load_from_bytes(&saved).unwrap();
    let loaded_v = loaded.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(loaded_v.deinterlace, Some(VideoDeinterlace { field: DeinterlaceField::Lower, method: DeinterlaceMethod::Duplication }));

    let mut s2 = crate::session();
    s2.add_unsaved_document(loaded);
    s2.active_mut().unwrap().set_active_layer(Some(id));
    s2.execute(INTERPRET, json!({"deinterlace": false})).unwrap();
    assert_eq!(s2.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().deinterlace, None);
    for (idx, raw) in originals.iter().enumerate() {
        s2.execute("timeline.setFrame", json!({"frame": idx})).unwrap();
        assert_eq!(&layer_pixels(&s2, id), raw, "frame {idx} restored identically after .pcraft reload");
    }

    // Older native manifests without `deinterlace` load as None.
    let older = json!({
        "frames": [],
        "source": "Blank",
        "fps": 30.0
    });
    assert_eq!(serde_json::from_value::<photocraft_format::manifest::VideoDataM>(older).unwrap().deinterlace, None);
}

#[test]
fn undo_and_redo_restore_setting_and_pixels_in_one_step() {
    let mut s = session();
    let (_dir, id) = load_two_frame_footage(&mut s, "undo");
    let before_px = layer_pixels(&s, id);
    let hist_before = s.active().unwrap().history.past_len();

    s.execute(INTERPRET, json!({"deinterlace": true, "field": "lower", "method": "duplication"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), hist_before + 1);
    assert_eq!(s.active().unwrap().history.current_label(), "Interpret Footage");
    let after_px = layer_pixels(&s, id);
    assert_ne!(after_px, before_px);
    assert_eq!(
        s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().deinterlace,
        Some(VideoDeinterlace { field: DeinterlaceField::Lower, method: DeinterlaceMethod::Duplication })
    );

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().deinterlace, None);
    assert_eq!(layer_pixels(&s, id), before_px);

    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(
        s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().deinterlace,
        Some(VideoDeinterlace { field: DeinterlaceField::Lower, method: DeinterlaceMethod::Duplication })
    );
    assert_eq!(layer_pixels(&s, id), after_px);
}

fn paint_pixel(s: &mut Session, rgba: [f32; 4]) {
    s.edit("Paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(1, 1, &rgba);
        Ok(())
    })
    .unwrap();
}

#[test]
fn painted_frames_keep_paint_while_restore_and_reload_apply_current_setting() {
    let mut s = session();
    let (dir, id) = load_two_frame_footage(&mut s, "paint-restore-reload");
    let originals = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().original_frames.clone().unwrap();

    // Turn on Upper/Duplication, then paint on frame 0.
    s.execute(INTERPRET, json!({"deinterlace": true, "field": "upper", "method": "duplication"})).unwrap();
    s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    paint_pixel(&mut s, [1.0, 0.0, 0.0, 1.0]);
    let painted0 = layer_pixels(&s, id);

    // Change setting to Lower/Interpolation: painted frame 0 keeps its paint, unpainted frame 1 updates.
    s.execute(INTERPRET, json!({"field": "lower", "method": "interpolation"})).unwrap();
    assert_eq!(layer_pixels(&s, id), painted0, "painted frame 0 keeps its pixels");
    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    let expected1 = filter_deinterlace(&originals[1], "oddFields", "interpolation");
    assert_eq!(layer_pixels(&s, id), expected1, "unpainted frame 1 updates to Lower/Interpolation");

    // Hide Altered Video on frame 0 shows the de-interlaced footage (via sync_layers).
    s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    let expected0 = filter_deinterlace(&originals[0], "oddFields", "interpolation");
    s.execute("layer.videoLayers.showAlteredVideo", json!({"show": false})).unwrap();
    assert_eq!(layer_pixels(&s, id), expected0, "Hide Altered Video shows de-interlaced footage");
    s.execute("layer.videoLayers.showAlteredVideo", json!({"show": true})).unwrap();
    assert_eq!(layer_pixels(&s, id), painted0, "Show Altered Video brings paint back");

    // Restore Frame on frame 0 brings back de-interlaced footage.
    s.execute("layer.videoLayers.restoreFrame", json!({})).unwrap();
    assert_eq!(layer_pixels(&s, id), expected0, "Restore Frame uses current de-interlace setting");

    // Paint both frames, then Restore All Frames brings both back with current de-interlace setting.
    paint_pixel(&mut s, [0.0, 1.0, 0.0, 1.0]);
    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    paint_pixel(&mut s, [0.0, 0.0, 1.0, 1.0]);
    s.execute("layer.videoLayers.restoreAllFrames", json!({})).unwrap();
    assert_eq!(layer_pixels(&s, id), expected1, "Restore All restores frame 1 with current setting");
    s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    assert_eq!(layer_pixels(&s, id), expected0, "Restore All restores frame 0 with current setting");

    // Reload Frame on unpainted frame 0 picks up updated disk file with current de-interlace setting.
    let updated_rows = [
        [10, 10, 200, 255],
        [200, 10, 10, 255],
        [10, 200, 10, 255],
        [200, 200, 10, 255],
        [10, 200, 200, 255],
        [200, 10, 200, 255],
        [100, 100, 100, 255],
        [50, 180, 90, 255],
    ];
    write_striped_png(&dir.join("f01.png"), &updated_rows);
    s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap();
    let new_orig0 = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().original_frames.as_ref().unwrap()[0].clone();
    let expected_reloaded = filter_deinterlace(&new_orig0, "oddFields", "interpolation");
    assert_eq!(layer_pixels(&s, id), expected_reloaded, "Reload Frame applies current de-interlace setting");
}

#[test]
fn command_parameters_preserve_omitted_values_and_reject_invalid_values() {
    let mut s = session();
    let spec = crate::registry::spec(INTERPRET).unwrap();
    for key in ["fps", "deinterlace", "field", "method"] {
        assert!(spec.params.contains(key), "parameter description lists `{key}`: {}", spec.params);
    }

    let id = LayerId(s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap());
    let setting = |s: &Session| s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().deinterlace;

    // Turning on with omitted field/method uses defaults (Upper, Interpolation).
    s.execute(INTERPRET, json!({"deinterlace": true})).unwrap();
    assert_eq!(setting(&s), Some(VideoDeinterlace { field: DeinterlaceField::Upper, method: DeinterlaceMethod::Interpolation }));

    // Omitting deinterlace/method keeps them while changing field.
    s.execute(INTERPRET, json!({"field": "lower"})).unwrap();
    assert_eq!(setting(&s), Some(VideoDeinterlace { field: DeinterlaceField::Lower, method: DeinterlaceMethod::Interpolation }));

    // Omitting deinterlace/field keeps them while changing method.
    s.execute(INTERPRET, json!({"method": "duplication"})).unwrap();
    assert_eq!(setting(&s), Some(VideoDeinterlace { field: DeinterlaceField::Lower, method: DeinterlaceMethod::Duplication }));

    // Changing only fps keeps the de-interlace setting.
    s.execute(INTERPRET, json!({"fps": 24.0})).unwrap();
    assert_eq!(setting(&s), Some(VideoDeinterlace { field: DeinterlaceField::Lower, method: DeinterlaceMethod::Duplication }));

    // Invalid parameter values fail without editing the document or history.
    let before = s.active().unwrap();
    let (doc, history) = (before.doc.clone(), before.history.past_len());
    for bad in [
        json!({"deinterlace": "yes"}),
        json!({"deinterlace": 1}),
        json!({"field": "top"}),
        json!({"field": 0}),
        json!({"method": "blend"}),
        json!({"method": true}),
        json!({"deinterlace": false, "field": "bad"}),
    ] {
        assert!(s.execute(INTERPRET, bad.clone()).is_err(), "must reject {bad}");
        let after = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&after.doc, &doc), "rejected {bad} must not edit doc");
        assert_eq!(after.history.past_len(), history, "rejected {bad} must not add history");
    }

    // Turning off clears both field and method.
    s.execute(INTERPRET, json!({"deinterlace": false})).unwrap();
    assert_eq!(setting(&s), None);
}

#[test]
fn blank_video_layer_frames_never_change() {
    let mut s = session();
    let id = LayerId(s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap());
    // Paint alternating pixels on frame 0 of the blank video layer.
    paint_pixel(&mut s, [1.0, 0.0, 0.0, 1.0]);
    let before = layer_pixels(&s, id);

    s.execute(INTERPRET, json!({"deinterlace": true, "field": "upper", "method": "duplication"})).unwrap();
    assert_eq!(
        s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().deinterlace,
        Some(VideoDeinterlace { field: DeinterlaceField::Upper, method: DeinterlaceMethod::Duplication })
    );
    assert_eq!(layer_pixels(&s, id), before, "blank video layer has no footage so its frames never change");
}

#[test]
fn restore_commands_stay_disabled_on_unpainted_deinterlaced_footage() {
    const RESTORE_FRAME: &str = "layer.videoLayers.restoreFrame";
    const RESTORE_ALL: &str = "layer.videoLayers.restoreAllFrames";

    let mut s = session();
    let (_dir, _id) = load_two_frame_footage(&mut s, "restore-enabled");

    // Turning De-Interlace on must not mark unpainted footage frames as painted.
    s.execute(INTERPRET, json!({"deinterlace": true, "field": "upper", "method": "interpolation"})).unwrap();
    assert!(!s.is_enabled(RESTORE_FRAME), "Restore Frame is disabled on unpainted de-interlaced frame");
    assert!(!s.is_enabled(RESTORE_ALL), "Restore All Frames is disabled on unpainted de-interlaced clip");
    assert!(!super::several_frames_painted(&s), "unpainted de-interlaced clip does not report several painted frames");

    // Painting frame 0 enables Restore Frame and Restore All Frames.
    paint_pixel(&mut s, [1.0, 0.0, 0.0, 1.0]);
    assert!(s.is_enabled(RESTORE_FRAME), "Restore Frame enables after painting");
    assert!(s.is_enabled(RESTORE_ALL), "Restore All Frames enables after painting");
    assert!(!super::several_frames_painted(&s), "only one frame is painted");

    // Restoring frame 0 disables both again.
    s.execute(RESTORE_FRAME, json!({})).unwrap();
    assert!(!s.is_enabled(RESTORE_FRAME), "Restore Frame disables after restoring frame 0");
    assert!(!s.is_enabled(RESTORE_ALL), "Restore All Frames disables after restoring the only painted frame");

    // Painting both frames enables both and reports several_frames_painted; Restore All disables both again.
    paint_pixel(&mut s, [0.0, 1.0, 0.0, 1.0]);
    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    paint_pixel(&mut s, [0.0, 0.0, 1.0, 1.0]);
    assert!(s.is_enabled(RESTORE_FRAME));
    assert!(s.is_enabled(RESTORE_ALL));
    assert!(super::several_frames_painted(&s));

    s.execute(RESTORE_ALL, json!({})).unwrap();
    assert!(!s.is_enabled(RESTORE_FRAME), "Restore Frame disables after Restore All Frames");
    assert!(!s.is_enabled(RESTORE_ALL), "Restore All Frames disables after Restore All Frames");
    assert!(!super::several_frames_painted(&s));
}

#[test]
fn replace_footage_shows_the_new_footage_as_the_kept_setting_interprets_it() {
    let mut s = session();
    let (_dir, id) = load_two_frame_footage(&mut s, "replace-old");
    s.execute(INTERPRET, json!({"deinterlace": true, "field": "upper", "method": "interpolation"})).unwrap();

    let new_dir = tmpdir("replace-new");
    write_striped_png(&new_dir.join("f01.png"), &frame1_rows());
    write_striped_png(&new_dir.join("f02.png"), &frame0_rows());
    s.execute("layer.videoLayers.replaceFootage", json!({"path": new_dir.to_string_lossy()})).unwrap();

    let originals = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().original_frames.clone().unwrap();
    assert_eq!(originals.len(), 2);
    // The stored footage is the replacement file's, not the old footage kept over.
    assert_eq!(originals[0].read_region(Rect::new(0, 0, 8, 8)), rows_pixels(&frame1_rows()));
    assert_eq!(originals[1].read_region(Rect::new(0, 0, 8, 8)), rows_pixels(&frame0_rows()));
    for (idx, raw) in originals.iter().enumerate() {
        s.execute("timeline.setFrame", json!({"frame": idx})).unwrap();
        assert_eq!(layer_pixels(&s, id), filter_deinterlace(raw, "evenFields", "interpolation"), "frame {idx} of the replacement is de-interlaced");
        assert!(!s.is_enabled("layer.videoLayers.restoreFrame"), "frame {idx} of the replacement is not painted");
    }
    assert!(!s.is_enabled("layer.videoLayers.restoreAllFrames"));
    assert!(!super::several_frames_painted(&s));

    // A later setting change still follows the replaced footage.
    s.execute(INTERPRET, json!({"field": "lower"})).unwrap();
    s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    assert_eq!(layer_pixels(&s, id), filter_deinterlace(&originals[0], "oddFields", "interpolation"));
}

#[test]
fn a_footage_layer_without_stored_originals_refuses_to_turn_de_interlace_on() {
    let mut s = session();
    let (_dir, id) = load_two_frame_footage(&mut s, "legacy");
    s.edit("Forget footage", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().video.as_mut().unwrap().original_frames = None;
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap();
    let (doc, history) = (before.doc.clone(), before.history.past_len());

    for params in [json!({"deinterlace": true}), json!({"deinterlace": true, "field": "lower"})] {
        let err = s.execute(INTERPRET, params.clone()).unwrap_err().to_string();
        assert!(err.contains("no stored footage"), "{err}");
        let after = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&after.doc, &doc), "refused {params} must not edit doc");
        assert_eq!(after.history.past_len(), history, "refused {params} must not add history");
    }
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().deinterlace, None);

    // Turning it off, or changing only the rate, is not a de-interlace change.
    s.execute(INTERPRET, json!({"deinterlace": false, "fps": 12.0})).unwrap();
    s.execute(INTERPRET, json!({"fps": 24.0})).unwrap();
}

#[test]
fn field_and_method_change_nothing_while_de_interlace_is_off() {
    let mut s = session();
    let (_dir, id) = load_two_frame_footage(&mut s, "off-ignores");
    let before = layer_pixels(&s, id);
    s.execute(INTERPRET, json!({"field": "lower", "method": "duplication"})).unwrap();
    s.execute(INTERPRET, json!({"deinterlace": false, "field": "lower"})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().deinterlace, None);
    assert_eq!(layer_pixels(&s, id), before);
    // The ignored values are not remembered for a later turn-on.
    s.execute(INTERPRET, json!({"deinterlace": true})).unwrap();
    assert_eq!(
        s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().deinterlace,
        Some(VideoDeinterlace { field: DeinterlaceField::Upper, method: DeinterlaceMethod::Interpolation })
    );
}

#[test]
fn geometry_edits_keep_unpainted_frames_following_the_setting_and_painted_ones_painted() {
    const RESTORE_FRAME: &str = "layer.videoLayers.restoreFrame";
    const RESTORE_ALL: &str = "layer.videoLayers.restoreAllFrames";
    let edits = [
        ("image.canvasSize", json!({"width": 8, "height": 10, "anchor": "center"})),
        ("image.imageRotation.flipCanvasVertical", json!({})),
        ("image.imageRotation.90cw", json!({})),
    ];
    for (command, params) in edits {
        let mut s = session();
        let (_dir, id) = load_two_frame_footage(&mut s, "geometry");
        s.execute(INTERPRET, json!({"deinterlace": true, "field": "upper", "method": "duplication"})).unwrap();
        // Frame 0 is painted, frame 1 is not.
        s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
        paint_pixel(&mut s, [1.0, 0.0, 0.0, 1.0]);
        s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();

        s.execute(command, params).unwrap();
        s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
        s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
        assert!(!s.is_enabled(RESTORE_FRAME), "{command}: the unpainted frame stays unpainted");
        assert!(s.is_enabled(RESTORE_ALL), "{command}: the painted frame stays painted");
        assert!(!super::several_frames_painted(&s), "{command}: only one frame is painted");

        // Turning De-Interlace off brings back the footage on the unpainted frame only.
        s.execute(INTERPRET, json!({"deinterlace": false})).unwrap();
        let st = s.active().unwrap();
        let bounds = st.doc.bounds();
        let video = st.doc.layer(id).unwrap().video.as_ref().unwrap();
        let originals = video.original_frames.as_ref().unwrap();
        assert_eq!(video.frames[1].read_region(bounds), originals[1].read_region(bounds), "{command}: frame 1 follows the setting");
        assert_ne!(video.frames[0].read_region(bounds), originals[0].read_region(bounds), "{command}: frame 0 keeps its paint");
        assert_eq!(layer_pixels(&s, id), originals[1].read_region(bounds), "{command}: the layer shows the footage");
    }
}

/// A layer on the last test's footage, with the playhead on frame 1, as `(session, layer)`.
fn deinterlaced_session(tag: &str, params: serde_json::Value) -> (Session, LayerId) {
    let mut s = session();
    let (_dir, id) = load_two_frame_footage(&mut s, tag);
    s.execute(INTERPRET, params).unwrap();
    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    (s, id)
}

/// The frame `i` of the layer as the settings interpret its footage within the document now.
fn interpreted(s: &Session, id: LayerId, i: usize) -> Vec<f32> {
    let st = s.active().unwrap();
    let v = st.doc.layer(id).unwrap().video.as_ref().unwrap();
    super::interpret_frame(&v.original_frames.as_ref().unwrap()[i], v.deinterlace, st.doc.bounds()).read_region(st.doc.bounds())
}

#[test]
fn hide_altered_video_shows_the_footage_as_the_setting_gives_it_after_a_geometry_edit() {
    let edits = [("image.canvasSize", json!({"width": 8, "height": 10, "anchor": "center"})), ("image.imageRotation.flipCanvasVertical", json!({}))];
    for (command, params) in edits {
        // The frame at the playhead is painted, and the preview still shows the footage.
        let (mut s, id) = deinterlaced_session("hidden-preview", json!({"deinterlace": true, "field": "upper", "method": "duplication"}));
        paint_pixel(&mut s, [1.0, 0.0, 0.0, 1.0]);
        s.execute("layer.videoLayers.showAlteredVideo", json!({"show": false})).unwrap();
        s.execute(command, params).unwrap();
        assert_eq!(layer_pixels(&s, id), interpreted(&s, id, 1), "{command}: the preview follows the moved footage");
    }
}

#[test]
fn a_canvas_that_grows_from_the_top_keeps_unpainted_frames_following_the_setting() {
    let (mut s, id) = deinterlaced_session("top-anchor", json!({"deinterlace": true}));
    s.execute("image.canvasSize", json!({"width": 8, "height": 10, "anchor": "topLeft"})).unwrap();
    assert!(!s.is_enabled("layer.videoLayers.restoreFrame"), "the frame is still unpainted");
    assert!(!s.is_enabled("layer.videoLayers.restoreAllFrames"));
    s.execute(INTERPRET, json!({"deinterlace": false})).unwrap();
    let st = s.active().unwrap();
    let v = st.doc.layer(id).unwrap().video.as_ref().unwrap();
    let originals = v.original_frames.as_ref().unwrap();
    for i in 0..2 {
        assert_eq!(v.frames[i].read_region(st.doc.bounds()), originals[i].read_region(st.doc.bounds()), "frame {i} shows the footage");
    }
}

#[test]
fn a_depth_conversion_keeps_unpainted_frames_following_the_setting() {
    let (mut s, id) = deinterlaced_session("depth", json!({"deinterlace": true, "field": "lower", "method": "interpolation"}));
    s.execute("image.mode.bits32", json!({})).unwrap();
    assert!(!s.is_enabled("layer.videoLayers.restoreFrame"), "the frame is still unpainted");
    assert!(!s.is_enabled("layer.videoLayers.restoreAllFrames"));
    s.execute(INTERPRET, json!({"deinterlace": false})).unwrap();
    let st = s.active().unwrap();
    let v = st.doc.layer(id).unwrap().video.as_ref().unwrap();
    let originals = v.original_frames.as_ref().unwrap();
    for i in 0..2 {
        assert_eq!(v.frames[i].read_region(st.doc.bounds()), originals[i].read_region(st.doc.bounds()), "frame {i} shows the footage");
    }
}

#[test]
fn a_refused_de_interlace_leaves_a_floating_selection_floating() {
    let mut s = session();
    let (_dir, id) = load_two_frame_footage(&mut s, "legacy-float");
    s.edit("Forget footage", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().video.as_mut().unwrap().original_frames = None;
        Ok(())
    })
    .unwrap();
    paint_pixel(&mut s, [1.0, 0.0, 0.0, 1.0]);
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.float", json!({"dx": 1, "dy": 0})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    let history = s.active().unwrap().history.past_len();

    assert!(s.execute(INTERPRET, json!({"deinterlace": true})).is_err());
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece is still floating");
    assert_eq!(s.active().unwrap().history.past_len(), history, "no step for the drop");
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().deinterlace, None);
}

#[test]
fn a_content_aware_crop_keeps_the_pixels_it_filled_on_the_frame_shown() {
    let (mut s, id) = deinterlaced_session("crop-fill", json!({"deinterlace": true, "field": "upper", "method": "duplication"}));
    s.execute("image.crop", json!({"x": 0, "y": -1, "width": 8, "height": 9, "contentAware": true})).unwrap();
    let st = s.active().unwrap();
    let bounds = st.doc.bounds();
    let v = st.doc.layer(id).unwrap().video.as_ref().unwrap();
    let photocraft_doc::LayerContent::Raster(content) = &st.doc.layer(id).unwrap().content else { panic!("expected raster layer") };
    // The filled row is on the layer, not only in the footage the stack keeps.
    let top = Rect::new(0, 0, 8, 1);
    assert!(content.read_region(top).iter().any(|c| *c != 0.0), "the filled row is kept");
    assert_ne!(content.read_region(bounds), interpreted(&s, id, 1), "the content is not replaced by the footage");
    assert_eq!(v.frames.len(), 2);
}

#[test]
fn a_layer_copied_to_another_document_keeps_unpainted_frames_following_the_setting() {
    let mut s = session();
    let (_dir, id) = load_two_frame_footage(&mut s, "copy-to-document");
    s.execute(INTERPRET, json!({"deinterlace": true, "field": "upper", "method": "duplication"})).unwrap();
    // Frame 0 is painted, frame 1 is not.
    paint_pixel(&mut s, [1.0, 0.0, 0.0, 1.0]);
    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("document.activate", json!({"document": 0})).unwrap();
    // One row down: the field kept by the setting is the other one on the copy.
    s.execute("layer.copyToDocument", json!({"layers": [id.0], "document": 1, "offset": [0, 1]})).unwrap();
    s.execute("document.activate", json!({"document": 1})).unwrap();

    let copy = s.active().unwrap().doc.layers.iter().find(|l| l.video.is_some()).map(|l| l.id).expect("the copy is in the destination");
    s.execute(INTERPRET, json!({"deinterlace": false})).unwrap();
    let st = s.active().unwrap();
    let bounds = st.doc.bounds();
    let v = st.doc.layer(copy).unwrap().video.as_ref().unwrap();
    let originals = v.original_frames.as_ref().unwrap();
    assert_eq!(v.frames[1].read_region(bounds), originals[1].read_region(bounds), "the unpainted frame shows the footage again");
    assert_ne!(v.frames[0].read_region(bounds), originals[0].read_region(bounds), "the painted frame keeps its paint");
}

#[test]
fn a_reopened_document_has_the_painted_state_of_its_de_interlaced_frames_worked_out_in_the_background() {
    let (s, id) = deinterlaced_session("reopen", json!({"deinterlace": true, "field": "lower", "method": "interpolation"}));
    let saved = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &photocraft_format::SaveOptions::default()).unwrap();
    let loaded = photocraft_format::load_from_bytes(&saved).unwrap();
    let mut s2 = crate::session();
    s2.add_unsaved_document(loaded);

    let known = |s: &Session| {
        let st = s.active().unwrap();
        let v = st.doc.layer(id).unwrap().video.as_ref().unwrap();
        let raws = v.original_frames.as_ref().unwrap();
        v.frames.iter().zip(raws).all(|(frame, raw)| super::known_unpainted(frame, raw, v.deinterlace, st.doc.bounds()))
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !known(&s2) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(known(&s2), "every frame's answer was kept without a menu check asking");
    assert!(!s2.is_enabled("layer.videoLayers.restoreAllFrames"), "nothing is painted");
}

#[test]
fn a_reverted_document_has_the_painted_state_of_its_de_interlaced_frames_worked_out_in_the_background() {
    let (mut s, id) = deinterlaced_session("revert", json!({"deinterlace": true, "field": "lower", "method": "interpolation"}));
    let saved = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &photocraft_format::SaveOptions::default()).unwrap();
    s.active_mut().unwrap().path = Some("reverted.pcraft".into());
    crate::file_cmds::revert_with(&mut s, &saved).unwrap();

    let known = |s: &Session| {
        let st = s.active().unwrap();
        let v = st.doc.layer(id).unwrap().video.as_ref().unwrap();
        let raws = v.original_frames.as_ref().unwrap();
        v.frames.iter().zip(raws).all(|(frame, raw)| super::known_unpainted(frame, raw, v.deinterlace, st.doc.bounds()))
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !known(&s) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(known(&s), "every frame's answer was kept without a menu check asking");
    assert!(!s.is_enabled("layer.videoLayers.restoreAllFrames"), "nothing is painted");
}

#[test]
fn a_flip_of_footage_that_mirrors_itself_still_leaves_unpainted_frames_following_the_setting() {
    let mirrored = |a: [u8; 4], b: [u8; 4], c: [u8; 4], d: [u8; 4]| [a, b, c, d, d, c, b, a];
    let mut s = session();
    let dir = tmpdir("mirrored");
    write_striped_png(&dir.join("f01.png"), &mirrored([10, 20, 30, 255], [60, 70, 80, 255], [110, 120, 130, 255], [160, 170, 180, 255]));
    write_striped_png(&dir.join("f02.png"), &mirrored([200, 10, 10, 255], [10, 200, 10, 255], [10, 10, 200, 255], [200, 200, 10, 255]));
    let id = LayerId(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": dir.to_string_lossy()})).unwrap()["layer"].as_u64().unwrap());
    s.execute(INTERPRET, json!({"deinterlace": true, "field": "upper", "method": "duplication"})).unwrap();
    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();

    let footage = |s: &Session| {
        let st = s.active().unwrap();
        let v = st.doc.layer(id).unwrap().video.as_ref().unwrap();
        v.original_frames.as_ref().unwrap().iter().map(|f| f.read_region(st.doc.bounds())).collect::<Vec<_>>()
    };
    let before = footage(&s);
    s.execute("image.imageRotation.flipCanvasVertical", json!({})).unwrap();
    assert_eq!(footage(&s), before, "the footage is the same after the flip");
    assert!(!s.is_enabled("layer.videoLayers.restoreFrame"), "the frame is still unpainted");
    assert!(!s.is_enabled("layer.videoLayers.restoreAllFrames"));
    s.execute(INTERPRET, json!({"deinterlace": false})).unwrap();
    let st = s.active().unwrap();
    let v = st.doc.layer(id).unwrap().video.as_ref().unwrap();
    let originals = v.original_frames.as_ref().unwrap();
    for i in 0..2 {
        assert_eq!(v.frames[i].read_region(st.doc.bounds()), originals[i].read_region(st.doc.bounds()), "frame {i} shows the footage");
    }
}
