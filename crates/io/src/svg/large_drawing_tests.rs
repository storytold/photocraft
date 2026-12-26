//! #31735: a shape too large for the memory limits as a whole is drawn a few rows of tiles at a time, and one that
//! still doesn't fit is named.

use super::*;

const TILE_BYTES: u64 = 256 * 256 * 4;

/// Every tile it touches is different: 36 of the drawing's 64.
const GRADIENT: &str = r##"<path id="glow" d="M0 0H2048L0 2048z" fill="url(#g)"/>"##;

/// A large shape that keeps one tile, and a small one.
const SKY_AND_DOT: &str = r##"<rect id="sky" width="2048" height="2048" fill="#0000ff"/><rect id="dot" width="64" height="64" fill="#c81e1e"/>"##;

/// A 2048 x 2048 drawing (8 x 8 tiles) opened with room for `tiles` tiles.
fn opened_with(shapes: &str, tiles: u64, policy: OmissionPolicy) -> Result<ImportResult, IoError> {
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="2048" height="2048"><defs><linearGradient id="g"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs>{shapes}</svg>"##
    );
    import_parsed_with_limits("large", parse(svg.as_bytes())?, MAX_GROUP_DEPTH, None, false, tiles * TILE_BYTES, policy)
}

fn opened(shapes: &str, tiles: u64) -> ImportResult {
    opened_with(shapes, tiles, OmissionPolicy::Warn).unwrap()
}

/// Which of the layers show something.
fn drawn(result: &ImportResult) -> Vec<bool> {
    result.document.layers.iter().map(|l| l.surface().is_some()).collect()
}

/// Every layer is a shape with the pixels it has without a limit.
fn assert_drawn_as_without_limits(result: &ImportResult, layers: usize) {
    assert_eq!(result.warnings, [""; 0]);
    let doc = &result.document;
    assert_eq!(doc.layers.len(), layers);
    for layer in doc.layers.iter() {
        let LayerContent::Shape(shape) = &layer.content else { panic!("an editable shape") };
        let whole = photocraft_vector::render_shape(shape, doc.pixel_format(), doc.bounds());
        assert!(shape.cache.as_ref().unwrap().read_region(doc.bounds()) == whole.read_region(doc.bounds()), "{}", layer.name);
    }
}

#[test]
fn plain_shapes_larger_than_the_budget_draw_as_they_would_without_one() {
    // The framed square keeps its 28 edge tiles and one for its middle; the background one more.
    let shapes = r##"<rect width="2048" height="2048" fill="#0000ff"/><rect x="100" y="100" width="1848" height="1848" fill="#c81e1e" stroke="#fff" stroke-width="3"/>"##;
    assert_drawn_as_without_limits(&opened(shapes, 40), 2);
}

#[test]
fn a_large_shape_keeps_the_long_tip_of_a_sharp_corner() {
    // The corner at 300,1000 has a tip 280 px long, seven times the stroke's width and in the next column of tiles.
    let shapes = r##"<path d="M300 1000L1000 950V100H1900V1900H1000V1050z" fill="#c81e1e" stroke="#fff" stroke-width="40" stroke-miterlimit="20"/>"##;
    let result = opened(shapes, 40);
    assert_drawn_as_without_limits(&result, 1);
    let tip = result.document.layers[0].surface().unwrap().read_region(Rect::new(0, 990, 200, 1010));
    assert!(tip.iter().any(|v| *v > 0.5));
}

#[test]
fn a_shape_that_clearly_does_not_fit_leaves_the_others_drawn() {
    let glow = r##"<rect id="glow" width="2048" height="2048" fill="url(#g)"/>"##;
    let result = opened(&format!("{glow}{SKY_AND_DOT}"), 40);
    assert_eq!(result.warnings.last().unwrap(), "SVG: 1 shape is not drawn, because the drawing needs too much memory: glow");
    assert_eq!(drawn(&result), [false, true, true]);
}

#[test]
fn after_a_shape_that_ran_out_of_memory_only_small_ones_are_drawn() {
    // A hole in the middle of every tile shows only once the tile is drawn. "sky" alone would fit, but trying every
    // large shape after such a failure would make a hostile file slow.
    let holes: String = (0..64).map(|i| format!("M{} {}h50v50h-50z", i % 8 * 256 + 100, i / 8 * 256 + 100)).collect();
    let mesh = format!(r##"<path id="mesh" d="M0 0H2048V2048H0z{holes}" fill-rule="evenodd" fill="#00ff00"/>"##);
    let result = opened(&format!("{mesh}{SKY_AND_DOT}"), 40);
    assert_eq!(result.warnings.last().unwrap(), "SVG: 2 shapes are not drawn, because the drawing needs too much memory: mesh, sky");
    assert_eq!(drawn(&result), [false, false, true]);
}

#[test]
fn a_large_shape_gets_only_the_memory_the_later_elements_leave() {
    assert_eq!(drawn(&opened(GRADIENT, 36)), [true]);
    let dot = r##"<rect id="dot" x="1900" y="1900" width="64" height="64" fill="#c81e1e"/>"##;
    // Inside a group with one shape, the warning gives the name the layer has.
    let result = opened(&format!("<g id='backdrop'>{GRADIENT}</g>{dot}"), 36);
    assert_eq!(result.warnings.last().unwrap(), "SVG: 1 shape is not drawn, because the drawing needs too much memory: backdrop");
    assert_eq!(drawn(&result), [false, true]);
}

#[test]
fn a_large_shape_does_not_push_out_an_image_of_a_smart_object() {
    let image = "<image x='1900' y='1900' width='64' height='64' href='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC'/>";
    let result = opened_with(&format!("{GRADIENT}{image}"), 36, OmissionPolicy::Reject).unwrap();
    assert_eq!(drawn(&result), [false, true]);
}
