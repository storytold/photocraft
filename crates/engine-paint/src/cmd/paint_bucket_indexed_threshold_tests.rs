//! #17747: original synthetic palette patches, no external assets or reference samples.
use super::*;
use photocraft_geom::Rect;

const GRAY: [f32; 4] = [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0];

fn fixture() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "background": "white"})).unwrap();
    s.edit("palette patches", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 20, 20), &GRAY);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", json!({"palette":"exact", "forced":"none", "dither":"none"})).unwrap();
    s.execute("image.mode.colorTable", json!({"colors":["#808080", "#ffffff", "#000000", "#285a14"]})).unwrap();
    s
}

fn pixels(s: &Session) -> Vec<f32> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(d.doc.bounds())
}

fn fill(s: &mut Session, opacity: f64, mode: &str, extra: Value) -> Value {
    let mut p = json!({"x":10,"y":10,"color":"#ffffff","opacity":opacity,"mode":mode,"antiAlias":true,"tolerance":0});
    for (key, value) in extra.as_object().unwrap() {
        p[key] = value.clone();
    }
    s.execute("paint.bucket", p).unwrap()
}

#[test]
fn indexed_whole_percent_opacity_is_threshold_with_one_undoable_edit() {
    for opacity in [1, 25, 49, 50, 75, 100] {
        for (source, want) in [("#ffffff", [1.0; 4]), ("#00ff00", [40.0 / 255.0, 90.0 / 255.0, 20.0 / 255.0, 1.0])] {
            let mut s = fixture();
            let before = pixels(&s);
            let table = s.active().unwrap().doc.color_table.clone();
            let history = s.active().unwrap().history.past_len();
            assert_eq!(fill(&mut s, f64::from(opacity), "normal", json!({"color":source}))["filled"], true);
            let after = pixels(&s);
            for y in 0..20 {
                for x in 0..40 {
                    let start = (y * 40 + x) * 4;
                    let expected = if x < 20 && opacity >= 50 { &want[..] } else { &before[start..start + 4] };
                    assert_eq!(&after[start..start + 4], expected, "{opacity}, {source}, ({x},{y})");
                }
            }
            assert_eq!(s.active().unwrap().history.past_len(), history + 1);
            assert_eq!(s.active().unwrap().history.entries().last().unwrap().to_string(), "Paint Bucket");
            assert_eq!(s.active().unwrap().doc.color_table, table);
            assert!(s.undo());
            assert_eq!(pixels(&s), before);
        }
    }
}

#[test]
fn indexed_unavailable_blends_and_behind_use_threshold() {
    for mode in ["multiply", "screen", "darken", "behind"] {
        for opacity in [49.0, 50.0, 100.0] {
            let mut normal = fixture();
            let mut other = fixture();
            fill(&mut normal, opacity, "normal", json!({"color":"#000000"}));
            fill(&mut other, opacity, mode, json!({"color":"#000000"}));
            assert_eq!(pixels(&other), pixels(&normal), "{mode}, {opacity}");
        }
    }
}

#[test]
fn indexed_dissolve_writes_only_whole_entries_on_the_existing_canvas_map() {
    for opacity in [1, 25, 50, 75, 100] {
        let mut s = fixture();
        let before = pixels(&s);
        fill(&mut s, f64::from(opacity), "dissolve", json!({}));
        let after = pixels(&s);
        let mut count = 0;
        for y in 0..20 {
            for x in 0..40 {
                let i = (y * 40 + x) * 4;
                let painted = x < 20 && photocraft_color::dissolve_paints(x as i32, y as i32, opacity as f32 / 100.0);
                assert_eq!(&after[i..i + 4], if painted { &[1.0; 4] } else { &before[i..i + 4] }, "{opacity}:({x},{y})");
                count += usize::from(painted);
            }
        }
        assert!((count as f64 / 400.0 - opacity as f64 / 100.0).abs() <= 0.04, "{opacity}: {count}");
        assert!(s.undo());
        fill(&mut s, f64::from(opacity), "dissolve", json!({}));
        assert_eq!(pixels(&s), after, "keep the existing deterministic map");
    }
}

#[test]
fn indexed_clear_is_an_error_without_pixels_or_history() {
    let mut s = fixture();
    for extra in [json!({}), json!({"contents":"pattern","pattern":"Checkerboard"}), json!({"x":-5})] {
        let before = pixels(&s);
        let history = s.active().unwrap().history.past_len();
        let mut p = json!({"mode":"clear","x":10,"y":10});
        for (key, value) in extra.as_object().unwrap() {
            p[key] = value.clone();
        }
        let error = s.execute("paint.bucket", p).unwrap_err().to_string();
        assert!(error.contains("Indexed Color") && error.contains("RGB Color"), "{error}");
        assert_eq!(s.active().unwrap().history.past_len(), history);
        assert_eq!(pixels(&s), before);
    }
}

/// #26993: the refusal comes before a moved selection is dropped, so the piece still floats and no
/// Move step is added.
#[test]
fn a_refused_click_leaves_a_floating_selection_floating() {
    for (mode, params) in [(ColorMode::Indexed, json!({"x":10,"y":10,"mode":"clear"})), (ColorMode::Bitmap, json!({"x":10,"y":10}))] {
        let mut s = floating_piece(mode);
        let steps = s.active().unwrap().history.past_len();
        s.execute("paint.bucket", params).unwrap_err();
        assert!(s.active().unwrap().floating.is_some(), "{mode:?}: the piece still floats");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{mode:?}: no Move step");
    }
}

/// A click the mode can take still drops the piece first.
#[test]
fn an_indexed_click_that_fills_still_drops_a_floating_selection() {
    let mut s = floating_piece(ColorMode::Indexed);
    s.execute("paint.bucket", json!({"x":10,"y":10,"color":"#000000"})).unwrap();
    assert!(s.active().unwrap().floating.is_none());
}

/// Clear works on a mask or channel, so only Clear on the pixels is refused.
#[test]
fn indexed_clear_is_refused_on_pixels_only() {
    let s = floating_piece(ColorMode::Indexed);
    let refused = |target: Value| crate::paint_cmds::bucket_mode_refusal(&s, &json!({"mode": "clear", "target": target})).is_err();
    assert!(refused(Value::Null));
    for target in [json!("mask"), json!("quickMask"), json!({"channel": 0})] {
        assert!(!refused(target.clone()), "{target}");
    }
}

fn floating_piece(mode: ColorMode) -> Session {
    use photocraft_doc::{ColorTable, Document, Size};
    let mut s = crate::session();
    let mut doc = Document::with_background("float", Size::new(64, 32), mode, photocraft_color::SampleType::U8, photocraft_color::Color::WHITE);
    doc.color_table = (mode == ColorMode::Indexed).then(|| ColorTable { colors: vec![[0, 0, 0], [255, 255, 255]], transparent: None });
    s.add_document(doc, None);
    s.execute("select.rect", json!({"x":4,"y":4,"width":8,"height":8})).unwrap();
    s.execute("select.float", json!({"dx":4,"dy":0})).unwrap();
    s
}

#[test]
fn indexed_threshold_keeps_selection_and_all_layers_region_clipping() {
    for all in [false, true] {
        let mut s = fixture();
        s.execute("select.rect", json!({"x":5,"y":5,"width":10,"height":10,"antiAlias":false})).unwrap();
        let before = pixels(&s);
        fill(&mut s, 50.0, "normal", json!({"sampleAllLayers":all}));
        let after = pixels(&s);
        for y in 0..20 {
            for x in 0..40 {
                let i = (y * 40 + x) * 4;
                assert_eq!(&after[i..i + 4], if (5..15).contains(&x) && (5..15).contains(&y) { &[1.0; 4] } else { &before[i..i + 4] });
            }
        }
    }
}

#[test]
fn unmeasured_fractional_gap_keeps_the_existing_blend() {
    let mut s = fixture();
    fill(&mut s, 49.5, "normal", json!({}));
    let after = pixels(&s);
    let expected = (128.0_f32 + (255.0 - 128.0) * 0.495).round() / 255.0;
    assert_eq!(after[0], expected);
    assert!(after[0] > GRAY[0] && after[0] < 1.0);
}

#[test]
fn nonindexed_modes_and_depths_keep_the_existing_bucket_compositor() {
    for (mode, depth) in
        [("rgb", 8), ("rgb", 16), ("rgb", 32), ("grayscale", 8), ("grayscale", 16), ("grayscale", 32), ("cmyk", 8), ("cmyk", 16), ("lab", 8), ("lab", 16)]
    {
        for (name, blend) in [
            ("normal", photocraft_color::BlendMode::Normal),
            ("multiply", photocraft_color::BlendMode::Multiply),
            ("dissolve", photocraft_color::BlendMode::Dissolve),
        ] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width":8,"height":8,"mode":mode,"depth":depth,"background":"white"})).unwrap();
            let doc = &s.active().unwrap().doc;
            let mut expected = doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().clone();
            photocraft_algo::paint::bucket_fill_inks(
                &mut expected,
                doc.bounds(),
                (3, 3),
                0.0,
                true,
                false,
                0.5,
                None,
                true,
                |_, _| [0.0, 0.0, 0.0, 1.0],
                None,
                FillMode::Blend(blend),
            );
            s.execute("paint.bucket", json!({"x":3,"y":3,"color":"#000000","opacity":50,"mode":name,"tolerance":0,"antiAlias":false})).unwrap();
            assert_eq!(pixels(&s), expected.read_region(Rect::new(0, 0, 8, 8)), "{mode}/{depth}/{name}");
        }
    }
}
