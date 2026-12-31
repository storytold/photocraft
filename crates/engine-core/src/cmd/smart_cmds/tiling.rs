//! Smart object tiling: copies of a placed object over the canvas around it, in the lattice its placement spans.
//!
//! The object itself stays one tile: its transform box, snapping, alignment and size are [`object_box`], not the canvas
//! the copies fill. The pixels are redrawn from the source for whatever changes the placement or the canvas
//! ([`follow_edit`]), so no command has to know about tiling.
//!
//! What a placement resamples ([`photocraft_algo::smart_tile::prepare`]) is kept in [`READY`]. A move by whole pixels only
//! covers the canvas from it again, which is cheap enough for every frame of a drag ([`shift_shown`]).

use std::sync::{Mutex, PoisonError, Weak};

use photocraft_algo::smart_tile::{self, Plan, Prepared, Repeat};
use photocraft_doc::{SmartContentsId, SmartTiling, StackMode};
use photocraft_geom::{Interpolation, TileRepeat};

use super::filters::{smart, smart_mut};
use super::rendering::{refresh_layer, refresh_layer_in, refresh_or_fail_in, source_drawn, unapplied_filters};
use super::source::{SourceImage, may_show, vector_scale};
use super::{
    Affine, Arc, Document, EngineError, JobCtx, Layer, LayerContent, LayerId, PixelFormat, Rect, Result, Session, SmartObject, SmartSource, Surface, Value,
    bad, json, layer_param, other,
};
use crate::commands::check_all_unlocked;

const SET_TILING: &str = "layer.smartObjects.setTiling";

/// Why an object bent by a warp, Distort or Perspective can't be tiled.
pub(super) const BENT: &str = "a smart object with a warp, Distort or Perspective can't be tiled; reset its transform first";

/// A source resampled for one placement, up to where that placement puts it.
struct Ready {
    /// The decoded source it was made from. Only the source cache keeps that alive: a source decoded again is resampled again.
    image: Weak<Surface>,
    rect: Rect,
    used: Use,
    repeat: Repeat,
    /// What a live move, which doesn't read the source, knows the object by.
    shown: Shown,
    /// `None` for a source drawn from its own pixels.
    raster: Option<Raster>,
    prepared: Arc<Prepared>,
}

/// How a vector source is rasterised to be repeated.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Raster {
    /// The factor asked for ([`vector_scale`]).
    pub scale: f64,
    /// The pixels in a unit of the source along each axis: the drawing fills whole pixels.
    pub per_unit: [f64; 2],
}

/// What a source was resampled for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Placement(Plan, Interpolation),
    /// A live transform, from the source brought down `2^level` times.
    Preview {
        level: u32,
        nearest: bool,
    },
}

/// What [`find`] found.
struct Found {
    rect: Rect,
    raster: Option<Raster>,
    used: Use,
    prepared: Arc<Prepared>,
}

#[derive(Clone, PartialEq)]
struct Shown {
    contents: SmartContentsId,
    source: SourceId,
    preview: Option<Bytes>,
    stack_mode: Option<StackMode>,
    format: PixelFormat,
    /// The profile its colours were converted to: two documents can hold copies of one object.
    profile: [u8; 32],
}

/// Which file a drawing was made from.
#[derive(Clone, PartialEq)]
enum SourceId {
    Embedded(Bytes),
    /// The path says nothing about what is in the file: that is the version ([`version`]).
    Linked(String, [u8; 4]),
}

/// The bytes of a file by where they are in memory, without holding on to them: while this refers to them, no others can be
/// there.
#[derive(Clone)]
struct Bytes(Weak<Vec<u8>>);

impl PartialEq for Bytes {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

/// Most recently used last.
static READY: Mutex<Vec<Ready>> = Mutex::new(Vec::new());
/// Far more than objects moved together, whose drawings are all needed for every frame.
const ENTRIES: usize = 256;
#[cfg(not(target_arch = "wasm32"))]
const BUDGET: usize = 512 << 20;
#[cfg(target_arch = "wasm32")]
const BUDGET: usize = 128 << 20;

impl Shown {
    /// The same, with contents of another version when they are a linked file's.
    fn at(mut self, version: [u8; 4]) -> Self {
        if let SourceId::Linked(_, of) = &mut self.source {
            *of = version;
        }
        self
    }
}

/// What [`SmartTiling::version`] says of `sm` drawn from `bytes`. Embedded contents are known by their own bytes.
pub(super) fn version(sm: &SmartObject, bytes: &[u8]) -> [u8; 4] {
    let mut out = [0; 4];
    if matches!(sm.source, SmartSource::Linked { .. }) {
        out.iter_mut().zip(blake3::hash(bytes).as_bytes()).for_each(|(o, b)| *o = *b);
    }
    out
}

fn shown(sm: &SmartObject, doc: &Document) -> Shown {
    let source = match &sm.source {
        SmartSource::Embedded { bytes, .. } => SourceId::Embedded(Bytes(Arc::downgrade(bytes))),
        SmartSource::Linked { path } => SourceId::Linked(path.clone(), sm.tiling.unwrap_or_default().version),
    };
    let profile = profile_digest(doc);
    Shown {
        contents: sm.contents_id,
        source,
        preview: sm.vector_preview.as_ref().map(|p| Bytes(Arc::downgrade(&p.svg))),
        stack_mode: sm.stack_mode,
        format: doc.pixel_format(),
        profile,
    }
}

/// The digest of the profile the sources are converted to, made once for each profile in use.
fn profile_digest(doc: &Document) -> [u8; 32] {
    type Known = Vec<(Weak<craft_cms::Profile>, [u8; 32])>;
    static EMBEDDED: Mutex<Known> = Mutex::new(Vec::new());
    static BUILT_IN: Mutex<Vec<(photocraft_color::ColorMode, photocraft_color::SampleType, [u8; 32])>> = Mutex::new(Vec::new());
    let digest = |p: &craft_cms::Profile| *blake3::hash(&p.to_bytes()).as_bytes();
    if let Some(profile) = crate::color_cmds::embedded_profile(doc) {
        let (of, mut known) = (Arc::downgrade(&profile), EMBEDDED.lock().unwrap_or_else(PoisonError::into_inner));
        known.retain(|(p, _)| p.strong_count() > 0);
        if let Some((_, digest)) = known.iter().find(|(p, _)| p.ptr_eq(&of)) {
            return *digest;
        }
        let made = digest(&profile);
        known.push((of, made));
        return made;
    }
    // One that depends on the mode and depth alone (`raster_profile`).
    let mut known = BUILT_IN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, _, digest)) = known.iter().find(|(mode, depth, _)| (*mode, *depth) == (doc.mode, doc.depth)) {
        return *digest;
    }
    let made = digest(&super::source::raster_profile(doc));
    known.push((doc.mode, doc.depth, made));
    made
}

fn repeat_of(tiling: SmartTiling) -> Repeat {
    [tiling.across, tiling.down]
}

/// `t` for the pixels of a source rasterised as `raster`.
fn unscaled(t: &Affine, raster: Option<Raster>) -> Affine {
    let [x, y] = raster.map_or([1.0; 2], |r| r.per_unit);
    let [a, b, c, d, e, f] = t.m;
    Affine { m: [a / x, b / x, c / y, d / y, e, f] }
}

fn pixels(r: Rect) -> u64 {
    u64::from(r.width()) * u64::from(r.height())
}

fn find(matches: impl Fn(&Ready) -> bool) -> Option<Found> {
    let mut ready = READY.lock().unwrap_or_else(PoisonError::into_inner);
    let i = ready.iter().rposition(matches)?;
    let hit = ready.remove(i);
    let found = Found { rect: hit.rect, raster: hit.raster, used: hit.used, prepared: hit.prepared.clone() };
    ready.push(hit);
    Some(found)
}

/// Bytes `ready` holds. Objects with the same contents share a drawing.
fn held(ready: &[Ready]) -> usize {
    let first = |i: usize, r: &Ready| !ready.iter().take(i).any(|q| Arc::ptr_eq(&q.prepared, &r.prepared));
    ready.iter().enumerate().filter(|(i, r)| first(*i, r)).map(|(_, r)| r.prepared.bytes()).sum()
}

fn keep(entry: Ready) {
    let mut ready = READY.lock().unwrap_or_else(PoisonError::into_inner);
    if matches!(entry.shown.source, SourceId::Linked(..)) {
        // Decoded anew, a file may hold something else than a preview of the same object was made from.
        ready.retain(|r| r.image.ptr_eq(&entry.image) || r.shown != entry.shown);
    }
    if entry.prepared.bytes() > BUDGET {
        return;
    }
    ready.push(entry);
    while ready.len() > ENTRIES || held(&ready) > BUDGET {
        ready.remove(0);
    }
}

/// `image`, the source of the object `known` rasterised as `raster`, resampled for `plan`: kept from before, else made and
/// kept.
fn ready(image: &SourceImage, raster: Option<Raster>, known: Shown, plan: Plan, repeat: Repeat, interp: Interpolation) -> Result<Arc<Prepared>> {
    let (rect, used) = (image.bounds, Use::Placement(plan, interp));
    let made = |r: &Ready| std::ptr::eq(r.image.as_ptr(), Arc::as_ptr(&image.surface)) && r.rect == rect && r.used == used && r.repeat == repeat;
    if let Some(hit) = find(|r| made(r) && r.shown == known) {
        return Ok(hit.prepared);
    }
    // Another object with the same contents shares its drawing, under its own name: a live move looks for that.
    let prepared = match find(made) {
        Some(hit) => hit.prepared,
        None => Arc::new(smart_tile::prepare(&image.surface, rect, plan, repeat, interp)?),
    };
    keep(Ready { image: Arc::downgrade(&image.surface), rect, used, repeat, shown: known, raster, prepared: prepared.clone() });
    Ok(prepared)
}

/// The copies of `sm` over the canvas of `doc`. `image` is its source, for a vector one rasterised as `raster`; `keep` its
/// drawing for later moves, as of that [`version`].
pub(super) fn place(
    doc: &Document,
    image: &SourceImage,
    raster: Option<Raster>,
    sm: &SmartObject,
    tiling: SmartTiling,
    keep: Option<[u8; 4]>,
) -> Result<Surface> {
    let canvas = doc.bounds();
    let (rect, repeat, interp) = (image.bounds, repeat_of(tiling), sm.sampling());
    let t = unscaled(&sm.transform, raster);
    let Some(version) = keep else {
        return Ok(smart_tile::tile(&image.surface, rect, &t, repeat, interp, canvas)?);
    };
    let Some(plan) = smart_tile::plan(rect, &t, repeat, interp, pixels(canvas)) else {
        // A placement without an area shows nothing, tiled or not.
        return Ok(Surface::new(image.surface.format()));
    };
    let prepared = ready(image, raster, shown(sm, doc).at(version), plan, repeat, interp)?;
    Ok(smart_tile::fill(&prepared, rect, &t, canvas)?)
}

/// Bytes held for redrawing tiled objects.
pub(super) fn bytes() -> usize {
    held(&READY.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Forgets every resampled source (Edit › Purge › All). Returns the bytes released.
pub(super) fn purge() -> usize {
    let mut ready = READY.lock().unwrap_or_else(PoisonError::into_inner);
    let freed = held(&ready);
    ready.clear();
    freed
}

fn tiled(l: &Layer) -> Option<(&SmartObject, SmartTiling)> {
    let LayerContent::Smart(sm) = &l.content else { return None };
    sm.tiled().map(|t| (sm, t))
}

/// The box of the object itself, on whole pixels, when `l` is a tiled smart object: what its transform box, snapping and
/// alignment work with, as its pixels fill the canvas. `None` for any other layer.
pub fn object_box(l: &Layer) -> Option<Rect> {
    tiled(l).and_then(|(sm, _)| sm.tiled_box())
}

/// The bounds of the pixels of `l`, with the box of the object for every tiled one in it.
pub fn layer_bounds(l: &Layer) -> Option<Rect> {
    match l.children() {
        Some(children) if l.artboard().is_none() => children.iter().filter_map(layer_bounds).reduce(|a, b| a.union(&b)),
        _ => object_box(l).or_else(|| crate::layer_multi_cmds::layer_bounds(l)),
    }
}

/// Forgets the previews made from other contents of the linked file `sm` was just drawn from, `image`: a transform is drawn
/// from the file as it is now.
pub(super) fn now_shows(doc: &Document, sm: &SmartObject, image: &SourceImage) {
    let any = |s: Shown| s.at([0; 4]);
    let known = any(shown(sm, doc));
    if matches!(known.source, SourceId::Linked(..)) {
        let image = Arc::downgrade(&image.surface);
        let other = |r: &Ready| matches!(r.used, Use::Preview { .. }) && !r.image.ptr_eq(&image) && any(r.shown.clone()) == known;
        READY.lock().unwrap_or_else(PoisonError::into_inner).retain(|r| !other(r));
    }
}

/// Whether `r` was made at the scale `sm` is rasterised at now: a vector source has a raster for each.
fn drawn_at(r: &Ready, sm: &SmartObject) -> bool {
    r.raster.is_none_or(|k| k.scale == vector_scale(sm))
}

/// The pixels tiled smart object `l` shows without its copies, and the area they are in. `None` for any other layer. An
/// object that reaches past the canvas is drawn from its source, unless it is many times larger than the canvas: then, and
/// when its source can't be read, the part on the canvas is all there is.
pub fn own_pixels(doc: &Document, l: &Layer) -> Option<(Surface, Rect)> {
    let (sm, _) = tiled(l)?;
    let (whole, canvas) = (object_box(l)?, doc.bounds());
    if !canvas.contains_rect(&whole) && pixels(whole) <= pixels(canvas).saturating_mul(4).max(1 << 20) {
        let mut alone = l.clone();
        if let LayerContent::Smart(sm) = &mut alone.content {
            sm.tiling = None;
        }
        if matches!(refresh_layer(doc, &mut alone), Ok(true)) {
            return alone.surface().cloned().map(|s| (s, whole));
        }
    }
    let (area, cache) = (whole.intersect(&canvas), sm.cache.as_ref()?);
    let mut out = Surface::new(cache.format());
    if area.is_empty() {
        // Nothing to see, but a box to take hold of.
        let part = Rect::from_xywh(whole.x0, whole.y0, whole.width().min(canvas.width()), whole.height().min(canvas.height()));
        return Some((out, part));
    }
    let [w, h] = sm.tiling?.contents?.map(f64::from);
    // An upright object fills its box of whole pixels.
    let upright = sm.transform.m[1].abs() < 1e-9 && sm.transform.m[2].abs() < 1e-9;
    let inv = sm.transform.inverse()?;
    let bpp = cache.format().bytes_per_pixel();
    let mut bytes = cache.try_to_interleaved(area).ok()?;
    for (y, row) in (area.y0..area.y1).zip(bytes.chunks_exact_mut(area.width() as usize * bpp)) {
        for (x, px) in (area.x0..area.x1).zip(row.chunks_exact_mut(bpp)) {
            let p = inv.apply(photocraft_geom::Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5));
            if !upright && (p.x < 0.0 || p.x > w || p.y < 0.0 || p.y > h) {
                px.fill(0);
            }
        }
    }
    out.try_write_interleaved(area, &bytes).ok()?;
    out.prune();
    Some((out, area))
}

fn shows_filters(sm: &SmartObject) -> bool {
    sm.filters_enabled && sm.smart_filters.iter().any(|f| f.visible)
}

/// Covers the canvas of `doc` with `l`, whose placement was moved by whole pixels (`dx`, `dy`) since it showed `before`,
/// without reading its source. False when the object isn't tiled, shows smart filters or was drawn too long ago: only a
/// redraw covers the canvas then. `live`: for a frame of a drag, where the strips a filtered object uncovers show without
/// the filters.
fn cover_moved(doc: &Document, l: &mut Layer, before: Option<&Surface>, (dx, dy): (i32, i32), live: bool) -> bool {
    let Some((sm, tiling)) = tiled(l) else { return false };
    let filtered = shows_filters(sm);
    if filtered && !(live && before.is_some()) {
        return false;
    }
    let canvas = doc.bounds();
    let (known, repeat, interp) = (shown(sm, doc), repeat_of(tiling), sm.sampling());
    let same = |r: &Ready| {
        let Use::Placement(plan, method) = r.used else { return false };
        r.repeat == repeat
            && method == interp
            && r.shown == known
            && drawn_at(r, sm)
            && smart_tile::plan(r.rect, &unscaled(&sm.transform, r.raster), repeat, interp, pixels(canvas)) == Some(plan)
    };
    let Some(Found { rect, raster, used, prepared }) = find(same).filter(|_| may_show(&doc.metadata, &sm.source)) else { return false };
    let t = unscaled(&sm.transform, raster);
    let fill = |area: Rect| smart_tile::fill(&prepared, rect, &t, area).ok();
    let kept = canvas.intersect(&canvas.translate(dx, dy));
    let drawn = match (before, used) {
        // Sampling costs per pixel, so only the strips the move uncovered are sampled.
        (Some(before), used) if !kept.is_empty() && (filtered || matches!(used, Use::Placement(Plan::Sampled { .. }, _))) => (|| {
            let mut out = photocraft_algo::resample::crop_surface(&crate::layer_multi_cmds::shift_surface(before, dx, dy), kept);
            let rows = Rect::new(canvas.x0, kept.y0, canvas.x1, kept.y1);
            for strip in [
                Rect::new(canvas.x0, canvas.y0, canvas.x1, kept.y0),
                Rect::new(canvas.x0, kept.y1, canvas.x1, canvas.y1),
                Rect::new(rows.x0, rows.y0, kept.x0, rows.y1),
                Rect::new(kept.x1, rows.y0, rows.x1, rows.y1),
            ] {
                if !strip.is_empty() {
                    let bytes = fill(strip)?.try_to_interleaved(strip).ok()?;
                    out.try_write_interleaved(strip, &bytes).ok()?;
                }
            }
            out.prune();
            Some(out)
        })(),
        _ => fill(canvas),
    };
    let (Some(drawn), LayerContent::Smart(sm)) = (drawn, &mut l.content) else { return false };
    sm.cache = Some(drawn);
    true
}

/// Moves the smart object `l` of `doc` by whole pixels for a live preview: its pixels shift, and the copies of a tiled one
/// cover the canvas from where it is then.
pub(crate) fn shift_shown(doc: &Document, l: &mut Layer, dx: i32, dy: i32) {
    let is_tiled = tiled(l).is_some();
    let LayerContent::Smart(sm) = &mut l.content else { return };
    let before = sm.cache.take_if(|_| is_tiled);
    super::shift_smart(sm, dx, dy);
    // A source that can't be read keeps the pixels it has.
    if is_tiled
        && !cover_moved(doc, l, before.as_ref(), (dx, dy), true)
        && !matches!(refresh_layer(doc, l), Ok(true))
        && let LayerContent::Smart(sm) = &mut l.content
    {
        sm.cache = before;
    }
}

/// The source of `sm` brought down `2^level` times, for [`preview`], or further where that would be too large to keep.
fn level(doc: &Document, sm: &SmartObject, tiling: SmartTiling, level: u32, nearest: bool) -> Option<(Rect, Option<Raster>, Arc<Prepared>)> {
    let (known, repeat) = (shown(sm, doc), repeat_of(tiling));
    let use_for = Use::Preview { level, nearest };
    if let Some(hit) = find(|r| r.used == use_for && r.repeat == repeat && r.shown == known && drawn_at(r, sm)).filter(|_| may_show(&doc.metadata, &sm.source))
    {
        return Some((hit.rect, hit.raster, hit.prepared));
    }
    let (image, raster) = source_drawn(doc, sm)?;
    let rect = image.bounds;
    // Nearest Neighbor shows pixels of the source as they are, whatever they take.
    let fits = |level: &u32| nearest || smart_tile::preview_bytes(rect, image.surface.format(), *level) <= BUDGET as u64;
    let level = (level..32).find(fits).unwrap_or(level);
    let prepared = Arc::new(smart_tile::prepare_preview(&image.surface, rect, level, repeat, nearest).ok()?);
    keep(Ready { image: Arc::downgrade(&image.surface), rect, used: use_for, repeat, shown: known, raster, prepared: prepared.clone() });
    Some((rect, raster, prepared))
}

/// The copies of tiled object `id` of `doc` over `area`, with the object moved by `map` (document to document) and all of it
/// drawn `k` times smaller: a live preview of a transform, sampled bilinearly (by the nearest pixel with `nearest`) from
/// the source brought near the size it shows at, so a frame costs what `area` does. `None` when the object isn't tiled
/// or its source can't be read.
pub fn preview(doc: &Document, id: LayerId, map: &Affine, k: f64, area: Rect, nearest: bool) -> Option<Surface> {
    let (sm, tiling) = tiled(doc.layer(id)?)?;
    let small = Affine { m: [1.0 / k, 0.0, 0.0, 1.0 / k, 0.0, 0.0] };
    let t = small.mul(map).mul(&sm.transform);
    let known = shown(sm, doc);
    let vector = match find(|r| r.shown == known) {
        Some(hit) => hit.raster.map(|_| vector_scale(sm)).map(|scale| Raster { scale, per_unit: [scale; 2] }),
        None => source_drawn(doc, sm)?.1,
    };
    let [a, b, c, d, ..] = unscaled(&t, vector).m;
    // Source pixels per preview pixel along the axis that shrinks least, to the nearest level.
    let step = 1.0 / a.hypot(b).max(c.hypot(d));
    if !step.is_finite() {
        return None;
    }
    let steps = if nearest || step <= 1.0 { 0 } else { step.log2().round().clamp(0.0, 24.0) as u32 };
    let (rect, raster, prepared) = level(doc, sm, tiling, steps, nearest)?;
    // On the whole pixels of the document the committed copies get, however far they are from the object.
    let placed = smart_tile::snapped(rect, &unscaled(&map.mul(&sm.transform), raster));
    smart_tile::fill(&prepared, rect, &small.mul(&placed), area).ok()
}

/// The whole-pixel move that takes `before` to `after`, if that is all that differs between the placements.
fn whole_move(before: &Affine, after: &Affine) -> Option<(i32, i32)> {
    let ([a, b, c, d, e, f], [a2, b2, c2, d2, e2, f2]) = (before.m, after.m);
    let (dx, dy) = (e2 - e, f2 - f);
    let whole = |v: f64| (v - v.round()).abs() < 1e-6 && v.abs() < f64::from(i32::MAX / 2);
    ([a, b, c, d] == [a2, b2, c2, d2] && whole(dx) && whole(dy)).then(|| (dx.round() as i32, dy.round() as i32))
}

/// A tiled object that could not be drawn anew and keeps the pixels it had.
pub struct Undrawn {
    pub name: String,
    /// It and every group around it are visible.
    pub shown: bool,
    pub why: String,
}

impl std::fmt::Display for Undrawn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the copies of the tiled smart object \"{}\" can't be drawn anew: {}", self.name, self.why)
    }
}

const UNREADABLE: &str = "its contents can't be read; relink them or rasterize the layer first";

/// Redraws the tiled smart objects whose placement or canvas an edit from `before` to `doc` changed, and those it brought
/// in, so their copies cover the canvas as it is now. An edit is refused when one can't be drawn anew for it: its pixels
/// would no longer show where it is.
pub(crate) fn follow_edit(before: &Document, doc: &mut Document, ctx: &JobCtx) -> Result<()> {
    if let Some(undrawn) = redraw_changed(before, doc, ctx)?.first() {
        return Err(other(undrawn.to_string()));
    }
    // An object is counted from its own box while it has a tiling, else from its pixels. Where that changes, the positions
    // layer comps recorded for it follow, as it hasn't moved.
    let tiling_of = |l: &Layer| matches!(&l.content, LayerContent::Smart(sm) if sm.tiling.is_some());
    let position = photocraft_doc::comps::layer_position;
    let counted: Vec<_> = before
        .walk()
        .into_iter()
        .filter_map(|(_, _, old)| {
            let new = doc.layer(old.id).filter(|new| tiling_of(old) != tiling_of(new))?;
            let ((x0, y0), (x1, y1)) = position(old).zip(position(new))?;
            Some((old.id, x1.saturating_sub(x0), y1.saturating_sub(y0)))
        })
        .collect();
    for (id, dx, dy) in counted {
        let states = doc.layer_comps.iter_mut().chain(doc.last_document_state.as_mut()).flat_map(|c| &mut c.states);
        for (x, y) in states.filter(|st| st.layer == id).filter_map(|st| st.position.as_mut()) {
            (*x, *y) = (x.saturating_add(dx), y.saturating_add(dy));
        }
    }
    Ok(())
}

/// [`follow_edit`] for a document made from `before` outside an edit, such as one built for an export. Returns the objects
/// that could not be drawn anew.
pub fn redraw_changed(before: &Document, doc: &mut Document, ctx: &JobCtx) -> Result<Vec<Undrawn>> {
    let old_of = |id: LayerId| match before.layer(id).map(|l| &l.content) {
        Some(LayerContent::Smart(old)) => Some(old),
        _ => None,
    };
    let same_canvas = before.bounds() == doc.bounds();
    let mut undrawn = Vec::new();
    let (mut stale, mut bent) = (Vec::new(), Vec::new());
    for (path, _, l) in doc.walk() {
        let LayerContent::Smart(sm) = &l.content else { continue };
        if sm.tiling.is_none() {
            continue;
        }
        let old = old_of(l.id);
        if sm.tiled().is_some() {
            // One that was bent until now shows its copies again.
            if !old.is_some_and(|old| same_canvas && old.transform == sm.transform && (old.tiled().is_some() || old.tiling.is_none())) {
                stale.push((l.id, doc.shown_at(&path)));
            }
        } else if old.is_some_and(|old| old.tiled().is_some()) {
            bent.push((l.id, doc.shown_at(&path)));
        }
    }
    // Drawn alone now, unless that failed, which the transform doesn't tell; what it drew is found ready.
    for (id, shows) in bent {
        ctx.check()?;
        let Some(mut l) = doc.layer(id).cloned() else { continue };
        if let Some(why) = redraw(doc, &mut l, ctx)? {
            undrawn.push(Undrawn { name: l.name, shown: shows, why });
        }
    }
    for (id, shows) in stale {
        ctx.check()?;
        let Some(mut l) = doc.layer(id).cloned() else { continue };
        let old = old_of(id);
        // Only a move: pixels of other contents, or drawn in another way, can't be kept.
        let as_drawn = |old: &SmartObject, sm: &SmartObject| shown(old, before) == shown(sm, doc) && old.sampling() == sm.sampling() && old.tiling == sm.tiling;
        let moved = old
            .filter(|old| old.tiled().is_some())
            .zip(tiled(&l))
            .filter(|(old, (sm, _))| as_drawn(old, sm))
            .and_then(|(old, (sm, _))| Some((old, whole_move(&old.transform, &sm.transform)?)));
        // From the pixels before the edit, which cover their canvas whatever the edit did to them since; not on another
        // canvas, and not when they show filters.
        let covered = moved.is_some_and(|(old, by)| {
            let pixels = old.cache.as_ref().filter(|_| same_canvas && !shows_filters(old));
            cover_moved(doc, &mut l, pixels, by, false)
        });
        let why = if covered { None } else { redraw(doc, &mut l, ctx)? };
        // The pixels it had still are its copies where they cover the canvas, as after a crop.
        let uncovered = why.filter(|_| {
            let kept = moved.and_then(|(old, (dx, dy))| {
                let cache = old.cache.as_ref().filter(|_| before.bounds().translate(dx, dy).contains_rect(&doc.bounds()))?;
                Some(photocraft_algo::resample::crop_surface(&crate::layer_multi_cmds::shift_surface(cache, dx, dy), doc.bounds()))
            });
            match (kept, &mut l.content) {
                (Some(kept), LayerContent::Smart(sm)) => {
                    sm.cache = Some(kept);
                    false
                }
                _ => true,
            }
        });
        match uncovered {
            None => {
                if let Some(dst) = doc.layer_mut(id) {
                    *dst = l;
                }
            }
            Some(why) if old.is_some_and(|old| old.tiling.is_some()) || leaves_gaps(before, doc, &l) => {
                undrawn.push(Undrawn { name: l.name, shown: shows, why })
            }
            Some(_) => {}
        }
    }
    Ok(undrawn)
}

/// Draws `l` of `doc` from its source, or says why it can't be drawn.
fn redraw(doc: &Document, l: &mut Layer, ctx: &JobCtx) -> Result<Option<String>> {
    let LayerContent::Smart(sm) = &l.content else { return Ok(None) };
    if let Some(filter) = unapplied_filters(sm).first() {
        return Ok(Some(format!("the {filter} smart filter is not supported")));
    }
    let done = refresh_layer_in(doc, l, ctx);
    ctx.check()?;
    Ok(match done {
        Ok(true) => None,
        Ok(false) => Some(UNREADABLE.into()),
        Err(e) => Some(e.to_string()),
    })
}

/// Whether the pixels `l` was brought into `doc` with end inside the canvas. A copy of an object of the same document has the
/// pixels of that one.
fn leaves_gaps(before: &Document, doc: &Document, l: &Layer) -> bool {
    let Some((sm, tiling)) = tiled(l) else { return false };
    let copied = |l: &Layer| matches!(&l.content, LayerContent::Smart(old) if old.contents_id == sm.contents_id);
    let covers = sm.cache.as_ref().is_some_and(|c| c.content_bounds().contains_rect(&doc.bounds()));
    let here = before.bounds() == doc.bounds() && before.walk().into_iter().any(|(_, _, l)| copied(l));
    !covers && !here && !repeat_of(tiling).contains(&TileRepeat::Off)
}

fn requested(p: &Value, key: &str, current: TileRepeat) -> Result<TileRepeat> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(current),
        Some(v) => v.as_str().and_then(TileRepeat::from_id).ok_or_else(|| bad(SET_TILING, format!("`{key}` must be \"off\", \"repeat\" or \"mirror\""))),
    }
}

/// The tiling as commands report it: null when there is none.
pub(crate) fn to_json(tiling: Option<SmartTiling>) -> Value {
    tiling.map_or(Value::Null, |t| json!({"across": t.across.id(), "down": t.down.id()}))
}

/// `layer.smartObjects.setTiling`: stores the tiling and redraws the object from its source in one undo step. The same
/// tiling again changes nothing and adds no History state.
pub(super) fn set_tiling(s: &mut Session, p: &Value) -> Result<Value> {
    let on = match p.get("enabled") {
        None | Some(Value::Null) => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(SET_TILING, "`enabled` must be true or false"))?,
    };
    let id = layer_param(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let sm = smart(doc, id)?;
    let current = sm.tiling.unwrap_or_default();
    let wanted = SmartTiling { across: requested(p, "across", current.across)?, down: requested(p, "down", current.down)?, ..current };
    let wanted = wanted.repeating().filter(|_| on);
    check_all_unlocked(doc, id)?;
    let out = json!({"layer": id.0, "tiling": to_json(wanted)});
    let bent = SmartObject { tiling: wanted, cache: None, ..sm.clone() };
    if wanted.is_some() && bent.tiled().is_none() {
        return Err(other(BENT));
    }
    if sm.tiling == wanted {
        return Ok(out);
    }
    // Checked before the edit, as Reset Transform and Interpolation do: a redraw would lose the effect of such a filter.
    if let Some(filter) = unapplied_filters(sm).first() {
        return Err(other(format!("the {filter} smart filter is not supported, so the smart object can't be redrawn with other tiling")));
    }
    // The registry leaves a floating piece alone for this command (`float_cmds::keeps_floating`): what is refused or changes
    // nothing doesn't settle it.
    if s.active().is_some_and(|st| st.floating.is_some()) {
        let mut trial = doc.layer(id).cloned().ok_or(EngineError::NoLayer(id))?;
        if let LayerContent::Smart(sm) = &mut trial.content {
            sm.tiling = wanted;
        }
        if let Some(why) = redraw(doc, &mut trial, &JobCtx::new())? {
            return Err(other(format!("the object can't be drawn with this tiling: {why}")));
        }
        crate::float_cmds::drop_floating(s)?;
    }
    crate::jobs::edit_job(
        s,
        "Smart Object Tiling",
        move |doc, _, ctx| {
            smart_mut(doc, id)?.tiling = wanted;
            refresh_or_fail_in(doc, id, ctx).map_err(|e| match wanted {
                None => other(format!("the object can't be shown without its copies ({e}); scale it down first if it is too large")),
                Some(_) => e,
            })
        },
        move |()| out,
    )
}

#[cfg(test)]
#[path = "tiling_tests.rs"]
mod tests;
