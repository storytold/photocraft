//! #19069: native CMYK/Lab capture agrees with Image > Mode > Grayscale.

use super::*;
use craft_cms::Builtin;
use photocraft_color::blend::BlendMode;
use photocraft_doc::Layer;

pub(super) fn source(mode: &str, depth: u32, blend: Option<BlendMode>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth})).unwrap();
    s.edit("Native source", |doc, active| {
        let values = if mode == "cmyk" { vec![0.7, 0.2, 0.1, 0.15, 1.0] } else { vec![0.55, 0.9, 0.15, 1.0] };
        doc.icc_profile = Some(if mode == "cmyk" { Builtin::CoatedFogra39 } else { Builtin::LabD50 }.profile().to_bytes());
        let bounds = doc.bounds();
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(bounds, &values);
        if let Some(blend) = blend {
            let mut layer = Layer::raster("Native blend", doc.pixel_format());
            layer.blend = blend;
            layer.opacity = 0.6;
            let values = if mode == "cmyk" { vec![0.1, 0.8, 0.4, 0.05, 0.7] } else { vec![0.7, 0.15, 0.85, 0.7] };
            layer.surface_mut().unwrap().fill_rect(bounds, &values);
            doc.layers.push(layer);
        }
        Ok(())
    })
    .unwrap();
    s
}

pub(super) fn capture(s: &mut Session, command: &str) -> Vec<f32> {
    let original = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    s.execute(command, json!({"name": "Native Gray"})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&original, &s.active().unwrap().doc));
    assert_eq!(history, s.active().unwrap().history.past_len());
    let TipShape::Sampled(tip) = &*s.tools.brush.tip else { panic!("expected sampled tip") };
    (0..tip.height).flat_map(|y| (0..tip.width).map(move |x| tip.get(x, y))).collect()
}

#[test]
fn cmyk_and_lab_match_mode_grayscale_at_each_depth_and_working_gray() {
    for command in ["brush.defineFromSelection", "edit.defineBrushPreset"] {
        for mode in ["cmyk", "lab"] {
            for depth in [8, 16, 32] {
                for gray in [Builtin::DotGain20Compat, Builtin::GrayGamma22] {
                    for (intent, bpc) in [("relative", true), ("absolute", false)] {
                        let mut s = source(mode, depth, None);
                        s.execute("edit.colorSettings", json!({"workingGray": gray.id(), "intent": intent, "bpc": bpc})).unwrap();
                        let native = capture(&mut s, command);
                        s.execute("image.mode.grayscale", json!({})).unwrap();
                        let oracle = capture(&mut s, command);
                        assert_eq!(native.len(), oracle.len());
                        for (actual, expected) in native.iter().zip(oracle) {
                            assert!((actual - expected).abs() <= 1.0 / 255.0, "{mode}, {depth}, {gray:?}, {intent}, BPC {bpc}: {actual} vs {expected}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn native_unsupported_blend_graphs_use_the_same_gray_layer_composition_as_mode() {
    for (mode, blend) in [("cmyk", BlendMode::Color), ("lab", BlendMode::Multiply)] {
        for depth in [8, 16] {
            for gray in [Builtin::DotGain20Compat, Builtin::GrayGamma22] {
                let mut s = source(mode, depth, Some(blend));
                let doc = &s.active().unwrap().doc;
                if mode == "cmyk" {
                    assert!(!photocraft_compose::cmyk::renders_inks(doc));
                } else {
                    assert!(photocraft_compose::native_lab::LabStack::new(doc).is_none());
                }
                s.execute("edit.colorSettings", json!({"workingGray": gray.id()})).unwrap();
                let native = capture(&mut s, "brush.defineFromSelection");
                s.execute("image.mode.grayscale", json!({})).unwrap();
                let oracle = capture(&mut s, "brush.defineFromSelection");
                assert_eq!(native.len(), oracle.len());
                assert!(native.iter().zip(oracle).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0), "{mode}, {depth}, {gray:?}");
            }
        }
    }
}

#[test]
fn native_capture_keeps_alpha_selection_and_hidden_layers() {
    for mode in ["cmyk", "lab"] {
        let mut s = source(mode, 16, None);
        s.edit("Partial coverage", |doc, active| {
            let bounds = doc.bounds();
            let values = if mode == "cmyk" { vec![0.7, 0.2, 0.1, 0.15, 0.5] } else { vec![0.55, 0.9, 0.15, 0.5] };
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(bounds, &values);
            let mut hidden = Layer::raster("Hidden", doc.pixel_format());
            hidden.visible = false;
            hidden.surface_mut().unwrap().fill_rect(bounds, &values);
            doc.layers.push(hidden);
            let mut clipped = Layer::raster("Clipped to hidden base", doc.pixel_format());
            clipped.clipped = true;
            let clipped_values = if mode == "cmyk" { vec![0.0, 0.0, 0.0, 1.0, 1.0] } else { vec![0.1, 0.5, 0.5, 1.0] };
            clipped.surface_mut().unwrap().fill_rect(bounds, &clipped_values);
            doc.layers.push(clipped);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x":2,"y":2,"width":4,"height":4})).unwrap();
        s.edit("Fractional selection", |doc, _| {
            doc.selection.as_mut().unwrap().fill_rect(Rect::new(2, 2, 6, 6), &[0.5]);
            Ok(())
        })
        .unwrap();
        let native = capture(&mut s, "edit.defineBrushPreset");
        assert_eq!(native.len(), 16);
        s.execute("image.mode.grayscale", json!({})).unwrap();
        let oracle = capture(&mut s, "edit.defineBrushPreset");
        assert!(native.iter().zip(oracle).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0));
    }
}

#[test]
fn native_capture_stays_selection_bounded_on_a_sparse_large_canvas() {
    for mode in ["cmyk", "lab"] {
        let mut s = source(mode, 16, None);
        s.edit("Sparse large canvas", |doc, _| {
            doc.size = photocraft_doc::Size::new(100_000, 100_000);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x":2,"y":2,"width":4,"height":4})).unwrap();
        let native = capture(&mut s, "brush.defineFromSelection");
        assert_eq!(native.len(), 16);
    }
}
