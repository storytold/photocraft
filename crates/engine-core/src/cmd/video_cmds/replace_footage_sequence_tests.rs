//! #31791: Replace Footage loads a numbered image series when one image of the series is picked.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use super::*;

fn write_solid_png(path: &std::path::Path, w: u32, h: u32, rgb: [u8; 3]) {
    let hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "background": hex})).unwrap();
    let bytes = photocraft_io::export(&s.active().unwrap().doc, "png", &photocraft_io::ExportOptions::default()).unwrap().bytes;
    std::fs::write(path, bytes).unwrap();
}

fn write_solid_jpg(path: &std::path::Path, w: u32, h: u32, rgb: [u8; 3]) {
    let hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "background": hex})).unwrap();
    let bytes = photocraft_io::export(&s.active().unwrap().doc, "jpg", &photocraft_io::ExportOptions::default()).unwrap().bytes;
    std::fs::write(path, bytes).unwrap();
}

fn write_gif(path: &std::path::Path, w: u32, h: u32, frames: &[([u8; 3], u16)]) {
    let gframes: Vec<_> = frames
        .iter()
        .map(|&(rgb, delay_cs)| photocraft_codecs::web::GifFrame { indices: vec![0; (w * h) as usize], palette: vec![rgb], transparent: None, delay_cs })
        .collect();
    let bytes = photocraft_codecs::web::encode_gif_animated(w, h, &gframes, true).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn write_solid_webp(path: &std::path::Path, w: u32, h: u32, rgb: [u8; 3]) {
    let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgb, rgb.repeat((w * h) as usize)).unwrap();
    let bytes = photocraft_codecs::encode(&img, photocraft_codecs::Format::WebP, &photocraft_codecs::EncodeOptions::default()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn write_webp(path: &std::path::Path, w: u32, h: u32, frames: &[([u8; 3], u32)]) {
    use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image, encode};
    let chunk = |id: &[u8; 4], data: &[u8]| {
        let mut c = id.to_vec();
        c.extend_from_slice(&(data.len() as u32).to_le_bytes());
        c.extend_from_slice(data);
        if data.len() % 2 == 1 {
            c.push(0);
        }
        c
    };
    let u24 = |v: u32| v.to_le_bytes()[..3].to_vec();
    let mut body = b"WEBP".to_vec();
    body.extend(chunk(b"VP8X", &[[0x02, 0, 0, 0].as_slice(), &u24(w - 1), &u24(h - 1)].concat()));
    body.extend(chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
    for &(c, ms) in frames {
        let img = Image::from_u8(w, h, ChannelLayout::Rgb, c.repeat((w * h) as usize)).unwrap();
        let still = encode(&img, Format::WebP, &EncodeOptions::default()).unwrap();
        let at = still.windows(4).position(|w| w == b"VP8L").unwrap();
        let len = u32::from_le_bytes(still[at + 4..at + 8].try_into().unwrap()) as usize;
        let anmf = [[0; 6].as_slice(), &u24(w - 1), &u24(h - 1), &u24(ms), &[0x02], &chunk(b"VP8L", &still[at + 8..at + 8 + len])].concat();
        body.extend(chunk(b"ANMF", &anmf));
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend(body);
    std::fs::write(path, out).unwrap();
}

fn write_multipage_tiff(path: &std::path::Path, pages: &[(u32, u32, u8)]) {
    let mut f = b"II".to_vec();
    f.extend_from_slice(&42u16.to_le_bytes());
    f.extend_from_slice(&0u32.to_le_bytes());
    let mut next_field = 4;
    for &(w, h, level) in pages {
        let data_at = f.len() as u32;
        f.extend(std::iter::repeat_n(level, (w * h) as usize));
        if f.len() % 2 == 1 {
            f.push(0);
        }
        let ifd_at = f.len() as u32;
        f[next_field..next_field + 4].copy_from_slice(&ifd_at.to_le_bytes());
        let entries: [(u16, u16, u32, u32); 10] = [
            (254, 4, 1, 0),
            (256, 4, 1, w),
            (257, 4, 1, h),
            (258, 3, 1, 8),
            (259, 3, 1, 1),
            (262, 3, 1, 1),
            (273, 4, 1, data_at),
            (277, 3, 1, 1),
            (278, 4, 1, h),
            (279, 4, 1, w * h),
        ];
        f.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (tag, typ, cnt, val) in entries {
            f.extend_from_slice(&tag.to_le_bytes());
            f.extend_from_slice(&typ.to_le_bytes());
            f.extend_from_slice(&cnt.to_le_bytes());
            f.extend_from_slice(&val.to_le_bytes());
        }
        next_field = f.len();
        f.extend_from_slice(&0u32.to_le_bytes());
    }
    std::fs::write(path, f).unwrap();
}

fn pixel_u8(surface: &Surface, x: i32, y: i32) -> [u8; 3] {
    let px = surface.pixel(x, y);
    [(px[0] * 255.0).round() as u8, (px[1] * 255.0).round() as u8, (px[2] * 255.0).round() as u8]
}

fn video_layer_session(w: u32, h: u32) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h})).unwrap();
    let r = s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    (s, LayerId(r["layer"].as_u64().unwrap()))
}

#[test]
fn replace_footage_loads_numbered_series_filters_unrelated_files_sets_30fps_without_timeline_and_undoes() {
    let dir = tempfile::tempdir().unwrap();
    let seq1 = dir.path().join("seq_001.png");
    let seq2 = dir.path().join("seq_002.png");
    let seq3 = dir.path().join("seq_003.png");
    write_solid_png(&seq1, 80, 60, [80, 0, 0]);
    write_solid_png(&seq2, 80, 60, [160, 0, 0]);
    write_solid_png(&seq3, 80, 60, [240, 0, 0]);
    // Unrelated files in the same folder that must be left out.
    write_solid_png(&dir.path().join("other_001.png"), 80, 60, [0, 255, 0]);
    write_solid_png(&dir.path().join("notes.png"), 80, 60, [0, 0, 255]);
    write_solid_png(&dir.path().join("seq_001_copy.png"), 80, 60, [255, 255, 0]);
    write_solid_jpg(&dir.path().join("seq_004.jpg"), 80, 60, [0, 255, 255]);
    std::fs::create_dir(dir.path().join("seq_005.png")).unwrap();

    let (mut s, id) = video_layer_session(80, 60);
    // Give the layer a non-30 rate and remove the timeline so the document has no timeline.
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 12.0})).unwrap();
    {
        let st = s.active_mut().unwrap();
        std::sync::Arc::make_mut(st.doc_mut()).timeline = None;
    }
    let steps_before = s.active().unwrap().history.past_len();

    let out = s.execute("layer.videoLayers.replaceFootage", json!({"path": seq1})).unwrap();
    assert_eq!(out["frames"], 3);

    let st = s.active().unwrap();
    assert!(st.doc.timeline.is_none());
    let layer = st.doc.layer(id).unwrap();
    let video = layer.video.as_ref().unwrap();
    assert_eq!(video.frames.len(), 3);
    assert_eq!(video.fps, 30.0);
    assert_eq!(pixel_u8(&video.frames[0], 10, 10), [80, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[1], 10, 10), [160, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[2], 10, 10), [240, 0, 0]);
    let display = layer.surface().unwrap();
    assert_eq!(display.covered_bounds(), Rect::new(0, 0, 80, 60));
    assert_eq!(pixel_u8(display, 10, 10), [80, 0, 0]);

    assert_eq!(st.history.past_len(), steps_before + 1);
    assert_eq!(st.history.undo_label(), Some("Replace Footage"));

    assert!(s.undo());
    let after_undo = s.active().unwrap();
    let video = after_undo.doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(video.frames.len(), 1);
    assert_eq!(video.fps, 12.0);
    assert_eq!(video.source, photocraft_doc::VideoSource::Blank);
}

#[test]
fn replace_footage_orders_numbered_series_numerically() {
    let dir = tempfile::tempdir().unwrap();
    let f2 = dir.path().join("frame2.png");
    let f10 = dir.path().join("frame10.png");
    let f100 = dir.path().join("frame100.png");
    write_solid_png(&f2, 8, 8, [80, 0, 0]);
    write_solid_png(&f10, 8, 8, [160, 0, 0]);
    write_solid_png(&f100, 8, 8, [240, 0, 0]);

    let (mut s, id) = video_layer_session(8, 8);
    let out = s.execute("layer.videoLayers.replaceFootage", json!({"path": f2})).unwrap();
    assert_eq!(out["frames"], 3);

    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [80, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [160, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[2], 0, 0), [240, 0, 0]);
}

#[test]
fn reload_frame_works_on_every_frame_of_replaced_series() {
    let dir = tempfile::tempdir().unwrap();
    let files = [dir.path().join("seq_001.png"), dir.path().join("seq_002.png"), dir.path().join("seq_003.png")];
    let initial = [[80, 0, 0], [160, 0, 0], [240, 0, 0]];
    let updated = [[0, 100, 0], [0, 0, 180], [0, 200, 200]];
    for (p, c) in files.iter().zip(initial) {
        write_solid_png(p, 8, 8, c);
    }

    let (mut s, id) = video_layer_session(8, 8);
    s.execute("layer.videoLayers.replaceFootage", json!({"path": &files[0]})).unwrap();

    for (p, c) in files.iter().zip(updated) {
        write_solid_png(p, 8, 8, c);
    }

    for (i, expected) in updated.iter().enumerate() {
        s.execute("timeline.setFrame", json!({"frame": i})).unwrap();
        let before = pixel_u8(s.active().unwrap().doc.layer(id).unwrap().surface().unwrap(), 0, 0);
        assert_eq!(before, initial[i]);
        s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap();
        let after = pixel_u8(s.active().unwrap().doc.layer(id).unwrap().surface().unwrap(), 0, 0);
        assert_eq!(after, *expected, "frame {i} should reload from {}", files[i].display());
    }
}

#[test]
fn folder_path_still_loads_every_image_in_name_order() {
    let dir = tempfile::tempdir().unwrap();
    write_solid_png(&dir.path().join("alpha.png"), 8, 8, [0, 255, 0]);
    write_solid_png(&dir.path().join("seq_001.png"), 8, 8, [80, 0, 0]);
    write_solid_png(&dir.path().join("seq_002.png"), 8, 8, [160, 0, 0]);

    let (mut s, id) = video_layer_session(8, 8);
    let out = s.execute("layer.videoLayers.replaceFootage", json!({"path": dir.path()})).unwrap();
    assert_eq!(out["frames"], 3);

    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [0, 255, 0]);
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [80, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[2], 0, 0), [160, 0, 0]);
}

#[test]
fn new_video_layer_from_file_and_video_frames_to_layers_are_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let seq1 = dir.path().join("seq_001.png");
    write_solid_png(&seq1, 8, 8, [80, 0, 0]);
    write_solid_png(&dir.path().join("seq_002.png"), 8, 8, [160, 0, 0]);
    write_solid_png(&dir.path().join("seq_003.png"), 8, 8, [240, 0, 0]);

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let r = s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": &seq1})).unwrap();
    assert_eq!(r["frames"], 1);

    let mut t = crate::session();
    t.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let r = t.execute("file.import.videoFramesToLayers", json!({"path": &seq1})).unwrap();
    assert_eq!(r["layers"], 1);
}

#[test]
fn lone_numbered_still_and_multiframe_files_keep_their_own_frames() {
    let dir = tempfile::tempdir().unwrap();
    let solo = dir.path().join("solo_001.png");
    write_solid_png(&solo, 8, 8, [80, 0, 0]);

    let gif1 = dir.path().join("anim_001.gif");
    let gif2 = dir.path().join("anim_002.gif");
    write_gif(&gif1, 8, 8, &[([255, 0, 0], 4), ([0, 255, 0], 4)]);
    write_gif(&gif2, 8, 8, &[([0, 0, 255], 4)]);

    let webp1 = dir.path().join("clip_001.webp");
    let webp2 = dir.path().join("clip_002.webp");
    write_webp(&webp1, 8, 8, &[([255, 0, 0], 50), ([0, 255, 0], 50)]);
    write_webp(&webp2, 8, 8, &[([0, 0, 255], 50)]);

    let tif1 = dir.path().join("scan_001.tif");
    let tif2 = dir.path().join("scan_002.tif");
    write_multipage_tiff(&tif1, &[(8, 8, 60), (8, 8, 200)]);
    write_multipage_tiff(&tif2, &[(8, 8, 120)]);

    let (mut s, id) = video_layer_session(8, 8);

    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": solo})).unwrap()["frames"], 1);

    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": gif1})).unwrap()["frames"], 2);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(video.fps, 25.0);
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [255, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [0, 255, 0]);

    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": webp1})).unwrap()["frames"], 2);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [255, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [0, 255, 0]);

    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": tif1})).unwrap()["frames"], 2);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [60, 60, 60]);
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [200, 200, 200]);
}

#[test]
fn series_past_frame_limit_returns_error_and_leaves_document_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let seq1 = dir.path().join("seq_001.png");
    write_solid_png(&seq1, 8, 8, [80, 0, 0]);
    write_solid_png(&dir.path().join("seq_002.png"), 8, 8, [160, 0, 0]);
    write_solid_png(&dir.path().join("seq_003.png"), 8, 8, [240, 0, 0]);

    let (mut s, id) = video_layer_session(8, 8);
    let before = s.active().unwrap();
    let (doc_before, steps_before) = (before.doc.clone(), before.history.past_len());

    {
        let _limit = limits::Scoped::max_footage_frames(2);
        let err = s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq1})).unwrap_err().to_string();
        assert!(err.contains("more than 2 frames"), "{err}");
    }
    let after = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&after.doc, &doc_before));
    assert_eq!(after.history.past_len(), steps_before);
    assert_eq!(after.doc.layer(id).unwrap().video.as_ref().unwrap().frames.len(), 1);

    // Exact limit succeeds.
    {
        let _limit = limits::Scoped::max_footage_frames(3);
        let out = s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq1})).unwrap();
        assert_eq!(out["frames"], 3);
    }
}

#[test]
fn series_files_propagates_directory_read_errors_instead_of_falling_back() {
    let dir = tempfile::tempdir().unwrap();
    let missing_dir_file = dir.path().join("no_such_dir").join("seq_001.png");
    let err = series_files(&missing_dir_file, "seq_", "png", "001", 10, footage_byte_limit()).unwrap_err().to_string();
    assert!(err.contains("read dir"), "{err}");

    // A successful directory read with no matching files still falls back to the picked file.
    let unmatched = dir.path().join("seq_001.png");
    let files = series_files(&unmatched, "seq_", "png", "001", 10, footage_byte_limit()).unwrap();
    assert_eq!(files, vec![unmatched]);
}

#[test]
fn replace_footage_leaves_out_multiframe_siblings_when_still_sibling_is_picked() {
    let dir = tempfile::tempdir().unwrap();

    let gif1 = dir.path().join("anim_001.gif");
    let gif2 = dir.path().join("anim_002.gif");
    write_gif(&gif1, 8, 8, &[([255, 0, 0], 4), ([0, 255, 0], 4)]);
    write_gif(&gif2, 8, 8, &[([0, 0, 255], 4)]);

    let webp1 = dir.path().join("clip_001.webp");
    let webp2 = dir.path().join("clip_002.webp");
    write_webp(&webp1, 8, 8, &[([255, 0, 0], 50), ([0, 255, 0], 50)]);
    write_solid_webp(&webp2, 8, 8, [0, 0, 255]);

    let tif1 = dir.path().join("scan_001.tif");
    let tif2 = dir.path().join("scan_002.tif");
    write_multipage_tiff(&tif1, &[(8, 8, 60), (8, 8, 200)]);
    write_multipage_tiff(&tif2, &[(8, 8, 120)]);

    let (mut s, id) = video_layer_session(8, 8);
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 12.0})).unwrap();
    {
        let st = s.active_mut().unwrap();
        std::sync::Arc::make_mut(st.doc_mut()).timeline = None;
    }

    // Picking the 1-frame GIF next to a 2-frame GIF keeps only the still GIF as a single File.
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &gif2})).unwrap()["frames"], 1);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(video.source, photocraft_doc::VideoSource::File { path: gif2.to_string_lossy().into_owned() });
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [0, 0, 255]);

    // Adding a second 1-frame GIF sibling expands only the still siblings, still skipping anim_001.gif.
    let gif3 = dir.path().join("anim_003.gif");
    write_gif(&gif3, 8, 8, &[([255, 255, 0], 4)]);
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &gif2})).unwrap()["frames"], 2);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(video.source, photocraft_doc::VideoSource::ImageSequence { path: gif2.to_string_lossy().into_owned() });
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [0, 0, 255]);
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [255, 255, 0]);

    // Same for animated WebP and multi-page TIFF siblings.
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &webp2})).unwrap()["frames"], 1);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(video.source, photocraft_doc::VideoSource::File { path: webp2.to_string_lossy().into_owned() });
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [0, 0, 255]);

    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &tif2})).unwrap()["frames"], 1);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(video.source, photocraft_doc::VideoSource::File { path: tif2.to_string_lossy().into_owned() });
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [120, 120, 120]);
}

#[test]
fn replace_footage_excludes_duplicate_numbers_with_different_zero_padding() {
    let dir = tempfile::tempdir().unwrap();
    let seq_001 = dir.path().join("seq_001.png");
    let seq_002 = dir.path().join("seq_002.png");
    let seq_100 = dir.path().join("seq_100.png");
    let seq_1000 = dir.path().join("seq_1000.png");
    let seq_1 = dir.path().join("seq_1.png");
    let seq_2 = dir.path().join("seq_2.png");
    let seq_01 = dir.path().join("seq_01.png");
    let seq_0001 = dir.path().join("seq_0001.png");

    write_solid_png(&seq_001, 8, 8, [10, 0, 0]);
    write_solid_png(&seq_002, 8, 8, [20, 0, 0]);
    write_solid_png(&seq_100, 8, 8, [100, 0, 0]);
    write_solid_png(&seq_1000, 8, 8, [200, 0, 0]);
    write_solid_png(&seq_1, 8, 8, [0, 10, 0]);
    write_solid_png(&seq_2, 8, 8, [0, 20, 0]);
    write_solid_png(&seq_01, 8, 8, [0, 0, 10]);
    write_solid_png(&seq_0001, 8, 8, [0, 0, 20]);

    let (mut s, id) = video_layer_session(8, 8);

    // Picking a 3-digit zero-padded file keeps 3-digit siblings and unpadded 4-digit continuations,
    // excluding differently padded duplicates (`seq_1`, `seq_01`, `seq_0001`).
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq_001})).unwrap()["frames"], 4);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [10, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [20, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[2], 0, 0), [100, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[3], 0, 0), [200, 0, 0]);

    // Picking an unpadded file excludes zero-padded siblings (`seq_001`, `seq_002`, `seq_01`, `seq_0001`).
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq_1})).unwrap()["frames"], 4);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [0, 10, 0]);
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [0, 20, 0]);
    assert_eq!(pixel_u8(&video.frames[2], 0, 0), [100, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[3], 0, 0), [200, 0, 0]);

    // Picking a 3-digit unpadded file (`seq_100`) deduplicates frame 1 and 2 by preferring width 3.
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq_100})).unwrap()["frames"], 4);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [10, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [20, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[2], 0, 0), [100, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[3], 0, 0), [200, 0, 0]);
}

#[cfg(unix)]
#[test]
fn replace_footage_fails_when_series_directory_cannot_be_listed() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let seq1 = dir.path().join("seq_001.png");
    write_solid_png(&seq1, 8, 8, [80, 0, 0]);
    write_solid_png(&dir.path().join("seq_002.png"), 8, 8, [160, 0, 0]);

    let original_mode = std::fs::metadata(dir.path()).unwrap().permissions().mode();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o111)).unwrap();

    // Root ignores 0o111; only assert when read_dir actually fails.
    if std::fs::read_dir(dir.path()).is_err() {
        let (mut s, id) = video_layer_session(8, 8);
        let doc_before = s.active().unwrap().doc.clone();
        let err = s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq1})).unwrap_err().to_string();
        assert!(err.contains("read dir"), "{err}");
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc_before));
        assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().frames.len(), 1);
    }

    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(original_mode)).unwrap();
}

#[test]
fn reload_frame_on_shortened_animated_gif_errors_instead_of_loading_sibling() {
    let dir = tempfile::tempdir().unwrap();
    let gif1 = dir.path().join("anim_001.gif");
    let gif2 = dir.path().join("anim_002.gif");
    write_gif(&gif1, 8, 8, &[([255, 0, 0], 4), ([0, 255, 0], 4)]);
    write_gif(&gif2, 8, 8, &[([0, 0, 255], 4)]);

    // Case 1: layer loaded via New Video Layer from File.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let r = s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": &gif1})).unwrap();
    assert_eq!(r["frames"], 2);
    let id1 = LayerId(r["layer"].as_u64().unwrap());

    // Case 2: layer loaded via Replace Footage (multi-frame GIF keeps SingleFile mode).
    let (mut t, id2) = video_layer_session(8, 8);
    let r2 = t.execute("layer.videoLayers.replaceFootage", json!({"path": &gif1})).unwrap();
    assert_eq!(r2["frames"], 2);

    // Rewrite anim_001.gif as a single-frame GIF; anim_002.gif remains beside it.
    write_gif(&gif1, 8, 8, &[([10, 20, 30], 4)]);

    for (session, id) in [(&mut s, id1), (&mut t, id2)] {
        session.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
        let before = pixel_u8(session.active().unwrap().doc.layer(id).unwrap().surface().unwrap(), 0, 0);
        assert_eq!(before, [0, 255, 0]);
        let err = session.execute("layer.videoLayers.reloadFrame", json!({})).unwrap_err().to_string();
        assert!(err.contains("now has 1 frames"), "{err}");
        let after = pixel_u8(session.active().unwrap().doc.layer(id).unwrap().surface().unwrap(), 0, 0);
        assert_eq!(after, [0, 255, 0]);
    }
}
