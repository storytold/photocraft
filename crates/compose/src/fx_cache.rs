use super::composite::texture_ctx;
use super::ctx::{Ctx, PREPARE_DEPTH};
use super::extents::{effect_outline, effect_shape_with, effect_source_bounds};
use super::{BufferAlloc, Document, InfallibleBufferAlloc, Layer, LayerContent, Rect, Surface, advanced, effects};

// ---------------------------------------------------------------------------------------------
// Layer-effect map cache

/// Identity of a surface's pixels: its format, default pixel and copy-on-write tile pointers,
/// each tile passed to `pin` (see [`layer_identity`]).
fn surface_fp(s: &Surface, pin: &mut dyn FnMut(&std::sync::Arc<photocraft_raster::Tile>)) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.format().hash(&mut h);
    // Missing tiles read the default pixel, so tile identity alone is not pixel identity.
    for sample in s.default_pixel() {
        sample.to_bits().hash(&mut h);
    }
    let tiles = s.tiles().fold(s.tile_count() as u64, |acc, (c, t)| {
        pin(t);
        let mut x = (std::sync::Arc::as_ptr(t) as usize as u64) ^ ((c.tx as u64) << 40) ^ ((c.ty as u32 as u64) << 8);
        x = x.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        acc.wrapping_add(x ^ (x >> 29))
    });
    tiles.hash(&mut h);
    h.finish()
}

/// Identity of a layer's pixels, masks, effects, Advanced Blending and Blend If and (for groups)
/// children. The effects list hashes in storage order: reordering same-kind instances changes
/// their coverage sharing, so a reordered layer's maps rebuild once.
/// Pixels are identified by their copy-on-write tile pointers. `pin` sees every tile hashed: a
/// cache entry keeps a [`std::sync::Weak`] to each, which reserves the tile's address (so no
/// other tile can reuse it and match the key) without keeping its pixels alive (#4530).
pub(crate) fn layer_identity(layer: &Layer, h: &mut std::collections::hash_map::DefaultHasher, pin: &mut dyn FnMut(&std::sync::Arc<photocraft_raster::Tile>)) {
    use std::hash::{Hash, Hasher};
    layer.id.0.hash(h);
    // The same display surface can blend differently before and after rasterizing a text child.
    std::mem::discriminant(&layer.content).hash(h);
    // What the maps depend on: `fill_opacity` shades them; layer `opacity` is applied when the
    // maps are composited and `visible` only skips the lookup entirely, so neither belongs in
    // the key (an opacity drag must not rebuild shadows over the whole layer; the GPU's
    // `fx::shape_key` keeps them out for the same reason).
    layer.fill_opacity.to_bits().hash(h);
    match &layer.content {
        LayerContent::Group(g) => {
            for c in &g.children {
                // A styled group's maps come from its children's composite, so how each child
                // composites (unlike the group's own visibility and opacity) shapes them.
                (c.visible, c.opacity.to_bits(), c.clipped).hash(h);
                format!("{:?}", c.blend).hash(h);
                layer_identity(c, h, pin);
            }
            format!("{:?}{:?}", g.artboard, g.frame_stroke).hash(h);
            format!("{:?}", layer.frame).hash(h);
        }
        LayerContent::Fill(f) => {
            format!("{f:?}").hash(h);
            // The cached pixels are what shapes the maps while they match the fill: a
            // pixel-only rewrite of the cache (Image › Transform, crop) leaves `f` alone, and
            // the stale maps would keep shadowing the pre-rewrite shape.
            if let Some(c) = &layer.fill_cache
                && c.fill == *f
            {
                surface_fp(&c.surface, pin).hash(h);
            }
        }
        LayerContent::Adjustment(a) => format!("{a:?}").hash(h),
        // A filter layer's filter shapes the group's alpha beneath it, so the maps.
        LayerContent::Filter(f) => format!("{f:?}").hash(h),
        LayerContent::Shape(shape) => {
            layer.surface().map_or(0, |s| surface_fp(s, pin)).hash(h);
            format!("{:?}{:?}{:?}{:?}", shape.path, shape.fill, shape.stroke, shape.live).hash(h);
            shape.use_aligned_rendering.hash(h);
            (shape.density.to_bits(), shape.feather.to_bits()).hash(h);
        }
        _ => layer.surface().map_or(0, |s| surface_fp(s, pin)).hash(h),
    }
    if let Some(m) = &layer.mask {
        (surface_fp(&m.surface, pin), m.enabled, m.density.to_bits(), m.feather.to_bits()).hash(h);
    }
    if let Some(vm) = &layer.vector_mask {
        format!("{vm:?}").hash(h);
    }
    format!("{:?}", layer.effects).hash(h);
    // Transparency Shapes Layer picks the shape (content or the whole layer); a group child's
    // Blend If and knockout change the composite a styled group's shape comes from.
    layer.advanced.hash(h);
    layer.blend_if.hash(h);
    h.write_u8(0xfe);
}

struct FxEntry {
    maps: std::sync::Arc<effects::FxMaps>,
    /// The tiles the key identifies (see [`layer_identity`]): their addresses, not their pixels.
    _pin: Vec<std::sync::Weak<photocraft_raster::Tile>>,
    /// What the reserved tile addresses keep allocated. The maps' arrays may be shared with other
    /// entries (a move rebases them), so they are counted per allocation in [`FxCache::arrays`].
    bytes: usize,
    /// The texture anchor the maps were built with ([`texture_ctx`]), for move reuse.
    anchor: (f64, f64),
    /// The layer the maps belong to (tests count builds and bytes per layer).
    #[cfg(test)]
    layer: u64,
}

/// Global cache of effect maps (bounded by bytes), one slot per layer state. Slots are filled
/// with `set`, never `get_or_init`: nothing may block on a build (see `cached_effect_maps_with`).
type FxSlot = std::sync::Arc<std::sync::OnceLock<FxEntry>>;

struct FxCache {
    map: std::collections::HashMap<u64, FxSlot>,
    /// Position-free index ([`move_key`]) → the exact key of the latest entry with it. Lookups
    /// go through `map`, so an evicted entry is simply a miss.
    moves: std::collections::HashMap<u64, u64>,
    /// Exact key → the move key it was indexed under, so dropping an entry finds its index record
    /// directly (only removed while it still points to that entry).
    move_of: std::collections::HashMap<u64, u64>,
    order: std::collections::VecDeque<u64>,
    bytes: usize,
    /// Each cached arrays allocation ([`effects::FxMaps::arrays_id`]) → how many cached entries
    /// share it and its bytes, counted in `bytes` once while any of them is cached. An entry keeps
    /// its arrays alive, so no other allocation can take the address meanwhile.
    arrays: std::collections::HashMap<usize, (usize, usize)>,
    /// `bytes` by layer (tests read their own layer's share while other tests render).
    #[cfg(test)]
    layer_bytes: std::collections::HashMap<u64, usize>,
}

/// Exact-region maps for groups with distant children. These never enter the global cache.
#[derive(Default)]
pub(crate) struct PagedFxMaps {
    maps: std::collections::HashMap<(u64, Rect, u64), std::sync::Arc<effects::FxMaps>>,
    order: std::collections::VecDeque<(u64, Rect, u64)>,
    bytes: usize,
    /// Every page and every set of displaced shadow maps handed out in a projected render: they
    /// stay counted as held until the last user drops them, whether or not `maps` still keeps them.
    live: Vec<std::sync::Weak<effects::FxMaps>>,
}

/// Bytes of `maps` not yet in `seen`: its arrays once however many maps share them (a page and the
/// set that wraps it with displaced shadow maps, or maps rebased), and its displaced maps.
fn count_held(maps: &effects::FxMaps, seen: &mut std::collections::HashSet<usize>) -> u64 {
    let arrays = if seen.insert(maps.arrays_id()) { maps.bytes() - maps.displaced_bytes() } else { 0 };
    (arrays + maps.displaced_bytes()) as u64
}

impl PagedFxMaps {
    /// Bytes of the live entries not in `seen`, forgetting those no one holds any more.
    fn live_bytes(&mut self, seen: &mut std::collections::HashSet<usize>) -> u64 {
        let mut total = 0u64;
        self.live.retain(|weak| {
            let Some(maps) = weak.upgrade() else { return false };
            total = total.saturating_add(count_held(&maps, seen));
            true
        });
        total
    }

    fn store(&mut self, key: (u64, Rect, u64), maps: std::sync::Arc<effects::FxMaps>) -> std::sync::Arc<effects::FxMaps> {
        if let Some(finished) = self.maps.get(&key) {
            return finished.clone();
        }
        let budget = effect_cache_budget().min(64 << 20);
        let bytes = maps.bytes().saturating_add(128);
        if bytes <= budget {
            while self.bytes.saturating_add(bytes) > budget {
                let Some(old) = self.order.pop_front() else { break };
                if let Some(old) = self.maps.remove(&old) {
                    self.bytes = self.bytes.saturating_sub(old.bytes().saturating_add(128));
                }
            }
            self.maps.insert(key, maps.clone());
            self.order.push_back(key);
            self.bytes += bytes;
        }
        maps
    }
}

/// Default effect-cache budget (Preferences › Performance can change it).
pub const DEFAULT_FX_CACHE_BUDGET: usize = 768 << 20;

static FX_CACHE_BUDGET: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(DEFAULT_FX_CACHE_BUDGET);

/// Set the memory budget (bytes) of the layer-effect map cache; entries over it are evicted
/// oldest-first on the next build.
pub fn set_effect_cache_budget(bytes: usize) {
    FX_CACHE_BUDGET.store(bytes.max(1 << 20), std::sync::atomic::Ordering::Relaxed);
}

/// The current effect-cache budget in bytes.
pub fn effect_cache_budget() -> usize {
    FX_CACHE_BUDGET.load(std::sync::atomic::Ordering::Relaxed)
}

/// Bytes currently held by the effect-map cache.
pub fn effect_cache_bytes() -> usize {
    fx_cache().lock().unwrap_or_else(|e| e.into_inner()).bytes
}

/// Drop every cached effect map (Edit › Purge › All). Returns the bytes released.
pub fn purge_effect_cache() -> usize {
    // Tests that read the cache across renders hold this so a parallel test can't purge between.
    #[cfg(test)]
    let _held = FX_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut c = fx_cache().lock().unwrap_or_else(|e| e.into_inner());
    let freed = c.bytes;
    c.map.clear();
    c.moves.clear();
    c.move_of.clear();
    c.order.clear();
    c.arrays.clear();
    c.bytes = 0;
    #[cfg(test)]
    c.layer_bytes.clear();
    freed
}

/// Discard derived pixels and their source pins once after each new scratch read failure.
/// This lets closing the affected document release its failed tiles instead of keeping them
/// in a cache. Caches never admit results built from unreadable tiles, so healthy documents'
/// caches are not purged again on every call while one document stays unreadable.
pub fn discard_unreadable_pixel_caches() {
    static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let generation = photocraft_raster::spill::read_error_generation();
    if SEEN.swap(generation, std::sync::atomic::Ordering::AcqRel) != generation && photocraft_raster::spill::any_failed() {
        purge_effect_cache();
        super::bounds::purge();
        super::masks::purge();
        super::shape_split::purge();
    }
}

fn fx_cache() -> &'static std::sync::Mutex<FxCache> {
    static C: std::sync::OnceLock<std::sync::Mutex<FxCache>> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        std::sync::Mutex::new(FxCache {
            map: Default::default(),
            moves: Default::default(),
            move_of: Default::default(),
            order: Default::default(),
            bytes: 0,
            arrays: Default::default(),
            #[cfg(test)]
            layer_bytes: Default::default(),
        })
    })
}

/// [`effect_region_in`] of an ordinary render.
#[cfg(test)]
pub(crate) fn effect_region(layer: &Layer, rect: Rect, cx: &Ctx) -> (Rect, bool) {
    effect_region_in(layer, rect, cx, false)
}

/// Where `layer`'s effect maps are built (see [`effect_maps`]) and whether that is clipped to the
/// rectangle being rendered rather than the whole region.
///
/// Transparency Shapes Layer off makes the region the whole canvas whatever the layer holds: on a
/// 1920 × 103675 webtoon page each such layer's maps took about 2.4 GB, and a render held them for
/// every layer at once (60 GB with 25 stroked type layers, #1909). When its effects are local
/// ([`effects::maps_are_local`]), such a layer's maps are built over the render rectangle padded
/// by twice the effect reach instead, which gives the same pixels there. So are any layer's local
/// maps when the render's whole-region maps wouldn't fit in the effect cache ([`fx_over_budget`]).
/// Only when `rect`, what
/// the caller composites the layer over, lies within the render rectangle: a group's effect shape
/// (or anything else rendering children over a wider area) gets the whole region.
///
/// `clip_local` (a projected render) clips every layer's local maps, whatever the cache budget.
fn effect_region_in(layer: &Layer, rect: Rect, cx: &Ctx, clip_local: bool) -> (Rect, bool) {
    let m = effects::local_margin(layer);
    let region = local_map_region(layer, cx.canvas, m);
    if effects::distant_shadow_in_children(layer) {
        let part = requested_map_region(layer, cx.canvas, rect, m);
        let source = effect_source_bounds(layer, cx.canvas).inflate(m);
        return (part, part != source);
    }
    // A distant parent shadow can ask a child for a translated source window beyond the canvas.
    // Build only the bounded local map window that request needs; do not unclip the whole layer.
    if !cx.canvas.contains_rect(&rect) && effects::maps_are_local(layer) {
        let part = requested_map_region(layer, cx.canvas, rect, m);
        let source = effect_source_bounds(layer, cx.canvas).inflate(m);
        return (part, part != source);
    }
    let clip = *cx.fx_clip.lock().unwrap_or_else(|e| e.into_inner());
    match clip {
        Some(c) if c.contains_rect(&rect) && (advanced::shapeless(layer) || cx.fx_over_budget || clip_local) && effects::maps_are_local(layer) => {
            let part = region.intersect(&c.inflate(m.saturating_mul(2)));
            (part, part != region)
        }
        _ => (region, false),
    }
}

fn local_map_region(layer: &Layer, canvas: Rect, margin: i32) -> Rect {
    effect_source_bounds(layer, canvas).inflate(margin).intersect(&canvas.inflate(margin))
}

fn requested_map_region(layer: &Layer, canvas: Rect, rect: Rect, margin: i32) -> Rect {
    effect_source_bounds(layer, canvas).inflate(margin).intersect(&rect.inflate(margin.saturating_mul(2)))
}

fn layer_scratch_is_healthy(layer: &Layer) -> bool {
    if !photocraft_raster::spill::any_failed() {
        return true;
    }
    let mut healthy = true;
    layer_identity(layer, &mut std::collections::hash_map::DefaultHasher::new(), &mut |tile| {
        healthy &= tile.scratch_health().is_ok();
    });
    healthy
}

#[cfg(test)]
#[test]
fn distant_child_effect_keeps_parent_source_bounds_off_canvas() {
    use photocraft_doc::{Effect, FxCommon, Shadow};

    let canvas = Rect::new(0, 0, 100, 100);
    let mut child = Layer::raster("child", photocraft_color::PixelFormat::RGBA8);
    child.surface_mut().unwrap().fill_rect(Rect::new(5, 20, 25, 40), &[1.0, 0.0, 0.0, 1.0]);
    child.effects.items = vec![Effect::DropShadow(Shadow {
        common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
        color: photocraft_color::Color::BLACK,
        angle: 0.0,
        use_global_light: false,
        distance: 600.0,
        spread: 0.0,
        size: 0.0,
        contour: photocraft_doc::Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    })];
    let group = Layer::group("parent", vec![child]);

    assert!(effects::distant_shadow_in_children(&group));
    let margin = effects::local_margin(&group);
    let source_frame = effect_source_bounds(&group, canvas);
    let source = source_frame.inflate(margin);
    let region = local_map_region(&group, canvas, margin);
    let empty_fallback = group_stroke_empty_fallback(&group, canvas);
    assert!(source.x0 < canvas.x0, "the child shadow makes the parent source bounds span off-canvas");
    assert!(source_frame.x0 < canvas.x0, "the gradient frame must retain the off-canvas child-effect extent");
    assert_eq!(empty_fallback, source_frame, "an empty page allocation cannot erase a valid frame");
    let canvas_halo = canvas.inflate(margin);
    assert!(source.x0 < canvas_halo.x0 && source.x1 > canvas_halo.x0 && source.x1 <= canvas_halo.x1);
    assert!(source.y0 >= canvas_halo.y0 && source.y1 <= canvas_halo.y1);
    assert_eq!(
        region,
        Rect::new(canvas_halo.x0, source.y0, source.x1, source.y1),
        "the bounded full map keeps the in-canvas child source and clips only the distant extent"
    );

    let request = Rect::new(-20, 20, -10, 30);
    let requested = requested_map_region(&group, canvas, request, margin);
    let request_halo = request.inflate(margin.saturating_mul(2));
    assert!(requested.x0 < canvas.x0, "the translated request can reach beyond the canvas");
    assert!(source.x0 < request_halo.x0 && source.x1 > request_halo.x1);
    assert!(source.y0 <= request_halo.y0 && source.y1 >= request_halo.y1);
    assert_eq!(requested, request_halo, "the off-canvas source is clipped to the translated request window");
}

/// A child with two far-apart pixels and a distant shadow gives its group's gradient stroke the
/// pixels' own tiles to sample, not every tile of the rectangle between them (#25498).
#[cfg(test)]
#[test]
fn a_sparse_raster_child_contributes_its_stored_tiles_not_its_bounding_rectangle() {
    use photocraft_doc::{Effect, FxCommon, FxPaint, Gradient, Shadow, StrokeFx, StrokePosition};

    let far = 100_000;
    let mut child = Layer::raster("two pixels", photocraft_color::PixelFormat::RGBA8);
    for (x, y) in [(0, 0), (far, far)] {
        child.surface_mut().unwrap().fill_rect(Rect::from_xywh(x, y, 1, 1), &[1.0, 0.0, 0.0, 1.0]);
    }
    child.effects.items = vec![Effect::DropShadow(Shadow {
        common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
        color: photocraft_color::Color::BLACK,
        angle: 0.0,
        use_global_light: false,
        distance: 600.0,
        spread: 0.0,
        size: 0.0,
        contour: photocraft_doc::Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    })];
    let mut group = Layer::group("parent", vec![child]);
    group.effects.items = vec![Effect::Stroke(StrokeFx {
        common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
        size: 4.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Gradient(Gradient::default()),
        overprint: false,
        fill: Default::default(),
    })];
    let mut doc = photocraft_doc::Document::with_background(
        "t",
        photocraft_geom::Size::new(100, 100),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::WHITE,
    );
    doc.layers.push(group);
    let patterns = super::pattern::PreparedPatterns::new(&doc.patterns, super::pattern::PREPARED_PATTERN_BYTES);
    let cx = Ctx::for_doc(&doc, &patterns);
    let group = &doc.layers[1];
    let LayerContent::Group(g) = &group.content else { panic!("the parent is a group") };

    let between = rect_tiles(super::extents::layer_bounds(&g.children[0], cx.canvas)).len();
    let tiles = group_content_tiles(group, cx.canvas, &cx.light);
    assert!(tiles.len() * 1000 < between, "{} tiles for two pixels, {between} in the rectangle between them", tiles.len());
    for (x, y) in [(0, 0), (far, far)] {
        assert!(tiles.iter().any(|t| t.contains(x, y)), "the pixel at ({x},{y}) keeps its tile");
    }
    let shape = group_stroke_shape_bounds(group, &cx, &InfallibleBufferAlloc).unwrap();
    assert!(shape.contains(0, 0) && shape.contains(far, far), "the stroke still sees both pixels: {shape:?}");
}

/// Gradient strokes on a paged group use sampled source bounds, while retaining the whole
/// conservative source envelope as the empty-page fallback. Child effects can contribute outside
/// the canvas even though each local effect map is clipped to its requested window.
pub(crate) fn distant_group_stroke_bounds<A: BufferAlloc>(layer: &Layer, cx: &Ctx, alloc: &A) -> Result<Option<(Rect, Rect)>, A::Error> {
    use photocraft_doc::{Effect, FxPaint};
    use std::hash::{Hash, Hasher};
    if !layer.effects.items.iter().any(|e| e.enabled() && matches!(e, Effect::Stroke(s) if matches!(s.paint, FxPaint::Gradient(_)))) {
        return Ok(None);
    }
    // A plain group's gradient stroke is framed by the canvas (#24131) in every render: a tile that
    // sees only part of its contributors must not lay the gradient out over them instead.
    if group_stroke_canvas(layer, cx).is_some() {
        return Ok(None);
    }
    let generation = photocraft_raster::spill::read_error_generation();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cx.layer_keys.identity(layer, cx).hash(&mut h);
    (cx.light.angle.to_bits(), cx.light.altitude.to_bits()).hash(&mut h);
    let key = (h.finish(), generation);
    if layer_scratch_is_healthy(layer)
        && let Some(bounds) = cx.paged_stroke_bounds.lock().unwrap_or_else(|e| e.into_inner()).get(&key).copied()
    {
        return Ok(Some(bounds));
    }
    let whole = group_stroke_empty_fallback(layer, cx.canvas);
    let shape = group_stroke_shape_bounds(layer, cx, alloc)?;
    let bounds = (shape, whole);
    if layer_scratch_is_healthy(layer) && photocraft_raster::spill::check_since(generation).is_ok() {
        cx.paged_stroke_bounds.lock().unwrap_or_else(|e| e.into_inner()).insert(key, bounds);
    }
    Ok(Some(bounds))
}

/// Conservative empty-page fallback; actual gradient coordinates come from sampled contributors.
fn group_stroke_empty_fallback(layer: &Layer, canvas: Rect) -> Rect {
    effect_source_bounds(layer, canvas)
}

/// Find the rendered source pixels without allocating a map across the gaps between distant
/// contributors. Each window is derived from one layer's ordinary source or a translated shadow;
/// rendering still goes through the group's normal child compositor, so masks and blending keep
/// their usual effect on the sampled alpha.
fn group_stroke_shape_bounds<A: BufferAlloc>(layer: &Layer, cx: &Ctx, alloc: &A) -> Result<Rect, A::Error> {
    let mut shape = Rect::EMPTY;
    for rect in group_content_tiles(layer, cx.canvas, &cx.light) {
        let samples = effect_shape_with(layer, rect, cx, alloc)?;
        let bounds = effects::stroke_shape_bounds(&samples, rect);
        shape = if shape.is_empty() {
            bounds
        } else if bounds.is_empty() {
            shape
        } else {
            shape.union(&bounds)
        };
    }
    Ok(shape)
}

/// Raster tiles where a group's child composite can contain alpha. Keeping the set tile-granular
/// deduplicates overlapping contributors at each nesting level without filling the gaps between
/// distant source and shadow tiles.
fn group_content_tiles(layer: &Layer, canvas: Rect, light: &photocraft_doc::GlobalLight) -> std::collections::HashSet<Rect> {
    if layer.frame.is_some() || advanced::shapeless(layer) {
        return rect_tiles(super::extents::layer_bounds(layer, canvas));
    }
    let LayerContent::Group(group) = &layer.content else {
        return rect_tiles(super::extents::layer_bounds(layer, canvas));
    };
    if group.artboard.is_some() {
        return rect_tiles(super::extents::layer_bounds(layer, canvas));
    }
    let mut tiles = std::collections::HashSet::new();
    for child in group.children.iter().filter(|child| child.visible) {
        tiles.extend(layer_output_tiles(child, canvas, light));
    }
    if group.frame_stroke.is_some() {
        tiles.extend(rect_tiles(super::extents::layer_bounds(layer, canvas)));
    }
    tiles
}

/// Conservative alpha-support tiles for one child after its own effects. Local effects expand
/// each contributor tile; a distant shadow adds translated tiles instead of spanning the gap.
fn layer_output_tiles(layer: &Layer, canvas: Rect, light: &photocraft_doc::GlobalLight) -> std::collections::HashSet<Rect> {
    let sources = match &layer.content {
        LayerContent::Group(group) if layer.frame.is_none() && group.artboard.is_none() && !advanced::shapeless(layer) => {
            let mut source = std::collections::HashSet::new();
            for child in group.children.iter().filter(|child| child.visible) {
                source.extend(layer_output_tiles(child, canvas, light));
            }
            if group.frame_stroke.is_some() {
                source.extend(rect_tiles(super::extents::layer_bounds(layer, canvas)));
            }
            source
        }
        _ => content_tiles(layer, canvas),
    };
    let margin = if effects::has_effects(layer) { effects::local_margin(layer) } else { 0 };
    let mut tiles = std::collections::HashSet::new();
    for source in &sources {
        tiles.extend(rect_tiles(source.inflate(margin)));
    }
    for effect in layer.effects.items.iter().filter(|effect| effect.enabled()) {
        let photocraft_doc::Effect::DropShadow(shadow) = effect else { continue };
        if !effects::distant_drop_shadow(shadow) {
            continue;
        }
        let Some(offset) = effects::DropShadowOffset::new(shadow, light) else {
            continue;
        };
        for source in &sources {
            tiles.extend(rect_tiles(offset.footprint(shadow, *source)));
        }
    }
    tiles
}

/// Tiles where a layer's own pixels can have alpha. A surface whose untouched pixels are clear
/// counts only its stored tiles, so two far-apart pixels don't fill the rectangle between them
/// with tiles (#25498). Other content keeps its bounds' tiles.
fn content_tiles(layer: &Layer, canvas: Rect) -> std::collections::HashSet<Rect> {
    let bounds = super::extents::layer_bounds(layer, canvas);
    match (&layer.content, layer.surface()) {
        (LayerContent::Raster(_) | LayerContent::Text(_) | LayerContent::Smart(_), Some(surface))
            if layer.frame.is_none() && !advanced::shapeless(layer) && surface.default_is_clear() =>
        {
            surface.tiles().map(|(c, _)| c.rect()).filter(|tile| !tile.intersect(&bounds).is_empty()).collect()
        }
        _ => rect_tiles(bounds),
    }
}

fn rect_tiles(rect: Rect) -> std::collections::HashSet<Rect> {
    rect.tiles().map(|tile| tile.rect()).collect()
}

/// Whether the effect maps of the visible layers of `layers` (groups included), each over its
/// whole region, would take more than the effect cache budget together. A render needs all of
/// them, so when they don't fit, building one evicts the next one needed and every render builds
/// them all again, seconds even for a small rect (#8330). Counted as [`effects::FxMaps::bytes`]
/// counts the built maps ([`effects::map_count`] arrays over each region).
pub(crate) fn fx_over_budget(layers: &[Layer], canvas: Rect) -> bool {
    fx_region_bytes(layers, canvas) > effect_cache_budget() as u64
}

/// The bytes [`fx_over_budget`] compares with the budget.
pub(crate) fn fx_region_bytes(layers: &[Layer], canvas: Rect) -> u64 {
    fn bytes(layers: &[Layer], canvas: Rect, depth: u32) -> u64 {
        let mut total = 0u64;
        for l in layers.iter().filter(|l| l.visible) {
            if effects::has_effects(l) {
                let m = effects::local_margin(l);
                let region = local_map_region(l, canvas, m);
                let maps = effects::map_count(l) as u64;
                let px = u64::from(region.width()) * u64::from(region.height());
                total = total.saturating_add(maps.saturating_mul(px).saturating_mul(4));
            }
            if let LayerContent::Group(g) = &l.content
                && depth < PREPARE_DEPTH
            {
                total = total.saturating_add(bytes(&g.children, canvas, depth + 1));
            }
        }
        total
    }
    bytes(layers, canvas, 0)
}

/// Counts `maps`, which a projected render is about to use, as held until it is dropped. Call it
/// in [`Reservation::hand_over`], so the bytes are never in neither count. Arrays
/// that other held maps share are counted once ([`held_bytes`]).
pub(crate) fn track_live<A: BufferAlloc>(maps: &std::sync::Arc<effects::FxMaps>, cx: &Ctx, alloc: &A) {
    if alloc.render_mode().is_none() {
        return;
    }
    let mut paged = cx.paged_fx.lock().unwrap_or_else(|e| e.into_inner());
    paged.live_bytes(&mut Default::default());
    paged.live.push(std::sync::Arc::downgrade(maps));
}

/// Bytes of the effect maps this projected render holds: those prepared for it and those still in
/// use ([`track_live`]), each array counted once.
pub(crate) fn held_bytes(cx: &Ctx) -> u64 {
    let mut seen = std::collections::HashSet::new();
    let prepared = cx.fx_maps.lock().unwrap_or_else(|e| e.into_inner()).values().fold(0u64, |sum, (maps, _)| sum.saturating_add(count_held(maps, &mut seen)));
    prepared.saturating_add(cx.paged_fx.lock().unwrap_or_else(|e| e.into_inner()).live_bytes(&mut seen))
}

/// Bytes reserved for a build ([`reserve_build`]), given back with [`BufferAlloc::release_effect_bytes`]
/// when dropped, so a build that fails part-way gives its reservation back too.
pub(crate) struct Reservation<'a, A: BufferAlloc> {
    alloc: &'a A,
    bytes: u64,
}

impl<'a, A: BufferAlloc> Reservation<'a, A> {
    /// Nothing reserved yet; [`Reservation::merge`] collects reservations in it.
    pub(crate) fn empty(alloc: &'a A) -> Self {
        Self { alloc, bytes: 0 }
    }

    /// Keep only `bytes` of it (at most what it holds) reserved: the rest is given back.
    pub(crate) fn shrink_to(&mut self, bytes: u64) {
        let kept = bytes.min(self.bytes);
        self.alloc.release_effect_bytes(self.bytes - kept);
        self.bytes = kept;
    }

    /// Take over `other`'s bytes, which are then given back with this one.
    pub(crate) fn merge(&mut self, mut other: Self) {
        self.bytes = self.bytes.saturating_add(std::mem::take(&mut other.bytes));
    }

    /// Runs `publish`, which counts the finished maps as held, and gives the reservation back, as
    /// one step for the check in [`reserve_build`].
    pub(crate) fn hand_over<T>(self, cx: &Ctx, publish: impl FnOnce() -> T) -> T {
        let _admission = self.alloc.render_mode().is_some().then(|| cx.fx_admission.lock().unwrap_or_else(|e| e.into_inner()));
        let published = publish();
        drop(self);
        published
    }
}

impl<A: BufferAlloc> Drop for Reservation<'_, A> {
    fn drop(&mut self) {
        self.alloc.release_effect_bytes(self.bytes);
    }
}

/// Reserves what building `maps` maps over `region` takes, on top of the maps this render
/// already holds; the reservation is given back when it is dropped. Counting at the build
/// covers every region a map is built over, also those a parent's effects ask of its children.
pub(crate) fn reserve_build<'a, A: BufferAlloc>(maps: usize, region: Rect, cx: &Ctx, alloc: &'a A) -> Result<Reservation<'a, A>, A::Error> {
    if alloc.render_mode().is_none() {
        return Ok(Reservation::empty(alloc));
    }
    // The silhouette's RGBA, the buffer a group composites its children over, and the coverage.
    const SOURCE_BYTES: u64 = 2 * std::mem::size_of::<[f32; 4]>() as u64 + 4;
    let px = u64::from(region.width()).saturating_mul(u64::from(region.height()));
    let bytes = px.saturating_mul((maps as u64).saturating_mul(4).saturating_add(SOURCE_BYTES));
    // No build may turn from reserved into held between the two counts.
    let _admission = cx.fx_admission.lock().unwrap_or_else(|e| e.into_inner());
    alloc.reserve_effect_bytes(held_bytes(cx), bytes)?;
    Ok(Reservation { alloc, bytes })
}

/// Most bytes one layer's effect maps and source may take to build, whatever the cache budget.
const MAX_FX_BUILD_BYTES: u64 = if cfg!(target_pointer_width = "64") { 4 << 30 } else { 512 << 20 };

/// The layer's effect maps over its region (layer bounds grown by the effect reach, within the
/// canvas grown likewise; see [`effect_region_in`]), built once per layer state and shared by every
/// tile. `rect` is what the caller composites the layer over (see [`effect_region_in`]).
pub(crate) fn effect_maps(layer: &Layer, rect: Rect, cx: &Ctx) -> std::sync::Arc<effects::FxMaps> {
    match local_effect_maps_with(layer, rect, cx, &InfallibleBufferAlloc) {
        Ok(maps) => maps,
        Err(never) => match never {},
    }
}

pub(crate) fn effect_maps_with<A: BufferAlloc>(layer: &Layer, rect: Rect, cx: &Ctx, alloc: &A) -> Result<std::sync::Arc<effects::FxMaps>, A::Error> {
    let maps = local_effect_maps_with(layer, rect, cx, alloc)?;
    effects::FxMaps::with_distant_shadows(maps, layer, rect, cx, alloc)
}

pub(crate) fn local_effect_maps_with<A: BufferAlloc>(layer: &Layer, rect: Rect, cx: &Ctx, alloc: &A) -> Result<std::sync::Arc<effects::FxMaps>, A::Error> {
    use std::hash::{Hash, Hasher};
    let projected = alloc.render_mode().is_some();
    let (mut region, clipped) = effect_region_in(layer, rect, cx, projected);
    // Non-local effects keep their whole source region, which a few distant pixels stretch over
    // the canvas: past the cap the effects are left out instead of allocating it.
    let region_px = u64::from(region.width()) * u64::from(region.height());
    if (effects::map_count(layer) as u64 + 1).saturating_mul(region_px).saturating_mul(4) > MAX_FX_BUILD_BYTES {
        region = Rect::EMPTY;
    }
    static NO_CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let paged_group = clipped && effects::distant_shadow_in_children(layer);
    let no_cache = *NO_CACHE.get_or_init(|| std::env::var_os("PHOTOCRAFT_FX_NOCACHE").is_some());
    if paged_group || no_cache {
        let generation = photocraft_raster::spill::read_error_generation();
        // A failed tile already present at entry does not advance the generation; never reuse or
        // retain a page for an unhealthy layer. The generation also separates pages after recovery.
        let key = (paged_group && !no_cache).then(|| (cx.layer_keys.identity(layer, cx), region, generation));
        let cacheable = key.is_some() && layer_scratch_is_healthy(layer) && photocraft_raster::spill::check_since(generation).is_ok();
        if cacheable
            && let Some(key) = key
            && let Some(maps) = cx.paged_fx.lock().unwrap_or_else(|e| e.into_inner()).maps.get(&key)
            && photocraft_raster::spill::check_since(generation).is_ok()
        {
            return Ok(maps.clone());
        }
        let reserved = reserve_build(effects::map_count(layer), region, cx, alloc)?;
        // Do not hold a cache lock while composing children: their maps may also be paged.
        let shape = if region.is_empty() { Vec::new() } else { effect_shape_with(layer, region, cx, alloc)? };
        let mut maps =
            effects::build_maps_prepared(layer, shape, region, &cx.light, &texture_ctx(layer, region, cx), cx.patterns, group_stroke_canvas(layer, cx));
        if paged_group && let Some((shape, whole)) = distant_group_stroke_bounds(layer, cx, alloc)? {
            maps.use_stroke_shape_bounds(shape, whole);
        }
        let maps = std::sync::Arc::new(maps);
        reserved.hand_over(cx, || track_live(&maps, cx, alloc));
        return Ok(match key {
            Some(key) if cacheable && photocraft_raster::spill::check_since(generation).is_ok() => {
                cx.paged_fx.lock().unwrap_or_else(|e| e.into_inner()).store(key, maps)
            }
            _ => maps,
        });
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if group_children_depend_on_canvas(layer) {
        (cx.canvas.x0, cx.canvas.y0, cx.canvas.x1, cx.canvas.y1).hash(&mut h);
    }
    cx.layer_keys.identity(layer, cx).hash(&mut h);
    // A plain group's gradient stroke spans the canvas, which cropping changes: so do the maps of a
    // group whose descendant has one (its shadow follows that stroke's alpha).
    if let Some(c) = canvas_framed_stroke(layer, cx) {
        (c.x0, c.y0, c.x1, c.y1).hash(&mut h);
    }
    // Converting a layer can reuse its exact tiles and ID but change how its stroke reads alpha.
    std::mem::discriminant(&layer.content).hash(&mut h);
    (region.x0, region.y0, region.x1, region.y1).hash(&mut h);
    (cx.light.angle.to_bits(), cx.light.altitude.to_bits()).hash(&mut h);
    let key = h.finish();
    // Prepared for this render (see `prepare_effects`): no global lookup, no build.
    if let Some((m, _)) = cx.fx_maps.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Ok(m.clone());
    }
    // Projected renders keep their maps in the per-render table only, never in the global cache.
    // Tiles that miss the same key at once each build it and the first insert wins, as in
    // `cached_effect_maps_with`: waiting for another build could deadlock under work stealing.
    if projected {
        let reserved = reserve_build(effects::map_count(layer), region, cx, alloc)?;
        let shape = if region.is_empty() { Vec::new() } else { effect_shape_with(layer, region, cx, alloc)? };
        let maps = std::sync::Arc::new(effects::build_maps_prepared(
            layer,
            shape,
            region,
            &cx.light,
            &texture_ctx(layer, region, cx),
            cx.patterns,
            group_stroke_canvas(layer, cx),
        ));
        return Ok(reserved.hand_over(cx, || cx.fx_maps.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_insert((maps, clipped)).0.clone()));
    }
    let maps = cached_effect_maps_with(layer, region, clipped, key, cx, alloc)?;
    Ok(cx.fx_maps.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_insert((maps, clipped)).0.clone())
}

/// Whether a group's rendered children include a canvas-relative gradient.
fn group_children_depend_on_canvas(layer: &Layer) -> bool {
    let LayerContent::Group(group) = &layer.content else { return false };
    fn depends(layer: &Layer) -> bool {
        let fill = matches!(&layer.content, LayerContent::Fill(photocraft_doc::Fill::Gradient { align: false, .. }));
        let effect = effects::has_effects(layer)
            && layer.effects.items.iter().filter(|e| e.enabled()).any(|e| match e {
                photocraft_doc::Effect::GradientOverlay { gradient, .. } => !gradient.align,
                photocraft_doc::Effect::Stroke(stroke) => {
                    matches!(&stroke.paint, photocraft_doc::FxPaint::Gradient(gradient) if !gradient.align)
                }
                _ => false,
            });
        let own = fill || effect;
        own || matches!(&layer.content, LayerContent::Group(group) if group.children.iter().filter(|child| child.visible).any(depends))
    }
    group.children.iter().filter(|child| child.visible).any(depends)
}

/// The frame a gradient stroke of `layer` spans when `layer` is a plain group: the document
/// canvas, not its children's bounds. The reference application lays it out so (#24131, measured
/// by the reporter: moving the group or cropping the canvas changes the stroke's colours). An
/// artboard, or a group inside one, keeps the stroke's own frame (not measured). `layer` is one of
/// `doc`'s own; the Free Transform preview asks for the group whose pixels it carries (#27074).
pub fn group_gradient_stroke_frame(doc: &Document, layer: &Layer) -> Option<Rect> {
    group_stroke_frame(layer, Some(doc), doc.bounds())
}

fn group_stroke_frame(layer: &Layer, doc: Option<&Document>, canvas: Rect) -> Option<Rect> {
    let LayerContent::Group(group) = &layer.content else { return None };
    let gradient =
        layer.effects.items.iter().any(|e| matches!(e, photocraft_doc::Effect::Stroke(st) if matches!(st.paint, photocraft_doc::FxPaint::Gradient(_))));
    if !gradient || group.artboard.is_some() || doc.is_some_and(|d| d.in_artboard(layer.id)) {
        return None;
    }
    Some(canvas)
}

/// [`group_gradient_stroke_frame`] in this render, where a plain group may be a raster proxy
/// ([`Ctx::proxy_group_stroke_frame`]).
pub(crate) fn group_stroke_canvas(layer: &Layer, cx: &Ctx) -> Option<Rect> {
    if let Some((ids, canvas)) = cx.proxy_group_stroke_frame
        && ids.contains(&layer.id)
    {
        return Some(canvas);
    }
    group_stroke_frame(layer, cx.board_doc, cx.canvas)
}

/// The canvas when `layer` or a group below it has a gradient stroke framed by it ([`group_stroke_canvas`]).
fn canvas_framed_stroke(layer: &Layer, cx: &Ctx) -> Option<Rect> {
    if let Some(c) = group_stroke_canvas(layer, cx) {
        return Some(c);
    }
    let LayerContent::Group(group) = &layer.content else { return None };
    group.children.iter().find_map(|c| canvas_framed_stroke(c, cx))
}

/// Builds `layer`'s maps over `region` from its `shape` there and fills `slot` with them (see
/// [`fill_slot`]).
fn build_fx_slot_maps(layer: &Layer, region: Rect, shape: Vec<f32>, generation: u64, key: u64, cx: &Ctx, slot: &FxSlot) -> std::sync::Arc<effects::FxMaps> {
    let tex = texture_ctx(layer, region, cx);
    let maps = effects::build_maps_prepared(layer, shape, region, &cx.light, &tex, cx.patterns, group_stroke_canvas(layer, cx));
    #[cfg(test)]
    count_build(layer.id.0);
    fill_slot(layer, std::sync::Arc::new(maps), tex.anchor, generation, key, cx, slot)
}

/// Fills `slot` with `maps` and returns the maps the slot holds: a concurrent fill that finished
/// first wins, so every tile shares one map. `generation` is the scratch read-error generation
/// from before the layer's pixels were read: maps whose shape came from a scratch placeholder
/// are returned for this frame but never cached.
fn fill_slot(
    layer: &Layer,
    maps: std::sync::Arc<effects::FxMaps>,
    anchor: (f64, f64),
    generation: u64,
    key: u64,
    cx: &Ctx,
    slot: &FxSlot,
) -> std::sync::Arc<effects::FxMaps> {
    let mut pin = Vec::new();
    let mut readable = true;
    let mut keep = |t: &std::sync::Arc<photocraft_raster::Tile>| {
        readable &= t.scratch_health().is_ok();
        pin.push(std::sync::Arc::downgrade(t));
    };
    layer_identity(layer, &mut std::collections::hash_map::DefaultHasher::new(), &mut keep);
    // Both exact and move identities use texture tile addresses.
    texture_identity(layer, cx, &mut std::collections::hash_map::DefaultHasher::new(), &mut keep);
    if !readable || photocraft_raster::spill::check_since(generation).is_err() {
        // Built from a scratch placeholder: use it for this frame, never cache it.
        return maps;
    }
    let bytes = pin.len().saturating_mul(std::mem::size_of::<photocraft_raster::Tile>() + 2 * std::mem::size_of::<usize>());
    #[cfg(test)]
    let entry = FxEntry { maps: maps.clone(), _pin: pin, bytes, anchor, layer: layer.id.0 };
    #[cfg(not(test))]
    let entry = FxEntry { maps: maps.clone(), _pin: pin, bytes, anchor };
    // Filled and counted under the cache lock, so eviction uncounts exactly what was counted:
    // only a fill that finds its slot still cached is counted (eviction may have dropped it).
    let lost = {
        let mut c = fx_cache().lock().unwrap_or_else(|e| e.into_inner());
        match slot.set(entry) {
            Ok(()) => {
                if c.map.get(&key).is_some_and(|s| std::sync::Arc::ptr_eq(s, slot))
                    && let Some(e) = slot.get()
                {
                    count_entry(&mut c, e);
                }
                None
            }
            Err(e) => Some(e),
        }
    };
    // A losing build's maps are freed outside the lock.
    drop(lost);
    slot.get().map_or(maps, |e| e.maps.clone())
}

/// Adds a cached entry to the byte count: its pins, and its arrays unless another cached entry
/// already counts them.
fn count_entry(c: &mut FxCache, e: &FxEntry) {
    let shared = c.arrays.entry(e.maps.arrays_id()).or_insert((0, e.maps.bytes()));
    shared.0 += 1;
    let added = e.bytes.saturating_add(if shared.0 == 1 { shared.1 } else { 0 });
    c.bytes = c.bytes.saturating_add(added);
    #[cfg(test)]
    {
        *c.layer_bytes.entry(e.layer).or_default() += added;
    }
}

/// The position-free key under which a whole-pixel move may reuse `layer`'s maps over `region`
/// (built elsewhere, at the same size), or `None` where a rebase couldn't be proven exact. It is
/// the GPU's move rule (`fx::shape_key` with an equal-size region): everything the maps are
/// built from except the shape, which [`moved_maps`] compares bit for bit, and the region's
/// origin. Unlike the GPU's key it holds the effects, since these maps are per effect.
///
/// Left out, rebuilt as before: maps that aren't [`effects::maps_are_local`] (their arithmetic
/// depends on where the region starts), a region clipped to the render rectangle (it follows the
/// render, not the layer), groups (their shape is their children's composite), fill layers (laid
/// out over their absolute frame, as on the GPU) and a bevel texture not linked with the layer
/// (it tiles from the canvas origin).
fn move_key(layer: &Layer, region: Rect, clipped: bool, cx: &Ctx) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    if clipped || region.is_empty() || !effects::maps_are_local(layer) {
        return None;
    }
    if matches!(layer.content, LayerContent::Group(_) | LayerContent::Fill(_) | LayerContent::Adjustment(_)) {
        return None;
    }
    if bevel_textures(layer).any(|t| !t.link) {
        return None;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    h.write_u8(0x4d);
    layer.id.0.hash(&mut h);
    layer.fill_opacity.to_bits().hash(&mut h);
    std::mem::discriminant(&layer.content).hash(&mut h);
    effect_outline(layer).is_some().hash(&mut h);
    // The effects without their reference point: where a linked texture anchors is checked
    // against the move itself (`anchor_follows`).
    format!("{:?}", layer.effects.items).hash(&mut h);
    // The settings name a texture's pattern, not its pixels: a pattern redefined under the same
    // id and name must not lend its old maps to the moved layer.
    texture_identity(layer, cx, &mut h, &mut |_| {});
    layer.effects.enabled.hash(&mut h);
    layer.advanced.hash(&mut h);
    layer.blend_if.hash(&mut h);
    (cx.light.angle.to_bits(), cx.light.altitude.to_bits()).hash(&mut h);
    (region.width(), region.height()).hash(&mut h);
    Some(h.finish())
}

/// Identity of what the enabled bevels' textures resolve to: each pattern's size and pixels (its
/// tile addresses, passed to `pin` as in [`layer_identity`]) and the whole
/// [`crate::pattern::PatternSpace`] they are painted in, not only its colour mode: the ordinary
/// and the profile-aware Grayscale preparation share a mode but sample different greys. The
/// cached entry pins those tiles, so a redefined pattern can't take their addresses.
pub(super) fn texture_identity(
    layer: &Layer,
    cx: &Ctx,
    h: &mut std::collections::hash_map::DefaultHasher,
    pin: &mut dyn FnMut(&std::sync::Arc<photocraft_raster::Tile>),
) {
    use std::hash::Hash;
    let mut any = false;
    for t in bevel_textures(layer) {
        any = true;
        match photocraft_doc::pattern::find(cx.patterns.source(), &t.id, &t.name) {
            Some(p) => (1u8, p.width, p.height, p.is_paintable(), surface_fp(&p.surface, pin)).hash(h),
            None => 0u8.hash(h),
        }
    }
    if any {
        (cx.mode, cx.patterns.space()).hash(h);
    }
}

/// The enabled bevels' textures: the only map input that reads the texture anchor.
fn bevel_textures(layer: &Layer) -> impl Iterator<Item = &photocraft_doc::BevelTexture> {
    layer.effects.items.iter().filter(|e| e.enabled()).filter_map(|e| match e {
        photocraft_doc::Effect::BevelEmboss(b) => b.texture.as_ref(),
        _ => None,
    })
}

/// Whether every linked bevel texture tiles from an origin that moved by exactly `d`, so each
/// map pixel samples the texture at the same tile coordinates as before. The texture places
/// pixel `x` at `x + 0.5 − (anchor + phase)` (`Placement::anchored`). Both `x` and the origin
/// moved by `d` without rounding, so each difference rounds from the same real number to the
/// same float: that holds only when `old + d` is exact and equals `new`, which the error term of
/// a two-sum checks.
fn anchor_follows(layer: &Layer, old: (f64, f64), new: (f64, f64), d: (i32, i32)) -> bool {
    fn exact_sum(a: f64, b: f64) -> Option<f64> {
        let s = a + b;
        let bb = s - a;
        let err = (a - (s - bb)) + (b - bb);
        (s.is_finite() && err == 0.0).then_some(s)
    }
    bevel_textures(layer).all(|t| {
        let axis = |old: f64, new: f64, phase: f32, d: i32| {
            let (o_old, o_new) = (old + f64::from(phase), new + f64::from(phase));
            exact_sum(o_old, f64::from(d)).is_some_and(|s| s.to_bits() == o_new.to_bits())
        };
        t.link && axis(old.0, new.0, t.phase.0, d.0) && axis(old.1, new.1, t.phase.1, d.1)
    })
}

/// What [`moved_maps`] found for a region.
enum MovedMaps {
    /// The moved-from entry's maps rebased onto the region, with the region's anchor.
    Reused(std::sync::Arc<effects::FxMaps>, (f64, f64)),
    /// Nothing to reuse: the maps are built afresh, from the layer's shape over the region when
    /// the check already computed it.
    Miss(Option<Vec<f32>>),
}

/// Maps for `layer` over `region` reused from the latest entry with the same [`move_key`]: when
/// that entry covers an equal-size region and the layer's shape over `region` equals the one it
/// was built from bit for bit, every map is the same array at a new origin.
fn moved_maps<A: BufferAlloc>(layer: &Layer, region: Rect, mk: u64, cx: &Ctx, alloc: &A) -> Result<MovedMaps, A::Error> {
    let found = {
        let c = fx_cache().lock().unwrap_or_else(|e| e.into_inner());
        c.moves.get(&mk).and_then(|k| c.map.get(k)).and_then(|s| s.get()).map(|e| (e.maps.clone(), e.anchor))
    };
    let Some((old, old_anchor)) = found else { return Ok(MovedMaps::Miss(None)) };
    let from = old.rect();
    if from.width() != region.width() || from.height() != region.height() {
        return Ok(MovedMaps::Miss(None));
    }
    let d = (region.x0.saturating_sub(from.x0), region.y0.saturating_sub(from.y0));
    let anchor = texture_ctx(layer, region, cx).anchor;
    if !anchor_follows(layer, old_anchor, anchor, d) {
        return Ok(MovedMaps::Miss(None));
    }
    let shape = effect_shape_with(layer, region, cx, alloc)?;
    let same = shape.len() == old.shape().len() && shape.iter().zip(old.shape()).all(|(a, b)| a.to_bits() == b.to_bits());
    if !same {
        return Ok(MovedMaps::Miss(Some(shape)));
    }
    Ok(MovedMaps::Reused(std::sync::Arc::new(old.rebased((region.x0, region.y0))), anchor))
}

fn evict_fx_cache_over_budget(key: u64) {
    let mut c = fx_cache().lock().unwrap_or_else(|e| e.into_inner());
    let budget = effect_cache_budget();
    while c.bytes > budget && c.order.len() > 1 {
        let Some(old) = c.order.pop_front() else { break };
        if old == key {
            c.order.push_back(old);
            continue;
        }
        remove_entry(&mut c, old);
    }
    // The current entry alone over the budget: its callers hold the maps, the cache must not.
    if c.bytes > budget && c.map.contains_key(&key) {
        c.order.retain(|k| *k != key);
        remove_entry(&mut c, key);
    }
}

/// Drops the entry under `key` (already out of `order`) from the cache and its bytes from the
/// count: its pins, and its arrays once no other cached entry shares them (a moved entry keeps
/// them alive).
fn remove_entry(c: &mut FxCache, key: u64) {
    if let Some(s) = c.map.remove(&key)
        && let Some(e) = s.get()
    {
        let id = e.maps.arrays_id();
        let mut freed = e.bytes;
        if let Some(shared) = c.arrays.get_mut(&id) {
            shared.0 = shared.0.saturating_sub(1);
            if shared.0 == 0 {
                freed = freed.saturating_add(shared.1);
                c.arrays.remove(&id);
            }
        }
        c.bytes = c.bytes.saturating_sub(freed);
        #[cfg(test)]
        if let Some(b) = c.layer_bytes.get_mut(&e.layer) {
            *b = b.saturating_sub(freed);
        }
    }
    unindex_move(c, key);
}

/// Drops the move-index record of the entry under `key`, unless a newer entry has taken it.
fn unindex_move(c: &mut FxCache, key: u64) {
    if let Some(mk) = c.move_of.remove(&key)
        && c.moves.get(&mk) == Some(&key)
    {
        c.moves.remove(&mk);
    }
}

/// The layer's effect maps from the global cache, built on a miss.
///
/// Never waits for another thread's build (#276): this can run on a Rayon worker inside a tile,
/// and the build itself runs Rayon work. A worker waiting on that work may steal another tile of
/// the same layer; had it blocked on a once-init held further up its own stack, it would deadlock.
/// Instead a miss builds the maps here and the first finished build is kept. Renders build every
/// layer's maps before their parallel tiles (`prepare_effects`), so tiles rarely miss.
fn cached_effect_maps_with<A: BufferAlloc>(
    layer: &Layer,
    region: Rect,
    clipped: bool,
    key: u64,
    cx: &Ctx,
    alloc: &A,
) -> Result<std::sync::Arc<effects::FxMaps>, A::Error> {
    let slot = {
        let mut c = fx_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = c.map.get(&key) {
            s.clone()
        } else {
            let s: FxSlot = Default::default();
            c.map.insert(key, s.clone());
            c.order.push_back(key);
            s
        }
    };
    let maps = match slot.get() {
        Some(e) => e.maps.clone(),
        None => {
            let generation = photocraft_raster::spill::read_error_generation();
            let mk = move_key(layer, region, clipped, cx);
            let build = || -> Result<std::sync::Arc<effects::FxMaps>, A::Error> {
                let shape = match mk {
                    Some(mk) => match moved_maps(layer, region, mk, cx, alloc)? {
                        // The arrays are shared with the entry moved from and counted once for both.
                        MovedMaps::Reused(maps, anchor) => return Ok(fill_slot(layer, maps, anchor, generation, key, cx, &slot)),
                        MovedMaps::Miss(shape) => shape,
                    },
                    None => None,
                };
                let shape = match shape {
                    Some(s) => s,
                    None if region.is_empty() => Vec::new(),
                    None => effect_shape_with(layer, region, cx, alloc)?,
                };
                Ok(build_fx_slot_maps(layer, region, shape, generation, key, cx, &slot))
            };
            match build() {
                Ok(maps) => {
                    // Only a filled slot still in the cache can be moved from (one built from
                    // unreadable tiles stays empty, and one evicted meanwhile would leave a stale
                    // index entry).
                    if let Some(mk) = mk
                        && slot.get().is_some()
                    {
                        let mut c = fx_cache().lock().unwrap_or_else(|e| e.into_inner());
                        if c.map.get(&key).is_some_and(|s| std::sync::Arc::ptr_eq(s, &slot)) {
                            c.moves.insert(mk, key);
                            c.move_of.insert(key, mk);
                        }
                    }
                    maps
                }
                Err(error) => {
                    // Allocation failures never publish a partial cache entry. If another renderer
                    // finished the same slot while this one failed, use that complete result.
                    let mut c = fx_cache().lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(entry) = slot.get() {
                        entry.maps.clone()
                    } else {
                        if c.map.get(&key).is_some_and(|current| std::sync::Arc::ptr_eq(current, &slot)) {
                            c.map.remove(&key);
                            c.order.retain(|candidate| *candidate != key);
                            unindex_move(&mut c, key);
                        }
                        return Err(error);
                    }
                }
            }
        }
    };
    // Evict the oldest entries over budget (never the one just used).
    evict_fx_cache_over_budget(key);
    Ok(maps)
}

/// Held by tests that read the effect cache across renders; [`purge_effect_cache`] takes it, so
/// a test purging in parallel waits instead of emptying the cache between their renders.
#[cfg(test)]
pub(crate) static FX_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
fn build_counts() -> &'static std::sync::Mutex<std::collections::HashMap<u64, usize>> {
    static B: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u64, usize>>> = std::sync::OnceLock::new();
    B.get_or_init(Default::default)
}

#[cfg(test)]
fn count_build(layer: u64) {
    *build_counts().lock().unwrap_or_else(|e| e.into_inner()).entry(layer).or_default() += 1;
}

/// How many times the maps of the layer with id `layer` were built (not reused).
#[cfg(test)]
pub(crate) fn fx_builds(layer: u64) -> usize {
    build_counts().lock().unwrap_or_else(|e| e.into_inner()).get(&layer).copied().unwrap_or(0)
}

/// The cached entries of the layer with id `layer`: their maps and their own bytes (pins).
#[cfg(test)]
pub(crate) fn fx_entries(layer: u64) -> Vec<(std::sync::Arc<effects::FxMaps>, usize)> {
    let c = fx_cache().lock().unwrap_or_else(|e| e.into_inner());
    c.map.values().filter_map(|s| s.get()).filter(|e| e.layer == layer).map(|e| (e.maps.clone(), e.bytes)).collect()
}

/// The part of [`effect_cache_bytes`] held by the layer with id `layer`.
#[cfg(test)]
pub(crate) fn fx_layer_bytes(layer: u64) -> usize {
    fx_cache().lock().unwrap_or_else(|e| e.into_inner()).layer_bytes.get(&layer).copied().unwrap_or(0)
}

/// Evicts the cached entries of the layer with id `layer` whose maps match `which`, as the
/// budget would.
#[cfg(test)]
pub(crate) fn fx_evict(layer: u64, which: impl Fn(&effects::FxMaps) -> bool) {
    let mut c = fx_cache().lock().unwrap_or_else(|e| e.into_inner());
    let keys: Vec<u64> = c.map.iter().filter(|(_, s)| s.get().is_some_and(|e| e.layer == layer && which(&e.maps))).map(|(k, _)| *k).collect();
    for k in keys {
        remove_entry(&mut c, k);
        c.order.retain(|o| *o != k);
    }
}
