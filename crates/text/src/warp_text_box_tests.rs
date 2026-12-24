//! #32423: Warp Text on one line of point type bends its text box, not its line box. The expected ink bounds
//! were measured in the reference application. The measured font can't ship here: the bundled face stands in
//! with its cap height and depth, set to the same width.

use photocraft_color::PixelFormat;
use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, Orientation, TextRun, TextShape, TextWarp};
use photocraft_geom::Affine;

use crate::TextEngine;
use crate::render::{layout_deform, rasterize_warped, warp_box};

const TEXT: &str = "WARP TEXT";

/// The sample, its line starting at (100, 250).
fn sample(horizontal_scale: f32) -> TextLayer {
    let style = CharStyle { font_family: "Sans".into(), size_pt: 72.0, horizontal_scale, ..Default::default() };
    TextLayer { text: TEXT.into(), runs: vec![TextRun { len: TEXT.len(), style }], transform: Affine::translate(100.0, 250.0), ..Default::default() }
}

#[test]
fn warped_point_text_covers_the_measured_area() {
    let mut e = TextEngine::new();
    e.register_font_data_as(crate::type_box_tests::face(1466, -771), "Sans");
    let natural = e.layout(&sample(1.0), 72.0).lines[0].x1;
    let mut t = sample(418.0 / natural);
    let layout = e.layout(&t, 72.0);
    let measured = [
        ("warpArcLower", 50.0, true, 0.0, [100, 198, 517, 310]),
        ("warpArcUpper", -50.0, true, 0.0, [100, 198, 518, 277]),
        ("warpBulge", 50.0, true, 0.0, [100, 131, 518, 284]),
        ("warpArc", 50.0, false, 0.0, [89, -41, 510, 372]),
        ("warpArc", 0.0, true, 50.0, [99, 181, 517, 258]),
    ];
    for (style, value, horizontal, horizontal_distortion, want) in measured {
        t.warp = Some(TextWarp { style: style.into(), value, horizontal_distortion, vertical_distortion: 0.0, horizontal, ..Default::default() });
        let warp = layout_deform(&layout, &t);
        let ink = rasterize_warped(&layout, &t.transform, PixelFormat::RGBA8, t.antialias, warp.as_ref()).surface.content_bounds();
        let got = [ink.x0, ink.y0, ink.x1, ink.y1];
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 3), "{style}: {got:?}, measured {want:?}");
    }

    // Only one horizontal line of point type was measured. Anything else still bends over its lines.
    let paragraph = TextLayer { shape: TextShape::Box { x: 0.0, y: 0.0, width: 2000.0, height: 200.0 }, ..sample(1.0) };
    let vertical = TextLayer { orientation: Orientation::Vertical, ..sample(1.0) };
    let two_lines = TextLayer { text: "WARP\nTEXT".into(), ..sample(1.0) };
    for t in [paragraph, vertical, two_lines] {
        let layout = e.layout(&t, 72.0);
        assert_eq!(warp_box(&layout, &t), layout.bounds(), "{:?} {:?}", t.shape, t.orientation);
    }
}
