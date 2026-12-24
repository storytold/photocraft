//! Shared source fixtures for CMYK/Lab native brush capture tests (#19069, #21405).

use super::*;
use photocraft_color::{Color, ColorMode, PixelFormat, blend::BlendMode};
use photocraft_doc::{Effect, Fill, FillCache, Frame, FxCommon, GradientStyle, Layer, LayerContent, Path, ShapeLayer, ShapeStroke, Subpath, VectorMask};
use photocraft_geom::Affine;

pub(super) fn add_remaining_source(s: &mut Session, kind: &str) {
    s.edit("Remaining native source", |doc, active| {
        let color = Color::rgba(0.2, 0.3, 0.4, 1.0);
        let path = || Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)])]);
        match kind {
            "fill" | "foreign-solid" => doc.layers.push(Layer::new("Fill", LayerContent::Fill(Fill::Solid(color)))),
            "foreign-solid-cache" => {
                // Foreign colour descriptor paired with a native-mode fill cache.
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
