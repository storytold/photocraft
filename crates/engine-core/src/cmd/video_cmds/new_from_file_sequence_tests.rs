//! Picking one file of a numbered still series loads the whole numbered series as one video layer (#31266).

use photocraft_doc::{LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use super::limits;
use crate::Session;

const NEW: &str = "layer.videoLayers.newVideoLayerFromFile";
const RELOAD: &str = "layer.videoLayers.reloadFrame";
const REPLACE: &str = "layer.videoLayers.replaceFootage";
const FRAMES_TO_LAYERS: &str = "file.import.videoFramesToLayers";

fn solid_png(w: u32, h: u32, color: &str) -> Vec<u8> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "background": color})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes
}

fn write_png(path: &std::path::Path, w: u32, h: u32, color: &str) {
    std::fs::write(path, solid_png(w, h, color)).unwrap();
}

fn write_gif(path: &std::path::Path, w: u32, h: u32, frames: &[([u8; 3], u16)]) {
    let gframes: Vec<_> = frames
        .iter()
        .map(|&(rgb, delay_cs)| photocraft_codecs::web::GifFrame { indices: vec![0u8; (w * h) as usize], palette: vec![rgb], transparent: None, delay_cs })
        .collect();
    let bytes = photocraft_codecs::web::encode_gif_animated(w, h, &gframes, true).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn write_animated_webp(path: &std::path::Path, w: u32, h: u32, frames: &[(&str, u32)]) {
    let chunk = |id: &[u8; 4], data: &[u8]| {
        let mut c = id.to_vec();
        c.extend_from_slice(&(data.len() as u32).to_le_bytes());
        c.extend_from_slice(data);
        if data.len() % 2 == 1 {
            c.push(0);
        }
        c
    };
    let u24 = |v: u32| [(v & 0xff) as u8, ((v >> 8) & 0xff) as u8, ((v >> 16) & 0xff) as u8];
    let mut body = Vec::new();
    let mut vp8x = vec![0u8; 10];
    vp8x[0] = 0x02; // animation flag
    vp8x[4..7].copy_from_slice(&u24(w - 1));
    vp8x[7..10].copy_from_slice(&u24(h - 1));
    body.extend_from_slice(&chunk(b"VP8X", &vp8x));
    body.extend_from_slice(&chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
    for &(color, ms) in frames {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": w, "height": h, "background": color})).unwrap();
        let still = photocraft_io::export(&s.active().unwrap().doc, "webp", &Default::default()).unwrap().bytes;
        let at = still.windows(4).position(|tag| tag == b"VP8L").unwrap();
        let len = u32::from_le_bytes(still[at + 4..at + 8].try_into().unwrap()) as usize;
        let mut anmf = Vec::new();
        anmf.extend_from_slice(&[0u8; 6]); // x, y = 0
        anmf.extend_from_slice(&u24(w - 1));
        anmf.extend_from_slice(&u24(h - 1));
        anmf.extend_from_slice(&u24(ms));
        anmf.push(0x02); // do not blend
        anmf.extend_from_slice(&chunk(b"VP8L", &still[at + 8..at + 8 + len]));
        body.extend_from_slice(&chunk(b"ANMF", &anmf));
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(&body);
    std::fs::write(path, out).unwrap();
}

/// Minimal uncompressed multi-page RGB8 TIFF so each page has its own solid colour.
fn write_multipage_tiff(path: &std::path::Path, w: u32, h: u32, colors: &[[u8; 3]]) {
    let mut out = Vec::new();
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes()); // first IFD offset
    let row_bytes = (w * 3) as usize;
    let strip_bytes = row_bytes * h as usize;
    for (idx, &rgb) in colors.iter().enumerate() {
        let ifd_start = out.len();
        let entries: u16 = 9;
        let ifd_size = 2 + entries as usize * 12 + 4;
        let bps_off = (ifd_start + ifd_size) as u32;
        let strip_off = bps_off + 6;
        let next_ifd = if idx + 1 < colors.len() { strip_off + strip_bytes as u32 } else { 0 };
        out.extend_from_slice(&entries.to_le_bytes());
        let mut tag = |id: u16, ty: u16, count: u32, val: u32| {
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&ty.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&val.to_le_bytes());
        };
        tag(256, 4, 1, w); // ImageWidth
        tag(257, 4, 1, h); // ImageLength
        tag(258, 3, 3, bps_off); // BitsPerSample
        tag(259, 3, 1, 1); // Compression = None
        tag(262, 3, 1, 2); // Photometric = RGB
        tag(273, 4, 1, strip_off); // StripOffsets
        tag(277, 3, 1, 3); // SamplesPerPixel
        tag(278, 4, 1, h); // RowsPerStrip
        tag(279, 4, 1, strip_bytes as u32); // StripByteCounts
        out.extend_from_slice(&next_ifd.to_le_bytes());
        for _ in 0..3 {
            out.extend_from_slice(&8u16.to_le_bytes());
        }
        for _ in 0..(w * h) {
            out.extend_from_slice(&rgb);
        }
    }
    std::fs::write(path, out).unwrap();
}

fn dominant_channel(px: Vec<f32>) -> usize {
    if px[0] >= px[1] && px[0] >= px[2] {
        0
    } else if px[1] >= px[2] {
        1
    } else {
        2
    }
}

fn session(w: u32, h: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "background": "white"})).unwrap();
    s
}

#[test]
fn picking_any_file_of_a_numbered_series_loads_all_frames_in_numeric_order_and_undoes_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let f1 = dir.path().join("seq_001.png");
    let f2 = dir.path().join("seq_002.png");
    let f3 = dir.path().join("seq_003.png");
    write_png(&f1, 64, 48, "#ff0000");
    write_png(&f2, 64, 48, "#00ff00");
    write_png(&f3, 64, 48, "#0000ff");
    // Unrelated files and a matching-named directory must be ignored.
    write_png(&dir.path().join("other.png"), 64, 48, "#ffffff");
    write_png(&dir.path().join("other_001.png"), 64, 48, "#ffff00");
    std::fs::write(dir.path().join("seq_001.jpg"), solid_png(64, 48, "#000000")).unwrap();
    std::fs::create_dir(dir.path().join("seq_004.png")).unwrap();

    for picked in [&f1, &f3] {
        let mut s = session(64, 48);
        let before_layers = s.active().unwrap().doc.layers.len();
        let before_history = s.active().unwrap().history.past_len();

        let r = s.execute(NEW, json!({"path": picked})).unwrap();
        assert_eq!(r["frames"], 3);
        let id = LayerId(r["layer"].as_u64().unwrap());

        let st = s.active().unwrap();
        assert_eq!(st.doc.layers.len(), before_layers + 1);
        assert_eq!(st.history.past_len(), before_history + 1);
        let layer = st.doc.layer(id).unwrap();
        let video = layer.video.as_ref().unwrap();
        assert_eq!(video.frames.len(), 3);
        assert_eq!(video.fps, 30.0);
        assert_eq!(st.doc.timeline.as_ref().unwrap().fps, 30.0);
        assert_eq!(video.frames[0].covered_bounds(), Rect::new(0, 0, 64, 48));
        assert_eq!(dominant_channel(video.frames[0].pixel(0, 0)), 0, "frame 0 is red");
        assert_eq!(dominant_channel(video.frames[1].pixel(0, 0)), 1, "frame 1 is green");
        assert_eq!(dominant_channel(video.frames[2].pixel(0, 0)), 2, "frame 2 is blue");
        let LayerContent::Raster(shown) = &layer.content else { panic!("video layer content is raster") };
        assert_eq!(dominant_channel(shown.pixel(63, 47)), 0);

        assert!(s.undo());
        let after_undo = &s.active().unwrap().doc;
        assert!(after_undo.layer(id).is_none());
        assert!(after_undo.timeline.is_none());
    }
}

#[test]
fn numeric_order_puts_9_before_10_and_matches_extension_case_insensitively() {
    let dir = tempfile::tempdir().unwrap();
    let f9 = dir.path().join("seq_9.png");
    let f10 = dir.path().join("seq_10.PNG");
    let f11 = dir.path().join("seq_11.png");
    write_png(&f9, 8, 8, "#ff0000");
    write_png(&f10, 8, 8, "#00ff00");
    write_png(&f11, 8, 8, "#0000ff");

    let mut s = session(8, 8);
    let r = s.execute(NEW, json!({"path": &f10, "fps": 24.0})).unwrap();
    assert_eq!(r["frames"], 3);
    let id = LayerId(r["layer"].as_u64().unwrap());
    let video = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(video.fps, 24.0, "explicit fps is honored");
    assert_eq!(dominant_channel(video.frames[0].pixel(0, 0)), 0, "seq_9 before seq_10");
    assert_eq!(dominant_channel(video.frames[1].pixel(0, 0)), 1, "seq_10 in the middle");
    assert_eq!(dominant_channel(video.frames[2].pixel(0, 0)), 2, "seq_11 last");

    // Arbitrary-length contiguous numbers past u128::MAX also sort and step without overflow.
    let huge = tempfile::tempdir().unwrap();
    let h1 = huge.path().join("big_9999999999999999999999999999999999999999.png");
    let h2 = huge.path().join("big_10000000000000000000000000000000000000000.png");
    write_png(&h1, 8, 8, "#ff0000");
    write_png(&h2, 8, 8, "#0000ff");
    let mut s2 = session(8, 8);
    let r2 = s2.execute(NEW, json!({"path": &h2})).unwrap();
    assert_eq!(r2["frames"], 2);
    let id2 = LayerId(r2["layer"].as_u64().unwrap());
    let v2 = s2.active().unwrap().doc.layer(id2).unwrap().video.as_ref().unwrap();
    assert_eq!(dominant_channel(v2.frames[0].pixel(0, 0)), 0);
    assert_eq!(dominant_channel(v2.frames[1].pixel(0, 0)), 2);
}

#[test]
fn gaps_and_duplicate_frame_numbers_return_errors_without_editing_the_document() {
    // Gap: seq_001.png and seq_003.png (missing seq_002.png).
    let gap_dir = tempfile::tempdir().unwrap();
    write_png(&gap_dir.path().join("seq_001.png"), 8, 8, "#ff0000");
    write_png(&gap_dir.path().join("seq_003.png"), 8, 8, "#0000ff");
    let mut s = session(8, 8);
    let before = (s.active().unwrap().doc.layers.len(), s.active().unwrap().history.past_len());
    let err = s.execute(NEW, json!({"path": gap_dir.path().join("seq_001.png")})).unwrap_err().to_string();
    assert!(err.contains("gap"), "{err}");
    assert!(err.starts_with(&format!("`{}`", gap_dir.path().join("seq_001.png").display())), "the footage alert needs the picked file first: {err}");
    assert_eq!((s.active().unwrap().doc.layers.len(), s.active().unwrap().history.past_len()), before);
    assert!(s.active().unwrap().doc.timeline.is_none());

    // Duplicate frame number: seq_1.png and seq_01.png.
    let dup_dir = tempfile::tempdir().unwrap();
    write_png(&dup_dir.path().join("seq_1.png"), 8, 8, "#ff0000");
    write_png(&dup_dir.path().join("seq_01.png"), 8, 8, "#00ff00");
    let err = s.execute(NEW, json!({"path": dup_dir.path().join("seq_1.png")})).unwrap_err().to_string();
    assert!(err.contains("duplicate"), "{err}");
    assert!(err.starts_with(&format!("`{}`", dup_dir.path().join("seq_1.png").display())), "the footage alert needs the picked file first: {err}");
    assert_eq!((s.active().unwrap().doc.layers.len(), s.active().unwrap().history.past_len()), before);
    assert!(s.active().unwrap().doc.timeline.is_none());
}

#[test]
fn reload_frame_reloads_every_frame_of_a_numbered_series() {
    let dir = tempfile::tempdir().unwrap();
    let f1 = dir.path().join("seq_001.png");
    let f2 = dir.path().join("seq_002.png");
    let f3 = dir.path().join("seq_003.png");
    write_png(&f1, 16, 12, "#ff0000");
    write_png(&f2, 16, 12, "#00ff00");
    write_png(&f3, 16, 12, "#0000ff");

    let mut s = session(16, 12);
    // Pick the last file so source.path is not frame 0.
    let r = s.execute(NEW, json!({"path": &f3})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());

    // Overwrite all three files on disk with swapped colours.
    write_png(&f1, 16, 12, "#0000ff");
    write_png(&f2, 16, 12, "#ff0000");
    write_png(&f3, 16, 12, "#00ff00");

    let frame_channels = |s: &Session| {
        let v = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
        v.frames.iter().map(|f| dominant_channel(f.pixel(0, 0))).collect::<Vec<_>>()
    };

    // Reload frame 0 -> only frame 0 changes from red(0) to blue(2).
    s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    s.execute(RELOAD, json!({})).unwrap();
    assert_eq!(frame_channels(&s), [2, 1, 2]);

    // Reload frame 1 -> frame 1 changes from green(1) to red(0).
    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    s.execute(RELOAD, json!({})).unwrap();
    assert_eq!(frame_channels(&s), [2, 0, 2]);

    // Reload frame 2 -> frame 2 changes from blue(2) to green(1).
    s.execute("timeline.setFrame", json!({"frame": 2})).unwrap();
    s.execute(RELOAD, json!({})).unwrap();
    assert_eq!(frame_channels(&s), [2, 0, 1]);
}

#[test]
fn reload_frame_follows_frame_numbers_when_files_are_added_or_removed_before_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let f = |n: u32| dir.path().join(format!("seq_{n:03}.png"));
    write_png(&f(1), 8, 8, "#ff0000");
    write_png(&f(2), 8, 8, "#00ff00");
    write_png(&f(3), 8, 8, "#0000ff");

    let mut s = session(8, 8);
    let r = s.execute(NEW, json!({"path": f(3)})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    let frame_channels = |s: &Session| {
        let v = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
        v.frames.iter().map(|f| dominant_channel(f.pixel(0, 0))).collect::<Vec<_>>()
    };

    // A file added before the first does not shift the frames: frame 0 is still seq_001.
    write_png(&f(0), 8, 8, "#00ff00");
    write_png(&f(1), 8, 8, "#0000ff");
    s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    s.execute(RELOAD, json!({})).unwrap();
    assert_eq!(frame_channels(&s), [2, 1, 2]);
    std::fs::remove_file(f(0)).unwrap();

    // The first file is gone: the others still have no gap, but frame 0 has no file. Nothing changes.
    std::fs::remove_file(f(1)).unwrap();
    let steps = s.active().unwrap().history.past_len();
    for frame in [0, 1, 2] {
        s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
        let err = s.execute(RELOAD, json!({})).unwrap_err().to_string();
        assert!(err.contains("first frame"), "{err}");
        assert!(err.starts_with(&format!("`{}`", f(3).display())), "{err}");
    }
    assert_eq!(frame_channels(&s), [2, 1, 2]);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

#[test]
fn reload_frame_errors_without_changes_when_the_series_folder_cannot_be_listed() {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("frames");
    std::fs::create_dir(&dir).unwrap();
    let f = |n: u32| dir.join(format!("seq_{n:03}.png"));
    write_png(&f(1), 8, 8, "#ff0000");
    write_png(&f(2), 8, 8, "#00ff00");
    write_png(&f(3), 8, 8, "#0000ff");
    let mut s = session(8, 8);
    let r = s.execute(NEW, json!({"path": f(3)})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    let steps = s.active().unwrap().history.past_len();

    // The folder is moved away, so it can no longer be listed.
    std::fs::rename(&dir, parent.path().join("moved")).unwrap();
    s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    let err = s.execute(RELOAD, json!({})).unwrap_err().to_string();
    assert!(err.contains("could not list"), "{err}");
    let v = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(dominant_channel(v.frames[0].pixel(0, 0)), 0, "frame 0 is still seq_001, not the picked seq_003");
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

#[test]
fn folder_path_and_lone_numbered_still_keep_working() {
    let dir = tempfile::tempdir().unwrap();
    let solo = dir.path().join("only_001.png");
    write_png(&solo, 8, 8, "#ff0000");

    let mut s = session(8, 8);
    let r = s.execute(NEW, json!({"path": &solo})).unwrap();
    assert_eq!(r["frames"], 1);
    let id = LayerId(r["layer"].as_u64().unwrap());

    // Reloading the lone numbered still picks up edits on disk.
    write_png(&solo, 8, 8, "#00ff00");
    s.execute(RELOAD, json!({})).unwrap();
    assert_eq!(dominant_channel(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().frames[0].pixel(0, 0)), 1);

    // Passing a folder still loads every image inside it.
    let folder = tempfile::tempdir().unwrap();
    write_png(&folder.path().join("a.png"), 8, 8, "#ff0000");
    write_png(&folder.path().join("b.png"), 8, 8, "#0000ff");
    let r = s.execute(NEW, json!({"path": folder.path()})).unwrap();
    assert_eq!(r["frames"], 2);
}

#[test]
fn animated_gif_webp_and_multipage_tiff_with_numbered_names_do_not_scan_siblings() {
    let dir = tempfile::tempdir().unwrap();

    // Numbered animated GIFs: picking anim_001.gif loads only its own 2 frames, not anim_002.gif's.
    let gif1 = dir.path().join("anim_001.gif");
    let gif2 = dir.path().join("anim_002.gif");
    write_gif(&gif1, 8, 8, &[([255, 0, 0], 5), ([0, 255, 0], 5)]);
    write_gif(&gif2, 8, 8, &[([0, 0, 255], 5), ([255, 255, 0], 5)]);
    let mut s = session(8, 8);
    let r = s.execute(NEW, json!({"path": &gif1})).unwrap();
    assert_eq!(r["frames"], 2, "animated GIF keeps its own frames");
    let id = LayerId(r["layer"].as_u64().unwrap());
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().fps, 20.0);

    // Numbered animated WebPs: picking clip_001.webp loads only its own 2 frames.
    let webp1 = dir.path().join("clip_001.webp");
    let webp2 = dir.path().join("clip_002.webp");
    write_animated_webp(&webp1, 8, 8, &[("#ff0000", 50), ("#00ff00", 50)]);
    write_animated_webp(&webp2, 8, 8, &[("#0000ff", 50), ("#ffff00", 50)]);
    let mut s = session(8, 8);
    let r = s.execute(NEW, json!({"path": &webp1})).unwrap();
    assert_eq!(r["frames"], 2, "animated WebP keeps its own frames");
    let id = LayerId(r["layer"].as_u64().unwrap());
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().fps, 20.0);

    // Numbered multi-page TIFFs: picking pages_001.tif loads only its own 2 pages.
    let tif1 = dir.path().join("pages_001.tif");
    let tif2 = dir.path().join("pages_002.tif");
    write_multipage_tiff(&tif1, 8, 8, &[[255, 0, 0], [0, 255, 0]]);
    write_multipage_tiff(&tif2, 8, 8, &[[0, 0, 255], [255, 255, 0]]);
    let mut s = session(8, 8);
    let r = s.execute(NEW, json!({"path": &tif1})).unwrap();
    assert_eq!(r["frames"], 2, "multi-page TIFF keeps its own pages");
}

#[test]
fn replace_footage_and_video_frames_to_layers_keep_single_file_behavior() {
    let dir = tempfile::tempdir().unwrap();
    let f1 = dir.path().join("seq_001.png");
    let f2 = dir.path().join("seq_002.png");
    let f3 = dir.path().join("seq_003.png");
    write_png(&f1, 8, 8, "#ff0000");
    write_png(&f2, 8, 8, "#00ff00");
    write_png(&f3, 8, 8, "#0000ff");

    // Video Frames to Layers on a single numbered file still adds 1 layer.
    let mut s = session(8, 8);
    let r = s.execute(FRAMES_TO_LAYERS, json!({"path": &f1})).unwrap();
    assert_eq!(r["layers"], 1);

    // Replace Footage on a single numbered file still loads 1 frame, and Reload Frame reloads that file.
    let mut s = session(8, 8);
    let blank = s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    let id = LayerId(blank["layer"].as_u64().unwrap());
    let r = s.execute(REPLACE, json!({"path": &f3})).unwrap();
    assert_eq!(r["frames"], 1);
    assert_eq!(dominant_channel(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().frames[0].pixel(0, 0)), 2);

    write_png(&f3, 8, 8, "#00ff00");
    s.execute(RELOAD, json!({})).unwrap();
    assert_eq!(
        dominant_channel(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().frames[0].pixel(0, 0)),
        1,
        "reloading a 1-frame replaceFootage layer reloads seq_003.png, not seq_001.png"
    );
}

#[test]
fn series_past_the_frame_limit_returns_an_error_without_changing_the_document() {
    let dir = tempfile::tempdir().unwrap();
    for i in 1..=4 {
        write_png(&dir.path().join(format!("seq_{i:03}.png")), 8, 8, "#ff0000");
    }
    let _cap = limits::Scoped::max_footage_frames(3);
    let mut s = session(8, 8);
    let before = s.active().unwrap();
    let (layers, steps) = (before.doc.layers.len(), before.history.past_len());

    let err = s.execute(NEW, json!({"path": dir.path().join("seq_001.png")})).unwrap_err().to_string();
    assert!(err.contains("more than 3 frames"), "{err}");
    assert!(err.starts_with(&format!("`{}`", dir.path().join("seq_001.png").display())), "the footage alert needs the picked file first: {err}");

    let after = s.active().unwrap();
    assert_eq!(after.doc.layers.len(), layers);
    assert_eq!(after.history.past_len(), steps);
    assert!(after.doc.timeline.is_none());
}

#[test]
fn still_gif_series_past_the_frame_limit_is_refused_before_the_picked_gif_is_decoded() {
    let dir = tempfile::tempdir().unwrap();
    for i in 1..=4 {
        write_gif(&dir.path().join(format!("seq_{i:03}.gif")), 8, 8, &[([255, 0, 0], 10)]);
    }
    // Keep the picked GIF's block structure (one frame, then the trailer) but make its pixel data
    // undecodable: only a decode of it could fail with anything but the frame-limit refusal.
    let picked = dir.path().join("seq_001.gif");
    let mut bytes = std::fs::read(&picked).unwrap();
    let gce = bytes.windows(3).position(|w| w == [0x21, 0xF9, 0x04]).expect("the encoder writes a graphic control block");
    let descriptor = gce + 8;
    assert_eq!(bytes[descriptor], 0x2C);
    let packed = bytes[descriptor + 9];
    let local_table = if packed & 0x80 != 0 { 3usize << ((packed & 7) + 1) } else { 0 };
    bytes[descriptor + 10 + local_table] = 0xFF;
    std::fs::write(&picked, &bytes).unwrap();
    assert!(photocraft_io::import_gif_frames("seq_001.gif", &bytes, &mut |_, _| Ok(())).is_err(), "the picked GIF must not decode");

    let _cap = limits::Scoped::max_footage_frames(3);
    let mut s = session(8, 8);
    let err = s.execute(NEW, json!({"path": picked})).unwrap_err().to_string();
    assert!(err.contains("more than 3 frames"), "{err}");
    assert!(err.starts_with(&format!("`{}`", picked.display())), "the footage alert needs the picked file first: {err}");
}

#[test]
fn numbered_files_of_an_unrecognized_type_load_alone_and_give_their_own_error() {
    let dir = tempfile::tempdir().unwrap();
    // Two numbered non-images with a gap between them: no series is looked for.
    for name in ["GOPR0012.MP4", "GOPR0015.MP4"] {
        std::fs::write(dir.path().join(name), "ordinary text").unwrap();
    }
    let picked = dir.path().join("GOPR0012.MP4");
    let mut s = session(8, 8);
    let before = (s.active().unwrap().doc.layers.len(), s.active().unwrap().history.past_len());
    let err = s.execute(NEW, json!({"path": picked})).unwrap_err().to_string();
    assert_eq!(err, format!("{}: codec: unrecognized image format", picked.display()));
    assert_eq!((s.active().unwrap().doc.layers.len(), s.active().unwrap().history.past_len()), before);

    // Contiguous numbers: the sibling is not read either.
    std::fs::write(dir.path().join("GOPR0013.MP4"), "other text").unwrap();
    std::fs::write(dir.path().join("GOPR0014.MP4"), "other text").unwrap();
    let err = s.execute(NEW, json!({"path": picked})).unwrap_err().to_string();
    assert_eq!(err, format!("{}: codec: unrecognized image format", picked.display()));
}

#[test]
fn the_picker_check_finds_the_refusals_of_a_numbered_series_without_the_command() {
    let fmt = session(8, 8).active().unwrap().doc.pixel_format();
    let s = session(8, 8);
    let check = |path: &std::path::Path| super::check_picked_series(&s, &path.to_string_lossy(), fmt).map_err(|e| e.to_string());

    let dir = tempfile::tempdir().unwrap();
    write_png(&dir.path().join("seq_001.png"), 8, 8, "#ff0000");
    write_png(&dir.path().join("seq_003.png"), 8, 8, "#0000ff");
    let err = check(&dir.path().join("seq_001.png")).unwrap_err();
    assert!(err.contains("gap") && err.starts_with(&format!("`{}`", dir.path().join("seq_001.png").display())), "{err}");
    write_png(&dir.path().join("seq_002.png"), 8, 8, "#00ff00");
    assert_eq!(check(&dir.path().join("seq_003.png")), Ok(()));

    write_png(&dir.path().join("seq_01.png"), 8, 8, "#00ff00");
    let err = check(&dir.path().join("seq_001.png")).unwrap_err();
    assert!(err.contains("duplicate"), "{err}");

    let limited = tempfile::tempdir().unwrap();
    for i in 1..=4 {
        write_png(&limited.path().join(format!("a{i}.png")), 8, 8, "#ff0000");
    }
    let _cap = limits::Scoped::max_footage_frames(3);
    let err = check(&limited.path().join("a1.png")).unwrap_err();
    assert!(err.contains("more than 3 frames"), "{err}");

    // A still GIF is checked by its block structure, an animated one is left to the command, and a
    // numbered file of an unknown type has no series to refuse.
    let gifs = tempfile::tempdir().unwrap();
    for i in [1, 3] {
        write_gif(&gifs.path().join(format!("g{i}.gif")), 8, 8, &[([255, 0, 0], 10)]);
    }
    assert!(check(&gifs.path().join("g1.gif")).unwrap_err().contains("gap"));
    write_gif(&gifs.path().join("g1.gif"), 8, 8, &[([255, 0, 0], 10), ([0, 255, 0], 10)]);
    assert_eq!(check(&gifs.path().join("g1.gif")), Ok(()));
    let text = tempfile::tempdir().unwrap();
    for name in ["clip1.mp4", "clip3.mp4"] {
        std::fs::write(text.path().join(name), "ordinary text").unwrap();
    }
    assert_eq!(check(&text.path().join("clip1.mp4")), Ok(()));
}

#[test]
fn a_damaged_picked_file_of_a_series_names_the_picked_path_once() {
    let dir = tempfile::tempdir().unwrap();
    let picked = dir.path().join("seq_001.png");
    std::fs::write(&picked, b"not an image").unwrap();
    write_png(&dir.path().join("seq_002.png"), 8, 8, "#00ff00");
    let mut s = session(8, 8);
    let err = s.execute(NEW, json!({"path": picked})).unwrap_err().to_string();
    let shown = picked.display().to_string();
    assert_eq!(err.matches(&shown).count(), 1, "the picked path appears once: {err}");

    // A failure in another file of the series still names the picked file first.
    write_png(&picked, 8, 8, "#ff0000");
    std::fs::write(dir.path().join("seq_002.png"), b"not an image").unwrap();
    let err = s.execute(NEW, json!({"path": picked})).unwrap_err().to_string();
    assert!(err.starts_with(&format!("`{shown}`: ")), "{err}");
    assert!(err.contains("seq_002.png"), "{err}");
}

/// A listing entry whose file-type check can be made to fail.
struct FakeEntry {
    path: std::path::PathBuf,
    stat_fails: bool,
}

impl super::SeriesEntry for FakeEntry {
    fn path(&self) -> std::path::PathBuf {
        self.path.clone()
    }

    fn is_regular_file(&self) -> std::io::Result<bool> {
        if self.stat_fails { Err(std::io::Error::other("stat failed")) } else { Ok(true) }
    }
}

#[test]
fn series_discovery_warns_on_unreadable_dir_and_errors_on_entry_or_file_type_failures() {
    let dir = std::path::Path::new("unreadable_dir");
    let picked = dir.join("seq_001.png");
    let query = super::SeriesQuery { picked: &picked, dir, prefix: b"seq_", ext: Some(std::ffi::OsStr::new("png")), max_frames: 100 };

    // read_dir failure keeps the picked file and reports a discovery warning.
    let (files, warning) =
        super::collect_series(&query, Err::<Vec<std::io::Result<FakeEntry>>, _>(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"))).unwrap();
    assert_eq!(files, vec![picked.clone()]);
    let warning = warning.expect("read_dir failure must produce a discovery warning");
    assert!(warning.contains("unreadable_dir"), "{warning}");

    // Per-entry listing error propagates instead of silently skipping entries.
    let entries: Vec<std::io::Result<FakeEntry>> =
        vec![Ok(FakeEntry { path: picked.clone(), stat_fails: false }), Err(std::io::Error::other("entry io error"))];
    let err = super::collect_series(&query, Ok(entries)).unwrap_err().to_string();
    assert!(err.contains("entry io error"), "{err}");
    assert!(err.starts_with(&format!("`{}`", picked.display())), "{err}");

    // file_type() failure on a matching sibling propagates instead of silently skipping it.
    let entries: Vec<std::io::Result<FakeEntry>> =
        vec![Ok(FakeEntry { path: picked.clone(), stat_fails: false }), Ok(FakeEntry { path: dir.join("seq_002.png"), stat_fails: true })];
    let err = super::collect_series(&query, Ok(entries)).unwrap_err().to_string();
    assert!(err.contains("stat failed"), "{err}");
    assert!(err.starts_with(&format!("`{}`", picked.display())), "{err}");
}

#[cfg(unix)]
#[test]
fn unlistable_folder_imports_picked_still_and_gif_with_discovery_warning() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("seq_001.png");
    let gif = dir.path().join("clip_001.gif");
    write_png(&png, 8, 8, "#ff0000");
    write_gif(&gif, 8, 8, &[([0, 255, 0], 5)]);

    // Execute-only (0o111): files can be opened by exact path, but read_dir fails with EACCES.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o111)).unwrap();
    let unlistable = std::fs::read_dir(dir.path()).is_err();

    let check = |path: &std::path::Path| {
        let mut s = session(8, 8);
        let r = s.execute(NEW, json!({"path": path})).unwrap();
        assert_eq!(r["frames"], 1);
        let warnings = r["warnings"].as_array().unwrap();
        assert!(!warnings.is_empty(), "expected discovery warning for {}", path.display());
    };
    if unlistable {
        check(&png);
        check(&gif);
    }

    // Restore permissions so TempDir cleanup succeeds.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn reload_frame_does_not_expand_siblings_for_single_file_or_replaced_multipage_source() {
    let dir = tempfile::tempdir().unwrap();
    let p1 = dir.path().join("pages_001.tif");
    let p2 = dir.path().join("pages_002.tif");

    // Case 1: Replace Footage with a 2-page numbered TIFF beside pages_001.tif, then rewrite
    // pages_002.tif to 1 page. Reload must stay on pages_002.tif (never pull pages_001.tif).
    write_multipage_tiff(&p1, 8, 8, &[[255, 0, 0]]);
    write_multipage_tiff(&p2, 8, 8, &[[0, 255, 0], [0, 0, 255]]);

    let mut s = session(8, 8);
    let blank = s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    let id = LayerId(blank["layer"].as_u64().unwrap());
    let r = s.execute(REPLACE, json!({"path": &p2})).unwrap();
    assert_eq!(r["frames"], 2);
    assert!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().source_series.is_none());

    // Rewrite pages_002.tif with a single blue page.
    write_multipage_tiff(&p2, 8, 8, &[[0, 0, 255]]);

    // Frame 0 reloads the replacement page from pages_002.tif (blue), not pages_001.tif (red).
    s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    s.execute(RELOAD, json!({})).unwrap();
    let v = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(dominant_channel(v.frames[0].pixel(0, 0)), 2, "frame 0 came from pages_002.tif, not pages_001.tif");

    // Frame 1 fails because pages_002.tif no longer has a 2nd page, leaving the layer unchanged.
    s.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    let before_steps = s.active().unwrap().history.past_len();
    let err = s.execute(RELOAD, json!({})).unwrap_err().to_string();
    assert!(err.contains("has 1 frames"), "{err}");
    assert_eq!(s.active().unwrap().history.past_len(), before_steps);

    // Case 2: New Video Layer from File on a 2-page numbered TIFF beside pages_001.tif also
    // has no series first number and keeps single-file reload behavior.
    write_multipage_tiff(&p2, 8, 8, &[[0, 255, 0], [0, 0, 255]]);
    let mut s2 = session(8, 8);
    let r2 = s2.execute(NEW, json!({"path": &p2})).unwrap();
    assert_eq!(r2["frames"], 2);
    let id2 = LayerId(r2["layer"].as_u64().unwrap());
    assert!(s2.active().unwrap().doc.layer(id2).unwrap().video.as_ref().unwrap().source_series.is_none());

    write_multipage_tiff(&p2, 8, 8, &[[0, 0, 255]]);
    s2.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    s2.execute(RELOAD, json!({})).unwrap();
    assert_eq!(dominant_channel(s2.active().unwrap().doc.layer(id2).unwrap().video.as_ref().unwrap().frames[0].pixel(0, 0)), 2);
    s2.execute("timeline.setFrame", json!({"frame": 1})).unwrap();
    assert!(s2.execute(RELOAD, json!({})).is_err());

    // Case 3: Replacing footage on a layer originally created from an image sequence clears its series first number.
    let seq_dir = tempfile::tempdir().unwrap();
    let f1 = seq_dir.path().join("seq_001.png");
    let f2 = seq_dir.path().join("seq_002.png");
    write_png(&f1, 8, 8, "#ff0000");
    write_png(&f2, 8, 8, "#00ff00");
    let mut s3 = session(8, 8);
    let r3 = s3.execute(NEW, json!({"path": &f1})).unwrap();
    let id3 = LayerId(r3["layer"].as_u64().unwrap());
    assert_eq!(s3.active().unwrap().doc.layer(id3).unwrap().video.as_ref().unwrap().source_series.as_deref(), Some("001"));
    s3.execute(REPLACE, json!({"path": &f2})).unwrap();
    assert!(s3.active().unwrap().doc.layer(id3).unwrap().video.as_ref().unwrap().source_series.is_none());

    // Case 4: Reloading a layer that has a series first number keeps series mode even if the
    // picked file later gains extra pages (frame 0 still reloads from seq_001.tif).
    let tif_dir = tempfile::tempdir().unwrap();
    let t1 = tif_dir.path().join("seq_001.tif");
    let t2 = tif_dir.path().join("seq_002.tif");
    write_multipage_tiff(&t1, 8, 8, &[[255, 0, 0]]);
    write_multipage_tiff(&t2, 8, 8, &[[0, 255, 0]]);
    let mut s4 = session(8, 8);
    let r4 = s4.execute(NEW, json!({"path": &t2})).unwrap();
    let id4 = LayerId(r4["layer"].as_u64().unwrap());
    assert_eq!(s4.active().unwrap().doc.layer(id4).unwrap().video.as_ref().unwrap().source_series.as_deref(), Some("001"));

    // Rewrite seq_001.tif to blue and seq_002.tif to a 2-page TIFF (green, red).
    write_multipage_tiff(&t1, 8, 8, &[[0, 0, 255]]);
    write_multipage_tiff(&t2, 8, 8, &[[0, 255, 0], [255, 0, 0]]);
    s4.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    s4.execute(RELOAD, json!({})).unwrap();
    assert_eq!(
        dominant_channel(s4.active().unwrap().doc.layer(id4).unwrap().video.as_ref().unwrap().frames[0].pixel(0, 0)),
        2,
        "frame 0 reloaded from seq_001.tif, not page 0 of seq_002.tif"
    );
}
