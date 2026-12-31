//! Regression tests for stacked filter layers (#29640):
//! - Five or more stacked filter layers must match a single-tile render without tile-edge seams.
//! - Evaluation must scale linearly O(N) with stack depth, not exponentially O(2^N).
//! - Parallel tiled renders must be deterministic (no thread-local nesting counter).
//! - Filter layers inside Normal and PassThrough groups (and with shallow knockouts) must not seam.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_compose::Buffer;
use photocraft_compose::filter_layer::{FilterLayerRenderer, set_renderer};
use photocraft_doc::{Document, FilterLayer, Knockout, Layer, LayerContent, Rect, Size};

static APPLY_CALLS: AtomicUsize = AtomicUsize::new(0);
static COUNT_LOCK: Mutex<()> = Mutex::new(());

struct TestFilters;

impl TestFilters {
    fn parse(filter: &FilterLayer) -> Option<(&str, i32)> {
        let (kind, radius) = filter.command.split_once(':')?;
        let r = radius.parse::<i32>().ok()?.max(0);
        Some((kind, r))
    }
}

impl FilterLayerRenderer for TestFilters {
    fn reach(&self, filter: &FilterLayer, _canvas: Rect) -> Option<i32> {
        match Self::parse(filter) {
            Some(("test.minimum" | "test.boxBlur", r)) => Some(r),
            _ => Some(0),
        }
    }

    fn apply(&self, filter: &FilterLayer, input: &Buffer, canvas: Rect) -> Option<Buffer> {
        let (kind, r) = Self::parse(filter)?;
        if !matches!(kind, "test.minimum" | "test.boxBlur") {
            return None;
        }
        APPLY_CALLS.fetch_add(1, Ordering::Relaxed);
        let rect = input.rect;
        if rect.is_empty() {
            return Some(Buffer::transparent(rect));
        }
        let clamp_x = |x: i32| x.clamp(canvas.x0, canvas.x1 - 1).clamp(rect.x0, rect.x1 - 1);
        let clamp_y = |y: i32| y.clamp(canvas.y0, canvas.y1 - 1).clamp(rect.y0, rect.y1 - 1);
        let mut out = Buffer::transparent(rect);
        let w = rect.width() as usize;
        match kind {
            "test.minimum" => {
                for y in rect.y0..rect.y1 {
                    for x in rect.x0..rect.x1 {
                        let mut m = [f32::INFINITY; 4];
                        for dy in -r..=r {
                            let sy = clamp_y(y + dy);
                            for dx in -r..=r {
                                let p = input.get(clamp_x(x + dx), sy);
                                for c in 0..4 {
                                    m[c] = m[c].min(p[c]);
                                }
                            }
                        }
                        out.px[(y - rect.y0) as usize * w + (x - rect.x0) as usize] = m;
                    }
                }
            }
            "test.boxBlur" => {
                let side = (2 * r + 1) as f32;
                let area = side * side;
                for y in rect.y0..rect.y1 {
                    for x in rect.x0..rect.x1 {
                        let mut sum = [0.0f32; 4];
                        for dy in -r..=r {
                            let sy = clamp_y(y + dy);
                            for dx in -r..=r {
                                let p = input.get(clamp_x(x + dx), sy);
                                for c in 0..4 {
                                    sum[c] += p[c];
                                }
                            }
                        }
                        out.px[(y - rect.y0) as usize * w + (x - rect.x0) as usize] = [sum[0] / area, sum[1] / area, sum[2] / area, sum[3] / area];
                    }
                }
            }
            _ => return None,
        }
        Some(out)
    }
}

static TEST_FILTERS: TestFilters = TestFilters;

fn install() {
    let _ = set_renderer(&TEST_FILTERS);
}

fn filter_layer(command: &str, radius: i32) -> Layer {
    Layer::new(command, LayerContent::Filter(FilterLayer { command: format!("{command}:{radius}"), params: Default::default() }))
}

fn square_layer(doc: &Document, name: &str, rect: Rect, rgba: [f32; 4]) -> Layer {
    let mut layer = Layer::raster(name, doc.pixel_format());
    if let Some(s) = layer.surface_mut() {
        s.fill_rect(rect, &photocraft_raster::from_rgba(&doc.pixel_format(), rgba));
    }
    layer
}

fn max_diff(a: &Buffer, b: &Buffer) -> f32 {
    assert_eq!(a.rect, b.rect);
    a.px.iter().zip(&b.px).flat_map(|(pa, pb)| (0..4).map(|c| (pa[c] - pb[c]).abs())).fold(0.0f32, f32::max)
}

#[test]
fn five_and_six_stacked_minimum_filters_have_no_tile_seams() {
    install();
    let _guard = COUNT_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for count in [5usize, 6] {
        let mut doc = Document::with_background("min-stack", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        doc.layers.push(square_layer(&doc, "Square", Rect::new(20, 20, 44, 44), [0.0, 0.0, 0.0, 1.0]));
        for _ in 0..count {
            doc.layers.push(filter_layer("test.minimum", 5));
        }
        let whole = photocraft_compose::render_tiled(&doc, doc.bounds(), 4096);
        for tile in [7, 16] {
            let tiled = photocraft_compose::render_tiled(&doc, doc.bounds(), tile);
            let diff = max_diff(&tiled, &whole);
            assert_eq!(diff, 0.0, "{count} stacked Minimum(5) layers with {tile}-px tiles differed from whole render by {diff}");
        }
    }
}

#[test]
fn stacked_box_blur_filters_match_single_tile_deterministically() {
    install();
    let _guard = COUNT_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut doc = Document::with_background("box-stack", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    doc.layers.push(square_layer(&doc, "Square", Rect::new(18, 14, 46, 42), [0.0, 0.0, 0.0, 1.0]));
    for _ in 0..6 {
        doc.layers.push(filter_layer("test.boxBlur", 3));
    }
    let whole = photocraft_compose::render_tiled(&doc, doc.bounds(), 4096);
    for run in 0..5 {
        for tile in [7, 16] {
            let tiled = photocraft_compose::render_tiled(&doc, doc.bounds(), tile);
            let diff = max_diff(&tiled, &whole);
            assert!(diff < 1e-5, "run {run}, {tile}-px tiles differed from whole render by {diff}");
        }
    }
}

#[test]
fn deep_filter_stack_runs_linearly_not_exponentially() {
    install();
    let _guard = COUNT_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let depth = 12usize;
    let mut doc = Document::with_background("deep-stack", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    doc.layers.push(square_layer(&doc, "Square", Rect::new(24, 24, 40, 40), [0.0, 0.0, 0.0, 1.0]));
    for _ in 0..depth {
        doc.layers.push(filter_layer("test.minimum", 2));
    }
    // Single 16x16 sub-tile: each of the 12 filters should run exactly once (12 calls, not 2^12 - 1 = 4095).
    APPLY_CALLS.store(0, Ordering::SeqCst);
    let _tile = photocraft_compose::render_tiled(&doc, Rect::new(16, 16, 32, 32), 64);
    let calls = APPLY_CALLS.load(Ordering::SeqCst);
    assert_eq!(calls, depth, "expected O(N)={depth} filter applications for a single tile, got {calls}");

    let whole = photocraft_compose::render_tiled(&doc, doc.bounds(), 4096);
    let tiled = photocraft_compose::render_tiled(&doc, doc.bounds(), 16);
    let diff = max_diff(&tiled, &whole);
    assert_eq!(diff, 0.0, "{depth} stacked Minimum(2) layers differed from whole render by {diff}");
}

#[test]
fn stacked_filters_inside_normal_and_passthrough_groups_have_no_tile_seams() {
    install();
    let _guard = COUNT_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for blend in [BlendMode::Normal, BlendMode::PassThrough] {
        let mut doc = Document::with_background("group-stack", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let mut children = vec![
            square_layer(&doc, "White", Rect::new(0, 0, 64, 64), [1.0, 1.0, 1.0, 1.0]),
            square_layer(&doc, "Square", Rect::new(20, 20, 44, 44), [0.0, 0.0, 0.0, 1.0]),
        ];
        for _ in 0..6 {
            children.push(filter_layer("test.minimum", 5));
        }
        let mut group = Layer::group("Group", children);
        group.blend = blend;
        doc.layers.push(group);
        let whole = photocraft_compose::render_tiled(&doc, doc.bounds(), 4096);
        for tile in [7, 16] {
            let tiled = photocraft_compose::render_tiled(&doc, doc.bounds(), tile);
            let diff = max_diff(&tiled, &whole);
            assert_eq!(diff, 0.0, "{blend:?} group with 6 stacked Minimum(5) layers ({tile}-px tiles) differed by {diff}");
        }
    }

    // Root filter above a group that itself holds 5 stacked filters.
    let mut doc = Document::with_background("nested-group-stack", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut children = vec![
        square_layer(&doc, "White", Rect::new(0, 0, 64, 64), [1.0, 1.0, 1.0, 1.0]),
        square_layer(&doc, "Square", Rect::new(22, 22, 42, 42), [0.0, 0.0, 0.0, 1.0]),
    ];
    for _ in 0..5 {
        children.push(filter_layer("test.minimum", 3));
    }
    doc.layers.push(Layer::group("Inner", children));
    doc.layers.push(filter_layer("test.minimum", 3));
    let whole = photocraft_compose::render_tiled(&doc, doc.bounds(), 4096);
    let tiled = photocraft_compose::render_tiled(&doc, doc.bounds(), 16);
    let diff = max_diff(&tiled, &whole);
    assert_eq!(diff, 0.0, "root filter over group with 5 stacked filters differed by {diff}");
}

#[test]
fn shallow_knockout_in_group_with_stacked_filters_has_no_tile_seams() {
    install();
    let _guard = COUNT_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut doc = Document::with_background("ko-stack", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut children = vec![square_layer(&doc, "Red", Rect::new(16, 16, 48, 48), [1.0, 0.0, 0.0, 1.0])];
    for _ in 0..5 {
        children.push(filter_layer("test.minimum", 3));
    }
    let mut ko = square_layer(&doc, "Knockout", Rect::new(24, 24, 40, 40), [0.0, 0.0, 1.0, 1.0]);
    ko.advanced.knockout = Knockout::Shallow;
    ko.fill_opacity = 0.0;
    children.push(ko);
    let mut group = Layer::group("Group", children);
    group.blend = BlendMode::Normal;
    doc.layers.push(group);

    let whole = photocraft_compose::render_tiled(&doc, doc.bounds(), 4096);
    for tile in [7, 16] {
        let tiled = photocraft_compose::render_tiled(&doc, doc.bounds(), tile);
        let diff = max_diff(&tiled, &whole);
        assert_eq!(diff, 0.0, "shallow knockout above 5 stacked filters ({tile}-px tiles) differed by {diff}");
    }
}
