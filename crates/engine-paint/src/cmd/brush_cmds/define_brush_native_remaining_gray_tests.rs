//! #21405: CMYK and Lab Define Brush Preset agrees with Image > Mode > Grayscale for
//! patterns, layer effects, stroked shapes/frames, mixed-model caches, foreign solids, and custom artboards.

use super::define_brush_native_gray_fallback_tests::add_remaining_source;
use super::define_brush_native_gray_tests::{capture, source};
use super::*;
use craft_cms::Builtin;
use photocraft_color::{Color, ColorMode, PixelFormat, blend::BlendMode};
use photocraft_doc::{
    Artboard, ArtboardBackground, Bevel, Effect, Fill, Frame, FxCommon, FxPaint, Glow, Gradient, GradientStyle, Layer, LayerContent, Path, Pattern, Satin,
    Shadow, ShapeLayer, ShapeStroke, StrokeFill, StrokeFx, StrokePosition, Subpath, VectorMask, effects::GradientInterpolation,
};
use photocraft_geom::Affine;

fn assert_matches_mode_grayscale(s: &mut Session, command: &str, flatten: bool, label: &str) {
    let actual = capture(s, command);
    let params = if flatten { json!({"flatten": true}) } else { json!({}) };
    s.execute("image.mode.grayscale", params).unwrap();
    let expected = capture(s, command);
    assert_eq!(actual.len(), expected.len(), "{label}: length mismatch");
    for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
        assert!((a - e).abs() <= 1.0 / 255.0, "{label} pixel {i}: actual={a} vs mode_grayscale(flatten={flatten})={e}");
    }
}

fn add_test_pattern(doc: &mut Document) -> (String, String) {
    let mut tile = Surface::new(PixelFormat::RGBA8);
    tile.fill_rect(Rect::new(0, 0, 2, 2), &[0.85, 0.15, 0.2, 1.0]);
    tile.fill_rect(Rect::new(1, 0, 2, 2), &[0.15, 0.75, 0.3, 1.0]);
    let pattern = Pattern::new("Chromatic stripes", tile, 2, 2);
    let id = pattern.id.clone();
    let name = pattern.name.clone();
    doc.patterns.push(pattern);
    (id, name)
}

#[test]
fn remaining_native_sources_match_mode_grayscale_at_each_depth_and_working_gray() {
    for command in ["brush.defineFromSelection", "edit.defineBrushPreset"] {
        for mode in ["cmyk", "lab"] {
            for depth in [8, 16, 32] {
                for kind in [
                    "pattern",
                    "effect",
                    "shape-stroked",
                    "frame-stroked",
                    "group-frame",
                    "mixed-cache",
                    "foreign-solid",
                    "foreign-solid-cache",
                    "custom-artboard",
                ] {
                    for gray in [Builtin::DotGain20Compat, Builtin::GrayGamma22] {
                        for (intent, bpc) in [("relative", true), ("absolute", false)] {
                            let mut s = source(mode, depth, None);
                            add_remaining_source(&mut s, kind);
                            s.execute("edit.colorSettings", json!({"workingGray": gray.id(), "intent": intent, "bpc": bpc})).unwrap();
                            if kind == "pattern" {
                                assert_eq!(s.active().unwrap().doc.patterns.len(), 1);
                                let painted = capture(&mut s, command);
                                assert!(painted.windows(2).any(|pair| (pair[0] - pair[1]).abs() > 1.0 / 255.0), "the pattern must visibly vary");
                            }
                            assert_matches_mode_grayscale(
                                &mut s,
                                command,
                                kind == "pattern",
                                &format!("{command}, {mode}, {depth}, {kind}, {gray:?}, {intent}, bpc={bpc}"),
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn native_layer_effects_and_selection_crossing_shadows_match_mode_grayscale() {
    for mode in ["cmyk", "lab"] {
        for depth in [8, 16] {
            for gray in [Builtin::DotGain20Compat, Builtin::GrayGamma22] {
                for kind in
                    ["native-color-overlay", "drop-shadow-across-selection", "gradient-overlay", "stroke-gradient", "pattern-overlay", "bevel-satin-glow"]
                {
                    let mut s = source(mode, depth, None);
                    s.edit("Native effect fixture", |doc, active| {
                        let native_a = if doc.mode == ColorMode::Cmyk {
                            Color { mode: ColorMode::Cmyk, c: [0.75, 0.25, 0.1, 0.1], alpha: 1.0 }
                        } else {
                            Color { mode: ColorMode::Lab, c: [0.55, 0.85, 0.2, 0.0], alpha: 1.0 }
                        };
                        let native_b = if doc.mode == ColorMode::Cmyk {
                            Color { mode: ColorMode::Cmyk, c: [0.1, 0.8, 0.65, 0.05], alpha: 1.0 }
                        } else {
                            Color { mode: ColorMode::Lab, c: [0.3, 0.2, 0.8, 0.0], alpha: 1.0 }
                        };
                        let (pat_id, pat_name) = add_test_pattern(doc);
                        let doc_fmt = doc.pixel_format();
                        let doc_mode = doc.mode;
                        let layer = doc.layer_mut(active.unwrap()).unwrap();
                        if kind == "drop-shadow-across-selection" {
                            // Paint only on the left half; select the right half so the drop shadow casts across the selection boundary.
                            let mut surf = Surface::new(doc_fmt);
                            let px = if doc_mode == ColorMode::Cmyk { vec![0.7, 0.2, 0.1, 0.15, 1.0] } else { vec![0.55, 0.9, 0.15, 1.0] };
                            surf.fill_rect(Rect::new(0, 0, 4, 8), &px);
                            *layer.surface_mut().unwrap() = surf;
                        }
                        layer.effects.enabled = true;
                        match kind {
                            "native-color-overlay" => {
                                layer.effects.items.push(Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 0.75), color: native_a });
                            }
                            "drop-shadow-across-selection" => {
                                layer.effects.items.push(Effect::DropShadow(Shadow {
                                    common: FxCommon::new(BlendMode::Multiply, 0.8),
                                    color: native_a,
                                    angle: 180.0,
                                    use_global_light: false,
                                    distance: 2.0,
                                    spread: 0.0,
                                    size: 2.0,
                                    ..match Effect::default_drop_shadow() {
                                        Effect::DropShadow(sh) => sh,
                                        _ => panic!("expected default drop shadow"),
                                    }
                                }));
                            }
                            "gradient-overlay" => {
                                let interp = GradientInterpolation::new("perceptual", 50.0, vec![(0.0, native_a), (1.0, native_b)]);
                                let stops = photocraft_io::gradient_bake::bake_interpolation(&interp);
                                layer.effects.items.push(Effect::GradientOverlay {
                                    common: FxCommon::new(BlendMode::Normal, 0.85),
                                    gradient: Gradient { stops, angle: 0.0, ..Gradient::default() },
                                    dither: false,
                                    interpolation: Some(interp),
                                });
                            }
                            "stroke-gradient" => {
                                let interp = GradientInterpolation::new("perceptual", 50.0, vec![(0.0, native_a), (1.0, native_b)]);
                                let stops = photocraft_io::gradient_bake::bake_interpolation(&interp);
                                layer.effects.items.push(Effect::Stroke(StrokeFx {
                                    common: FxCommon::new(BlendMode::Normal, 1.0),
                                    size: 2.0,
                                    position: StrokePosition::Inside,
                                    paint: FxPaint::Gradient(Gradient { stops, angle: 45.0, ..Gradient::default() }),
                                    overprint: false,
                                    fill: StrokeFill { interpolation: Some(interp), ..StrokeFill::default() },
                                }));
                            }
                            "pattern-overlay" => {
                                layer.effects.items.push(Effect::PatternOverlay {
                                    common: FxCommon::new(BlendMode::Normal, 1.0),
                                    name: pat_name,
                                    id: pat_id,
                                    scale: 1.0,
                                    angle: 0.0,
                                    link: true,
                                    phase: (0.0, 0.0),
                                });
                            }
                            "bevel-satin-glow" => {
                                layer.effects.items.push(Effect::InnerGlow(Glow {
                                    common: FxCommon::new(BlendMode::Normal, 0.7),
                                    paint: FxPaint::Gradient(Gradient { stops: vec![(0.0, native_a), (1.0, native_b)], ..Gradient::default() }),
                                    technique: photocraft_doc::GlowTechnique::Softer,
                                    spread: 0.0,
                                    size: 2.0,
                                    contour: photocraft_doc::Contour::Linear,
                                    anti_alias: false,
                                    range: 0.5,
                                    jitter: 0.0,
                                    noise: 0.0,
                                    source: photocraft_doc::GlowSource::Edge,
                                }));
                                layer.effects.items.push(Effect::Satin(Satin {
                                    common: FxCommon::new(BlendMode::Multiply, 0.5),
                                    color: native_a,
                                    angle: 19.0,
                                    distance: 2.0,
                                    size: 2.0,
                                    contour: photocraft_doc::Contour::Linear,
                                    anti_alias: false,
                                    invert: false,
                                }));
                                layer.effects.items.push(Effect::BevelEmboss(Bevel {
                                    enabled: true,
                                    style: photocraft_doc::BevelStyle::InnerBevel,
                                    technique: photocraft_doc::BevelTechnique::Smooth,
                                    depth: 1.0,
                                    up: true,
                                    size: 2.0,
                                    soften: 0.0,
                                    angle: 120.0,
                                    altitude: 30.0,
                                    use_global_light: true,
                                    gloss_contour: photocraft_doc::Contour::Linear,
                                    gloss_anti_alias: false,
                                    highlight: FxCommon::new(BlendMode::Screen, 0.75),
                                    highlight_color: native_a,
                                    shadow: FxCommon::new(BlendMode::Multiply, 0.75),
                                    shadow_color: native_b,
                                    contour: None,
                                    texture: None,
                                }));
                            }
                            _ => panic!("unknown effect fixture kind {kind}"),
                        }
                        Ok(())
                    })
                    .unwrap();
                    if kind == "drop-shadow-across-selection" {
                        s.execute("select.rect", json!({"x": 4, "y": 0, "width": 4, "height": 8})).unwrap();
                    }
                    s.execute("edit.colorSettings", json!({"workingGray": gray.id()})).unwrap();
                    assert_matches_mode_grayscale(
                        &mut s,
                        "brush.defineFromSelection",
                        kind == "pattern-overlay",
                        &format!("{mode}, {depth}, {gray:?}, {kind}"),
                    );
                }
            }
        }
    }
}

#[test]
fn stroked_shapes_group_frames_and_custom_artboards_match_mode_grayscale() {
    for mode in ["cmyk", "lab"] {
        for depth in [8, 16] {
            for gray in [Builtin::DotGain20Compat, Builtin::GrayGamma22] {
                // 1. Stroked shape with native CMYK/Lab fill, native gradient stroke, reduced fill opacity, clipped layer, and effect.
                let mut s = source(mode, depth, None);
                s.edit("Native stroked shape", |doc, active| {
                    let native_fill = if doc.mode == ColorMode::Cmyk {
                        Color { mode: ColorMode::Cmyk, c: [0.65, 0.15, 0.25, 0.1], alpha: 1.0 }
                    } else {
                        Color { mode: ColorMode::Lab, c: [0.6, 0.8, 0.25, 0.0], alpha: 1.0 }
                    };
                    let native_stroke = if doc.mode == ColorMode::Cmyk {
                        Color { mode: ColorMode::Cmyk, c: [0.1, 0.85, 0.5, 0.2], alpha: 1.0 }
                    } else {
                        Color { mode: ColorMode::Lab, c: [0.35, 0.2, 0.85, 0.0], alpha: 1.0 }
                    };
                    let cache = doc.layer(active.unwrap()).unwrap().surface().unwrap().clone();
                    let shape = ShapeLayer {
                        path: Path::new(vec![Subpath::polygon(&[(1.0, 1.0), (7.0, 1.0), (7.0, 7.0), (1.0, 7.0)])]),
                        fill: Some(Fill::Solid(native_fill)),
                        stroke: Some(ShapeStroke {
                            width: 2.0,
                            paint: Fill::gradient(vec![(0.0, native_stroke), (1.0, native_fill)], 0.0, 100.0, GradientStyle::Linear, false),
                            ..ShapeStroke::default()
                        }),
                        cache: Some(cache),
                        ..ShapeLayer::default()
                    };
                    let mut layer = Layer::new("Native Stroked Shape", LayerContent::Shape(shape));
                    layer.fill_opacity = 0.5;
                    layer.effects.enabled = true;
                    layer.effects.items.push(Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 0.4), color: native_stroke });
                    doc.layers.push(layer);
                    Ok(())
                })
                .unwrap();
                s.execute("edit.colorSettings", json!({"workingGray": gray.id()})).unwrap();
                assert_matches_mode_grayscale(&mut s, "brush.defineFromSelection", false, &format!("{mode}, {depth}, {gray:?}, native-stroked-shape"));

                // 2. Real Group Frame with stroke + chromatic & neutral custom artboards.
                for bg in [Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.5, 0.5, 0.5)] {
                    let mut s = source(mode, depth, None);
                    s.edit("Frame group and custom artboard", |doc, active| {
                        // Mode > Grayscale leaves a frame's stroke colour as it is, whatever its model.
                        let red = Color::rgb(0.8, 0.2, 0.1);
                        let frame_color = if bg == Color::rgb(0.5, 0.5, 0.5) { red.in_mode(doc.mode) } else { red };
                        let cache = doc.layer(active.unwrap()).unwrap().surface().unwrap().clone();
                        let mut child = Layer::raster("Child", doc.pixel_format());
                        *child.surface_mut().unwrap() = cache;
                        let frame = Frame {
                            path: Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)])]),
                            transform: Affine { m: [6.0, 0.0, 0.0, 6.0, 1.0, 1.0] },
                            stroke: Some(ShapeStroke { width: 2.0, paint: Fill::Solid(frame_color), ..ShapeStroke::default() }),
                        };
                        let mut group = Layer::group("Stroked Frame Group", vec![child]);
                        group.vector_mask = Some(VectorMask::new(frame.outline()));
                        group.frame = Some(Box::new(frame));
                        doc.layers.push(group);

                        let mut board = Layer::group("Custom board", Vec::new());
                        let LayerContent::Group(g) = &mut board.content else { panic!("group") };
                        let mut ab = Artboard::new(Rect::new(0, 0, 4, 8));
                        ab.background = ArtboardBackground::Custom(bg);
                        g.artboard = Some(ab);
                        doc.layers.push(board);
                        Ok(())
                    })
                    .unwrap();
                    s.execute("edit.colorSettings", json!({"workingGray": gray.id()})).unwrap();
                    assert_matches_mode_grayscale(&mut s, "edit.defineBrushPreset", false, &format!("{mode}, {depth}, {gray:?}, frame+artboard {bg:?}"));
                }
            }
        }
    }
}

#[test]
fn remaining_sources_stay_selection_bounded_and_fallible_on_a_large_sparse_canvas() {
    for mode in ["cmyk", "lab"] {
        for kind in ["pattern", "effect", "shape-stroked", "frame-stroked", "group-frame", "mixed-cache", "custom-artboard"] {
            let mut s = source(mode, 16, None);
            add_remaining_source(&mut s, kind);
            let original = s.active().unwrap().doc.clone();
            let history = s.active().unwrap().history.past_len();
            if matches!(kind, "effect" | "shape-stroked") {
                assert!(native_gradient_projection::prepare(&s, 0).is_err(), "{mode}, {kind}: zero budget must fail fallibly");
                assert!(std::sync::Arc::ptr_eq(&original, &s.active().unwrap().doc));
                assert_eq!(history, s.active().unwrap().history.past_len());
            }
            let mut small_oracle = source(mode, 16, None);
            add_remaining_source(&mut small_oracle, kind);
            s.edit("Sparse 100k canvas", |doc, _| {
                doc.size = photocraft_doc::Size::new(100_000, 100_000);
                Ok(())
            })
            .unwrap();
            s.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
            let actual = capture(&mut s, "brush.defineFromSelection");
            assert_eq!(actual.len(), 16, "{mode}, {kind}");
            let expected = if kind == "pattern" {
                small_oracle.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
                small_oracle.execute("image.mode.grayscale", json!({"flatten": true})).unwrap();
                capture(&mut small_oracle, "brush.defineFromSelection")
            } else {
                s.execute("image.mode.grayscale", json!({})).unwrap();
                capture(&mut s, "brush.defineFromSelection")
            };
            assert_eq!(actual.len(), expected.len(), "{mode}, {kind}");
            assert!(actual.iter().zip(expected).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0), "{mode}, {kind}");
        }
    }
}

#[test]
fn pattern_fill_and_overlay_follow_working_gray_dot_gain_darker_than_gamma_22() {
    for mode in ["cmyk", "lab"] {
        for depth in [8, 16] {
            for overlay in [false, true] {
                let make = || {
                    let mut s = source(mode, depth, None);
                    s.edit("Solid chromatic pattern", |doc, active| {
                        let mut tile = Surface::new(PixelFormat::RGBA8);
                        tile.fill_rect(Rect::new(0, 0, 4, 4), &[200.0 / 255.0, 80.0 / 255.0, 48.0 / 255.0, 1.0]);
                        let pattern = Pattern::new("TestSolid", tile, 4, 4);
                        let (id, name) = (pattern.id.clone(), pattern.name.clone());
                        doc.patterns.push(pattern);
                        if overlay {
                            let layer = doc.layer_mut(active.unwrap()).unwrap();
                            layer.effects.enabled = true;
                            layer.effects.items.push(Effect::PatternOverlay {
                                common: FxCommon::new(BlendMode::Normal, 1.0),
                                name,
                                id,
                                scale: 1.0,
                                angle: 0.0,
                                link: true,
                                phase: (0.0, 0.0),
                            });
                        } else {
                            let fill = Fill::Pattern { name, id, scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) };
                            doc.layers.push(Layer::new("Pattern Fill", LayerContent::Fill(fill)));
                        }
                        Ok(())
                    })
                    .unwrap();
                    s
                };
                let mut dg = make();
                dg.execute("edit.colorSettings", json!({"workingGray": Builtin::DotGain20Compat.id()})).unwrap();
                let dg_tip = capture(&mut dg, "edit.defineBrushPreset");
                dg.execute("image.mode.grayscale", json!({"flatten": true})).unwrap();
                let dg_oracle = capture(&mut dg, "edit.defineBrushPreset");

                let mut gg = make();
                gg.execute("edit.colorSettings", json!({"workingGray": Builtin::GrayGamma22.id()})).unwrap();
                let gg_tip = capture(&mut gg, "edit.defineBrushPreset");
                gg.execute("image.mode.grayscale", json!({"flatten": true})).unwrap();
                let gg_oracle = capture(&mut gg, "edit.defineBrushPreset");

                assert!(dg_tip.iter().zip(&dg_oracle).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0), "{mode}/{depth} overlay={overlay} DG20 mismatch");
                assert!(gg_tip.iter().zip(&gg_oracle).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0), "{mode}/{depth} overlay={overlay} GG22 mismatch");
                // Dot Gain 20% must yield higher ink density (darker gray) than Gray Gamma 2.2.
                assert!(
                    dg_tip[0] - gg_tip[0] > 15.0 / 255.0,
                    "{mode}/{depth} overlay={overlay}: DG20 density {} must exceed GG22 density {} by >15/255",
                    dg_tip[0],
                    gg_tip[0]
                );
            }
        }
    }
}

#[test]
fn dialog_preview_sample_selection_brush_matches_mode_grayscale() {
    for mode in ["cmyk", "lab"] {
        for gray in [Builtin::DotGain20Compat, Builtin::GrayGamma22] {
            let mut s = source(mode, 16, None);
            s.edit("Native effect for preview", |doc, active| {
                let native = if doc.mode == ColorMode::Cmyk {
                    Color { mode: ColorMode::Cmyk, c: [0.75, 0.25, 0.1, 0.1], alpha: 1.0 }
                } else {
                    Color { mode: ColorMode::Lab, c: [0.55, 0.85, 0.2, 0.0], alpha: 1.0 }
                };
                let layer = doc.layer_mut(active.unwrap()).unwrap();
                layer.effects.enabled = true;
                layer.effects.items.push(Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 0.75), color: native });
                Ok(())
            })
            .unwrap();
            s.execute("edit.colorSettings", json!({"workingGray": gray.id()})).unwrap();
            let preview = sample_selection_brush(&s).unwrap();
            let TipShape::Sampled(preview_tip) = &*preview.tip else { panic!("expected sampled preview tip") };
            let preview_vals: Vec<f32> = (0..preview_tip.height).flat_map(|y| (0..preview_tip.width).map(move |x| preview_tip.get(x, y))).collect();
            s.execute("image.mode.grayscale", json!({})).unwrap();
            let oracle = capture(&mut s, "edit.defineBrushPreset");
            assert_eq!(preview_vals.len(), oracle.len());
            assert!(
                preview_vals.iter().zip(oracle).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0),
                "{mode}, {gray:?}: dialog preview should match Mode > Grayscale"
            );
        }
    }
}

/// A stroke painted with a document pattern (#25131) takes the working Gray like a pattern fill.
#[test]
fn pattern_painted_shape_strokes_match_mode_grayscale() {
    for mode in ["cmyk", "lab"] {
        for depth in [8, 16] {
            let mut s = source(mode, depth, None);
            s.edit("Pattern stroke", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().visible = false;
                let (id, name) = add_test_pattern(doc);
                let paint = Fill::Pattern { name, id, scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) };
                let mut shape = ShapeLayer {
                    path: Path::new(vec![Subpath::polygon(&[(2.0, 2.0), (6.0, 2.0), (6.0, 6.0), (2.0, 6.0)])]),
                    fill: Some(Fill::Solid(Color::rgb(0.9, 0.9, 0.9).in_mode(doc.mode))),
                    stroke: Some(ShapeStroke { width: 2.0, paint, ..ShapeStroke::default() }),
                    ..ShapeLayer::default()
                };
                shape.cache = Some(photocraft_compose::shape_paint::render_shape(doc, &shape, doc.pixel_format(), doc.bounds()));
                let mut layer = Layer::new("Pattern stroke", LayerContent::Shape(shape));
                // Only the stroke shows, so flattening mixes no partly transparent colours.
                layer.fill_opacity = 0.0;
                doc.layers.push(layer);
                Ok(())
            })
            .unwrap();
            s.execute("edit.colorSettings", json!({"workingGray": Builtin::DotGain20Compat.id()})).unwrap();
            assert_matches_mode_grayscale(&mut s, "brush.defineFromSelection", true, &format!("{mode}, {depth}, pattern stroke"));
        }
    }
}

/// Everything an effect copy owns on the heap is charged, so preparing it past the budget is
/// refused instead of allocated.
#[test]
fn effect_contours_and_glow_paints_are_charged_to_the_budget() {
    let points = vec![photocraft_doc::adjust::CurvePoint { input: 0.5, output: 0.5 }; 4096];
    let contour_bytes = std::mem::size_of_val(points.as_slice());
    let bytes = |contour: photocraft_doc::Contour| {
        let mut s = source("cmyk", 8, None);
        s.edit("Contoured glow", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            layer.effects.enabled = true;
            let Effect::DropShadow(shadow) = Effect::default_drop_shadow() else { panic!("shadow") };
            layer.effects.items.push(Effect::DropShadow(Shadow { contour: contour.clone(), ..shadow }));
            Ok(())
        })
        .unwrap();
        let used = native_gradient_projection::prepare(&s, usize::MAX).unwrap().unwrap().preparation_bytes;
        assert!(native_gradient_projection::prepare(&s, used - 1).is_err());
        used
    };
    let plain = bytes(photocraft_doc::Contour::Linear);
    let custom = bytes(photocraft_doc::Contour::Custom { name: "Custom".into(), points, corners: Vec::new() });
    assert!(custom >= plain + contour_bytes, "{custom} bytes with the contour, {plain} without");
}
