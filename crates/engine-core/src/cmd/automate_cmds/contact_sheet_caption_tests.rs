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
    for (dpi, size, width, top, inset) in [(72.0, 400, 190.0, 181.8, 5.0), (300.0, 800, 385.0, 320.0, 10.0)] {
        let d = sheet(&dir, json!({"resolution":dpi,"width":size,"height":size,"placeAcrossFirst":false}));
        assert_eq!(d.resolution_dpi, dpi as f32);
        for (name, t) in captions(&d) { eprintln!("DBG {dpi} {name} {:?} {:?}", t.shape, t.transform.m); }
        for ((name, t), (x, y)) in captions(&d).into_iter().zip([(inset, top), (inset, top + width + 2.0 * inset), (width + 3.0 * inset, top)]) {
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
    let dir = folder("caption-nondefault-sizes-13700", &["a.png"]);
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

#[test]
fn measured_paragraph_captions_ignore_saved_indents_without_changing_type_defaults_or_point_fallback() {
    fn seeded(dir: &str, dpi: f64, pt: f64, indents: [f32; 3]) -> Document {
        let mut s = crate::session();
        s.execute("file.new", json!({"width":100,"height":100})).unwrap();
        s.execute(
            "type.create",
            json!({"text":"saved style","font":"Inter","fontStyle":"Bold Italic","size":12,
            "tracking":40,"startIndent":indents[0],"endIndent":indents[1],"firstLineIndent":indents[2]}),
        )
        .unwrap();
        s.execute("type.saveDefaultTypeStyles", json!({})).unwrap();
        let saved = s.type_defaults.clone();
        let source = s.active().unwrap().doc.clone();
        let size = if dpi == 72.0 { 400 } else { 800 };
        let result = s
            .execute(
                "file.automate.contactSheetII",
                json!({"input":dir,"units":"pixels","width":size,"height":size,
            "resolution":dpi,"columns":2,"rows":2,"autoSpacing":false,"horizontal":10,"vertical":10,
            "flatten":false,"font":"Inter","fontSize":pt}),
            )
            .unwrap();
        assert_eq!(result["errors"], json!([]));
        let doc = s.documents()[result["documents"][0].as_u64().unwrap() as usize].doc.as_ref().clone();
        assert_eq!(s.type_defaults, saved, "the caption must not rewrite saved styles");
        assert!(std::sync::Arc::ptr_eq(&source, &s.documents()[0].doc), "the original type document remains untouched");
        let next = s.execute("type.create", json!({"text":"ordinary text"})).unwrap();
        let layer = s.active().unwrap().doc.layer(photocraft_doc::LayerId(next["layer"].as_u64().unwrap())).unwrap();
        let LayerContent::Text(next) = &layer.content else { panic!("ordinary editable text") };
        let para = next.paragraph_runs()[0].style.clone();
        assert_eq!([para.start_indent_pt, para.end_indent_pt, para.first_line_indent_pt], indents, "ordinary new text still uses the saved indents");
        assert_eq!(next.char_runs()[0].style.font_style, "Bold Italic");
        doc
    }
    let dir = folder("caption-saved-indents", &["a.png", "z a very long filename that cannot fit on one caption line in the requested face.png"]);
    for dpi in [72.0, 300.0] {
        let reference = seeded(&dir, dpi, 12.0, [0.0; 3]);
        for indents in [[20.0, 0.0, 0.0], [55.0, 45.0, 15.0]] {
            let d = seeded(&dir, dpi, 12.0, indents);
            let found = captions(&d);
            assert_eq!(found.len(), 2);
            let (_, t) = found[0];
            assert!(matches!(t.shape, TextShape::Box { .. }), "saved indents must not turn the short measured caption into point text");
            let para = t.paragraph_runs()[0].style.clone();
            assert_eq!([para.start_indent_pt, para.end_indent_pt, para.first_line_indent_pt], [0.0; 3]);
            assert_eq!((t.shape.clone(), t.transform), (captions(&reference)[0].1.shape.clone(), captions(&reference)[0].1.transform));
            let raster_bounds = |doc: &Document| doc.layers.iter().find(|l| l.name == "a.png").unwrap().surface().unwrap().content_bounds();
            assert_eq!(raster_bounds(&d), raster_bounds(&reference), "actual caption ink stays in the same centered position");
            let reference_style = captions(&reference)[0].1.char_runs()[0].style.clone();
            assert!(reference_style.italic, "the saved italic face stays requested");
            assert!(
                t.char_runs().iter().all(|r| r.style.font_style == reference_style.font_style
                    && r.style.weight == reference_style.weight
                    && r.style.italic == reference_style.italic
                    && r.style.tracking == 40.0),
                "indents do not change the actual saved face or tracking (family resolution may normalize the face label)"
            );
            let (_, long) = found[1];
            assert_eq!(long.shape, TextShape::Point);
            let para = long.paragraph_runs()[0].style.clone();
            assert_eq!([para.start_indent_pt, para.end_indent_pt, para.first_line_indent_pt], indents, "long point fallback retains defaults");
            let nondefault = seeded(&dir, dpi, 20.0, indents);
            for (_, t) in captions(&nondefault) {
                assert_eq!(t.shape, TextShape::Point);
                let para = t.paragraph_runs()[0].style.clone();
                assert_eq!([para.start_indent_pt, para.end_indent_pt, para.first_line_indent_pt], indents);
            }
        }
    }
}
