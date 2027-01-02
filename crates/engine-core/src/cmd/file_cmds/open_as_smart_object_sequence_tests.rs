//! File › Open as Smart Object with Image Sequence (#28421): the numbered run a file belongs to opens as one
//! untitled document holding a smart object whose contents are a video layer of every frame.

use super::*;
use photocraft_doc::SmartSource;

fn tmp(name: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("photocraft-open-as-so-seq-{}-{name}-{id}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A white `w` x `h` PNG with a red bar `bar` pixels wide down its left edge.
fn write_frame(dir: &std::path::Path, name: &str, w: u32, h: u32, bar: u32) -> String {
    let px: Vec<u8> = (0..h).flat_map(|_| (0..w).flat_map(move |x| if x < bar { [255, 0, 0] } else { [255, 255, 255] })).collect();
    let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgb, px).unwrap();
    let bytes = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

/// The issue's test folder: `frame001.png` to `frame003.png`, 40 x 30, with a red bar 10, 20 and 30 px wide.
fn three_frames(name: &str) -> (std::path::PathBuf, String) {
    let dir = tmp(name);
    let first = write_frame(&dir, "frame001.png", 40, 30, 10);
    write_frame(&dir, "frame002.png", 40, 30, 20);
    write_frame(&dir, "frame003.png", 40, 30, 30);
    (dir, first)
}

/// Whether the pixel at `x, y` is red rather than white.
fn red(surface: &photocraft_raster::Surface, x: i32, y: i32) -> bool {
    let px = surface.pixel(x, y);
    px[0] > 0.0 && px[1] == 0.0 && px[2] == 0.0
}

fn smart(doc: &Document) -> &SmartObject {
    let layer = doc.layers.first().expect("one layer");
    let LayerContent::Smart(so) = &layer.content else { panic!("{} is not a smart object", layer.name) };
    so
}

#[test]
fn a_numbered_run_opens_as_one_untitled_document_with_one_smart_object() {
    let (_dir, first) = three_frames("open");
    let mut s = crate::session();
    let r = s.execute("file.openAsSmartObject", json!({"path": first, "imageSequence": true})).unwrap();
    assert_eq!(r["name"], "Untitled-1", "{r}");
    assert_eq!(r["frames"], 3, "{r}");
    assert_eq!(s.documents().len(), 1);
    let st = s.active().unwrap();
    let doc = &st.doc;
    assert_eq!(doc.name, "Untitled-1");
    assert_eq!((doc.size.width, doc.size.height), (40, 30));
    assert!(st.path.is_none(), "no file holds the document");
    assert!(st.is_dirty(), "unsaved");
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].name, "frame001");
    let so = smart(doc);
    let SmartSource::Embedded { file_name, .. } = &so.source else { panic!("embedded") };
    assert_eq!(file_name, "frame001.pcraft");
    assert_eq!(so.transform.m, Affine::IDENTITY.m, "at 0,0 at its own size");
    // The first frame shows: a red bar 10 px wide.
    let shown = flattened_checked(doc, doc.pixel_format(), CMD).unwrap();
    assert!(red(&shown, 5, 5) && !red(&shown, 15, 5), "the first frame shows");
    assert_eq!(st.history.entries(), ["Open As Smart Object"]);
    assert!(!st.history.can_undo());
}

#[test]
fn edit_contents_opens_a_video_layer_of_every_frame_in_number_order_at_the_chosen_rate() {
    let (_dir, first) = three_frames("contents");
    let mut s = crate::session();
    let r = s.execute("file.openAsSmartObject", json!({"path": first, "imageSequence": true, "fps": 24})).unwrap();
    assert_eq!(r["fps"], 24.0, "{r}");
    let child = s.execute("layer.smartObjects.editContents", json!({})).unwrap()["document"].as_u64().unwrap() as usize;
    let doc = &s.documents()[child].doc;
    assert_eq!((doc.size.width, doc.size.height), (40, 30));
    let walked = doc.walk();
    let videos: Vec<_> = walked.iter().filter_map(|(_, _, l)| l.video.as_ref()).collect();
    assert_eq!(videos.len(), 1, "one video layer");
    let v = videos[0];
    assert_eq!(v.frames.len(), 3);
    assert_eq!(v.fps, 24.0);
    assert_eq!(doc.timeline.as_ref().map(|t| t.fps), Some(24.0));
    // Bars 10, 20 and 30 px wide, in that order.
    assert!(red(&v.frames[0], 5, 5) && !red(&v.frames[0], 15, 5));
    assert!(red(&v.frames[1], 15, 5) && !red(&v.frames[1], 25, 5));
    assert!(red(&v.frames[2], 25, 5) && !red(&v.frames[2], 35, 5));
}

#[test]
fn the_frame_rate_is_30_unless_given() {
    let (_dir, first) = three_frames("rate");
    let mut s = crate::session();
    let r = s.execute("file.openAsSmartObject", json!({"path": first, "imageSequence": true})).unwrap();
    assert_eq!(r["fps"], 30.0, "{r}");
    let child = s.execute("layer.smartObjects.editContents", json!({})).unwrap()["document"].as_u64().unwrap() as usize;
    assert_eq!(s.documents()[child].doc.timeline.as_ref().map(|t| t.fps), Some(30.0));
}

#[test]
fn any_frame_of_the_run_opens_the_whole_run_named_after_that_frame() {
    let (dir, _) = three_frames("middle");
    let mut s = crate::session();
    let middle = dir.join("frame002.png").to_string_lossy().into_owned();
    let r = s.execute("file.openAsSmartObject", json!({"path": middle, "imageSequence": true})).unwrap();
    assert_eq!(r["frames"], 3, "{r}");
    assert_eq!(s.active().unwrap().doc.layers[0].name, "frame002");
    // The first frame of the run shows, whichever was picked.
    let doc = &s.active().unwrap().doc;
    let shown = flattened_checked(doc, doc.pixel_format(), CMD).unwrap();
    assert!(red(&shown, 5, 5) && !red(&shown, 15, 5));
}

#[test]
fn each_sequence_takes_the_next_untitled_number() {
    let (_dir, first) = three_frames("numbers");
    let mut s = crate::session();
    s.execute("file.openAsSmartObject", json!({"path": first, "imageSequence": true})).unwrap();
    let r = s.execute("file.openAsSmartObject", json!({"path": first, "imageSequence": true})).unwrap();
    assert_eq!(r["name"], "Untitled-2", "{r}");
}

#[test]
fn frames_are_in_number_order_not_name_order() {
    let dir = tmp("order");
    write_frame(&dir, "f9.png", 40, 30, 10);
    write_frame(&dir, "f10.png", 40, 30, 20);
    let files = crate::video_cmds::sequence_files(&dir.join("f10.png").to_string_lossy()).unwrap();
    let names: Vec<_> = files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["f9.png", "f10.png"]);
}

/// With the option off the command opens one still image, named after the file, as before.
#[test]
fn with_the_option_off_one_still_image_opens_named_after_the_file() {
    let (_dir, first) = three_frames("off");
    let mut s = crate::session();
    for params in [json!({"path": first}), json!({"path": first, "imageSequence": false})] {
        s.execute("file.openAsSmartObject", params).unwrap();
    }
    let names: Vec<_> = s.documents().iter().map(|d| d.doc.name.clone()).collect();
    assert_eq!(names, ["frame001-1", "frame001-2"]);
    let SmartSource::Embedded { file_name, .. } = &smart(&s.active().unwrap().doc).source else { panic!("embedded") };
    assert_eq!(file_name, "frame001.png");
}

fn refused(s: &mut Session, params: Value) -> String {
    let e = s.execute("file.openAsSmartObject", params).unwrap_err().to_string();
    assert!(s.documents().is_empty(), "nothing opens: {e}");
    e
}

#[test]
fn a_file_that_is_not_part_of_a_numbered_series_opens_nothing() {
    let dir = tmp("still");
    let still = write_frame(&dir, "still.png", 40, 30, 10);
    let mut s = crate::session();
    let e = refused(&mut s, json!({"path": still, "imageSequence": true}));
    assert!(e.contains("not part of a numeric sequence"), "{e}");
}

#[test]
fn a_missing_frame_opens_nothing() {
    let dir = tmp("gap");
    let first = write_frame(&dir, "frame001.png", 40, 30, 10);
    write_frame(&dir, "frame003.png", 40, 30, 30);
    let mut s = crate::session();
    let e = refused(&mut s, json!({"path": first, "imageSequence": true}));
    assert!(e.contains("missing frame `frame002.png`"), "{e}");
}

#[test]
fn frames_of_different_sizes_open_nothing() {
    let dir = tmp("sizes");
    let first = write_frame(&dir, "frame001.png", 40, 30, 10);
    write_frame(&dir, "frame002.png", 41, 30, 20);
    let mut s = crate::session();
    let e = refused(&mut s, json!({"path": first, "imageSequence": true}));
    assert!(e.contains("41 x 30") && e.contains("40 x 30"), "{e}");
}

#[test]
fn a_frame_that_cannot_be_read_opens_nothing() {
    let (dir, first) = three_frames("broken");
    std::fs::write(dir.join("frame002.png"), b"not a png").unwrap();
    let mut s = crate::session();
    refused(&mut s, json!({"path": first, "imageSequence": true}));
}

#[test]
fn a_missing_file_opens_nothing() {
    let dir = tmp("missing");
    let mut s = crate::session();
    let e = refused(&mut s, json!({"path": dir.join("frame001.png").to_string_lossy(), "imageSequence": true}));
    assert!(e.contains("is not a file"), "{e}");
}

#[test]
fn a_bad_frame_rate_or_option_opens_nothing() {
    let (_dir, first) = three_frames("bad");
    let mut s = crate::session();
    for fps in [json!(0), json!(-1), json!(1001), json!("fast"), json!(f64::MAX)] {
        let e = refused(&mut s, json!({"path": first, "imageSequence": true, "fps": fps}));
        assert!(e.contains("`fps`"), "{fps}: {e}");
    }
    let e = refused(&mut s, json!({"path": first, "fps": 24}));
    assert!(e.contains("imageSequence"), "{e}");
    let e = refused(&mut s, json!({"path": first, "imageSequence": "yes"}));
    assert!(e.contains("`imageSequence` must be true or false"), "{e}");
}
