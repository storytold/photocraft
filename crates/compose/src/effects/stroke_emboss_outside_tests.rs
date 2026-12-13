//! #24006: Stroke Emboss with an Outside stroke embosses outward from the shape's own edge
//! across the stroke (an Outer Bevel of the shape masked to the band), not inward from the
//! stroke's outer edge. With light from above (angle 90), the top of the band is lit strongest
//! next to the shape and fades outward; the old combined-outline Inner Bevel lit the band's
//! outer edge instead.

use super::{Bevel, BevelStyle, BevelTechnique, Contour, Effect};
use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::{Document, FxCommon, FxPaint, Layer, StrokeFx, StrokePosition};
use photocraft_geom::{Rect, Size};

fn render() -> impl Fn(i32, i32) -> [f32; 4] {
    let mut doc = Document::new("Stroke emboss", Size::new(120, 120), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Square", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::new(40, 40, 80, 80), &[0.5, 0.5, 0.5, 1.0]);
    layer.effects.items.push(Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 10.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Color(Color::rgb(0.25, 0.5, 0.75)),
        overprint: false,
    }));
    layer.effects.items.push(Effect::BevelEmboss(Bevel {
        enabled: true,
        style: BevelStyle::StrokeEmboss,
        technique: BevelTechnique::Smooth,
        depth: 1.0,
        up: true,
        size: 5.0,
        soften: 0.0,
        angle: 90.0,
        altitude: 30.0,
        use_global_light: false,
        gloss_contour: Contour::Linear,
        gloss_anti_alias: false,
        highlight: FxCommon::new(BlendMode::Normal, 1.0),
        highlight_color: Color::WHITE,
        shadow: FxCommon::new(BlendMode::Normal, 1.0),
        shadow_color: Color::BLACK,
        contour: None,
        texture: None,
    }));
    doc.layers.push(layer);
    let image = crate::flatten(&doc);
    move |x, y| image.get(x, y)
}

#[test]
fn an_outside_stroke_emboss_fades_outward_from_the_shape_edge() {
    let px = render();
    let lum = |x: i32, y: i32| {
        let c = px(x, y);
        c[0] + c[1] + c[2]
    };
    // Top side (light from above): next to the shape's edge is lit strongest, fading outward.
    let near = lum(60, 38);
    let far = lum(60, 34);
    assert!(near > far + 0.05, "top of the stroke band fades outward from the shape: near {near} vs far {far}");
    // Bottom side is shaded: next to the shape is darkest there.
    let near_b = lum(60, 81);
    let far_b = lum(60, 85);
    assert!(near_b < far_b - 0.05, "bottom of the band shades from the shape outward: near {near_b} vs far {far_b}");
}
