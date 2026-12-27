//! #19069: staged native support must preserve existing captures for the other source graphs.

use super::define_brush_native_gray_tests::{capture, source};
use super::*;
use craft_cms::{Builtin, Intent, TransformOptions};
use photocraft_color::{Color, ColorMode, PixelFormat, blend::BlendMode};
use photocraft_doc::{Effect, Fill, FillCache, Frame, FxCommon, GradientStyle, Layer, LayerContent, Path, ShapeLayer, ShapeStroke, Subpath, VectorMask};
use photocraft_geom::Affine;

fn legacy_density(s: &Session) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    let source = crate::color_cmds::working_profile(ColorMode::Rgb);
    let options = TransformOptions { intent: Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    let gray = craft_cms::cached(&source, Builtin::SGray.profile(), options).unwrap();
    let mut density = Vec::new();
    photocraft_compose::try_render_bands(doc, doc.bounds(), 0, |band| {
        for pixel in &band.px {
            let white = [pixel[0], pixel[1], pixel[2]].map(|v| v * pixel[3] + 1.0 - pixel[3]);
            let mut converted = [0.0; 16];
            gray.eval(&white, &mut converted).unwrap();
            density.push((1.0 - converted[0]).clamp(0.0, 1.0));
        }
        Ok::<_, ()>(())
    })
    .unwrap();
    let (brush, _, _) = sampled_brush("legacy capture oracle", &density, 8, 8).unwrap();
    let TipShape::Sampled(tip) = &*brush.tip else { panic!("expected sampled legacy tip") };
    (0..tip.height).flat_map(|y| (0..tip.width).map(move |x| tip.get(x, y))).collect()
}

pub(super) fn add_remaining_source(s: &mut Session, kind: &str) {
    s.edit("Remaining native source", |doc, active| {
        let color = Color::rgba(0.2, 0.3, 0.4, 1.0);
        let path = || Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)])]);
        match kind {
            "fill" | "foreign-solid" => doc.layers.push(Layer::new("Fill", LayerContent::Fill(Fill::Solid(color)))),
            "foreign-solid-cache" => {
                // The native cache format does not make its foreign colour descriptor eligible.
                let fill = Fill::Solid(Color::rgba(0.2, 0.3, 0.4, 0.8));
                let mut layer = Layer::new("Foreign solid cache", LayerContent::Fill(fill.clone()));
                let mut cached = Surface::new(doc.pixel_format());
                let pixels = if doc.mode == ColorMode::Cmyk { vec![0.2, 0.6, 0.3, 0.1, 0.3] } else { vec![0.4, 0.5, 0.6, 0.3] };
                cached.fill_rect(doc.bounds(), &pixels);
                layer.fill_cache = Some(FillCache { fill, surface: cached });
                doc.layers.push(layer);
            }
            "custom-artboard" => {
                let mut board = Layer::group("Custom artboard", Vec::new());
                let LayerContent::Group(group) = &mut board.content else { panic!("group") };
                let mut artboard = photocraft_doc::Artboard::new(doc.bounds());
                artboard.background = photocraft_doc::ArtboardBackground::Custom(Color::rgb(1.0, 0.0, 0.0));
                group.artboard = Some(artboard);
                doc.layers.push(board);
            }
            "gradient" => doc.layers.push(Layer::new(
                "Gradient",
                LayerContent::Fill(Fill::gradient(vec![(0.0, color), (1.0, Color::rgb(0.5, 0.6, 0.7))], 0.0, 100.0, GradientStyle::Linear, false)),
            )),
            "pattern" => {
                let mut tile = Surface::new(PixelFormat::RGBA8);
                tile.fill_rect(Rect::new(0, 0, 2, 2), &[0.15, 0.25, 0.35, 1.0]);
                tile.fill_rect(Rect::new(1, 0, 2, 2), &[0.75, 0.65, 0.55, 1.0]);
                let pattern = photocraft_doc::Pattern::new("Synthetic stripes", tile, 2, 2);
                let fill = Fill::Pattern { name: pattern.name.clone(), id: pattern.id.clone(), scale: 100.0, angle: 0.0, link: true, phase: (0.0, 0.0) };
                doc.patterns.push(pattern);
                doc.layers.push(Layer::new("Pattern", LayerContent::Fill(fill)));
            }
            "effect" => {
                let layer = doc.layer_mut(active.unwrap()).unwrap();
                layer.effects.enabled = true;
                layer.effects.items.push(Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 0.6), color });
            }
            "shape" | "shape-stroked" => {
                let cache = doc.layer(active.unwrap()).unwrap().surface().unwrap().clone();
                let shape = ShapeLayer {
                    path: path(),
                    fill: Some(Fill::Solid(color)),
                    stroke: (kind == "shape-stroked").then(ShapeStroke::default),
                    cache: Some(cache),
                    ..Default::default()
                };
                doc.layers.push(Layer::new("Shape", LayerContent::Shape(shape)));
                if kind == "shape-stroked" {
                    let mut clipped = Layer::raster("Clipped", doc.pixel_format());
                    clipped.clipped = true;
                    let pixel = if doc.mode == ColorMode::Cmyk { vec![0.2, 0.3, 0.4, 0.1, 0.4] } else { vec![0.4, 0.5, 0.6, 0.4] };
                    clipped.surface_mut().unwrap().fill_rect(doc.bounds(), &pixel);
                    doc.layers.push(clipped);
                }
            }
            "frame" | "frame-stroked" => {
                let path = Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)])]);
                doc.layer_mut(active.unwrap()).unwrap().frame =
                    Some(Box::new(Frame { path, transform: Affine::scale(8.0), stroke: (kind == "frame-stroked").then(ShapeStroke::default) }));
            }
            "group-frame" => {
                let cache = doc.layer(active.unwrap()).unwrap().surface().unwrap().clone();
                let mut child = Layer::raster("Frame child", doc.pixel_format());
                *child.surface_mut().unwrap() = cache;
                let mut group = Layer::group("Group frame", vec![child]);
                group.vector_mask = Some(VectorMask::new(path()));
                if let LayerContent::Group(g) = &mut group.content {
                    g.frame_stroke = Some(ShapeStroke::default());
                }
                doc.layers.push(group);
            }
            "mixed-cache" => {
                let mut layer = Layer::raster("RGB cache", PixelFormat::new(ColorMode::Rgb, doc.depth, true));
                layer.surface_mut().unwrap().fill_rect(doc.bounds(), &[0.2, 0.3, 0.4, 0.6]);
                doc.layers.push(layer);
            }
            _ => panic!("unknown fixture kind"),
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn remaining_native_sources_keep_the_exact_legacy_capture_instead_of_new_errors() {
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
                        let mut s = source(mode, depth, None);
                        assert!(photocraft_compose::gray_bands::supports(&s.active().unwrap().doc));
                        add_remaining_source(&mut s, kind);
                        assert!(!photocraft_compose::gray_bands::supports(&s.active().unwrap().doc));
                        s.execute("edit.colorSettings", json!({"workingGray":gray.id(),"intent":"absolute","bpc":false})).unwrap();
                        let expected = legacy_density(&s);
                        if kind == "pattern" {
                            assert_eq!(s.active().unwrap().doc.patterns.len(), 1);
                            assert!(expected.windows(2).any(|pair| (pair[0] - pair[1]).abs() > 1.0 / 255.0), "resolvable pattern must visibly vary");
                        }
                        let actual = capture(&mut s, command);
                        assert_eq!(actual.len(), expected.len(), "{command}, {mode}, {depth}, {kind}, {gray:?}");
                        assert!(actual.iter().zip(expected).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0), "{command}, {mode}, {depth}, {kind}, {gray:?}");
                    }
                }
            }
        }
    }
}
