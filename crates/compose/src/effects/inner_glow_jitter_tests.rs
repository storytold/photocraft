//! #14925 - Inner Glow's Jitter scatters a gradient glow's colours per pixel.
//!
//! The issue's test document: 400 x 300 px, RGB 8 bit, white Background, an orange (255, 128, 0)
//! pixel layer covering x 100..299, y 75..224. Inner Glow Normal 100 %, red to blue, Softer,
//! Edge, Size 10, Range 50 %. Without Jitter the reference application paints one colour along
//! row y 75 (the shape's top row); Jitter 50 and 100 scatter it, and the interior stays at the
//! right stop. A solid-colour glow is the same at every Jitter.

use super::{Contour, Effect, FxPaint, Glow, GlowSource, GlowTechnique, Gradient, GradientStyle};
use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::{Document, FxCommon, Layer, adjust::CurvePoint};
use photocraft_geom::{Rect, Size};

fn red_to_blue() -> FxPaint {
    gradient(Color::rgb(0.0, 0.0, 1.0), vec![])
}

/// A gradient from red to `end`, with `opacity_stops`.
fn gradient(end: Color, opacity_stops: Vec<(f32, f32)>) -> FxPaint {
    FxPaint::Gradient(Gradient {
        stops: vec![(0.0, Color::rgb(1.0, 0.0, 0.0)), (1.0, end)],
        opacity_stops,
        style: GradientStyle::Linear,
        angle: 90.0,
        scale: 1.0,
        reverse: false,
        align: true,
        offset: (0.0, 0.0),
    })
}

fn inner_glow(paint: FxPaint, jitter: f32) -> Glow {
    Glow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        paint,
        technique: GlowTechnique::Softer,
        spread: 0.0,
        size: 10.0,
        contour: Contour::Linear,
        anti_alias: false,
        range: 0.5,
        jitter,
        noise: 0.0,
        source: GlowSource::Edge,
        interpolation: None,
    }
}

/// The flattened document as 8-bit RGB, row by row.
fn render(glow: Glow) -> Vec<[u8; 3]> {
    let mut doc = Document::new("Inner glow jitter", Size::new(400, 300), ColorMode::Rgb, SampleType::U8);
    let mut background = Layer::raster("Background", doc.pixel_format());
    background.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 400, 300), &[1.0, 1.0, 1.0, 1.0]);
    doc.layers.push(background);
    let mut shape = Layer::raster("Shape", doc.pixel_format());
    shape.surface_mut().unwrap().fill_rect(Rect::new(100, 75, 300, 225), &[1.0, 128.0 / 255.0, 0.0, 1.0]);
    shape.effects.items.push(Effect::InnerGlow(glow));
    doc.layers.push(shape);
    let image = crate::flatten(&doc);
    let mut out = Vec::with_capacity(400 * 300);
    for y in 0..300 {
        for x in 0..400 {
            let p = image.get(x, y);
            out.push([0, 1, 2].map(|c| (p[c].clamp(0.0, 1.0) * 255.0).round() as u8));
        }
    }
    out
}

fn row(image: &[[u8; 3]], y: usize) -> &[[u8; 3]] {
    &image[y * 400..(y + 1) * 400]
}

/// The shape's interior, well past the glow's 10 px reach.
fn interior(image: &[[u8; 3]]) -> Vec<[u8; 3]> {
    (100..200).flat_map(|y| row(image, y)[130..270].to_vec()).collect()
}

/// Done when: Jitter 50 and 100 scatter row y 75 (at least a third of x 110..289 differ from
/// the colour without Jitter), the interior stays the right stop, and the same settings render
/// the same twice.
#[test]
fn jitter_scatters_a_gradient_inner_glow_and_keeps_the_interior() {
    let plain = render(inner_glow(red_to_blue(), 0.0));
    let flat = row(&plain, 75)[110];
    assert!(row(&plain, 75)[110..290].iter().all(|p| *p == flat), "without Jitter row y 75 is one colour");
    let inside = interior(&plain);
    assert!(inside.iter().all(|p| p[2] > p[0] && p[2] > p[1]), "without Jitter the interior is the right (blue) stop");
    for jitter in [0.5, 1.0] {
        let image = render(inner_glow(red_to_blue(), jitter));
        let moved = row(&image, 75)[110..290].iter().filter(|p| **p != flat).count();
        assert!(moved >= 60, "Jitter {jitter}: only {moved} of 180 pixels on row y 75 changed");
        assert!(interior(&image) == inside, "Jitter {jitter}: the interior moved off the right stop");
        assert!(image == render(inner_glow(red_to_blue(), jitter)), "Jitter {jitter}: a second render differs");
    }
}

/// Done when: with a solid colour, Jitter 100 is pixel-identical to Jitter 0.
#[test]
fn jitter_leaves_a_solid_inner_glow_alone() {
    let red = || FxPaint::Color(Color::rgb(1.0, 0.0, 0.0));
    assert!(render(inner_glow(red(), 1.0)) == render(inner_glow(red(), 0.0)));
}

/// Jitter moves a gradient's colours, not its opacity: a red glow that fades through its
/// opacity stops is the same at Jitter 100 as at Jitter 0.
#[test]
fn jitter_leaves_an_inner_gradients_opacity_alone() {
    let fading_red = || gradient(Color::rgb(1.0, 0.0, 0.0), vec![(0.0, 1.0), (1.0, 0.0)]);
    assert!(render(inner_glow(fading_red(), 1.0)) == render(inner_glow(fading_red(), 0.0)));
}

/// Jitter with another blend mode, Choke, Noise, a custom contour, the Precise technique or the
/// Center source was not measured, so those glows keep painting without scatter: Jitter 100 matches Jitter 0.
#[test]
fn unmeasured_inner_glow_combinations_ignore_jitter() {
    let base = || inner_glow(red_to_blue(), 1.0);
    let cone = Contour::Custom {
        name: "Cone".into(),
        points: [(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)].map(|(input, output)| CurvePoint { input, output }).to_vec(),
        corners: vec![],
    };
    let cases = [
        ("Screen", Glow { common: FxCommon::new(BlendMode::Screen, 1.0), ..base() }),
        ("Choke 20", Glow { spread: 0.2, ..base() }),
        ("Noise 20", Glow { noise: 0.2, ..base() }),
        ("a custom contour", Glow { contour: cone, ..base() }),
        ("Precise", Glow { technique: GlowTechnique::Precise, ..base() }),
        ("Center", Glow { source: GlowSource::Center, ..base() }),
    ];
    for (name, glow) in cases {
        let unjittered = Glow { jitter: 0.0, ..glow.clone() };
        assert!(render(glow) == render(unjittered), "{name}: Jitter 100 changed the image");
    }
}
