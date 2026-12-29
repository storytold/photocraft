//! The compose crate's hostile-input sweep: documents built so that rendering them would do
//! unbounded work. Each must render, and give the GPU compositor its stroke frames, in bounded
//! work. Add a case for each such input that is fixed.

use photocraft_color::{BlendMode, Color, ColorMode, PixelFormat, SampleType};
use photocraft_compose::{render, stroke_frame};
use photocraft_doc::{
    Artboard, ArtboardBackground, Contour, Document, Effect, FxCommon, FxPaint, Gradient, Layer, LayerContent, Rect, Shadow, StrokeFx, StrokePosition,
};
use photocraft_geom::Size;

/// The pixels a case must keep in view, with its document.
struct Case {
    name: &'static str,
    doc: Document,
    pixels: Vec<(i32, i32)>,
}

/// A group with a gradient stroke, inside an artboard, over a child with opaque pixels at (0, 0)
/// and (100000, 100000) and a distant shadow. Its stroke once sampled every tile of the
/// rectangle between the pixels, about ten billion writes (#25498).
fn two_distant_pixels() -> Case {
    let far = 100_000;
    let mut child = Layer::raster("two pixels", PixelFormat::RGBA8);
    for (x, y) in [(0, 0), (far, far)] {
        child.surface_mut().unwrap().fill_rect(Rect::from_xywh(x, y, 1, 1), &[1.0, 0.0, 0.0, 1.0]);
    }
    child.effects.items = vec![Effect::DropShadow(Shadow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        color: Color::BLACK,
        angle: 0.0,
        use_global_light: false,
        distance: 600.0,
        spread: 0.0,
        size: 0.0,
        contour: Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    })];
    let mut group = Layer::group("parent", vec![child]);
    group.effects.items = vec![Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 4.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Gradient(Gradient::default()),
        overprint: false,
        fill: Default::default(),
    })];
    let mut board = Layer::group("Artboard 1", vec![group]);
    if let LayerContent::Group(g) = &mut board.content {
        g.artboard = Some(Artboard { rect: Rect::new(0, 0, 100, 100), background: ArtboardBackground::White, preset: String::new() });
    }
    let mut doc = Document::new("two distant pixels", Size::new(100, 100), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(board);
    Case { name: "two distant pixels", doc, pixels: vec![(0, 0), (far, far)] }
}

fn cases() -> Vec<Case> {
    vec![two_distant_pixels()]
}

/// The groups in `layers` and below, each with its gradient strokes.
fn gradient_strokes(layers: &[Layer]) -> Vec<(&Layer, &StrokeFx)> {
    let mut out = Vec::new();
    for layer in layers {
        for effect in &layer.effects.items {
            if let Effect::Stroke(st) = effect
                && matches!(st.paint, FxPaint::Gradient(_))
            {
                out.push((layer, st));
            }
        }
        if let LayerContent::Group(g) = &layer.content {
            out.extend(gradient_strokes(&g.children));
        }
    }
    out
}

#[test]
fn hostile_documents_render_in_bounded_work() {
    for case in cases() {
        let doc = &case.doc;
        render(doc, doc.bounds());
        let strokes = gradient_strokes(&doc.layers);
        assert!(!strokes.is_empty(), "{}: the case has a gradient stroke to lay out", case.name);
        for (layer, st) in strokes {
            let frame = stroke_frame(doc, layer, st).unwrap_or_else(|| panic!("{}: {} has a stroke frame", case.name, layer.name));
            for &(x, y) in &case.pixels {
                assert!(frame.contains(x, y), "{}: {}'s stroke frame {frame:?} keeps ({x},{y}) in view", case.name, layer.name);
            }
        }
    }
}
