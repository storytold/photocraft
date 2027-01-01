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
    let blank_frames = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().frames.len();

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
    assert_eq!(video.frames.len(), blank_frames);
    assert_eq!(video.fps, 12.0);
    assert_eq!(video.source, photocraft_doc::VideoSource::Blank);
}

#[test]
fn replace_footage_orders_numbered_series_numerically() {
    let dir = tempfile::tempdir().unwrap();
    let f2 = dir.path().join("frame8.png");
    let f10 = dir.path().join("frame9.png");
    let f100 = dir.path().join("frame10.png");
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
    let blank_frames = before.doc.layer(id).unwrap().video.as_ref().unwrap().frames.len();

    {
        let _limit = limits::Scoped::max_footage_frames(2);
        let err = s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq1})).unwrap_err().to_string();
        assert!(err.contains("more than 2 frames"), "{err}");
    }
    let after = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&after.doc, &doc_before));
    assert_eq!(after.history.past_len(), steps_before);
    assert_eq!(after.doc.layer(id).unwrap().video.as_ref().unwrap().frames.len(), blank_frames);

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

    // A still file beside an animated or multi-page sibling loads as itself alone.
    for (still, color) in [(&gif2, [0, 0, 255]), (&webp2, [0, 0, 255]), (&tif2, [120, 120, 120])] {
        assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": still})).unwrap()["frames"], 1);
        let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
        assert_eq!(video.source, photocraft_doc::VideoSource::File { path: still.to_string_lossy().into_owned() });
        assert_eq!(pixel_u8(&video.frames[0], 0, 0), color);
    }

    // Still GIFs with no animated sibling are a series; an animated one after them stops it.
    let still1 = dir.path().join("still_001.gif");
    let still2 = dir.path().join("still_002.gif");
    write_gif(&still1, 8, 8, &[([255, 0, 0], 4)]);
    write_gif(&still2, 8, 8, &[([0, 255, 0], 4)]);
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &still1})).unwrap()["frames"], 2);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(video.source, photocraft_doc::VideoSource::ImageSequence { path: still1.to_string_lossy().into_owned() });
    write_gif(&dir.path().join("still_003.gif"), 8, 8, &[([0, 0, 255], 4), ([255, 255, 0], 4)]);
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &still1})).unwrap()["frames"], 1);
}

#[test]
fn replace_footage_loads_only_a_contiguous_series_picked_at_its_first_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, r: u8| {
        let path = dir.path().join(name);
        write_solid_png(&path, 8, 8, [r, 0, 0]);
        path
    };
    let (mut s, id) = video_layer_session(8, 8);
    let mut load = |path: &std::path::Path| {
        let frames = s.execute("layer.videoLayers.replaceFootage", json!({"path": path})).unwrap()["frames"].as_u64().unwrap();
        let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
        (frames, video.source.clone())
    };

    // A pick from the middle of a series keeps today's single frame.
    let seq1 = file("seq_001.png", 10);
    let seq2 = file("seq_002.png", 20);
    file("seq_003.png", 30);
    assert_eq!(load(&seq2), (1, photocraft_doc::VideoSource::File { path: seq2.to_string_lossy().into_owned() }));
    assert_eq!(load(&seq1).0, 3);

    // A gap in the numbers keeps it too.
    file("seq_005.png", 50);
    assert_eq!(load(&seq1).0, 1);

    // So do two files with one number, whatever their zero-padding.
    let gap = dir.path().join("seq_005.png");
    std::fs::remove_file(gap).unwrap();
    file("seq_1.png", 99);
    assert_eq!(load(&seq1).0, 1);
    std::fs::remove_file(dir.path().join("seq_1.png")).unwrap();
    assert_eq!(load(&seq1).0, 3);

    // Unpadded numbers that grow a digit stay in the run, in number order.
    let nine = file("clip_9.png", 90);
    file("clip_10.png", 100);
    file("clip_11.png", 110);
    assert_eq!(load(&nine).0, 3);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [90, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [100, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[2], 0, 0), [110, 0, 0]);
}

#[test]
fn replace_footage_excludes_duplicate_numbers_with_different_zero_padding() {
    let dir = tempfile::tempdir().unwrap();
    let seq_001 = dir.path().join("seq_001.png");
    write_solid_png(&seq_001, 8, 8, [10, 0, 0]);
    write_solid_png(&dir.path().join("seq_002.png"), 8, 8, [20, 0, 0]);
    // A padded series that grows a digit stays one run: 998, 999, 1000.
    let seq_998 = dir.path().join("run_998.png");
    write_solid_png(&seq_998, 8, 8, [1, 0, 0]);
    write_solid_png(&dir.path().join("run_999.png"), 8, 8, [2, 0, 0]);
    write_solid_png(&dir.path().join("run_1000.png"), 8, 8, [3, 0, 0]);

    let (mut s, id) = video_layer_session(8, 8);
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq_001})).unwrap()["frames"], 2);
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq_998})).unwrap()["frames"], 3);
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(pixel_u8(&video.frames[2], 0, 0), [3, 0, 0]);

    // A file that repeats a number with other zero-padding (`seq_1`, `seq_01`, `seq_0001`) makes the
    // numbers ambiguous, so the pick keeps today's single frame and never takes the other file.
    for (name, color) in [("seq_1.png", [0, 10, 0]), ("seq_01.png", [0, 0, 10]), ("seq_0001.png", [0, 0, 20])] {
        let dup = dir.path().join(name);
        write_solid_png(&dup, 8, 8, [color[0], color[1], color[2]]);
        assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq_001})).unwrap()["frames"], 1, "{name}");
        let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
        assert_eq!(video.source, photocraft_doc::VideoSource::File { path: seq_001.to_string_lossy().into_owned() });
        assert_eq!(pixel_u8(&video.frames[0], 0, 0), [10, 0, 0]);
        std::fs::remove_file(dup).unwrap();
    }
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq_001})).unwrap()["frames"], 2);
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
        // With no neighbours to find, the pick loads as the one file it always did.
        let (mut s, id) = video_layer_session(8, 8);
        assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq1})).unwrap()["frames"], 1);
        let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
        assert_eq!(video.source, photocraft_doc::VideoSource::File { path: seq1.to_string_lossy().into_owned() });
        assert_eq!(pixel_u8(&video.frames[0], 0, 0), [80, 0, 0]);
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

#[test]
fn reload_frame_errors_instead_of_taking_frames_of_the_first_file_when_it_becomes_an_animation() {
    let dir = tempfile::tempdir().unwrap();
    let files = [dir.path().join("anim_001.gif"), dir.path().join("anim_002.gif"), dir.path().join("anim_003.gif")];
    for (p, c) in files.iter().zip([[255, 0, 0], [0, 255, 0], [0, 0, 255]]) {
        write_gif(p, 8, 8, &[(c, 4)]);
    }
    let (mut s, id) = video_layer_session(8, 8);
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &files[0]})).unwrap()["frames"], 3);

    // The picked file becomes a 3-frame animation: frame 2 never takes one of its frames.
    write_gif(&files[0], 8, 8, &[([1, 2, 3], 4), ([4, 5, 6], 4), ([7, 8, 9], 4)]);
    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    let err = s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap_err().to_string();
    assert!(err.contains("numbered series changed"), "{err}");
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [0, 255, 0]);
    assert_eq!(pixel_u8(&video.original_frames.as_ref().unwrap()[1], 0, 0), [0, 255, 0]);

    // The first frame still comes from the recorded first file.
    s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap();
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(video.frames.len(), 3);
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [1, 2, 3]);
}

#[test]
fn replace_footage_does_not_open_siblings_outside_a_valid_run() {
    let dir = tempfile::tempdir().unwrap();
    let seq1 = dir.path().join("seq_001.gif");
    let seq3 = dir.path().join("seq_003.gif");
    write_gif(&seq1, 8, 8, &[([80, 0, 0], 4)]);
    write_gif(&seq3, 8, 8, &[([160, 0, 0], 4)]);
    // A byte limit below the size of a GIF makes reading a sibling in full fail, as a read error
    // would; the picked file itself is never probed.
    let max_bytes = 40;
    assert!(std::fs::metadata(&seq3).unwrap().len() > max_bytes);

    // The gap makes the pick a single file, so the sibling beyond it is never read.
    let files = series_files(&seq1, "seq_", "gif", "001", 10, max_bytes).unwrap();
    assert_eq!(files, vec![seq1.clone()]);

    // In a valid run its read error stays visible.
    write_gif(&dir.path().join("seq_002.gif"), 8, 8, &[([120, 0, 0], 4)]);
    let err = series_files(&seq1, "seq_", "gif", "001", 10, max_bytes).unwrap_err().to_string();
    assert!(err.contains("read"), "{err}");
}

#[test]
fn reload_frame_decodes_only_the_file_of_its_frame() {
    let dir = tempfile::tempdir().unwrap();
    let files = [dir.path().join("seq_001.png"), dir.path().join("seq_002.png"), dir.path().join("seq_003.png")];
    for (p, r) in files.iter().zip([10u8, 20, 30]) {
        write_solid_png(p, 8, 8, [r, 0, 0]);
    }
    let (mut s, id) = video_layer_session(8, 8);
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &files[0]})).unwrap()["frames"], 3);

    // Another file of the series cannot be decoded now, but it is not the file of the frame.
    write_solid_png(&files[1], 8, 8, [99, 0, 0]);
    std::fs::write(&files[2], b"not an image").unwrap();
    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap();
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(video.frames.len(), 3);
    assert_eq!(pixel_u8(&video.frames[0], 0, 0), [10, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [99, 0, 0]);
    assert_eq!(pixel_u8(&video.original_frames.as_ref().unwrap()[1], 0, 0), [99, 0, 0]);
    assert_eq!(pixel_u8(&video.frames[2], 0, 0), [30, 0, 0]);

    // Its own file is still read, so a file that cannot be decoded is an error.
    s.execute("timeline.setFrame", json!({"frame": 2})).unwrap();
    assert!(s.execute("layer.videoLayers.reloadFrame", json!({})).is_err());
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(pixel_u8(&video.frames[2], 0, 0), [30, 0, 0]);
}

#[test]
fn reload_frame_errors_instead_of_loading_another_file_when_the_series_changes() {
    let dir = tempfile::tempdir().unwrap();
    let files = [dir.path().join("anim_001.gif"), dir.path().join("anim_002.gif"), dir.path().join("anim_003.gif")];
    for (p, c) in files.iter().zip([[255, 0, 0], [0, 255, 0], [0, 0, 255]]) {
        write_gif(p, 8, 8, &[(c, 4)]);
    }
    let (mut s, id) = video_layer_session(8, 8);
    assert_eq!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &files[0]})).unwrap()["frames"], 3);

    // The second file becomes an animation: the series is no longer one run of single images.
    write_gif(&files[1], 8, 8, &[([1, 2, 3], 4), ([4, 5, 6], 4)]);
    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    let err = s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap_err().to_string();
    assert!(err.contains("now has 1 frames"), "{err}");
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(pixel_u8(&video.frames[1], 0, 0), [0, 255, 0]);
    assert_eq!(pixel_u8(&video.frames[2], 0, 0), [0, 0, 255]);
}

#[test]
fn failed_replace_footage_restores_floating_selection_pixels_and_history() {
    let dir = tempfile::tempdir().unwrap();
    let initial = dir.path().join("init.png");
    write_solid_png(&initial, 16, 12, [200, 40, 40]);

    let seq1 = dir.path().join("seq_001.png");
    let seq2 = dir.path().join("seq_002.png");
    write_solid_png(&seq1, 16, 12, [40, 200, 40]);
    std::fs::write(&seq2, b"not a valid png").unwrap();

    let (mut s, id) = video_layer_session(16, 12);
    s.execute("layer.videoLayers.replaceFootage", json!({"path": &initial})).unwrap();
    s.execute("select.rect", json!({"x": 1, "y": 1, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 5, "dy": 2})).unwrap();

    let before = s.active().unwrap();
    let steps_before = before.history.past_len();
    let entries_before = before.history.entries();
    let revision_before = before.revision;
    let surface_before = before.doc.layer(id).unwrap().surface().unwrap().clone();
    assert_eq!(crate::float_cmds::floating(before).unwrap().offset, (5, 2));

    assert!(s.execute("layer.videoLayers.replaceFootage", json!({"path": &seq1})).is_err());

    let after = s.active().unwrap();
    assert_eq!(after.history.past_len(), steps_before);
    assert_eq!(after.history.entries(), entries_before);
    assert_eq!(after.revision, revision_before);
    assert_eq!(crate::float_cmds::floating(after).unwrap().offset, (5, 2));
    assert!(after.doc.layer(id).unwrap().surface().unwrap().same_pixels(&surface_before));
}
