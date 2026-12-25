//! A Displace map read from a file has to be 8 bits per channel (#29512).
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::Document;
use photocraft_geom::{Rect, Size};
use serde_json::json;

use crate::Session;

fn pixels(s: &Session) -> Vec<f32> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 32, 32))
}

#[test]
fn displace_refuses_a_map_file_that_is_not_8_bit() {
    let dir = std::env::temp_dir().join(format!("pcraft-displace-depth-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let map_file = |depth: SampleType, name: &str| {
        let white = Document::with_background("map", Size::new(32, 32), ColorMode::Rgb, depth, Color::rgba(1.0, 1.0, 1.0, 1.0));
        let path = dir.join(name);
        std::fs::write(&path, photocraft_io::export(&white, name, &Default::default()).unwrap().bytes).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let eight = map_file(SampleType::U8, "eight.psd");
    let deep = [map_file(SampleType::U16, "sixteen.psd"), map_file(SampleType::U16, "sixteen.png"), map_file(SampleType::F32, "float.psd")];
    for image_depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 32, "depth": image_depth})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("pattern", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for x in 0..32 {
                surface.fill_rect(Rect::new(x, 0, x + 1, 32), &[x as f32 / 31.0, 0.0, 0.0, 1.0]);
            }
            Ok(())
        })
        .unwrap();
        s.execute("filter.other.offset", json!({"horizontal": 3})).unwrap();
        let before = pixels(&s);
        let steps = s.active().unwrap().history.entries().len();
        for map in &deep {
            let error = s.execute("filter.distort.displace", json!({"horizontal": 10, "vertical": 10, "mapPath": map})).unwrap_err().to_string();
            assert!(error.contains("8 bits per channel"), "{map}: {error}");
            assert_eq!(pixels(&s), before, "{map}");
            assert_eq!(s.active().unwrap().history.entries().len(), steps, "{map}");
        }
        assert_eq!(crate::filters::last_filter(&s).unwrap().0, "filter.other.offset", "Last Filter repeats the filter that ran");
        s.execute("filter.distort.displace", json!({"horizontal": 10, "vertical": 10, "mapPath": eight})).unwrap();
        assert_ne!(pixels(&s), before, "an 8-bit map on a {image_depth}-bit image");

        // A refused map adds no smart filter either.
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let steps = s.active().unwrap().history.entries().len();
        assert!(s.execute("filter.distort.displace", json!({"horizontal": 10, "vertical": 10, "mapPath": deep[0]})).is_err());
        assert_eq!(s.active().unwrap().history.entries().len(), steps);

        // A smart filter that names such a file still renders it.
        let unfiltered = pixels(&s);
        s.execute("filter.distort.displace", json!({"horizontal": 10, "vertical": 10, "mapPath": eight})).unwrap();
        s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"mapPath": deep[0]}})).unwrap();
        assert_ne!(pixels(&s), unfiltered, "a smart filter's 16-bit map on a {image_depth}-bit image");

        // So does an edit that names an open document beside the file, as the dialog sends it when a
        // document is picked for a filter that already has a map file.
        s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"horizontal": 5, "mapPath": deep[0], "mapDocument": 0}})).unwrap();
        assert_ne!(pixels(&s), unfiltered, "a 16-bit map file beside a document on a {image_depth}-bit image");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// The refusal comes after dispatch would drop a floating piece: the piece has to float again, with no history step.
#[test]
fn a_refused_map_leaves_a_floating_selection_floating() {
    let dir = std::env::temp_dir().join(format!("pcraft-displace-depth-float-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let white = Document::with_background("map", Size::new(32, 32), ColorMode::Rgb, SampleType::U16, Color::rgba(1.0, 1.0, 1.0, 1.0));
    let path = dir.join("sixteen.psd");
    std::fs::write(&path, photocraft_io::export(&white, "sixteen.psd", &Default::default()).unwrap().bytes).unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 12, 12), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let before = pixels(&s);
    let steps = s.active().unwrap().history.past_len();
    let error = s.execute("filter.distort.displace", json!({"horizontal": 10, "vertical": 10, "mapPath": path.to_str().unwrap()})).unwrap_err().to_string();
    assert!(error.contains("8 bits per channel"), "{error}");
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert_eq!(st.history.past_len(), steps, "no history step");
    assert_eq!(pixels(&s), before);
    std::fs::remove_dir_all(&dir).ok();
}

/// Last Filter repeats Displace with the map file it last ran with: if that file is 16-bit by now, the repeat is
/// refused like Displace itself, and a floating piece still floats.
#[test]
fn last_filter_refused_for_a_replaced_map_leaves_a_floating_selection_floating() {
    let dir = std::env::temp_dir().join(format!("pcraft-displace-depth-last-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let map = |depth: SampleType| {
        let white = Document::with_background("map", Size::new(32, 32), ColorMode::Rgb, depth, Color::rgba(1.0, 1.0, 1.0, 1.0));
        photocraft_io::export(&white, "map.psd", &Default::default()).unwrap().bytes
    };
    let path = dir.join("map.psd");
    std::fs::write(&path, map(SampleType::U8)).unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 12, 12), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("filter.distort.displace", json!({"horizontal": 10, "vertical": 10, "mapPath": path.to_str().unwrap()})).unwrap();
    std::fs::write(&path, map(SampleType::U16)).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let before = pixels(&s);
    let steps = s.active().unwrap().history.past_len();
    let error = s.execute("filter.lastFilter", json!({})).unwrap_err().to_string();
    assert!(error.contains("8 bits per channel"), "{error}");
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert_eq!(st.history.past_len(), steps, "no history step");
    assert_eq!(pixels(&s), before);
    std::fs::remove_dir_all(&dir).ok();
}
