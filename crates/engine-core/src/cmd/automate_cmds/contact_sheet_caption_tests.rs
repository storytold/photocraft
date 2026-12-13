//! #13700: full filenames and measured 12 pt paragraph captions, without changing image names.
//! Synthetic file/shape cases adapted from rmsff's released #13926; current-main geometry only.

use super::tests::{images, tmp};
use super::*;
use photocraft_color::Color;
use photocraft_doc::text::{TextAlign, TextShape};
use photocraft_doc::{Document, TextLayer};

fn folder(tag: &str, names: &[&str]) -> String {
    let dir = tmp(tag);
    for name in names {
        let png = images(&dir, 1, 20, 10).remove(0);
        let doc = import(&file_name(&png), &std::fs::read(&png).unwrap()).unwrap();
        std::fs::remove_file(png).unwrap();
        crate::file_cmds::save_doc(&doc, &format!("{dir}/{name}"), None).unwrap();
    }
    dir
}

fn sheet(dir: &str, extra: Value) -> Document {
    let mut p = json!({"input":dir,"units":"pixels","width":400,"height":400,"resolution":72,"columns":2,"rows":2,
        "autoSpacing":false,"horizontal":10,"vertical":10,"flatten":false});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let mut s = crate::session();
    s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    let r = s.execute("file.automate.contactSheetII", p).unwrap();
    assert_eq!(r["errors"], json!([]));
    s.documents()[r["documents"][0].as_u64().unwrap() as usize].doc.as_ref().clone()
}

fn captions(d: &Document) -> Vec<(&str, &TextLayer)> {
    d.layers
        .iter()
        .filter_map(|l| match &l.content {
            LayerContent::Text(t) => Some((l.name.as_str(), t)),
            _ => None,
        })
        .collect()
}

fn image_names(d: &Document) -> Vec<&str> {
    d.layers.iter().filter(|l| l.name != "Background" && matches!(l.content, LayerContent::Raster(_))).map(|l| l.name.as_str()).collect()
}

#[test]
fn full_filenames_caption_each_source_format_but_pixel_layers_keep_the_stems() {
    let dir = folder("caption-filenames", &["a.png", "b.jpg", "c.psd", "d gray.tif"]);
    let d = sheet(&dir, json!({}));
    assert_eq!(image_names(&d), ["a", "b", "c", "d gray"]);
    let found = captions(&d);
    assert_eq!(
        found.iter().map(|(name, t)| (*name, t.text.as_str())).collect::<Vec<_>>(),
        [("a.png", "a.png"), ("b.jpg", "b.jpg"), ("c.psd", "c.psd"), ("d gray.tif", "d gray.tif")]
    );
}

#[test]
fn paragraph_boxes_use_current_cell_left_width_and_sixteen_point_height_at_each_resolution() {
    let dir = folder("caption-boxes", &["a.png", "b.png", "c.png"]);
    for (dpi, size, width, top) in [(72.0, 400, 185.0, 177.0), (300.0, 800, 385.0, 320.0)] {
        let d = sheet(&dir, json!({"resolution":dpi,"width":size,"height":size,"placeAcrossFirst":false}));
        assert_eq!(d.resolution_dpi, dpi as f32);
        for ((name, t), (x, y)) in captions(&d).into_iter().zip([(10.0, top), (10.0, top + width + 10.0), (width + 20.0, top)]) {
            let TextShape::Box { x: bx, y: by, width: w, height: h } = t.shape else { panic!("{name} must be paragraph type") };
            assert_eq!((bx, by, w), (0.0, 0.0, width as f32));
            assert!((f64::from(h) - 16.0 * dpi / 72.0).abs() < 0.001);
            assert!((t.transform.m[4] - x).abs() < 0.001 && (t.transform.m[5] - y).abs() < 0.001, "{name}: {:?}", t.transform);
            assert_eq!(t.paragraph_runs()[0].style.align, TextAlign::Center);
            assert!(t.char_runs().iter().all(|r| r.style.color == Color::BLACK));
            assert_eq!(t.size_pt, 12.0);
        }
    }
}

#[test]
fn long_names_keep_point_layout_based_on_the_requested_faces_actual_layout() {
    let long = "a long filename whose original one line is wider than this narrow cell.png";
    let dir = folder("caption-long", &[long, "b.png"]);
    let d = sheet(&dir, json!({"width":200,"height":100,"rows":1,"fontStyle":"Bold Italic"}));
    let found = captions(&d);
    let (name, t) = found[0];
    assert_eq!((name, t.text.as_str()), (long, long));
    assert_eq!(t.shape, TextShape::Point);
    assert!((t.transform.m[4] - 52.5).abs() < 0.001 && (t.transform.m[5] - 84.96).abs() < 0.001);
    assert!(t.char_runs().iter().all(|r| r.style.font_style == "Bold Italic"));
    let mut engine = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let point = engine.layout(t, 72.0);
    assert!(point.bounds().is_some_and(|b| b[2] - b[0] > 85.0), "the chosen font actually exceeds this cell");
    let mut boxed = t.clone();
    boxed.shape = TextShape::Box { x: 0.0, y: 0.0, width: 85.0, height: 16.0 };
    let layout = engine.layout(&boxed, 72.0);
    assert!(layout.lines.len() > 1 || layout.overflows(&boxed.text), "paragraph placement would change the unmeasured long-name behavior");
    assert!(matches!(found[1].1.shape, TextShape::Box { .. }), "a short caption in the same face remains paragraph type");
}

#[test]
fn nondefault_sizes_keep_the_existing_point_anchor_and_selected_style() {
    let dir = folder("caption-size", &["a.png"]);
    for pt in [10.0, 12.5, 20.0] {
        let d = sheet(&dir, json!({"fontSize":pt,"fontStyle":"Bold"}));
        let (name, t) = captions(&d)[0];
        assert_eq!((name, t.text.as_str()), ("a.png", "a.png"));
        assert_eq!(t.shape, TextShape::Point);
        assert_eq!(t.size_pt, pt as f32);
        assert!(t.char_runs().iter().all(|r| r.style.font_style == "Bold"));
        assert!((t.transform.m[4] - 102.5).abs() < 0.001);
        assert!((t.transform.m[5] - (195.0 - pt * 1.5 * 0.28)).abs() < 0.001, "the old baseline is retained");
    }
}

#[test]
fn model_depth_caption_off_and_flatten_routes_keep_their_existing_roles() {
    let dir = folder("caption-routes", &["a.png"]);
    for mode in ["rgb", "gray"] {
        for depth in [8, 16] {
            let d = sheet(&dir, json!({"mode":mode,"depth":depth}));
            assert_eq!(d.depth, if depth == 8 { photocraft_color::SampleType::U8 } else { photocraft_color::SampleType::U16 });
            assert_eq!(captions(&d)[0].0, "a.png");
            assert!(matches!(captions(&d)[0].1.shape, TextShape::Box { .. }));
            let none = sheet(&dir, json!({"mode":mode,"depth":depth,"caption":false}));
            assert!(captions(&none).is_empty());
            assert_eq!(image_names(&none), ["a"]);
            let flat = sheet(&dir, json!({"mode":mode,"depth":depth,"flatten":true}));
            assert_eq!(flat.layers.len(), 1);
            assert_eq!(flat.layers[0].name, "Contact Sheet II");
            assert!(matches!(flat.layers[0].content, LayerContent::Raster(_)));
            assert_eq!((flat.mode, flat.depth), (d.mode, d.depth));
        }
    }
}
