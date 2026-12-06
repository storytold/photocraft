//! #19069: bounded style sources use exactly the Mode > Grayscale conversion order.

use super::define_brush_native_gray_fallback_tests::add_remaining_source;
use super::define_brush_native_gray_tests::{capture, source};
use super::*;
use craft_cms::Builtin;
use photocraft_color::{Color, ColorMode};
use photocraft_doc::{Fill, FillCache, Frame, Layer, LayerContent, Path, Subpath, VectorMask};
use photocraft_geom::Affine;

fn add_style(s: &mut Session, kind: &str) {
    if kind == "frame" {
        s.edit("Clipped native frame", |doc, _| {
            let mut child = Layer::raster("Frame child", doc.pixel_format());
            let pixels = if doc.mode == ColorMode::Cmyk { vec![0.1, 0.1, 0.1, 0.0, 0.7] } else { vec![0.8, 0.5, 0.5, 0.7] };
            child.surface_mut().unwrap().fill_rect(doc.bounds(), &pixels);
            let frame = Frame {
                path: Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)])]),
                transform: Affine { m: [4.0, 0.0, 0.0, 4.0, 2.0, 2.0] },
                stroke: None,
            };
            let mut group = Layer::group("Frame", vec![child]);
            group.vector_mask = Some(VectorMask::new(frame.outline()));
            group.frame = Some(Box::new(frame));
            doc.layers.push(group);
            Ok(())
        })
        .unwrap();
        return;
    }
    if matches!(kind, "fill" | "shape") {
        add_remaining_source(s, kind);
        return;
    }
    s.edit("Native solid style", |doc, _| {
        let native = Color { mode: doc.mode, c: if doc.mode == ColorMode::Cmyk { [0.7, 0.2, 0.1, 0.15] } else { [0.55, 0.9, 0.15, 0.0] }, alpha: 0.65 };
        let fill = Fill::Solid(if kind == "foreign-solid-cache" { Color::rgba(0.2, 0.3, 0.4, 0.8) } else { native });
        let mut layer = Layer::new("Solid", LayerContent::Fill(fill.clone()));
        if kind.ends_with("cache") {
            let mut cached = Surface::new(doc.pixel_format());
            let pixels = if kind == "native-solid-cache" {
                // Mode converts this surface, then invalidates it when its native Fill changes.
                if doc.mode == ColorMode::Cmyk { vec![0.0, 0.0, 0.0, 0.0, 1.0] } else { vec![1.0, 0.5, 0.5, 1.0] }
            } else if doc.mode == ColorMode::Cmyk {
                vec![0.2, 0.6, 0.3, 0.1, 0.3]
            } else {
                vec![0.4, 0.5, 0.6, 0.3]
            };
            cached.fill_rect(doc.bounds(), &pixels);
            layer.fill_cache = Some(FillCache { fill, surface: cached });
        }
        doc.layers.push(layer);
        Ok(())
    })
    .unwrap();
}

#[test]
fn solid_fills_cached_shapes_and_plain_frames_match_the_actual_mode_command() {
    for command in ["brush.defineFromSelection", "edit.defineBrushPreset"] {
        for mode in ["cmyk", "lab"] {
            for depth in [8, 16, 32] {
                for kind in ["fill", "shape", "frame", "native-solid", "native-solid-cache", "foreign-solid-cache"] {
                    for gray in [Builtin::DotGain20Compat, Builtin::GrayGamma22] {
                        for (intent, bpc) in [("relative", true), ("absolute", false)] {
                            let mut s = source(mode, depth, None);
                            add_style(&mut s, kind);
                            assert!(photocraft_compose::gray_bands::supports(&s.active().unwrap().doc), "{kind}");
                            s.execute("edit.colorSettings", json!({"workingGray":gray.id(),"intent":intent,"bpc":bpc})).unwrap();
                            let actual = capture(&mut s, command);
                            s.execute("image.mode.grayscale", json!({})).unwrap();
                            let expected = capture(&mut s, command);
                            assert_eq!(actual.len(), expected.len(), "{command}, {mode}, {depth}, {kind}, {gray:?}");
                            assert!(
                                actual.iter().zip(expected).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0),
                                "{command}, {mode}, {depth}, {kind}, {gray:?}, {intent}, BPC {bpc}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn new_style_capture_stays_bounded_to_the_selection_on_a_large_canvas() {
    for mode in ["cmyk", "lab"] {
        for kind in ["fill", "shape", "frame"] {
            let mut s = source(mode, 16, None);
            add_style(&mut s, kind);
            s.edit("Large sparse canvas", |doc, _| {
                doc.size = photocraft_doc::Size::new(100_000, 100_000);
                Ok(())
            })
            .unwrap();
            let (start, size) = if kind == "frame" { (1, 6) } else { (2, 4) };
            s.execute("select.rect", json!({"x":start,"y":start,"width":size,"height":size})).unwrap();
            let actual = capture(&mut s, "brush.defineFromSelection");
            assert_eq!(actual.len(), size * size);
            if kind == "frame" {
                assert!((actual[0] - actual[14]).abs() > 1.0 / 255.0, "selection must cross a visible frame clip edge");
            }
            s.execute("image.mode.grayscale", json!({})).unwrap();
            let expected = capture(&mut s, "brush.defineFromSelection");
            assert!(actual.iter().zip(expected).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0));
        }
    }
}
