use super::content::empty_in;
use super::fx_cache::{distant_group_stroke_bounds, fx_over_budget, layer_identity, local_effect_maps_with, texture_identity};
use super::{Buffer, BufferAlloc, Document, InfallibleBufferAlloc, Layer, LayerContent, Rect, adjust, advanced, effects, pattern};

type VectorMaskSlot = std::sync::Arc<std::sync::OnceLock<photocraft_vector::CompiledVectorMask>>;

#[derive(Default)]
pub(crate) struct RenderVectorMasks {
    /// Compiled masks by content. Callers pass temporary clones (see `advanced.rs`), so an
    /// address cannot identify a mask: a dropped clone's address is reused by the next one.
    masks: std::sync::Mutex<std::collections::HashMap<u64, Vec<(photocraft_doc::VectorMask, VectorMaskSlot)>>>,
}

/// Equal masks have equal fingerprints; unequal ones rarely share one.
fn mask_fingerprint(mask: &photocraft_doc::VectorMask) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (mask.enabled, mask.linked, mask.density.to_bits(), mask.feather.to_bits(), mask.path.inverted, mask.path.fill_rule as u8, mask.path.subpaths.len())
        .hash(&mut h);
    for sub in &mask.path.subpaths {
        (sub.closed, sub.op as u8, sub.knots.len()).hash(&mut h);
        for k in &sub.knots {
            (
                k.anchor.x.to_bits(),
                k.anchor.y.to_bits(),
                k.in_ctrl.x.to_bits(),
                k.in_ctrl.y.to_bits(),
                k.out_ctrl.x.to_bits(),
                k.out_ctrl.y.to_bits(),
                k.smooth,
            )
                .hash(&mut h);
        }
    }
    h.finish()
}

impl RenderVectorMasks {
    pub(crate) fn values(&self, mask: &photocraft_doc::VectorMask, rect: Rect) -> Vec<f32> {
        let slot = {
            let mut masks = self.masks.lock().unwrap_or_else(|e| e.into_inner());
            // A cheap content fingerprint picks the bucket, so a lookup compares only masks that
            // already look alike instead of every mask the render has seen (quadratic in layers).
            let bucket = masks.entry(mask_fingerprint(mask)).or_default();
            match bucket.iter().find(|(m, _)| {
                m.enabled == mask.enabled
                    && m.linked == mask.linked
                    && m.density.to_bits() == mask.density.to_bits()
                    && m.feather.to_bits() == mask.feather.to_bits()
                    && m.path == mask.path
            }) {
                Some((_, slot)) => slot.clone(),
                None => {
                    let slot = VectorMaskSlot::default();
                    bucket.push((mask.clone(), slot.clone()));
                    slot
                }
            }
        };
        // Compilation is sequential. Rendering can enter Rayon and must happen after
        // initialization, so waiting tiles cannot re-enter a slot still being built.
        let compiled = slot.get_or_init(|| photocraft_vector::CompiledVectorMask::new(mask));
        super::par::nested(|| compiled.render(rect))
    }
}

/// Raster proxies of plain groups, and the canvas their gradient strokes span.
pub(crate) type ProxyStrokeFrame<'a> = (&'a [photocraft_doc::LayerId], Rect);

/// Rendering context shared down the tree.
pub(crate) struct Ctx<'a> {
    /// Document canvas: fill layers and gradients are laid out relative to it, never to the render rect.
    pub(crate) canvas: Rect,
    /// Tone transfer used by adjustments that work in linear light.
    pub(crate) transfer: adjust::Transfer,
    /// Global light for layer effects.
    pub(crate) light: photocraft_doc::GlobalLight,
    /// Prepared document patterns, shared across all tiles and bands of this render call.
    pub(crate) patterns: &'a pattern::PreparedPatterns<'a>,
    /// The document's colour mode (channel restrictions name its channels).
    pub(crate) mode: photocraft_color::ColorMode,
    pub(crate) depth: photocraft_color::SampleType,
    /// At most 1 MiB of tone tables, initialized once and shared by this render's tiles and bands.
    pub(crate) tone_luts: Vec<(&'a photocraft_doc::Adjustment, std::sync::OnceLock<[Vec<f32>; 4]>)>,
    pub(crate) vector_masks: RenderVectorMasks,
    /// Feathered combined masks this render keeps across output tiles.
    pub(crate) held_masks: super::masks::HeldMasks,
    pub(crate) cmyk_shapes: super::shape_split::RenderCmykShapes,
    pub(crate) projected_shapes: super::shape_split::RenderProjectedShapes,
    /// Effect maps used by this render, by cache key: built before the parallel tiles (see
    /// [`prepare_effects`]) and held for the whole render (or band, for maps clipped to it: the
    /// `bool`), so eviction can't force a rebuild.
    pub(crate) fx_maps: std::sync::Mutex<std::collections::HashMap<u64, (std::sync::Arc<effects::FxMaps>, bool)>>,
    /// The rectangle being rendered (a band of [`render_bands`]); see `fx_cache::effect_region_in`.
    pub(crate) fx_clip: std::sync::Mutex<Option<Rect>>,
    /// Bounded group pages shared while rendering the current band, and (in a projected render) the
    /// pages and displaced shadow maps still in use, which count as held.
    pub(crate) paged_fx: std::sync::Mutex<super::fx_cache::PagedFxMaps>,
    /// Taken by a projected render while it checks a build against its memory limit and while a
    /// finished build turns from reserved into held, so a check never sees it as neither. Taken
    /// before `fx_maps` and `paged_fx`, never while something is built.
    pub(crate) fx_admission: std::sync::Mutex<()>,
    /// Gradient stroke shape/whole-region bounds for groups with displaced child shadows.
    pub(crate) paged_stroke_bounds: std::sync::Mutex<std::collections::HashMap<(u64, u64), (Rect, Rect)>>,
    /// The whole-region effect maps of this render's layers wouldn't fit in the effect cache
    /// together ([`fx_over_budget`]), so local ones are clipped to the render rect (#8330).
    pub(crate) fx_over_budget: bool,
    /// The document context for effects, layer identities and knockout targets, when available.
    /// The compositing scope decides whether knockouts can reach its Background.
    pub(crate) doc: Option<&'a Document>,
    /// Raster proxies of plain groups in a temporary transform preview, and their original
    /// canvas frame in work pixels. The rest of the temporary document keeps its own frames.
    pub(crate) proxy_group_stroke_frame: Option<ProxyStrokeFrame<'a>>,
    /// A temporary render of an isolated Inner Bevel pass for a clipped pixel layer.
    pub(crate) inner_bevel_layer: Option<&'a Layer>,
    /// Effect-map identities of this render's document layers (see [`LayerKeys`]).
    pub(crate) layer_keys: LayerKeys,
    /// Whether 8-bit RGB Curves put each channel's output on a whole level
    /// ([`adjust::tone_luts_depth_in`]); false for the split route's CMYK stand-ins.
    pub(crate) curve_levels: bool,
    /// Native gradient inputs for the CMYK stand-in, kept out of whole-canvas caches.
    pub(crate) ink_source: Option<(&'a Document, [usize; 3])>,
    /// The haze colours of this render's Dehaze layers (see [`HazeColours`]).
    pub(crate) haze: HazeColours,
}

/// What a layer that reads the whole image ([`adjust::whole_image`]) needs of it.
#[derive(Clone)]
pub(crate) enum Found {
    /// Dehaze: the haze colour (linear light, per channel).
    Haze([f32; 3]),
    /// Light: the image's tones.
    Light(adjust::light::LightImage),
}

/// A layer and the pass it was drawn in ([`HAZE_PASS`]).
type InPass = (photocraft_doc::LayerId, u64);

/// What was found for each Dehaze and Light layer, by its id and the pass it was drawn in.
pub(crate) type HazeByLayer = std::collections::HashMap<InPass, Found>;

/// The settings of the Light layers resolved for their images, with the settings they are for.
type LightTones = std::collections::HashMap<InPass, (craft_develop::image_tone::ToneControls, std::sync::Arc<adjust::light::LightTone>)>;

thread_local! {
    /// Which pass over its groups a layer is drawn in: 0, or inside [`isolated_haze_pass`] a
    /// number made of the groups drawn once more.
    static HAZE_PASS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

struct RestorePass(u64);

impl Drop for RestorePass {
    fn drop(&mut self) {
        HAZE_PASS.set(self.0);
    }
}

/// Runs `f`, which draws a tile from its document's root. A thread waiting for Rayon inside
/// [`isolated_haze_pass`] can be handed another tile, which is not in that pass.
pub(crate) fn root_haze_pass<R>(f: impl FnOnce() -> R) -> R {
    let _restore = RestorePass(HAZE_PASS.replace(0));
    f()
}

/// Runs `f`, which draws `group` isolated after it was already drawn into its backdrop: a Dehaze
/// or Light layer inside has another input there, so another haze colour or tones.
pub(crate) fn isolated_haze_pass<R>(group: photocraft_doc::LayerId, f: impl FnOnce() -> R) -> R {
    let outer = HAZE_PASS.get();
    let _restore = RestorePass(outer);
    HAZE_PASS.set(outer.wrapping_mul(0x0100_0000_01b3).wrapping_add(group.0).wrapping_add(1));
    f()
}

/// The haze colour of each Dehaze layer of a render (`adjust::clarity`), by the layer's id
/// (an address would not survive the copies `advanced::effects_source` makes of a group): the
/// brightest colour of the layer's whole input, which no tile holds. `render::prepare_haze` finds
/// them before tiles start, by one render of the whole area with `record` set: each Dehaze layer
/// there sees its whole input and records its colour. A Light layer's image is found the same way
/// (`adjust::light`).
#[derive(Default)]
pub(crate) struct HazeColours {
    /// `None` until prepared: a layer then uses the brightest colour of the buffer it is given.
    pub(crate) colours: std::sync::Mutex<Option<HazeByLayer>>,
    pub(crate) record: bool,
    tones: std::sync::Mutex<LightTones>,
}

impl HazeColours {
    /// A recorder for the render that finds the colours.
    pub(crate) fn recording() -> Self {
        Self { colours: std::sync::Mutex::new(Some(Default::default())), record: true, tones: Default::default() }
    }

    pub(crate) fn prepared(&self) -> bool {
        self.colours.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// The haze colour for layer `id` applied to `buf`: the prepared one, or else `buf`'s own
    /// (recorded when this is a recorder). `linear`: `buf` holds linear light, not encoded samples.
    fn colour(&self, id: photocraft_doc::LayerId, buf: &Buffer, linear: bool) -> [f32; 3] {
        let mut colours = self.colours.lock().unwrap_or_else(|e| e.into_inner());
        let key = (id, HAZE_PASS.get());
        // A colour found for the first pass only is still one every tile shares.
        let known = colours.as_ref().and_then(|m| m.get(&key).or_else(|| if self.record { None } else { m.get(&(id, 0)) }));
        if let Some(Found::Haze(c)) = known {
            return *c;
        }
        let own = adjust::clarity::haze_of(buf, linear);
        if self.record
            && let Some(m) = colours.as_mut()
        {
            m.insert(key, Found::Haze(own));
        }
        own
    }

    /// The image of the Light layer `id` applied to `buf`, found and recorded as [`Self::colour`].
    fn light_image(&self, id: photocraft_doc::LayerId, buf: &Buffer) -> Option<adjust::light::LightImage> {
        let key = (id, HAZE_PASS.get());
        {
            let colours = self.colours.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(Found::Light(image)) = colours.as_ref().and_then(|m| m.get(&key).or_else(|| if self.record { None } else { m.get(&(id, 0)) })) {
                return Some(image.clone());
            }
            // The render that looked for it never reached the layer: every tile leaves out the
            // settings that need it, rather than each taking its own tones.
            if colours.is_some() && !self.record {
                return None;
            }
        }
        // Measured outside the lock: it uses Rayon, whose threads may be drawing tiles that wait for it.
        let own = adjust::light::LightImage::new(buf)?;
        if self.record
            && let Some(m) = self.colours.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
        {
            m.insert(key, Found::Light(own.clone()));
        }
        Some(own)
    }

    /// Applies the Light layer `id` with `controls` to `buf`.
    fn apply_light(&self, id: photocraft_doc::LayerId, controls: &craft_develop::image_tone::ToneControls, buf: &mut Buffer) {
        if controls.is_identity() {
            return;
        }
        // An image that was not found is the buffer's own, which is no other tile's.
        let shared = !controls.reads_image() || self.record || self.prepared();
        let key = (id, HAZE_PASS.get());
        let resolved = {
            let tones = self.tones.lock().unwrap_or_else(|e| e.into_inner());
            tones.get(&key).filter(|(c, _)| shared && c == controls).map(|(_, t)| t.clone())
        };
        let tone = match resolved {
            Some(tone) => tone,
            None => {
                let image = if controls.reads_image() { self.light_image(id, buf) } else { None };
                let tone = std::sync::Arc::new(adjust::light::LightTone::new(controls, image.as_ref()));
                if shared {
                    self.tones.lock().unwrap_or_else(|e| e.into_inner()).insert(key, (*controls, tone.clone()));
                }
                tone
            }
        };
        tone.apply(buf);
    }

    /// Hands over what a recording found (or a render before it), and resolves the Light layers of
    /// `lights` for it, so that no tile has to.
    pub(crate) fn supply(&self, found: HazeByLayer, lights: &[(photocraft_doc::LayerId, craft_develop::image_tone::ToneControls)]) {
        let mut tones = LightTones::new();
        for (key, f) in &found {
            if let Found::Light(image) = f
                && let Some((_, controls)) = lights.iter().find(|(id, _)| *id == key.0)
            {
                tones.insert(*key, (*controls, std::sync::Arc::new(adjust::light::LightTone::new(controls, Some(image)))));
            }
        }
        *self.tones.lock().unwrap_or_else(|e| e.into_inner()) = tones;
        *self.colours.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
    }
}

/// Memo of effect-map input identities for this render. A layer and its resolved bevel textures
/// are unchanged across tiles, so hash them once per layer per render. Only layers that sit in
/// the document tree are memoised by address: the document
/// is borrowed for the whole render, so no other object can live at such an address. Temporary
/// copies (`advanced::effects_source`) are never in the tree and always take the full path.
#[derive(Default)]
pub(crate) struct LayerKeys {
    /// Addresses of every layer in the document tree, collected on first use.
    in_doc: std::sync::OnceLock<std::collections::HashSet<usize>>,
    ids: std::sync::Mutex<std::collections::HashMap<usize, u64>>,
    /// Identities computed (tests count them).
    #[cfg(test)]
    pub(crate) built: std::sync::atomic::AtomicUsize,
}

impl LayerKeys {
    pub(crate) fn identity(&self, layer: &Layer, cx: &Ctx) -> u64 {
        let addr = std::ptr::from_ref(layer) as usize;
        let in_doc = cx.doc.is_some_and(|d| self.in_doc.get_or_init(|| doc_layer_addresses(d)).contains(&addr));
        if in_doc {
            let mut ids = self.ids.lock().unwrap_or_else(|e| e.into_inner());
            // The identity hashes immutable layer data and resolved bevel-texture inputs.
            // It neither starts Rayon work nor re-enters this memo. Keep the miss and insertion atomic.
            *ids.entry(addr).or_insert_with(|| self.compute(layer, cx))
        } else {
            self.compute(layer, cx)
        }
    }

    fn compute(&self, layer: &Layer, cx: &Ctx) -> u64 {
        use std::hash::Hasher;
        #[cfg(test)]
        self.built.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        layer_identity(layer, &mut h, &mut |_| {});
        texture_identity(layer, cx, &mut h, &mut |_| {});
        h.finish()
    }
}

/// Addresses of all layers of `doc` (groups' children included).
fn doc_layer_addresses(doc: &Document) -> std::collections::HashSet<usize> {
    let mut out = std::collections::HashSet::new();
    let mut todo: Vec<&Layer> = doc.layers.iter().collect();
    while let Some(l) = todo.pop() {
        out.insert(std::ptr::from_ref(l) as usize);
        if let LayerContent::Group(g) = &l.content {
            todo.extend(g.children.iter());
        }
    }
    out
}

impl<'a> Ctx<'a> {
    pub(crate) fn for_doc(doc: &'a Document, patterns: &'a pattern::PreparedPatterns<'a>) -> Self {
        Self {
            doc: Some(doc),
            proxy_group_stroke_frame: None,
            inner_bevel_layer: None,
            canvas: doc.bounds(),
            transfer: adjust::Transfer::for_profile(doc.mode, doc.depth, doc.icc_profile.as_ref()),
            light: doc.global_light,
            patterns,
            mode: doc.mode,
            depth: doc.depth,
            vector_masks: RenderVectorMasks::default(),
            held_masks: Default::default(),
            cmyk_shapes: Default::default(),
            projected_shapes: Default::default(),
            fx_maps: Default::default(),
            fx_clip: Default::default(),
            paged_fx: Default::default(),
            fx_admission: Default::default(),
            paged_stroke_bounds: Default::default(),
            fx_over_budget: fx_over_budget(&doc.layers, doc.bounds()),
            layer_keys: Default::default(),
            tone_luts: prepare_tones(&doc.layers, 0),
            curve_levels: true,
            ink_source: None,
            haze: HazeColours::default(),
        }
    }

    /// Start rendering `rect`: effect maps clipped to the previous rectangle are let go.
    pub(crate) fn set_fx_clip(&self, rect: Rect) {
        let mut clip = self.fx_clip.lock().unwrap_or_else(|e| e.into_inner());
        if *clip != Some(rect) {
            *clip = Some(rect);
            self.fx_maps.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, (_, clipped)| !*clipped);
            *self.paged_fx.lock().unwrap_or_else(|e| e.into_inner()) = Default::default();
            self.projected_shapes.release_band();
        }
    }

    /// [`apply_adjustment`](Self::apply_adjustment) of layer `id`'s adjustment: one that reads the
    /// whole image gets the colour or tones found for that layer.
    pub(crate) fn apply_layer_adjustment(&self, id: photocraft_doc::LayerId, adj: &photocraft_doc::Adjustment, buf: &mut Buffer) {
        if let Some(controls) = adjust::light::controls(adj)
            && photocraft_doc::Adjustment::holds_light(self.mode, self.depth)
        {
            self.haze.apply_light(id, &controls, buf);
        } else if matches!(adj, photocraft_doc::Adjustment::ClarityDehaze { .. }) && adjust::whole_image(adj) {
            let haze = self.haze.colour(id, buf, self.transfer.is_linear());
            adjust::clarity::with_haze(haze, || self.apply_adjustment(adj, buf));
        } else {
            self.apply_adjustment(adj, buf);
        }
    }

    pub(crate) fn apply_adjustment(&self, adj: &photocraft_doc::Adjustment, buf: &mut Buffer) {
        // RAW Develop develops each tile as its part of the canvas, so Vignette and Grain line up
        // across tiles (#1755).
        if let photocraft_doc::Adjustment::RawDevelop { settings } = adj {
            adjust::raw_develop::apply(settings, buf, self.canvas, Some(self.depth), self.mode);
            return;
        }
        let cached = self.tone_luts.iter().find(|(a, _)| std::ptr::eq(*a, adj));
        // Without a cached table, only a stand-in's tables (unrounded Curves) are built here;
        // other documents take `apply_in`, which builds the same tables as `for_doc` would.
        if let photocraft_doc::Adjustment::Levels { space, .. } | photocraft_doc::Adjustment::Curves { space, .. } = adj
            && !matches!(adj, photocraft_doc::Adjustment::Levels { space: photocraft_doc::adjust::ToneSpace::Rgb, .. } if self.depth == photocraft_color::SampleType::F32)
            && (cached.is_some() || !self.curve_levels)
        {
            let identity = adjust::float_tone_identity(adj, Some(self.depth));
            if identity == [true; 3] {
                return;
            }
            let extrapolate = adjust::float_tone_extrapolates(adj, Some(self.depth), self.mode);
            let tables = || adjust::tone_luts_depth_in(adj, Some(self.depth), self.curve_levels);
            let built;
            let luts = match cached {
                Some((_, luts)) => luts.get_or_init(tables),
                None => {
                    built = tables();
                    &built
                }
            };
            adjust::apply_tone(buf, *space, luts, identity, extrapolate);
        } else {
            adjust::apply_in_canvas(adj, buf, self.transfer, Some(self.depth), self.mode, self.canvas);
        }
    }
}

pub(crate) fn prepare_tones(layers: &[Layer], depth: u32) -> Vec<(&photocraft_doc::Adjustment, std::sync::OnceLock<[Vec<f32>; 4]>)> {
    let mut out = Vec::new();
    for layer in layers.iter().filter(|l| l.visible) {
        if out.len() == 16 {
            break;
        }
        match &layer.content {
            LayerContent::Adjustment(a @ (photocraft_doc::Adjustment::Levels { .. } | photocraft_doc::Adjustment::Curves { .. })) => {
                out.push((a, Default::default()))
            }
            LayerContent::Group(g) if depth < PREPARE_DEPTH => out.extend(prepare_tones(&g.children, depth + 1).into_iter().take(16 - out.len())),
            _ => {}
        }
    }
    out
}

/// Deepest group nesting preparation walks (deeper layers prepare on demand).
pub(crate) const PREPARE_DEPTH: u32 = 64;

/// Build the effect maps of every visible layer in `layers` (groups included) that can reach
/// `rect` before tiles render in parallel, layers concurrently on native targets, each build
/// inside `setting` (the tiles' thread-local colour setting). Tiles then only read finished maps:
/// none builds one while others need it (#276), and none duplicates another's build. Builds never
/// wait on each other (`cached_effect_maps_with`), so building them in parallel can't deadlock.
pub(crate) fn prepare_effects(layers: &[Layer], rect: Rect, cx: &Ctx, setting: impl Fn(&mut dyn FnMut()) + Sync) {
    let _ = prepare_effects_with(layers, rect, cx, &InfallibleBufferAlloc, |build| {
        let mut infallible = || match build() {
            Ok(()) => (),
            Err(never) => match never {},
        };
        setting(&mut infallible);
        Ok(())
    });
}

/// Fallible counterpart of [`prepare_effects`], used by the compositor before it starts tiles.
pub(crate) fn prepare_effects_with<A, F>(layers: &[Layer], rect: Rect, cx: &Ctx, alloc: &A, setting: F) -> Result<(), A::Error>
where
    A: BufferAlloc + Sync,
    F: Fn(&mut dyn FnMut() -> Result<(), A::Error>) -> Result<(), A::Error> + Sync,
{
    let mut todo = Vec::new();
    effect_layers(layers, rect, 0, &mut todo);
    let build = |l: &std::borrow::Cow<Layer>| {
        if effects::distant_shadow_in_children(l) {
            return setting(&mut || distant_group_stroke_bounds(l, cx, alloc).map(|_| ()));
        }
        setting(&mut || local_effect_maps_with(l, rect, cx, alloc).map(|_| ()))
    };
    // A projected render works within a memory limit: one build at a time, so what it needs does
    // not depend on the number of cores.
    #[cfg(not(target_arch = "wasm32"))]
    if todo.len() > 1 && alloc.render_mode().is_none() && super::multithreaded() {
        use rayon::prelude::*;
        return todo.par_iter().try_for_each(build);
    }
    todo.iter().try_for_each(build)
}

/// The visible layers of `layers` (groups included) with effects that can reach `rect`.
pub(crate) fn effect_layers<'l>(layers: &'l [Layer], rect: Rect, depth: u32, out: &mut Vec<std::borrow::Cow<'l, Layer>>) {
    let mut base_visible = true;
    for l in layers {
        if !l.clipped {
            base_visible = l.visible;
        }
        // A clipping group is drawn only when its base is.
        if !l.visible || !base_visible {
            continue;
        }
        if effects::has_effects(l) && !empty_in(l, rect) {
            // A mask that hides the effects is left out of the shape they are built from.
            out.push(advanced::effects_source(l));
        }
        if let LayerContent::Group(g) = &l.content
            && depth < PREPARE_DEPTH
        {
            effect_layers(&g.children, rect, depth + 1, out);
        }
    }
}

#[cfg(test)]
mod haze_pass_tests {
    use super::*;

    /// A thread that waits inside an isolated pass can draw a tile of another render: what that render
    /// finds and keeps must be of its own pass.
    #[test]
    fn a_render_inside_an_isolated_pass_is_its_own() {
        let mut doc = Document::new("light", photocraft_geom::Size::new(200, 100), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
        let mut photo = Layer::raster("photo", doc.pixel_format());
        let surface = photo.surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 100, 100), &[0.2, 0.2, 0.2, 1.0]);
        surface.fill_rect(Rect::new(100, 0, 200, 100), &[0.8, 0.8, 0.8, 1.0]);
        let light = photocraft_doc::Adjustment::Light { exposure: 0.0, contrast: 60.0, highlights: 0.0, shadows: 0.0, whites: 0.0, blacks: 0.0 };
        doc.layers.push(photo);
        doc.layers.push(Layer::new("Light 1", LayerContent::Adjustment(light)));
        let whole = super::super::render(&doc, doc.bounds());
        super::super::forget_haze(doc.id);
        let inside = isolated_haze_pass(doc.layers[0].id, || super::super::render(&doc, doc.bounds()));
        assert!(inside.px == whole.px, "drawn inside the pass");
        assert!(super::super::render(&doc, doc.bounds()).px == whole.px, "drawn after it, with what the first render kept");
    }
}
