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
use photocraft_doc::{Document, FilterLayer, Knockout, Layer, LayerContent, LayerMask, Rect, Size};

static APPLY_CALLS: AtomicUsize = AtomicUsize::new(0);
static MAX_INPUT_PIXELS: AtomicUsize = AtomicUsize::new(0);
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
        MAX_INPUT_PIXELS.fetch_max(input.px.len(), Ordering::Relaxed);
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

#[test]
fn fully_masked_filter_does_not_expand_input_rect_during_planning() {
    install();
    let _guard = COUNT_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut doc = Document::with_background("masked-skip", Size::new(512, 512), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    doc.layers.push(square_layer(&doc, "Square", Rect::new(100, 100, 400, 400), [0.0, 0.0, 0.0, 1.0]));
    // Lower active filter with tiny reach=1.
    doc.layers.push(filter_layer("test.minimum", 1));
    // Upper filter with huge reach=200, fully masked out over the interior tile (200..232, 200..232).
    let mut masked = filter_layer("test.boxBlur", 200);
    masked.mask = Some(LayerMask::hide_all());
    doc.layers.push(masked);
    // Zero-opacity unmasked filter with huge reach=200 above that.
    let mut zero_op = filter_layer("test.boxBlur", 200);
    zero_op.opacity = 0.0;
    doc.layers.push(zero_op);

    APPLY_CALLS.store(0, Ordering::SeqCst);
    MAX_INPUT_PIXELS.store(0, Ordering::SeqCst);
    let tile = Rect::new(200, 200, 232, 232);
    let _out = photocraft_compose::render_tiled(&doc, tile, 64);

    assert_eq!(APPLY_CALLS.load(Ordering::SeqCst), 1, "only the unmasked lower filter should run");
    // Without skipping masked/transparent filters during planning, the lower filter's input would
    // expand to (32 + 2*200 + 2*200 + 2)^2 instead of (32 + 2)^2 = 1156 pixels.
    assert_eq!(MAX_INPUT_PIXELS.load(Ordering::SeqCst), 34 * 34, "masked/zero-opacity filters must not expand the planned rect");
}

#[test]
fn masked_lower_filter_visible_in_upper_filter_halo_still_matches_whole_render() {
    install();
    let _guard = COUNT_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut doc = Document::with_background("halo-mask", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    doc.layers.push(square_layer(&doc, "Square", Rect::new(14, 14, 50, 50), [0.0, 0.0, 0.0, 1.0]));

    // Lower filter is masked out inside (20..36, 20..36) except in the surrounding halo (16..20, 16..40).
    let mut lower = filter_layer("test.minimum", 4);
    let mut mask = LayerMask::hide_all();
    mask.surface.fill_rect(Rect::new(16, 16, 20, 40), &[1.0]);
    lower.mask = Some(mask);
    doc.layers.push(lower);

    // Upper unmasked filter reaches 5px into that halo.
    doc.layers.push(filter_layer("test.boxBlur", 5));

    let whole = photocraft_compose::render_tiled(&doc, doc.bounds(), 4096);
    for tile in [7, 16] {
        let tiled = photocraft_compose::render_tiled(&doc, doc.bounds(), tile);
        let diff = max_diff(&tiled, &whole);
        assert!(diff < 1e-5, "masked lower filter active in upper halo ({tile}-px tiles) differed by {diff}");
    }
}

#[test]
fn special_fill_zero_filter_with_reveal_all_mask_is_not_skipped() {
    install();
    let _guard = COUNT_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let make_doc = |with_mask: bool| {
        let mut doc = Document::new("special-fill-mask", Size::new(32, 32), ColorMode::Rgb, SampleType::U8);
        doc.layers.push(square_layer(&doc, "Square", Rect::new(8, 8, 24, 24), [0.8, 0.2, 0.1, 1.0]));
        let mut filter = filter_layer("test.boxBlur", 3);
        filter.blend = BlendMode::ColorBurn;
        filter.opacity = 1.0;
        filter.fill_opacity = 0.0;
        if with_mask {
            filter.mask = Some(LayerMask::reveal_all());
        }
        doc.layers.push(filter);
        doc
    };

    let unmasked = photocraft_compose::render_tiled(&make_doc(false), Rect::new(0, 0, 32, 32), 64);
    APPLY_CALLS.store(0, Ordering::SeqCst);
    let masked = photocraft_compose::render_tiled(&make_doc(true), Rect::new(0, 0, 32, 32), 64);

    assert_eq!(APPLY_CALLS.load(Ordering::SeqCst), 1, "reveal-all masked special-fill filter with fill_opacity=0 and opacity>0 must still run");
    let diff = max_diff(&masked, &unmasked);
    assert_eq!(diff, 0.0, "reveal-all masked special-fill filter must match unmasked render (diff={diff})");
}
