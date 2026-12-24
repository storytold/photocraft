//! #25515: a solid colour fill's drop shadow is cast from past the canvas too, as if the fill went
//! on there, while its other effects take the canvas border as its edge (#16209).

use photocraft_color::{BlendMode, Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::effects::{Contour, Shadow};
use photocraft_doc::{Document, Effect, Fill, FillCache, FxCommon, FxPaint, Layer, LayerContent, LayerMask, Rect, Size, StrokeFx, StrokePosition};
use photocraft_raster::Surface;

const FILL: Color = Color::rgb(0.0, 1.0, 0.0);
const SHADOW: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const STROKE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// A fill masked to a bar from 40 px past the left canvas border to 40 px inside it, with a hard
/// red shadow 14 px down and to the right.
fn shadowed_bar(fill: Fill) -> Layer {
    let mut layer = Layer::new("fill", LayerContent::Fill(fill));
    let mut mask = LayerMask::reveal_all();
    mask.surface = Surface::with_default(PixelFormat::GRAY8, &[0.0]);
    mask.surface.fill_rect(Rect::new(-40, 20, 40, 50), &[1.0]);
    layer.mask = Some(mask);
    layer.effects.items.push(Effect::DropShadow(Shadow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        color: Color::rgb(1.0, 0.0, 0.0),
        angle: 135.0,
        use_global_light: false,
        distance: 20.0,
        spread: 0.0,
        size: 0.0,
        contour: Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    }));
    layer
}

/// `layer` with the pixels a PSD stores for its fill, which end at the canvas.
fn stored(mut layer: Layer, pixels: Option<Rect>) -> Layer {
    let LayerContent::Fill(fill) = &layer.content else { panic!("not a fill layer") };
    let mut surface = Surface::new(PixelFormat::RGBA8);
    if let Some(rect) = pixels {
        surface.fill_rect(rect, &[0.0, 1.0, 0.0, 1.0]);
    }
    layer.fill_cache = Some(FillCache { fill: fill.clone(), surface });
    layer
}

fn inside_stroke() -> Effect {
    Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 6.0,
        position: StrokePosition::Inside,
        paint: FxPaint::Color(Color::rgb(0.0, 0.0, 1.0)),
        overprint: false,
        fill: Default::default(),
    })
}

fn render(layer: Layer) -> impl Fn(i32, i32) -> [f32; 4] {
    let mut doc = Document::new("t", Size::new(120, 90), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(layer);
    let out = photocraft_compose::render(&doc, doc.bounds());
    move |x, y| out.get(x, y)
}

#[test]
fn a_solid_fills_shadow_goes_on_along_the_canvas_edge() {
    let bar = || shadowed_bar(Fill::Solid(FILL));
    for (what, layer) in [("made in the app", bar()), ("read from a PSD", stored(bar(), Some(Rect::new(0, 20, 40, 50))))] {
        let at = render(layer);
        assert_eq!(at(30, 57), SHADOW, "{what}: cast from inside the canvas");
        assert_eq!(at(3, 57), SHADOW, "{what}: cast from past the canvas");
        assert_eq!(at(60, 57)[3], 0.0, "{what}: the mask hides the fill there");
    }
}

/// The stored pixels of a fill that could not be read are empty: the layer casts nothing.
#[test]
fn an_unreadable_fill_casts_no_shadow_from_past_the_canvas() {
    let at = render(stored(shadowed_bar(Fill::Solid(FILL)), None));
    assert_eq!(at(3, 57)[3], 0.0);
}

/// The stroke's shape still ends at the canvas, also for a group around the shadowed fill, whose
/// shape holds the fill's shadow.
#[test]
fn an_inside_stroke_still_frames_a_shadowed_fill_at_the_canvas_border() {
    let mut layer = shadowed_bar(Fill::Solid(FILL));
    layer.effects.items.push(inside_stroke());
    let mut group = Layer::group("group", vec![shadowed_bar(Fill::Solid(FILL))]);
    group.effects.items.push(inside_stroke());
    for (what, layer) in [("fill", layer), ("group", group)] {
        let at = render(layer);
        assert_eq!(at(2, 35), STROKE, "{what}: along the canvas border");
        assert_eq!(at(15, 35), [0.0, 1.0, 0.0, 1.0], "{what}: further in");
    }
}
