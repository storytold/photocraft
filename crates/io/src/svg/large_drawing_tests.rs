//! #31735: every shape of a large drawing is drawn, at a smaller size or as one pixel layer when memory asks for it.

use super::*;

const RED: [u8; 4] = [200, 30, 30, 255];
const BLUE: [u8; 4] = [30, 30, 200, 255];

/// A red left half and a blue circle on the right, `width` x `height` with the viewBox 0 0 100 60.
fn drawing(width: u32, height: u32) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 100 60">
          <rect width="50" height="60" fill="rgb(200,30,30)"/><circle cx="75" cy="30" r="20" fill="rgb(30,30,200)"/></svg>"##
    )
}

fn open(svg: &str, pixel_budget: u64) -> ImportResult {
    import_parsed_with_budget("large.svg", parse(svg.as_bytes()).unwrap(), MAX_GROUP_DEPTH, pixel_budget).unwrap()
}

/// The composite at a point of the drawing's 100 x 60 box, in bytes.
fn colour_at(opened: &ImportResult, x: f64, y: f64) -> [u8; 4] {
    let size = opened.document.size;
    let (x, y) = ((x / 100.0 * f64::from(size.width)) as i32, (y / 60.0 * f64::from(size.height)) as i32);
    let at = Rect::new(x, y, x + 1, y + 1);
    let pixel = photocraft_compose::composite_to_surface(&opened.document, at, opened.document.pixel_format(), None).read_region(at);
    [0, 1, 2, 3].map(|c| (pixel[c] * 255.0).round() as u8)
}

fn shows_both_shapes(opened: &ImportResult) {
    for (x, y, wanted) in [(0.5, 0.5, RED), (25.0, 30.0, RED), (49.0, 59.0, RED), (75.0, 30.0, BLUE), (60.0, 30.0, BLUE), (55.0, 5.0, [0; 4])] {
        assert_eq!(colour_at(opened, x, y), wanted, "at {x},{y} of {:?}: {:?}", opened.document.size, opened.warnings);
    }
}

fn shapes(opened: &ImportResult) -> usize {
    opened.document.layers.iter().filter(|l| matches!(&l.content, LayerContent::Shape(shape) if shape.cache.is_some())).count()
}

#[test]
fn a_20000_px_drawing_shows_both_shapes() {
    let opened = open(&drawing(20_000, 12_000), MAX_PIXEL_BYTES);
    assert_eq!(opened.document.size, Size::new(20_000, 12_000));
    assert_eq!(shapes(&opened), 2);
    shows_both_shapes(&opened);
    assert!(!opened.warnings.iter().any(|w| w.contains("memory")), "{:?}", opened.warnings);
}

#[test]
fn shapes_over_the_budget_open_smaller_with_a_warning() {
    // 8000 x 4800 px is more than one pixel layer may have, and its two shapes need about 100 MB.
    let opened = open(&drawing(8_000, 4_800), 40 << 20);
    assert_eq!(opened.document.size, Size::new(4_000, 2_400));
    assert_eq!(shapes(&opened), 2);
    shows_both_shapes(&opened);
    assert!(opened.warnings.iter().any(|w| w.contains("opened at 4000 × 2400 px")), "{:?}", opened.warnings);
}

#[test]
fn shapes_over_the_budget_of_a_smaller_drawing_open_as_one_pixel_layer() {
    let opened = open(&drawing(1_000, 600), 1 << 20);
    assert_eq!(opened.document.size, Size::new(1_000, 600));
    assert!(matches!(opened.document.layers.iter().map(|l| &l.content).collect::<Vec<_>>().as_slice(), [LayerContent::Raster(_)]));
    shows_both_shapes(&opened);
    assert!(opened.warnings.iter().any(|w| w.contains("opened as one pixel layer")), "{:?}", opened.warnings);
}

#[test]
fn a_drawing_that_ends_as_one_smaller_pixel_layer_says_both() {
    let opened = open(&drawing(8_000, 4_800), 1 << 20);
    assert_eq!(opened.document.size, Size::new(4_000, 2_400));
    shows_both_shapes(&opened);
    for wanted in ["opened at 4000 × 2400 px", "opened as one pixel layer"] {
        assert!(opened.warnings.iter().any(|w| w.contains(wanted)), "{wanted}: {:?}", opened.warnings);
    }
}

/// The shapes take most of the budget, and the masked square above them needs more than what is left.
#[test]
fn a_masked_element_over_large_shapes_is_drawn_too() {
    let masked = r##"<mask id="m"><rect width="100" height="60" fill="#fff"/></mask><g mask="url(#m)"><rect x="2" y="2" width="40" height="40" fill="#00ff00"/></g></svg>"##;
    let opened = open(&drawing(8_000, 4_800).replace("</svg>", masked), 128 << 20);
    assert_eq!(opened.document.size, Size::new(4_000, 2_400), "{:?}", opened.warnings);
    assert_eq!(colour_at(&opened, 12.0, 12.0), [0, 255, 0, 255]);
    assert_eq!(colour_at(&opened, 46.0, 30.0), RED);
}

/// The green masked square over [`drawing`]'s shapes needs 1 MiB, the shapes 2.5 MiB.
fn drawing_with_masked_square() -> String {
    let masked = r##"<mask id="m"><rect width="100" height="60" fill="#fff"/></mask><g mask="url(#m)"><rect x="2" y="2" width="40" height="40" fill="#00ff00"/></g></svg>"##;
    drawing(1_000, 600).replace("</svg>", masked)
}

/// The page fits one pixel layer and every shape has its pixels, but they leave no room for the masked square.
#[test]
fn a_masked_element_that_shapes_leave_no_room_for_is_drawn_too() {
    let green = |opened: &ImportResult| {
        assert_eq!(colour_at(opened, 12.0, 12.0), [0, 255, 0, 255], "{:?}", opened.warnings);
        assert_eq!(colour_at(opened, 46.0, 30.0), RED);
        assert_eq!(colour_at(opened, 75.0, 30.0), BLUE);
    };
    let roomy = open(&drawing_with_masked_square(), 4 << 20);
    assert_eq!(shapes(&roomy), 2, "{:?}", roomy.warnings);
    green(&roomy);
    let tight = open(&drawing_with_masked_square(), 3 << 20);
    assert_eq!(tight.document.size, Size::new(1_000, 600));
    assert_eq!((tight.document.layers.len(), shapes(&tight)), (1, 0), "{:?}", tight.warnings);
    green(&tight);
    assert!(tight.warnings.iter().any(|w| w.contains("opened as one pixel layer")), "{:?}", tight.warnings);
    assert!(!tight.warnings.iter().any(|w| w.contains("omitted")), "{:?}", tight.warnings);
    // Smart object contents refuse a drawing with something missing, and nothing is missing here.
    let parsed = parse(drawing_with_masked_square().as_bytes()).unwrap();
    green(&import_parsed_with_limits("large.svg", parsed, MAX_GROUP_DEPTH, None, false, 3 << 20, Policy::REJECT).unwrap());
}

/// Nested groups that each need a picture of the page: at the full size the whole drawing can't be rendered at once.
/// A small green square comes after the two shapes.
fn drawing_in_groups(depth: usize) -> String {
    let start = drawing(4_000, 2_400);
    let (head, shapes) = start.split_once('>').unwrap();
    let shapes = shapes.trim_end_matches("</svg>");
    let square = r##"<rect x="90" width="10" height="10" fill="#00ff00"/>"##;
    format!("{head}>{}{shapes}{square}{}</svg>", r#"<g style="isolation:isolate">"#.repeat(depth), "</g>".repeat(depth))
}

/// Neither the shapes nor one pixel layer fit at the full size, so the drawing opens smaller and not empty.
#[test]
fn a_drawing_that_can_not_be_one_pixel_layer_opens_smaller() {
    let svg = drawing_in_groups(60);
    let tree = parse(svg.as_bytes()).unwrap().tree;
    assert!(!canvas(&tree, &mut Vec::new()).renders_as_one_layer(&tree));
    let opened = open(&svg, 16 << 20);
    assert_eq!(opened.document.size, Size::new(2_000, 1_200), "{:?}", opened.warnings);
    shows_both_shapes(&opened);
    // A page of a fixed size keeps what fits and says that something is missing.
    let import = |omission| {
        let policy = Policy { resizable: false, omission, ..Policy::WARN };
        import_parsed_with_limits("large.svg", parse(svg.as_bytes()).unwrap(), MAX_GROUP_DEPTH, None, false, 24 << 20, policy)
    };
    let fixed = import(OmissionPolicy::Warn).unwrap();
    assert_eq!(fixed.document.size, Size::new(4_000, 2_400));
    // The circle has no room beside the red half. The square after it has.
    assert_eq!([(25.0, 30.0), (75.0, 30.0), (95.0, 5.0)].map(|(x, y)| colour_at(&fixed, x, y)), [RED, [0; 4], [0, 255, 0, 255]], "{:?}", fixed.warnings);
    assert!(fixed.warnings.iter().any(|w| w.contains("some shapes have no pixels")), "{:?}", fixed.warnings);
    assert!(import(OmissionPolicy::Reject).is_err());
}

/// Every shape of such a drawing has its pixels, but they leave no room for a masked square: it opens smaller too.
#[test]
fn a_masked_element_without_room_opens_a_drawing_that_can_not_be_one_pixel_layer_smaller() {
    let masked =
        r##"<mask id="m"><rect width="100" height="60" fill="#fff"/></mask><g mask="url(#m)"><rect x="2" y="2" width="40" height="40" fill="#00ff00"/></g>"##;
    let svg = drawing_in_groups(60).replacen("</g>", &format!("{masked}</g>"), 1);
    let tree = parse(svg.as_bytes()).unwrap().tree;
    assert!(!canvas(&tree, &mut Vec::new()).renders_as_one_layer(&tree));
    for (budget, size) in [(64 << 20, Size::new(4_000, 2_400)), (40 << 20, Size::new(2_000, 1_200))] {
        let opened = open(&svg, budget);
        assert_eq!(opened.document.size, size, "{:?}", opened.warnings);
        assert_eq!([(12.0, 12.0), (46.0, 30.0), (75.0, 30.0)].map(|(x, y)| colour_at(&opened, x, y)), [[0, 255, 0, 255], RED, BLUE]);
        assert!(!opened.warnings.iter().any(|w| w.contains("omitted")), "{:?}", opened.warnings);
    }
    // A page that keeps its size keeps its shapes and says what is missing; contents that must be complete are refused.
    let import = |omission| {
        let policy = Policy { resizable: false, omission, ..Policy::WARN };
        import_parsed_with_limits("large.svg", parse(svg.as_bytes()).unwrap(), MAX_GROUP_DEPTH, None, false, 40 << 20, policy)
    };
    let fixed = import(OmissionPolicy::Warn).unwrap();
    assert_eq!([(12.0, 12.0), (75.0, 30.0)].map(|(x, y)| colour_at(&fixed, x, y)), [RED, BLUE], "{:?}", fixed.warnings);
    assert!(fixed.warnings.iter().any(|w| w.contains("omitted")), "{:?}", fixed.warnings);
    assert!(import(OmissionPolicy::Reject).is_err());
}

/// Without the shapes the masked square has no room either, so they stay shapes, as before.
#[test]
fn shapes_stay_when_a_masked_element_is_too_large_by_itself() {
    let masked =
        r##"<mask id="m"><rect width="100" height="60" fill="#fff"/></mask><g mask="url(#m)"><rect width="100" height="60" fill="#00ff00"/></g></svg>"##;
    // The masked square needs 3 MiB, the small shape 256 KiB.
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="600" viewBox="0 0 100 60"><rect width="10" height="10" fill="rgb(200,30,30)"/>{masked}"##
    );
    let opened = open(&svg, 2 << 20);
    assert_eq!((opened.document.layers.len(), shapes(&opened)), (1, 1), "{:?}", opened.warnings);
    assert!(opened.warnings.iter().any(|w| w.contains("omitted")), "{:?}", opened.warnings);
}

/// A page above what one pixel layer holds keeps its size too when an element is left out for its own size.
#[test]
fn an_element_too_large_by_itself_does_not_make_the_page_smaller() {
    let masked =
        r##"<mask id="m"><rect width="100" height="60" fill="#fff"/></mask><g mask="url(#m)"><rect width="50" height="60" fill="#00ff00"/></g></svg>"##;
    // The masked half needs 76 MiB, the small shape 2 MiB.
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="8000" height="4800" viewBox="0 0 100 60"><rect x="90" width="10" height="10" fill="rgb(200,30,30)"/>{masked}"##
    );
    let opened = open(&svg, 64 << 20);
    assert_eq!((opened.document.size, shapes(&opened)), (Size::new(8_000, 4_800), 1), "{:?}", opened.warnings);
    assert!(opened.warnings.iter().any(|w| w.contains("omitted")), "{:?}", opened.warnings);
}

/// Callers that need the layers, such as Edit Contents, get an error and not one pixel layer.
#[test]
fn a_caller_that_needs_the_layers_is_refused() {
    let parsed = parse(drawing(1_000, 600).as_bytes()).unwrap();
    let result = import_parsed_with_limits("large.svg", parsed, MAX_GROUP_DEPTH, Some(MAX_RASTER_PIXELS), true, 1 << 20, Policy::WARN);
    assert!(result.is_err_and(|e| e.to_string().contains("cache budget")));
}

/// Two specks in opposite corners make a shape that keeps two tiles and looks at the whole page: a short file with many
/// of them has a limit too.
#[test]
fn shapes_that_look_at_many_pixels_count_for_them() {
    let conversion = |scanned: u64| {
        let parsed = parse(drawing(1_000, 600).as_bytes()).unwrap();
        let document = Document::new("large.svg", Size::new(1_000, 600), ColorMode::Rgb, SampleType::U8);
        let mut conv = Conv {
            fmt: document.pixel_format(),
            canvas: document.bounds(),
            global: tiny_skia::Transform::from_scale(10.0, 10.0),
            at_max_side: None,
            max_group_depth: None,
            warnings: Vec::new(),
            noted: Vec::new(),
            content_omitted: false,
            counts: [0; 4],
            pixel_budget: MAX_PIXEL_BYTES,
            retained_pixel_bytes: 0,
            shape_pixel_bytes: 0,
            editable_gradients: false,
            shapes_required: true,
            scanned_shape_pixels: scanned,
        };
        conv.convert_children(parsed.tree.root().children(), 0, 0, parsed.tree.root().abs_transform());
        conv.noted.contains(&SHAPE_LEFT_OUT)
    };
    assert!(!conversion(0));
    assert!(conversion(MAX_SHAPE_SCAN_PIXELS));
}

/// A placed drawing and the contents of a smart object never change their size. Contents too large for the budget are
/// refused.
#[test]
fn placed_drawings_and_smart_object_contents_keep_their_size() {
    let placed = Policy { resizable: false, ..Policy::WARN };
    let placed = import_parsed_with_limits("large.svg", parse(drawing(8_000, 4_800).as_bytes()).unwrap(), MAX_GROUP_DEPTH, None, false, 1 << 20, placed);
    assert_eq!(placed.unwrap().document.size, Size::new(8_000, 4_800));
    let import = |svg: &str| import_parsed_with_limits("large.svg", parse(svg.as_bytes()).unwrap(), MAX_GROUP_DEPTH, None, false, 1 << 20, Policy::REJECT);
    assert!(import(&drawing(8_000, 4_800)).is_err_and(|e| e.to_string().contains("incomplete")));
    let opened = import(&drawing(1_000, 600)).unwrap();
    assert_eq!(opened.document.size, Size::new(1_000, 600));
    shows_both_shapes(&opened);
}

/// Many shapes that each cover the canvas: the budget holds for all of them together, whatever size the file asks for.
#[test]
fn many_large_shapes_stay_within_the_budget() {
    let rects = r##"<rect width="100" height="60" fill="rgb(30,30,200)"/>"##.repeat(300);
    let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="16000" height="9600" viewBox="0 0 100 60">{rects}</svg>"##);
    let opened = open(&svg, 64 << 20);
    let kept = kept_bytes(&opened);
    assert!(kept <= 64 << 20, "{kept} bytes at {:?}", opened.document.size);
    assert_eq!(colour_at(&opened, 50.0, 30.0), BLUE, "{:?}", opened.warnings);
}

/// The bytes of the tiles the layers keep.
fn kept_bytes(opened: &ImportResult) -> u64 {
    let stored = |s: &Surface| photocraft_raster::stored_tiles_bytes(s.tile_count() as u64, &s.format());
    opened.document.layers.iter().filter_map(Layer::surface).map(stored).sum()
}

/// A miter join between two nearly parallel lines ends far outside the box of its path. Its pixels are counted before they
/// are drawn; the same path with bevel joins stays small (#31735).
#[test]
fn long_miter_joins_stay_within_the_budget() {
    let d: Vec<String> = (0..360)
        .map(|angle| {
            let (sin, cos) = f64::from(angle).to_radians().sin_cos();
            let at = |x: f64, y: f64| format!("{:.4} {:.4}", 2_000.0 + x * cos - y * sin, 2_000.0 + x * sin + y * cos);
            format!("M{} L{} L{}", at(250.0, -1.0), at(0.0, 0.0), at(250.0, 1.0))
        })
        .collect();
    let d = d.join(" ");
    let svg = |join: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="4000" height="4000"><path d="{d}" fill="none" stroke="rgb(200,30,30)"
              stroke-width="16" stroke-miterlimit="500" stroke-linejoin="{join}"/></svg>"##
        )
    };
    let budget = 20 << 20;
    let bevel = open(&svg("bevel"), budget);
    assert_eq!((shapes(&bevel), bevel.document.size), (1, Size::new(4_000, 4_000)));
    assert!(kept_bytes(&bevel) <= 4 << 20);
    let fixed_size = Policy { resizable: false, ..Policy::WARN };
    let miter = svg("miter");
    let placed = import_parsed_with_limits("large.svg", parse(miter.as_bytes()).unwrap(), MAX_GROUP_DEPTH, None, false, budget, fixed_size).unwrap();
    for opened in [open(&miter, budget), placed] {
        assert!(kept_bytes(&opened) <= budget, "{} bytes: {:?}", kept_bytes(&opened), opened.warnings);
        assert!(!opened.warnings.is_empty());
    }
    // With room for it, the join is drawn to its tip.
    let whole = open(&miter, MAX_PIXEL_BYTES);
    assert_eq!(shapes(&whole), 1);
    assert!(kept_bytes(&whole) > budget, "{} bytes", kept_bytes(&whole));
}

/// A shape drawn a strip at a time is the shape drawn at once, across tile rows, with a stroke and a gradient that
/// spans the canvas.
#[test]
fn strips_draw_the_same_pixels() {
    let document = Document::new("large.svg", Size::new(900, 1_300), ColorMode::Rgb, SampleType::U8);
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="900" height="1300"><defs><linearGradient id="g" x2="1" y2="1">
      <stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>
      <path d="M100 90 L800 400 L500 1250 Z" fill="url(#g)" stroke="#00ff00" stroke-width="30"/></svg>"##;
    let opened = open(svg, MAX_PIXEL_BYTES);
    let [Layer { content: LayerContent::Shape(shape), .. }] = opened.document.layers.as_slice() else { panic!("one shape") };
    let whole = photocraft_vector::render_shape(shape, document.pixel_format(), document.bounds());
    // One row of tiles at a time.
    let compiled = CompiledShape::new(shape, photocraft_vector::DEFAULT_TOLERANCE, document.bounds());
    let drawn = shape_pixels(&compiled, document.pixel_format(), document.bounds(), 1);
    assert_eq!(drawn.tile_count(), whole.tile_count());
    assert_eq!(drawn.read_region(document.bounds()), whole.read_region(document.bounds()));
}
