//! #31734: an SVG sized in inches or another physical unit opens at that size, 72 pixels to the inch.

use super::*;

/// A red page of the given size.
fn drawing(width: &str, height: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 100 60" preserveAspectRatio="none"><rect width="100" height="60" fill="red"/></svg>"#
    )
}

/// The document's size in pixels, after a check that the red drawing covers all of it.
fn opened(svg: &str) -> (u32, u32) {
    let doc = import_svg("page.svg", svg.as_bytes()).unwrap().document;
    let (w, h) = (doc.size.width, doc.size.height);
    let picture = photocraft_compose::flatten(&doc);
    for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1), (w / 2, h / 2)] {
        let px = picture.get(x as i32, y as i32);
        assert!(px[0] > 0.99 && px[1] < 0.01 && px[3] > 0.4, "{svg}: ({x}, {y}) is {px:?}");
    }
    (w, h)
}

#[test]
fn a_page_with_a_physical_size_opens_at_that_size() {
    for (width, height, want) in [
        ("2in", "1.2in", (144, 86)),
        ("5cm", "3cm", (142, 85)),
        ("50mm", "30mm", (142, 85)),
        ("100pt", "60pt", (100, 60)),
        ("10pc", "6pc", (120, 72)),
        ("100", "60", (100, 60)),
        ("100px", "60px", (100, 60)),
        ("10em", "6em", (120, 72)),
        ("10ex", "10ex", (60, 60)),
    ] {
        let svg = drawing(width, height);
        let got = opened(&svg);
        assert!(got.0.abs_diff(want.0) <= 1 && got.1.abs_diff(want.1) <= 1, "{width} x {height}: {got:?}, not {want:?}");
    }
    let doc = import_svg("page.svg", drawing("2in", "1.2in").as_bytes()).unwrap().document;
    assert!((doc.size.width as f32 / doc.resolution_dpi - 2.0).abs() < 0.02, "it prints 2 in wide");
}

/// In px a file may say it in more than one way, and a drawing without a `viewBox` still fills its page.
#[test]
fn the_unit_is_read_from_the_root_tag_only() {
    let inner = r#"<rect width="192" height="96" fill="red"/>"#;
    for (head, want) in [
        (r#"<svg xmlns="http://www.w3.org/2000/svg" width = '2in' height="1in">"#, (144, 72)),
        (
            "<?xml version=\"1.0\"?>\n<!-- <svg width=\"9px\" height=\"9px\"> -->\n<svg\n xmlns=\"http://www.w3.org/2000/svg\"\n width=\"2in\"\n height=\"1in\">",
            (144, 72),
        ),
        (r#"<svg xmlns="http://www.w3.org/2000/svg" data-width="2in" stroke-width="1pt" width="192" height="96">"#, (192, 96)),
        (r#"<svg xmlns="http://www.w3.org/2000/svg" width="2&#105;n" height="1&#x69;n">"#, (144, 72)),
        // One side of each kind was not measured, so it stays as it was.
        (r#"<svg xmlns="http://www.w3.org/2000/svg" width="2in" height="96px">"#, (192, 96)),
        (r#"<svg xmlns="http://www.w3.org/2000/svg" width="2in" height="100%">"#, (192, 96)),
        (r#"<svg xmlns="http://www.w3.org/2000/svg" width="100%" height="1in">"#, (192, 96)),
    ] {
        assert_eq!(opened(&format!("{head}{inner}</svg>")), want, "{head}");
    }
}

#[test]
fn a_placed_drawing_keeps_its_size() {
    let svg = drawing("2in", "1.2in");
    let placed = bounded_canvas_bounds(svg.as_bytes(), 24_000_000).unwrap();
    assert_eq!((placed.width(), placed.height()), (192, 115));
    let pixels = rasterize(svg.as_bytes(), 1.0).unwrap().rect;
    assert_eq!((pixels.width(), pixels.height()), (192, 116));
    let contents = import_svg_bounded_images_strict("page.svg", svg.as_bytes(), 24_000_000).unwrap().document;
    assert_eq!((contents.size.width, contents.size.height), (192, 115));
    let opts = crate::ImportOptions { svg_unit_pixels: true, ..Default::default() };
    let placed = crate::import_with_options("page.svg", svg.as_bytes(), &opts).unwrap().document;
    assert_eq!((placed.size.width, placed.size.height), (192, 115));
}

/// A smart object's source box, which Open as Smart Object fits to its document.
#[test]
fn only_a_physical_page_has_a_unit_size_of_its_own() {
    assert_eq!(physical_page_unit_size(drawing("2in", "1.2in").as_bytes()).unwrap(), Some(Size::new(192, 115)));
    assert_eq!(physical_page_unit_size(drawing("192", "115").as_bytes()).unwrap(), None);
    assert!(physical_page_unit_size(b"<svg").is_err());
}

/// #28429: `page_points` gives the page at 72 pixels to the inch without rounding: one unit to a pixel for a page
/// without a physical size, the physical size for one with.
#[test]
fn page_points_are_the_page_at_72_pixels_to_the_inch() {
    for (width, height, want) in
        [("100", "60", (100.0, 60.0)), ("100.5", "60.25", (100.5, 60.25)), ("2in", "1.2in", (144.0, 86.4)), ("100pt", "60pt", (100.0, 60.0))]
    {
        let (w, h) = page_points(drawing(width, height).as_bytes()).unwrap();
        assert!((w - want.0).abs() < 1e-3 && (h - want.1).abs() < 1e-3, "{width} x {height}: {w} x {h}, not {want:?}");
    }
    assert!(page_points(b"not an svg").is_err());
}
