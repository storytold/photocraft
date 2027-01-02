//! #31736: an SVG opens at its own size up to 32000 px a side; placed and pasted drawings keep the limit of 16384 px.

use super::*;

/// A small square in the corner of a `width` x `height` drawing.
fn drawing(width: &str, height: &str) -> Vec<u8> {
    format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"><rect width="40" height="40" fill="#ff0000"/></svg>"##).into_bytes()
}

fn opened(width: &str, height: &str, svg_unit_pixels: bool) -> ImportResult {
    import_svg_with_options("size.svg", &drawing(width, height), &ImportOptions { svg_unit_pixels, ..Default::default() }).unwrap()
}

fn scaled_down(result: &ImportResult) -> bool {
    result.warnings.iter().any(|w| w.contains("scaled down"))
}

#[test]
fn a_drawing_opens_at_its_own_size_up_to_32000_px() {
    for (width, height, size, warned) in [
        ("16384", "100", (16_384, 100), false),
        ("20000", "12000", (20_000, 12_000), false),
        ("300", "32000", (300, 32_000), false),
        ("32001", "100", (32_000, 100), true),
        ("64000", "32000", (32_000, 16_000), true),
        ("20000", "80000", (8_000, 32_000), true),
        // Physical units open at 72 px to the inch.
        ("300in", "100in", (21_600, 7_200), false),
        ("500in", "100in", (32_000, 6_400), true),
    ] {
        let result = opened(width, height, false);
        assert_eq!((result.document.size.width, result.document.size.height), size, "{width} x {height}");
        assert_eq!(scaled_down(&result), warned, "{width} x {height}: {:?}", result.warnings);
        assert_eq!(result.warnings.iter().any(|w| w.contains("fit 32000 px")), warned);
    }
}

#[test]
fn placed_and_pasted_drawings_keep_their_limit() {
    let placed = opened("20000", "12000", true);
    assert_eq!(placed.document.size, Size::new(16_384, 9_830));
    assert!(scaled_down(&placed));
    let bytes = drawing("20000", "1000");
    let pasted = import_svg_bounded("size.svg", &bytes, MAX_RASTER_PIXELS).unwrap().document;
    assert_eq!(pasted.size, Size::new(16_384, 819));
    assert_eq!(bounded_canvas_bounds(&bytes, MAX_RASTER_PIXELS).unwrap(), pasted.bounds());
    let contents = import_svg_bounded_images_strict("size.svg", &bytes, MAX_RASTER_PIXELS).unwrap().document;
    assert_eq!(contents.size, pasted.size);
}

/// What does not fit above 16384 px opens as it did before: with every element, at 16384 px.
#[test]
fn a_drawing_that_needs_too_much_at_its_own_size_opens_at_16384_px() {
    let page_sized = r##"<rect width="20000" height="1400" fill="#00ff00"/>"##;
    let masked = format!(r##"<mask id="m"><rect width="20000" height="1400" fill="#fff"/></mask><g mask="url(#m)">{page_sized}</g>"##);
    let many = page_sized.repeat(MAX_NODES + 1);
    let costly = format!(
        r##"<filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="20000" height="1400"><feTurbulence baseFrequency="0.1" numOctaves="4"/></filter>{page_sized}<g filter="url(#f)"><rect width="1" height="1"/></g>"##
    );
    for (name, content) in [("masked", &masked), ("many", &many), ("filter", &costly)] {
        let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="1400">{content}</svg>"##);
        let result = import_svg_with_options("size.svg", svg.as_bytes(), &ImportOptions::default()).unwrap();
        assert_eq!(result.document.size, Size::new(16_384, 1_147), "{name}: {:?}", result.warnings);
        let pixel = photocraft_compose::render(&result.document, Rect::new(9_000, 700, 9_001, 701)).get(9_000, 700);
        assert!(pixel[3] > 0.0, "{name}: {:?}", result.warnings);
        assert!(result.warnings.iter().any(|w| w.contains("16384")), "{name}: {:?}", result.warnings);
    }
}

/// A drawing that falls back names the size it was brought down to, not the 32000 px that were tried first, and the reason.
#[test]
fn the_warnings_of_a_drawing_that_falls_back_are_about_its_size() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="64000" height="5600"><mask id="m"><rect width="64000" height="5600" fill="#fff"/></mask>
      <g mask="url(#m)"><rect width="64000" height="5600" fill="#00ff00"/></g></svg>"##;
    let result = import_svg_with_options("size.svg", svg.as_bytes(), &ImportOptions::default()).unwrap();
    assert_eq!(result.document.size, Size::new(16_384, 1_434));
    assert_eq!(
        result.warnings,
        [
            "SVG: the 64000 × 5600 px drawing was scaled down to fit 16384 px",
            "SVG: a group with a mask was rasterised, so it is not editable as shapes",
            "SVG: opened at 16384 × 1434 px, because parts of it are too large to open at a larger size",
        ]
    );
}

/// A smart object measures its SVG at 16384 px at most, so the document it is opened from keeps that size.
#[test]
fn a_smart_objects_document_keeps_its_limit() {
    let opts = ImportOptions { svg_smart_object: true, ..Default::default() };
    let result = import_svg_with_options("size.svg", &drawing("20000", "1000"), &opts).unwrap();
    assert_eq!(result.document.size, Size::new(16_384, 819));
}

/// A short file that asks for a huge canvas full of shapes stays within the memory limit, and still shows its shapes.
#[test]
fn a_huge_canvas_of_full_size_shapes_stays_within_the_limit() {
    let rects = r##"<rect width="999999" height="999999" fill="#0000ff"/>"##.repeat(400);
    let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="999999" height="999999">{rects}</svg>"##);
    let parsed = parse(svg.as_bytes()).unwrap();
    let budget = 128 << 20;
    let result = import_parsed_with_budget("size.svg", parsed, MAX_GROUP_DEPTH, budget).unwrap();
    let kept: u64 =
        result.document.layers.iter().filter_map(Layer::surface).map(|s| photocraft_raster::stored_tiles_bytes(s.tile_count() as u64, &s.format())).sum();
    assert!(kept > 0 && kept <= budget, "{kept} bytes at {:?}", result.document.size);
    assert_eq!(result.document.size, Size::new(4_096, 4_096), "{:?}", result.warnings);
}

/// A gradient that repeats is exact only as pixels: where the shape is too large for that above 16384 px and not at
/// 16384 px, the drawing opens as it did before. Where neither has room, or the shape is off the canvas, it keeps its size.
#[test]
fn a_repeated_gradient_is_not_approximated_to_open_larger() {
    for (page_height, x, width, height, size, approximated) in [
        (1_400, 0, "20000", "1400", (16_384, 1_147), false),
        (12_000, 0, "20000", "12000", (20_000, 12_000), true),
        (1_400, 30_000, "20000", "1400", (20_000, 1_400), false),
        // At 16384 px, 15000 x 1600 is exactly the most that is rasterised, and 16384 x 1465 is just over it.
        (2_000, 0, "18310.546875", "1953.125", (16_384, 1_638), false),
        (1_788, 0, "20000", "1788", (20_000, 1_788), true),
    ] {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="{page_height}">
                <linearGradient id="g" x2="0.25" spreadMethod="reflect"><stop stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient>
                <rect x="{x}" width="{width}" height="{height}" fill="url(#g)"/></svg>"##
        );
        let case = format!("{width} x {height} at {x} on {page_height}");
        let result = import_svg_with_options("size.svg", svg.as_bytes(), &ImportOptions::default()).unwrap();
        assert_eq!((result.document.size.width, result.document.size.height), size, "{case}: {:?}", result.warnings);
        assert_eq!(result.warnings.iter().any(|w| w.contains("approximated")), approximated, "{case}: {:?}", result.warnings);
        if size.0 == 16_384 {
            // The gradient is black again at half the shape's width.
            let middle = (width.parse::<f64>().unwrap() * 16_384.0 / 20_000.0 / 2.0) as i32;
            let pixel = photocraft_compose::render(&result.document, Rect::new(middle, 500, middle + 1, 501)).get(middle, 500);
            assert!(pixel[0] < 0.01 && pixel[3] > 0.99, "{case}: {pixel:?}");
        }
    }
}
