//! Tests that run vector commands, moved from the engine-core `file_cmds` tests: 3 test(s).

use photocraft_engine::Session;

use photocraft_engine::EngineError;

use photocraft_doc::{Layer, LayerContent};
use photocraft_geom::Rect;

use serde_json::json;

/// Two textured PNGs named a_base.png and b_shift.png (texture, so Auto-Align finds features).
fn two_files(dir: &std::path::Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 96, "height": 72, "background": "#606060"}))?;
    s.edit("texture", |doc, active| {
        let surf = doc.layer_mut(active.ok_or(EngineError::NoDocument)?).and_then(Layer::surface_mut).ok_or(EngineError::NoDocument)?;
        for k in 0..40 {
            let (x, y, v) = ((k * 37) % 88, (k * 23) % 66, (k % 7) as f32 / 6.0);
            surf.fill_rect(photocraft_geom::Rect::new(x, y, x + 3 + k % 5, y + 2 + k % 4), &[v, 1.0 - v, 0.5, 1.0]);
        }
        Ok(())
    })?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let mut paths = Vec::new();
    for name in ["a_base.png", "b_shift.png"] {
        let path = dir.join(name).to_string_lossy().into_owned();
        photocraft_engine::file_cmds::save_doc(doc, &path, None)?;
        paths.push(path);
    }
    Ok(paths)
}

/// The smart object keeps the first file's name with and without aligning; only the document's
/// name changes.
#[test]
fn the_smart_object_keeps_the_first_files_name() {
    let dir = tempfile::tempdir().unwrap();
    let files = two_files(dir.path()).unwrap();
    for align in [false, true] {
        let mut s = Session::new();
        s.execute("file.scripts.loadFilesIntoStack", json!({"paths": files, "align": align, "createSmartObject": true})).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.doc.name, "Untitled-1", "align {align}");
        assert_eq!(st.path, None, "align {align}");
        assert_eq!(st.doc.layers.len(), 1, "align {align}");
        assert!(matches!(st.doc.layers[0].content, LayerContent::Smart(_)), "align {align}");
        // Named exactly like its top layer, extension included (#13998).
        assert_eq!(st.doc.layers[0].name, "a_base.png", "align {align}");
    }
}

/// A 96 x 72 textured RGB document at `depth` (texture, so Auto-Align finds features), saved as `<dir>/<name>`.
fn textured(dir: &std::path::Path, name: &str, depth: u32) -> Result<String, Box<dyn std::error::Error>> {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 96, "height": 72, "depth": depth, "background": "#606060"}))?;
    s.edit("texture", |doc, active| {
        let surf = doc.layer_mut(active.ok_or(EngineError::NoDocument)?).and_then(Layer::surface_mut).ok_or(EngineError::NoDocument)?;
        for k in 0..40 {
            let (x, y, v) = ((k * 37) % 88, (k * 23) % 66, (k % 7) as f32 / 6.0);
            surf.fill_rect(photocraft_geom::Rect::new(x, y, x + 3 + k % 5, y + 2 + k % 4), &[v, 1.0 - v, 0.5, 1.0]);
        }
        Ok(())
    })?;
    let path = dir.join(name).to_string_lossy().into_owned();
    photocraft_engine::file_cmds::save_doc(&s.active().ok_or(EngineError::NoDocument)?.doc, &path, None)?;
    Ok(path)
}

/// #13995: with Auto-Align the first file of the list stays the top layer.
#[test]
fn auto_align_keeps_the_first_file_on_top() {
    let dir = tempfile::tempdir().unwrap();
    let files = two_files(dir.path()).unwrap();
    let mut s = Session::new();
    s.execute("file.scripts.loadFilesIntoStack", json!({"paths": files, "align": true})).unwrap();
    let top_down: Vec<&str> = s.active().unwrap().doc.layers.iter().rev().map(|l| l.name.as_str()).collect();
    assert_eq!(top_down, ["a_base.png", "b_shift.png"]);
}

/// #13997: a 16-bit file raises an 8-bit stack to 16 bits also when the stack is aligned.
#[test]
fn an_aligned_stack_with_a_16_bit_file_is_16_bit() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![textured(dir.path(), "t_16.tif", 16).unwrap(), textured(dir.path(), "t_8.tif", 8).unwrap()];
    let mut s = Session::new();
    s.execute("file.scripts.loadFilesIntoStack", json!({"paths": files, "align": true})).unwrap();
    assert_eq!(s.active().unwrap().doc.depth, photocraft_color::SampleType::U16);
}

/// #26330: stack two photos with complementary focused areas, then save the blended result.
/// The bottom file supplies the stack's photo metadata as it supplies its resolution and profile.
#[test]
fn a_focus_stack_saves_the_bottom_photos_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let photo = |name: &str, title: &str, sharp_left: bool| {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 48, "height": 32, "background": "#808080"})).unwrap();
        s.edit("focused half", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..32 {
                for x in 0..48 {
                    if (x < 24) == sharp_left {
                        let v = if (x / 3 + y / 3) % 2 == 0 { 0.2 } else { 0.8 };
                        surf.fill_rect(Rect::new(x, y, x + 1, y + 1), &[v, v, v, 1.0]);
                    }
                }
            }
            let camera = photocraft_algo::exif::CameraInfo { model: Some(title.into()), ..Default::default() };
            doc.metadata.exif = Some(photocraft_algo::exif::try_build(&camera).unwrap().into());
            if name.ends_with(".png") {
                doc.metadata.text.push(("Comment".into(), title.into()));
            }
            Ok(())
        })
        .unwrap();
        s.execute("file.fileInfo", json!({"title": title})).unwrap();
        let path = dir.path().join(name);
        s.execute("file.saveACopy", json!({"path": path})).unwrap();
        path
    };
    let left = photo("left.png", "Left frame", true);
    let right = photo("right.jpg", "Right frame", false);

    for (top, bottom, title, output) in [(&left, &right, "Right frame", "right-base.jpg"), (&right, &left, "Left frame", "left-base.jpg")] {
        let mut s = Session::new();
        s.execute("file.openAs", json!({"path": bottom})).unwrap();
        let info = s.execute("file.fileInfo", json!({})).unwrap();
        assert_eq!(info["camera"]["model"], title, "the source has EXIF");
        assert_eq!(info["title"], title, "the source has XMP");
        let source_text = s.active().unwrap().doc.metadata.text.clone();
        if bottom == &left {
            assert!(source_text.iter().any(|(key, value)| key == "Comment" && value == title), "the source has image text");
        }

        s.execute("file.scripts.loadFilesIntoStack", json!({"paths": [top, bottom]})).unwrap();
        s.execute("select.allLayers", json!({})).unwrap();
        s.execute("edit.autoBlendLayers", json!({"method": "stack"})).unwrap();
        assert_eq!(s.active().unwrap().doc.metadata.text, source_text, "the stack retains the bottom source's image text");
        let path = dir.path().join(output);
        s.execute("file.saveACopy", json!({"path": path})).unwrap();
        s.execute("file.openAs", json!({"path": path})).unwrap();
        let saved = s.execute("file.fileInfo", json!({})).unwrap();
        assert_eq!(saved["camera"]["model"], title, "the blended JPEG retains the bottom source's EXIF");
        assert_eq!(saved["title"], title, "the blended JPEG retains the bottom source's XMP");
    }
}
