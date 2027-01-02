//! Linear gradients on opened drawings: where they start and end, and how they go on past that.

use super::*;

/// A drawing with one `shape`, painted with the linear gradient `#g` that has `attrs`.
fn drawing(attrs: &str, shape: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="120">
          <defs><linearGradient id="g" {attrs}><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>
          {shape}
        </svg>"##
    )
}

/// Opens `svg` and compares its layers with the drawing itself, inside `interior`: the edges are
/// left out because the two path renderers cover them differently. A shape layer starts and ends
/// its gradient on whole pixels, so `tolerance` is what a pixel or two of the ramp makes.
fn open_like_the_drawing(svg: &str, interior: Rect, tolerance: f32) -> ImportResult {
    let opened = import_svg("gradient.svg", svg.as_bytes()).unwrap();
    let expected = rasterize(svg.as_bytes(), 1.0).unwrap();
    let actual = photocraft_compose::flatten(&opened.document);
    for y in interior.y0..interior.y1 {
        for x in interior.x0..interior.x1 {
            let (a, e) = (actual.get(x, y), expected.get(x, y));
            assert!(a.iter().zip(e).all(|(a, e)| (a - e).abs() <= tolerance), "({x}, {y}): {a:?} instead of {e:?}\n{svg}");
        }
    }
    opened
}

fn is_shape(opened: &ImportResult) -> bool {
    matches!(opened.document.layers.first().map(|l| &l.content), Some(LayerContent::Shape(_)))
}

const SQUARE: &str = r##"<rect x="20" y="10" width="100" height="100" fill="url(#g)"/>"##;
const SQUARE_INTERIOR: Rect = Rect { x0: 21, y0: 11, x1: 119, y1: 109 };

#[test]
fn a_reflected_gradient_runs_back_and_forth_across_the_shape() {
    let opened = open_like_the_drawing(&drawing(r#"x2="0.25" spreadMethod="reflect""#, SQUARE), SQUARE_INTERIOR, 0.02);
    // Red, blue, red, blue, red: at the left edge, each quarter and the right edge.
    let flat = photocraft_compose::flatten(&opened.document);
    for (x, red) in [(21, true), (45, false), (70, true), (95, false), (118, true)] {
        let [r, _, b, _] = flat.get(x, 60);
        assert!(if red { r > 0.9 && b < 0.1 } else { b > 0.9 && r < 0.1 }, "at {x}: red {r}, blue {b}");
    }
    assert!(!is_shape(&opened));
    assert!(opened.warnings.iter().any(|w| w.contains("not editable")), "{:?}", opened.warnings);
}

#[test]
fn a_repeated_gradient_starts_over_across_the_shape() {
    let opened = open_like_the_drawing(&drawing(r#"x1="0.3" x2="0.5" y2="0.1" spreadMethod="repeat""#, SQUARE), SQUARE_INTERIOR, 0.02);
    assert!(!is_shape(&opened));
    assert!(opened.warnings.iter().any(|w| w.contains("not editable")), "{:?}", opened.warnings);
}

#[test]
fn a_gradient_over_part_of_a_shape_keeps_its_start_and_end_and_stays_editable() {
    let wide = r##"<rect x="10" y="30" width="180" height="60" fill="url(#g)"/>"##;
    let wide_interior = Rect::new(11, 31, 189, 89);
    let line = r##"<path d="M20 60 H180" fill="none" stroke="url(#g)" stroke-width="30"/>"##;
    // The ramp covers the square exactly, though the upright box around the turned square is wider.
    let turned = r##"<rect x="70" y="30" width="60" height="60" fill="url(#g)" transform="rotate(45 100 60)"/>"##;
    // The curve reaches x = 115, its handles x = 140.
    let curve = r##"<path d="M40 20 C140 20 140 100 40 100 Z" fill="url(#g)"/>"##;
    for (attrs, shape, interior) in [
        (r#"x2="0.25""#, SQUARE, SQUARE_INTERIOR),
        (r#"x1="0.8" y1="0.7" x2="0.3" y2="0.2""#, SQUARE, SQUARE_INTERIOR),
        // The ends lie outside the shape.
        (r#"x1="-0.5" x2="2""#, SQUARE, SQUARE_INTERIOR),
        // A diagonal in object units: its bands follow the other diagonal of the wide shape.
        (r#"x2="1" y2="1""#, wide, wide_interior),
        (r#"gradientUnits="userSpaceOnUse" x1="40" y1="20" x2="90" y2="70" gradientTransform="skewX(20)""#, wide, wide_interior),
        (r#"gradientUnits="userSpaceOnUse" x1="60" y1="0" x2="120" y2="0""#, line, Rect::new(21, 46, 179, 74)),
        // Spreading past the ends never shows here.
        (r#"spreadMethod="reflect""#, SQUARE, SQUARE_INTERIOR),
        (r#"spreadMethod="reflect""#, turned, Rect::new(81, 41, 119, 79)),
        (r#"spreadMethod="reflect""#, curve, Rect::new(42, 46, 100, 74)),
    ] {
        let opened = open_like_the_drawing(&drawing(attrs, shape), interior, 0.06);
        assert!(is_shape(&opened), "{attrs}");
        assert!(opened.warnings.is_empty(), "{attrs}: {:?}", opened.warnings);
    }
}

#[test]
fn a_short_slanted_ramp_across_a_long_shape_is_not_turned() {
    let strip = r##"<rect y="50" width="200" height="6" fill="url(#g)"/>"##;
    let opened = open_like_the_drawing(&drawing(r#"x2="1" y2="1""#, strip), Rect::new(1, 51, 199, 55), 0.02);
    assert!(!is_shape(&opened));
}

#[test]
fn a_ramp_of_a_pixel_or_two_that_the_renderer_would_turn_is_not_left_to_it() {
    // The ends (100, 100) and (101, 100.6) snap to (100, 100) and (101, 100): the renderer would
    // draw the edge upright at x = 100, where the drawing has it slanted across the top near x = 161.
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
      <defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="100" y1="100" x2="101" y2="100.6"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>
      <rect width="200" height="200" fill="url(#g)"/>
    </svg>"##;
    let opened = open_like_the_drawing(svg, Rect::new(1, 1, 199, 199), 0.02);
    assert!(!is_shape(&opened));
    assert!(opened.warnings.iter().any(|w| w.contains("not editable")), "{:?}", opened.warnings);
}

#[test]
fn a_ramp_of_a_pixel_or_two_that_the_renderer_keeps_in_place_stays_editable() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
      <defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="100" y1="100" x2="101" y2="100"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>
      <rect width="200" height="200" fill="url(#g)"/>
    </svg>"##;
    let opened = import_svg("gradient.svg", svg.as_bytes()).unwrap();
    assert!(is_shape(&opened));
    assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
}

#[test]
fn shapes_taken_for_their_geometry_keep_a_gradient_that_would_be_rasterised() {
    let reflected = drawing(r#"x2="0.25" spreadMethod="reflect""#, SQUARE);
    let thin_bar = drawing(r#"x2="1" y2="1""#, r##"<rect y="50" width="200" height="6" fill="url(#g)"/>"##);
    for svg in [reflected, thin_bar] {
        let opened = import_svg_bounded_shapes("gradient.svg", svg.as_bytes(), 24_000_000).unwrap();
        assert!(is_shape(&opened), "{svg}");
        assert_eq!(opened.document.layers.len(), 1);
        assert!(opened.warnings.iter().any(|w| w.contains("approximated")), "{:?}", opened.warnings);
        assert!(!opened.warnings.iter().any(|w| w.contains("not editable")), "{:?}", opened.warnings);
    }
}

#[test]
fn a_repeated_gradient_too_large_to_rasterise_is_still_drawn() {
    let svg = drawing(r#"x2="0.25" spreadMethod="reflect""#, SQUARE);
    let opened = import_parsed_with_budget("gradient.svg", parse(svg.as_bytes()).unwrap(), MAX_GROUP_DEPTH, 1).unwrap();
    assert!(!is_shape(&opened));
    assert!(opened.warnings.iter().any(|w| w.contains("opened as one pixel layer")), "{:?}", opened.warnings);
}

#[test]
fn a_rasterised_shape_keeps_the_whole_stroke() {
    let shape = r##"<rect x="40" y="30" width="100" height="60" fill="url(#g)" stroke="#00ff00" stroke-width="20"/>"##;
    // The stroke reaches ten pixels past the outline.
    let opened = open_like_the_drawing(&drawing(r#"x2="0.25" spreadMethod="reflect""#, shape), Rect::new(31, 21, 149, 99), 0.02);
    assert!(!is_shape(&opened));
}

#[test]
fn a_repeated_gradient_that_ends_just_inside_a_long_shape_still_starts_over() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="4000" height="8">
      <defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="3997" spreadMethod="repeat"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>
      <rect width="4000" height="8" fill="url(#g)"/>
    </svg>"##;
    let opened = open_like_the_drawing(svg, Rect::new(3990, 1, 3999, 7), 0.02);
    assert!(!is_shape(&opened));
}

#[test]
fn a_stroked_gradient_is_not_rasterised_where_its_cache_would_be_left_out() {
    // The stroke reaches ten pixels past the outline, so the box the pixels are drawn over starts
    // in the second tile column; the cache box, widened by the whole width, starts in the first.
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="600" height="64">
      <defs><linearGradient id="g" x2="0.25" spreadMethod="reflect"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>
      <rect x="270" y="30" width="20" height="20" fill="url(#g)" stroke="#00ff00" stroke-width="20"/>
    </svg>"##;
    let parsed = parse(svg.as_bytes()).unwrap();
    let document = Document::new("gradient.svg", Size::new(600, 64), ColorMode::Rgb, SampleType::U8);
    let fmt = document.pixel_format();
    // Room for one tile column but not for two.
    let tile = (photocraft_geom::TILE_SIZE as u64).pow(2) * fmt.bytes_per_pixel() as u64;
    let pixel_budget = tile * 3 / 2;
    let mut conv = Conv {
        fmt,
        canvas: document.bounds(),
        global: tiny_skia::Transform::identity(),
        at_max_side: None,
        max_group_depth: None,
        warnings: Vec::new(),
        noted: Vec::new(),
        content_omitted: false,
        counts: [0; 4],
        pixel_budget,
        retained_pixel_bytes: 0,
        shape_pixel_bytes: 0,
        editable_gradients: false,
        shapes_required: false,
        scanned_shape_pixels: 0,
    };
    let layers = conv.convert_children(parsed.tree.root().children(), 0, 0, parsed.tree.root().abs_transform());
    assert!(matches!(layers.as_slice(), [Layer { content: LayerContent::Shape(shape), .. }] if shape.cache.is_none()), "{:?}", conv.warnings);
    assert!(!conv.content_omitted);
    assert_eq!((conv.pixel_budget, conv.retained_pixel_bytes), (pixel_budget, 0));
}
