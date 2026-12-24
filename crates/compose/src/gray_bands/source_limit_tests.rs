//! #21405: what a projected render refuses, tolerates and keeps bounded.
use super::*;
use craft_cms::{Builtin, Intent};
use photocraft_color::{Color, blend::BlendMode};
use photocraft_doc::{Contour, Effect, FxCommon, FxPaint, Gradient, Path, Pattern, Shadow, ShapeLayer, Size, StrokeFx, StrokePosition, Subpath};

const OPAQUE: [f32; 5] = [0.7, 0.2, 0.1, 0.15, 1.0];

fn transform() -> Transform {
    Transform::new(Builtin::CoatedCmyk.profile(), Builtin::DotGain20Compat.profile(), Intent::RelativeColorimetric, true).unwrap()
}

fn document(size: u32) -> Document {
    Document::new("native", Size::new(size, size), ColorMode::Cmyk, SampleType::F32)
}

fn pixels(doc: &Document, area: Rect, styles: &PreparedStyles<'_>) -> Result<Vec<[f32; 4]>, Error<()>> {
    let mut out = Vec::new();
    render_with_styles(doc, area, 0, &transform(), styles, |band| {
        out.extend_from_slice(&band.px);
        Ok(())
    })?;
    Ok(out)
}

fn shadow(distance: f32) -> Effect {
    Effect::DropShadow(Shadow {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        color: Color::BLACK,
        angle: 180.0,
        use_global_light: false,
        distance,
        spread: 0.0,
        size: 0.0,
        contour: Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    })
}

fn stroked(name: &str, at: f64, side: f64, feather: f32) -> Layer {
    let shape = ShapeLayer {
        path: Path::new(vec![Subpath::polygon(&[(at, at), (at + side, at), (at + side, at + side), (at, at + side)])]),
        fill: Some(Fill::Solid(Color::BLACK)),
        stroke: Some(ShapeStroke { width: 2.0, ..ShapeStroke::default() }),
        feather,
        ..ShapeLayer::default()
    };
    let mut layer = Layer::new(name, LayerContent::Shape(shape));
    // Reduced Fill is what splits the shape from its stroke.
    layer.fill_opacity = 0.5;
    layer
}

fn prepared_shape(layer: &Layer) -> PreparedShape {
    let LayerContent::Shape(shape) = &layer.content else { panic!("shape") };
    PreparedShape::new(layer.id, shape.fill.clone(), shape.stroke.clone())
}

/// An unselected pixel casts its shadow by its alpha, whatever its colour; a selected one with
/// the same colour is still an error.
#[test]
fn a_silhouette_ignores_the_colour_of_unselected_pixels_only() {
    let mut doc = document(8);
    let mut layer = Layer::raster("shadowed", doc.pixel_format());
    let bad = [f32::NAN, 0.2, 0.1, 0.15, 1.0];
    layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 8), &bad);
    layer.effects.items = vec![shadow(2.0)];
    let effects = [PreparedEffects::new(layer.id, layer.effects.clone())];
    let styles = PreparedStyles { effects: &effects, ..Default::default() };
    doc.layers.push(layer);
    let mut selection = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    selection.fill_rect(Rect::new(4, 0, 8, 8), &[1.0]);
    doc.selection = Some(selection);
    let area = Rect::new(4, 0, 8, 8);
    let out = pixels(&doc, area, &styles).unwrap();
    assert!(out[0][3] > 0.5 && out[3][3] < 0.5, "the shadow reaches two pixels into the selection: {:?}", &out[..4]);
    doc.selection = None;
    assert!(matches!(pixels(&doc, doc.bounds(), &styles), Err(Error::Source(_))));
}

/// A pattern colour that cannot be converted fails the render instead of painting a made-up gray.
#[test]
fn a_non_finite_pattern_colour_is_an_error() {
    for (value, ok) in [(0.4, true), (f32::NAN, false)] {
        let mut doc = document(8);
        let mut tile = Surface::new(PixelFormat::RGBA32F);
        tile.fill_rect(Rect::new(0, 0, 2, 2), &[value, 0.3, 0.2, 1.0]);
        let pattern = Pattern::new("tile", tile, 2, 2);
        let fill = Fill::Pattern { name: pattern.name.clone(), id: pattern.id.clone(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) };
        doc.patterns.push(pattern);
        doc.layers.push(Layer::new("pattern", LayerContent::Fill(fill)));
        let result = pixels(&doc, doc.bounds(), &PreparedStyles::default());
        assert_eq!(result.is_ok(), ok, "{value}");
        assert!(ok || matches!(result, Err(Error::Source(_))));
    }
}

fn gradient_stroke() -> Effect {
    Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 2.0,
        position: StrokePosition::Inside,
        paint: FxPaint::Gradient(Gradient::default()),
        overprint: false,
        fill: Default::default(),
    })
}

/// A layer with a dab in two opposite corners of `doc`, so its bounds are nearly the canvas.
fn sparse(doc: &Document, effect: Effect) -> Layer {
    let mut layer = Layer::raster("sparse", doc.pixel_format());
    for at in [0, doc.size.width as i32 - 10] {
        layer.surface_mut().unwrap().fill_rect(Rect::from_xywh(at, at, 4, 4), &OPAQUE);
    }
    layer.effects.items = vec![effect];
    layer
}

/// Maps a group's effects ask of its children over the whole group count against the limit,
/// though each child's own effects are local and the rendered area is tiny.
#[test]
fn child_maps_built_for_a_groups_effects_count_against_the_limit() {
    // More than the group and one child take, less than sixteen children's kept maps.
    let limit = 170 << 20;
    for (count, fits) in [(1, true), (32, false)] {
        let mut doc = document(1000);
        let children: Vec<_> = (0..count).map(|_| sparse(&doc, shadow(2.0))).collect();
        let mut effects: Vec<_> = children.iter().map(|c| PreparedEffects::new(c.id, c.effects.clone())).collect();
        let mut group = Layer::group("group", children);
        group.effects.items = vec![gradient_stroke()];
        effects.push(PreparedEffects::new(group.id, group.effects.clone()));
        effects.sort_by_key(PreparedEffects::layer);
        doc.layers.push(group);
        let result = pixels(&doc, Rect::new(0, 0, 2, 2), &PreparedStyles { effects: &effects, max_effect_bytes: Some(limit), ..Default::default() });
        assert_eq!(result.is_ok(), fits, "{count} children");
        assert!(fits || matches!(result, Err(Error::Allocation(_))));
    }
}

/// A distant shadow's displaced map, wide with blur, counts too: the layer's other maps are tiny.
#[test]
fn displaced_shadow_maps_count_against_the_limit() {
    // One build takes about 6.6 MB, of which its finished map keeps a tenth.
    for (count, limit, fits) in [(1, 12 << 20, true), (1, 1 << 20, false), (32, 12 << 20, false)] {
        let mut doc = document(2000);
        let mut layer = Layer::raster("dab", doc.pixel_format());
        layer.surface_mut().unwrap().fill_rect(Rect::new(1000, 0, 1400, 400), &OPAQUE);
        let mut far = shadow(1000.0);
        if let Effect::DropShadow(shadow) = &mut far {
            shadow.size = 200.0;
        }
        layer.effects.items = vec![far; count];
        let effects = [PreparedEffects::new(layer.id, layer.effects.clone())];
        doc.layers.push(layer);
        // Whichever side the shadow falls on, one of the two areas is in it.
        let drawn: Vec<_> = [Rect::new(100, 100, 102, 102), Rect::new(1998, 100, 2000, 102)]
            .into_iter()
            .map(|area| pixels(&doc, area, &PreparedStyles { effects: &effects, max_effect_bytes: Some(limit), ..Default::default() }).is_ok())
            .collect();
        assert_eq!(drawn.iter().all(|&ok| ok), fits, "{count} shadows, {limit}");
    }
}

/// The displaced maps of a tile stay counted while its compositor holds them, not only while the
/// next map is built, and are given back when it drops them.
#[test]
fn displaced_shadow_maps_stay_counted_until_their_user_drops_them() {
    let mut doc = document(2000);
    let mut layer = Layer::raster("dab", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::new(1000, 0, 1400, 400), &OPAQUE);
    let mut far = shadow(1000.0);
    if let Effect::DropShadow(shadow) = &mut far {
        shadow.size = 200.0;
    }
    layer.effects.items = vec![far];
    let effects = [PreparedEffects::new(layer.id, layer.effects.clone())];
    doc.layers.push(layer);
    let styles = PreparedStyles { effects: &effects, ..Default::default() };
    let transform = transform();
    let pattern_failed = AtomicBool::new(false);
    let alloc = GrayAlloc {
        transform: &transform,
        mode: doc.mode,
        doc_depth: doc.depth,
        cmyk: None,
        selection: None,
        styles: &styles,
        pattern_failed: &pattern_failed,
        effect_bytes: AtomicU64::new(0),
    };
    let patterns = crate::pattern::PreparedPatterns::new(&[], crate::pattern::PREPARED_PATTERN_BYTES);
    let cx = crate::ctx::Ctx::for_doc(&doc, &patterns);
    let held = || crate::fx_cache::held_bytes(&cx);
    // Whichever side the shadow falls on, one of the two areas is in it.
    let mut counted = 0;
    for area in [Rect::new(0, 0, 500, 500), Rect::new(1500, 0, 2000, 500)] {
        let maps = crate::fx_cache::effect_maps_with(&doc.layers[0], area, &cx, &alloc).unwrap();
        assert_eq!(alloc.effect_bytes.load(Ordering::Relaxed), 0, "every build reservation is given back");
        let (with, displaced) = (held(), maps.displaced_bytes() as u64);
        drop(maps);
        if displaced > 0 {
            assert_eq!(with - held(), displaced, "only the displaced maps are given back");
            counted += 1;
        }
    }
    assert!(counted > 0, "a distant shadow falls in one of the areas");
}

/// A group page the page cache does not keep, wrapped with the group's own displaced shadow maps,
/// stays counted with its arrays while the tile holds the wrapper.
#[test]
fn a_group_page_wrapped_with_displaced_maps_keeps_its_arrays_counted() {
    let mut doc = document(2000);
    let mut dab = Layer::raster("dab", doc.pixel_format());
    dab.surface_mut().unwrap().fill_rect(Rect::new(1000, 0, 1400, 400), &OPAQUE);
    let mut far = shadow(1000.0);
    if let Effect::DropShadow(shadow) = &mut far {
        shadow.size = 200.0;
    }
    dab.effects.items = vec![far.clone()];
    let mut group = Layer::group("group", vec![dab]);
    group.effects.items = vec![far];
    let mut effects: Vec<_> = [&group, &group.children().unwrap()[0]].iter().map(|l| PreparedEffects::new(l.id, l.effects.clone())).collect();
    effects.sort_by_key(PreparedEffects::layer);
    doc.layers.push(group);
    let styles = PreparedStyles { effects: &effects, ..Default::default() };
    let transform = transform();
    let pattern_failed = AtomicBool::new(false);
    let alloc = GrayAlloc {
        transform: &transform,
        mode: doc.mode,
        doc_depth: doc.depth,
        cmyk: None,
        selection: None,
        styles: &styles,
        pattern_failed: &pattern_failed,
        effect_bytes: AtomicU64::new(0),
    };
    let patterns = crate::pattern::PreparedPatterns::new(&[], crate::pattern::PREPARED_PATTERN_BYTES);
    let cx = crate::ctx::Ctx::for_doc(&doc, &patterns);
    let mut wrapped = 0;
    for area in [Rect::new(0, 0, 500, 500), Rect::new(1500, 0, 2000, 500)] {
        let maps = crate::fx_cache::effect_maps_with(&doc.layers[0], area, &cx, &alloc).unwrap();
        // As if the page cache had evicted the page, or never kept it.
        *cx.paged_fx.lock().unwrap() = Default::default();
        crate::fx_cache::track_live(&maps, &cx, &alloc);
        let with = crate::fx_cache::held_bytes(&cx);
        let size = maps.bytes() as u64;
        let displaced = maps.displaced_bytes() > 0;
        drop(maps);
        // What remains is what the render prepared for the group's children.
        if displaced {
            wrapped += 1;
            assert_eq!(with - crate::fx_cache::held_bytes(&cx), size, "the page's arrays count with the displaced maps");
        }
    }
    assert!(wrapped > 0, "the group's own distant shadow falls in one of the areas");
}

/// Only one silhouette is read at a time, so independent layers need room for their maps and one
/// source, not for a source per core.
#[test]
fn whole_layer_effects_are_built_one_at_a_time() {
    let mut doc = document(1000);
    let layers: Vec<_> = (0..8).map(|_| sparse(&doc, gradient_stroke())).collect();
    let mut effects: Vec<_> = layers.iter().map(|l| PreparedEffects::new(l.id, l.effects.clone())).collect();
    effects.sort_by_key(PreparedEffects::layer);
    let megapixel = 1_100_000;
    let maps = layers.iter().map(crate::effects::map_count).sum::<usize>() as u64 * 4 * megapixel;
    doc.layers.extend(layers);
    let limit = maps + 2 * 36 * megapixel;
    // Wider than one tile: only then are the maps prepared ahead of the tiles.
    pixels(&doc, Rect::new(0, 0, 300, 300), &PreparedStyles { effects: &effects, max_effect_bytes: Some(limit), ..Default::default() }).unwrap();
}

/// An effect that needs its layer's whole region counts it against the limit however small the
/// rendered area is; a local effect needs only the area's surroundings.
#[test]
fn whole_layer_effects_are_refused_past_the_limit_before_anything_is_allocated() {
    let area = Rect::new(0, 0, 2, 2);
    for (effect, fits) in [(shadow(2.0), true), (gradient_stroke(), false)] {
        let mut doc = document(12_000);
        let layer = sparse(&doc, effect);
        let effects = [PreparedEffects::new(layer.id, layer.effects.clone())];
        doc.layers.push(layer);
        let result = pixels(&doc, area, &PreparedStyles { effects: &effects, max_effect_bytes: Some(1 << 20), ..Default::default() });
        assert_eq!(result.is_ok(), fits);
        assert!(fits || matches!(result, Err(Error::Allocation(_))));
    }
}

/// A feathered shape blurred only around the rendered area gives the pixels it gives when a
/// larger area is rendered.
#[test]
fn a_feather_built_around_the_area_matches_a_wider_render() {
    let mut doc = document(400);
    let mut layer = stroked("feathered", 100.0, 30.0, 20.0);
    let LayerContent::Shape(shape) = &mut layer.content else { panic!("shape") };
    shape.cache = Some(crate::shape_paint::render_shape(&doc, shape, doc.pixel_format(), doc.bounds()));
    let shapes = [prepared_shape(&layer)];
    doc.layers.push(layer);
    let styles = PreparedStyles { shapes: &shapes, ..Default::default() };
    let whole = pixels(&doc, doc.bounds(), &styles).unwrap();
    // One edge crosses the area; the blur also reaches the opposite one, outside it.
    let area = Rect::new(124, 108, 140, 124);
    let part = pixels(&doc, area, &styles).unwrap();
    let mut edge = (1.0f32, 0.0f32);
    for (i, p) in part.iter().enumerate() {
        let (x, y) = (area.x0 as usize + i % 16, area.y0 as usize + i / 16);
        let w = whole[y * 400 + x];
        assert!(p.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-3), "({x},{y}): {p:?} vs {w:?}");
        edge = (edge.0.min(p[3]), edge.1.max(p[3]));
    }
    assert!(edge.1 - edge.0 > 0.02, "the area must lie on the feathered edge: {edge:?}");
}

/// Reading a stroked shape's cache for a rectangle that crosses the canvas edge still skips the
/// samples its mask hides, as reading it inside the canvas does.
#[test]
fn a_masked_cache_sample_is_skipped_where_the_read_crosses_the_canvas() {
    let mut doc = document(16);
    let mut child = stroked("child", 0.0, 16.0, 0.0);
    let LayerContent::Shape(shape) = &mut child.content else { panic!("shape") };
    let mut cache = Surface::new(doc.pixel_format());
    cache.fill_rect(doc.bounds(), &OPAQUE);
    cache.write_pixel(8, 8, &[f32::NAN, 0.0, 0.0, 0.0, 1.0]);
    shape.cache = Some(cache);
    let mut mask = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    mask.fill_rect(doc.bounds(), &[1.0]);
    mask.fill_rect(Rect::new(8, 8, 9, 9), &[0.0]);
    child.mask = Some(photocraft_doc::LayerMask { surface: mask, ..photocraft_doc::LayerMask::reveal_all() });
    let shapes = [prepared_shape(&child)];
    let mut group = Layer::group("shadowed group", vec![child]);
    group.effects.items = vec![shadow(2.0)];
    let effects = [PreparedEffects::new(group.id, group.effects.clone())];
    doc.layers.push(group);
    let styles = PreparedStyles { shapes: &shapes, effects: &effects, ..Default::default() };
    pixels(&doc, doc.bounds(), &styles).unwrap();
}

/// A build refused part-way, after earlier windows were built and kept, gives every reservation
/// back, so tiles still running are not refused for bytes nobody holds.
#[test]
fn a_refused_build_gives_every_reservation_back() {
    let mut doc = document(2000);
    let mut layer = Layer::raster("dab", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(Rect::new(1000, 0, 1400, 400), &OPAQUE);
    let mut far = shadow(1000.0);
    if let Effect::DropShadow(shadow) = &mut far {
        shadow.size = 200.0;
    }
    layer.effects.items = vec![far; 32];
    let effects = [PreparedEffects::new(layer.id, layer.effects.clone())];
    doc.layers.push(layer);
    let styles = PreparedStyles { effects: &effects, max_effect_bytes: Some(12 << 20), ..Default::default() };
    let transform = transform();
    let pattern_failed = AtomicBool::new(false);
    let alloc = GrayAlloc {
        transform: &transform,
        mode: doc.mode,
        doc_depth: doc.depth,
        cmyk: None,
        selection: None,
        styles: &styles,
        pattern_failed: &pattern_failed,
        effect_bytes: AtomicU64::new(0),
    };
    let patterns = crate::pattern::PreparedPatterns::new(&[], crate::pattern::PREPARED_PATTERN_BYTES);
    let cx = crate::ctx::Ctx::for_doc(&doc, &patterns);
    let mut refused = 0;
    for area in [Rect::new(0, 0, 500, 500), Rect::new(1500, 0, 2000, 500)] {
        if crate::fx_cache::effect_maps_with(&doc.layers[0], area, &cx, &alloc).is_err() {
            refused += 1;
        }
        assert_eq!(alloc.effect_bytes.load(Ordering::Relaxed), 0, "nothing stays reserved");
    }
    assert!(refused > 0, "the shadows past the limit are refused");
}

/// Counts reservations, and runs `during` once between the moment a check has read the held bytes
/// and the moment it adds its own.
struct Interrupted<'a> {
    building: AtomicU64,
    /// Held and reserved bytes the last check saw.
    seen: AtomicU64,
    during: std::sync::Mutex<Option<Box<dyn FnOnce() + Send + 'a>>>,
}

impl BufferAlloc for Interrupted<'_> {
    type Error = std::convert::Infallible;
    fn render_mode(&self) -> Option<ColorMode> {
        Some(ColorMode::Grayscale)
    }
    fn reserve_effect_bytes(&self, held: u64, bytes: u64) -> Result<(), Self::Error> {
        let during = self.during.lock().unwrap().take();
        if let Some(during) = during {
            during();
        }
        self.seen.store(held + self.building.fetch_add(bytes, Ordering::SeqCst), Ordering::SeqCst);
        Ok(())
    }
    fn release_effect_bytes(&self, bytes: u64) {
        self.building.fetch_sub(bytes, Ordering::SeqCst);
    }
    fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<Buffer, Self::Error> {
        crate::InfallibleBufferAlloc.filled(rect, color)
    }
    fn clone(&self, buffer: &Buffer) -> Result<Buffer, Self::Error> {
        crate::InfallibleBufferAlloc.clone(buffer)
    }
    fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Self::Error> {
        crate::InfallibleBufferAlloc.scalar_filled(rect, value)
    }
}

/// A build another tile finishes while a check runs is still in one of the check's two counts.
#[test]
fn a_build_finished_during_a_check_is_still_counted() {
    let mut doc = document(64);
    let layer = sparse(&doc, gradient_stroke());
    doc.layers.push(layer);
    let patterns = crate::pattern::PreparedPatterns::new(&[], crate::pattern::PREPARED_PATTERN_BYTES);
    let cx = crate::ctx::Ctx::for_doc(&doc, &patterns);
    let alloc = Interrupted { building: AtomicU64::new(0), seen: AtomicU64::new(0), during: Default::default() };
    let area = Rect::new(0, 0, 8, 8);
    let maps = crate::fx_cache::local_effect_maps_with(&doc.layers[0], area, &cx, &alloc).unwrap();
    let size = maps.bytes() as u64;
    // Only the hand-over below makes them count as held again.
    cx.fx_maps.lock().unwrap().clear();
    assert_eq!(crate::fx_cache::held_bytes(&cx), 0);
    let mut finished = crate::fx_cache::reserve_build(1, area.inflate(64), &cx, &alloc).unwrap();
    finished.shrink_to(size);
    assert_eq!(alloc.building.load(Ordering::SeqCst), size, "the other tile's build is reserved");
    std::thread::scope(|scope| {
        let (cx, alloc, maps) = (&cx, &alloc, &maps);
        let (start, started) = std::sync::mpsc::channel::<()>();
        let (done, finished_early) = std::sync::mpsc::channel::<()>();
        scope.spawn(move || {
            started.recv().unwrap();
            finished.hand_over(cx, || crate::fx_cache::track_live(maps, cx, alloc));
            let _ = done.send(());
        });
        // The hand-over gets time to slip in; it must wait for the check instead.
        let interrupted: Box<dyn FnOnce() + Send> = Box::new(move || {
            start.send(()).unwrap();
            let _ = finished_early.recv_timeout(std::time::Duration::from_millis(500));
        });
        *alloc.during.lock().unwrap() = Some(interrupted);
        drop(crate::fx_cache::reserve_build(1, area, cx, alloc).unwrap());
    });
    assert!(alloc.seen.load(Ordering::SeqCst) >= size, "the finished build is in neither count");
    assert_eq!((alloc.building.load(Ordering::SeqCst), crate::fx_cache::held_bytes(&cx)), (0, size));
}
