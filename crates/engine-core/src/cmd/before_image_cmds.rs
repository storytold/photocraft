//! The "before" of a compare view (#28251): the document as it was opened or created, carried along with every change of
//! the canvas (rotation, flip, Image Size, Crop, Trim, Canvas Size), so an unedited pixel sits at the same place in it
//! and in the current image.
//!
//! [`BeforeImage`] keeps the opened document, whose tiles are shared with the current one, and the canvas changes made
//! since as a tree: a document names the place it stands at ([`photocraft_doc::CanvasState`]), so undo, redo, a chosen
//! snapshot and a step taken back need nothing here. The image itself is made only when it is asked for, by running the
//! canvas changes on the opened document. It is not written to a file and is no history state.

use std::sync::{Arc, Mutex};

use photocraft_algo::resample::Resample;
use photocraft_algo::transform::{Homography, Interp};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{CanvasState, Document, Fill, Knockout, Layer, LayerContent, LayerId, LayerMask, PathOp, Size, SmartSource, VectorMask};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::canvas_geom::{self, Turn, crop_shape_cache};
use crate::commands::{CommandSpec, int_i32};
use crate::{DocState, EngineError, Result, Session, image_cmds};

/// The command a refused canvas change names.
const CMD: &str = "document.before";

/// One change of the canvas, with every setting resolved against the document it was made in.
#[derive(Clone, Debug)]
pub(crate) enum CanvasStep {
    /// Image Rotation by a right angle, or a flip.
    Turn(Turn),
    /// Image Rotation by any other angle, clockwise in degrees. `flush`: the turned image starts at the canvas's corner.
    /// `keep_guides`: the guides turn with the canvas; a turned Crop and a Straighten drop them. `shift`: the turned image
    /// then moves by this many pixels (a turned photo copy's sub-pixel origin).
    Rotate { degrees: f64, flush: bool, interp: Interp, image_rotation: bool, keep_guides: bool, shift: [f64; 2] },
    /// A new resolution, then with `resample` a new size in pixels (`scale_styles`: layer effects follow it).
    /// `cmd` is the command that resampled: Image Size samples the edges of a layer in its own way.
    /// `noise`: how much noise Image Size took out while it enlarged.
    Resize { cmd: &'static str, resolution: Option<f32>, resample: Option<(Size, Resample)>, scale_styles: bool, noise: Option<u8> },
    /// The canvas gets `size` with the old one's origin at `offset`. `cut_background`: the Background lost what is outside.
    Canvas { offset: (i32, i32), size: Size, cut_background: bool },
    /// The first step of a turned crop: only the pixels in this area are kept, so the turn costs the frame's size.
    Keep(Rect),
    /// Crop or Trim to `rect`, then a new size in pixels and resolution. `delete`: the pixels outside are gone.
    /// `cut_board`: the frame was fitted to the only artboard's canvas.
    Crop { rect: Rect, delete: bool, cut_board: bool, resample: Option<(Size, Resample)>, resolution: Option<f32> },
    /// Perspective Crop of the quad `corners`, which `map` takes onto a canvas of `size`.
    Perspective { corners: [[f64; 2]; 4], map: Homography, size: Size, interp: Resample, resolution: Option<f32> },
}

// Plain values throughout; the resampling and geometry types belong to crates below the marker trait's.
impl craft_tracked::PlainData for CanvasStep {}

/// A canvas change and the state it was made from.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
struct CanvasNode {
    parent: CanvasState,
    step: CanvasStep,
    /// The canvas it left.
    size: Size,
}

/// The document as opened, taken along to the canvas state `at`.
#[derive(Clone, Debug)]
struct Placed {
    at: CanvasState,
    doc: Arc<Document>,
    /// The layer that was the Background, which the canvas changes treat as a normal layer ([`lock_background`]).
    background: Option<LayerId>,
}

/// The last [`Placed`] made, so a view can ask for it with every frame.
#[derive(Debug, Default)]
struct Held(Mutex<Option<Placed>>);

impl Held {
    fn get(&self) -> Option<Placed> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
    fn set(&self, placed: Option<Placed>) {
        *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = placed;
    }
}

// A copy of its own: the states of two copies of a document go apart.
impl Clone for Held {
    fn clone(&self) -> Self {
        Self(Mutex::new(self.get()))
    }
}

// What it holds is a pure function of the opened document and the canvas changes, so a shared reference can't change
// what readers see.
impl craft_tracked::PlainData for Held {}

/// The document as opened or created, and the canvas changes made since.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub(crate) struct BeforeImage {
    /// The document as opened. `None` once [`Self::release_opened`] gave it up to keep the history in its memory limit.
    opened: Option<Arc<Document>>,
    /// The canvas of the document as opened, which the changes below start from; it outlives `opened`.
    opened_size: Size,
    /// [`CanvasState`] n is the nth of these; 0 is the document as opened.
    nodes: Vec<CanvasNode>,
    /// The canvas state the file holds, which Revert goes back to.
    pub(crate) saved: CanvasState,
    held: Held,
}

impl BeforeImage {
    pub(crate) fn new(opened: Arc<Document>) -> Self {
        Self { opened_size: opened.size, opened: Some(opened), nodes: Vec::new(), saved: CanvasState::default(), held: Held::default() }
    }

    /// The document as opened or created, without the canvas changes; `None` once it was released.
    pub(crate) fn opened(&self) -> Option<&Arc<Document>> {
        self.opened.as_ref()
    }

    /// The type layers of the opened document were drawn again: their font arrived late. A released one stays released.
    pub(crate) fn redrawn(&mut self, opened: Arc<Document>) {
        if self.opened.is_some() {
            self.opened = Some(opened);
        }
        self.held.set(None);
    }

    /// Drops the last image made, which can be made again.
    pub(crate) fn release(&self) {
        self.held.set(None);
    }

    /// Gives up the opened document and the last image made, which frees the tiles nothing else holds. No "before" can be
    /// made after that: the canvas changes noted since stay, but there is nothing to run them on.
    pub(crate) fn release_opened(&mut self) {
        self.opened = None;
        self.held.set(None);
    }

    /// The documents it keeps in memory.
    pub(crate) fn documents(&self) -> Vec<Arc<Document>> {
        self.opened.iter().cloned().chain(self.held.get().map(|p| p.doc)).collect()
    }

    fn node(&self, at: CanvasState) -> Option<&CanvasNode> {
        self.nodes.get((at.0 as usize).checked_sub(1)?)
    }

    fn size(&self, at: CanvasState) -> Size {
        self.node(at).map_or(self.opened_size, |n| n.size)
    }

    /// `doc` was made by `step`, or, without one, by an edit that may have changed its canvas by itself (artboards,
    /// Auto-Align) and moved everything by `offset`. Notes the change and gives the document its new state.
    pub(crate) fn note(&mut self, doc: &mut Document, step: Option<CanvasStep>, offset: (i32, i32)) {
        let step = match step {
            Some(step) => step,
            None if doc.size == self.size(doc.canvas_state) && offset == (0, 0) => return,
            None => CanvasStep::Canvas { offset, size: doc.size, cut_background: false },
        };
        self.nodes.push(CanvasNode { parent: doc.canvas_state, step, size: doc.size });
        doc.canvas_state = CanvasState(u32::try_from(self.nodes.len()).unwrap_or(u32::MAX));
    }

    /// The opened document with the canvas changes that lead to `at`. Refused, and not kept, when a spilled tile of what it
    /// is made of cannot be read: the pixels would be zeros. A tile that had failed before this call is looked for in the
    /// document it starts from, as what is drawn from it has none.
    fn at(&self, at: CanvasState) -> Result<Arc<Document>> {
        let Some(opened) = &self.opened else {
            return Err(EngineError::Other("The image as it was opened is gone: it was released to keep the history within its memory limit".into()));
        };
        let generation = photocraft_raster::spill::read_error_generation();
        if self.node(at).is_none() {
            self.release();
            opened.scratch_health().map_err(EngineError::Other)?;
            return Ok(opened.clone());
        }
        let held = self.held.get();
        let mut steps = Vec::new();
        let mut from = at;
        while held.as_ref().is_none_or(|p| p.at.0 != from.0)
            && let Some(node) = self.node(from)
        {
            steps.push(&node.step);
            from = node.parent;
        }
        // A tile that failed in an earlier attempt is no new failure, and what is made from its zeros looks healthy.
        let source = held.as_ref().filter(|p| p.at.0 == from.0).map_or(opened, |p| &p.doc);
        if let Err(error) = source.scratch_health() {
            self.release();
            return Err(EngineError::Other(error));
        }
        let (mut doc, background) = match held {
            Some(p) if p.at.0 == from.0 => {
                if steps.is_empty() {
                    return Ok(p.doc);
                }
                let mut doc = (*p.doc).clone();
                lock_background(&mut doc, p.background, false);
                (doc, p.background)
            }
            _ => {
                let mut doc = (**opened).clone();
                // View and tool state of the opened file, not its picture.
                doc.selection = None;
                doc.quick_mask = None;
                keep_as_opened(&mut doc)?;
                let background = open_background(&mut doc);
                (doc, background)
            }
        };
        for step in steps.into_iter().rev() {
            step.run(&mut doc, background)?;
        }
        lock_background(&mut doc, background, true);
        photocraft_raster::spill::check_since(generation).and_then(|()| doc.scratch_health()).map_err(EngineError::Other)?;
        let doc = Arc::new(doc);
        self.held.set(Some(Placed { at, doc: doc.clone(), background }));
        Ok(doc)
    }
}

/// Ends what would not stay as it was opened: a layer that reaches past the canvas ends at its edge ([`end_at`]), so
/// area a canvas change adds is transparent; an artboard ends there too, and so does the stroke of a frame; a fill the
/// file stored the pixels of keeps them, and so does one laid out in a frame that a canvas change would move; a smart
/// object linked to a file outside the document keeps its pixels too, as that file can have changed since, and may not be
/// one this session can open: without pixels it stays empty.
fn keep_as_opened(doc: &mut Document) -> Result<()> {
    let paint = FillPaint::of(doc);
    let (canvas, fmt) = (paint.canvas, paint.fmt);
    let background = doc.background().map(|l| l.id);
    let (metadata, patterns) = (&doc.metadata, &doc.patterns);
    let mut failure = None;
    // A Shallow knockout at the top level reaches what a Deep one does. Said that way, a group the layer goes into below
    // ([`enclose`]) is not where it stops.
    for l in doc.layers.iter_mut().filter(|l| !l.clipped && l.advanced.knockout == Knockout::Shallow) {
        l.advanced.knockout = Knockout::Deep;
    }
    walk(&mut doc.layers, canvas, false, &mut |l, in_cut_group| {
        if let LayerContent::Smart(sm) = &mut l.content
            && matches!(&sm.source, SmartSource::Linked { path } if photocraft_io::linked::embedded_payload(metadata, path).is_none())
        {
            let px = sm.cache.take().unwrap_or_else(|| Surface::new(fmt));
            l.content = LayerContent::Raster(if px.format() == fmt { px } else { px.convert(fmt) });
            l.psd_blocks.retain(|(k, _)| !matches!(k, b"SoLd" | b"SoLE" | b"PlLd"));
        }
        if let LayerContent::Fill(fill) = &l.content
            && let Some(stored) = l.fill_cache.take()
            && stored.fill == *fill
        {
            // A fill has nothing outside the canvas.
            let px = clear_outside(&stored.surface, canvas);
            l.content = LayerContent::Raster(if px.format() == fmt { px } else { px.convert(fmt) });
            l.psd_blocks.retain(|(k, _)| !matches!(k, b"SoCo" | b"GdFl" | b"PtFl"));
        }
        if failure.is_none()
            && fill_needs_pixels(l)
            && let Err(error) = rasterize_fill(l, &paint, patterns)
        {
            failure = Some(error);
        }
        cut_board(l, canvas);
        let is_background = Some(l.id) == background;
        // A stroke is drawn over the canvas, whatever the masks of the frame say: only a group around it ends it.
        if !is_background && !in_cut_group && frame_stroke_reaches(l, canvas) {
            return Edge::Around;
        }
        // The Background is cut itself ([`open_background`]).
        let reaches = !is_background && reaches_past(l, canvas);
        let fill = matches!(l.content, LayerContent::Fill(_));
        // What is inside a group that ends at the edge ends with it, so pixels outside keep casting their shadows inside.
        // A fill has none of those: it ends itself.
        if reaches && (!in_cut_group || fill) && !end_at(l, canvas) {
            return Edge::Around;
        }
        if reaches && matches!(l.content, LayerContent::Group(_)) && l.artboard().is_none() { Edge::Inside } else { Edge::Open }
    });
    failure.map_or(Ok(()), Err)
}

/// What a layer needs for the canvas edge.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    /// Nothing more. What it holds, if anything, is looked at layer by layer.
    Open,
    /// It is a group that ends at the edge, and what it holds ends with it.
    Inside,
    /// None of its masks can carry the edge: something around it has to.
    Around,
}

/// `f` for every layer of `layers` and, after it, the layers of its group; `f` is given whether something around the layer
/// ends at the canvas edge already: a group, or the base it is clipped to, as it shows only where that does. A layer that
/// needs the edge around it goes into a group of its own ([`enclose`]). A Shallow knockout would stop at the bottom of
/// that one instead of its own group's, so its own group has to end at the edge: returns whether `layers` holds such a one.
fn walk(layers: &mut Vec<Layer>, canvas: Rect, in_cut_group: bool, f: &mut dyn FnMut(&mut Layer, bool) -> Edge) -> bool {
    let (mut has_base, mut group_ends, mut around) = (false, false, Vec::new());
    for (i, l) in layers.iter_mut().enumerate() {
        let cut = in_cut_group || (l.clipped && has_base);
        has_base |= !l.clipped;
        let edge = f(l, cut);
        if edge == Edge::Around {
            if !l.clipped && l.advanced.knockout == Knockout::Shallow {
                group_ends = true;
            } else {
                around.push(i);
            }
        }
        if let Some(children) = l.children_mut()
            && walk(children, canvas, cut || edge != Edge::Open, f)
            && !photocraft_compose::effects::has_effects(l)
        {
            // A group with effects has the edge in its masks already.
            end_group(l, canvas);
        }
    }
    // From the top, so the places below stay.
    for i in around.into_iter().rev() {
        enclose(layers, i, canvas);
    }
    group_ends
}

/// Ends a group without effects at `canvas`, in its pixel mask: the vector mask can be the shape of a frame.
fn end_group(l: &mut Layer, canvas: Rect) {
    match l.mask.as_mut().filter(|m| m.enabled) {
        Some(pixel) => cut_mask(pixel, canvas),
        None => l.mask = Some(canvas_mask(canvas)),
    }
}

/// Cuts an artboard's rectangle to `canvas`, as the Crop tool does: a board is painted over all of its rectangle.
fn cut_board(l: &mut Layer, canvas: Rect) {
    if let Some(board) = l.artboard_mut() {
        board.rect = board.rect.intersect(&canvas);
        board.preset.clear();
    }
}

/// Whether `r` has something outside `canvas`.
fn outside(r: Rect, canvas: Rect) -> bool {
    !r.is_empty() && r.intersect(&canvas) != r
}

/// Whether the stroke of a frame (the Frame tool's border, or a Photoshop Frame's along its vector mask) reaches past
/// `canvas`. It is drawn above the frame's content and over the whole canvas, so no mask of the frame cuts it.
fn frame_stroke_reaches(l: &Layer, canvas: Rect) -> bool {
    photocraft_compose::shape_split::frame_shape(l).and_then(|shape| photocraft_compose::shape_bounds(&shape)).is_some_and(|r| outside(r, canvas))
}

/// Whether a fill is drawn as pixels in "before": one with a layout that its canvas gives it or that its masks give it
/// (a gradient, a pattern), which a larger canvas, or a mask cut at the canvas edge, would change inside the opened
/// canvas; and one with effects and both masks, none of which hides the effects, as no mask is free for the canvas edge
/// then.
fn fill_needs_pixels(l: &Layer) -> bool {
    let LayerContent::Fill(fill) = &l.content else { return false };
    let both = l.vector_mask.as_ref().is_some_and(|m| m.enabled) && l.mask.as_ref().is_some_and(|m| m.enabled);
    !matches!(fill, Fill::Solid(_)) || (both && photocraft_compose::effects::has_effects(l) && !l.advanced.layer_mask_hides_effects)
}

/// How a document takes the pixels of its fills, as the compositor draws them.
struct FillPaint {
    canvas: Rect,
    fmt: PixelFormat,
    mode: ColorMode,
    depth: SampleType,
    /// The space of its pattern fills' pixels.
    space: photocraft_compose::pattern::PatternSpace,
    /// Its own CMYK profile.
    cmyk: Option<Arc<photocraft_color::convert::CmykSpace>>,
}

impl FillPaint {
    fn of(doc: &Document) -> Self {
        Self {
            canvas: doc.bounds(),
            fmt: doc.pixel_format(),
            mode: doc.mode,
            depth: doc.depth,
            space: photocraft_compose::pattern::PatternSpace::of_pixels(doc),
            cmyk: photocraft_compose::cmyk_space(doc),
        }
    }
}

/// Replaces the fill by its pixels inside the canvas, drawn and laid out as the compositor does it for the layer with its
/// masks, which the layer keeps. It is drawn in bands, after the memory check for the pixels it makes. Past the render
/// limit it is drawn only up to the bytes Image Size resamples to; a larger one is refused, as a fill left to lay itself
/// out would move with the canvas.
fn rasterize_fill(l: &mut Layer, paint: &FillPaint, patterns: &[photocraft_doc::Pattern]) -> Result<()> {
    let &FillPaint { canvas, fmt, mode, depth, space, ref cmyk } = paint;
    let pixels = u64::from(canvas.width()) * u64::from(canvas.height());
    if pixels == 0 || !matches!(l.content, LayerContent::Fill(_)) {
        return Ok(());
    }
    if pixels > photocraft_compose::MAX_RENDER_PIXELS && pixels.saturating_mul(fmt.bytes_per_pixel() as u64) > image_cmds::MAX_RESAMPLE_BYTES {
        let msg = format!("the {} x {} px canvas is too large to draw its fill layers as pixels", canvas.width(), canvas.height());
        return Err(EngineError::BadParams { cmd: CMD.into(), msg });
    }
    let channels = fmt.channels().max(1) as u64;
    let band = pixels.min(photocraft_compose::BAND_PIXELS);
    // Of a CMYK gradient's band also the surface its inks come in, and its conversion.
    let band_bytes = if mode == ColorMode::Cmyk { 20 + 2 * 20 + channels * 4 } else { 16 + channels * 4 };
    // The surface stores whole tiles, so a thin canvas takes far more than its pixels: count the tiles it touches.
    let tile = i64::from(photocraft_geom::TILE_SIZE);
    let touched = |from: i32, to: i32| (i64::from(to - 1).div_euclid(tile) - i64::from(from).div_euclid(tile) + 1) as u64;
    let stored = touched(canvas.x0, canvas.x1)
        .saturating_mul(touched(canvas.y0, canvas.y1))
        .saturating_mul((tile * tile) as u64)
        .saturating_mul(fmt.bytes_per_pixel() as u64);
    let need = stored.saturating_add(pixels.saturating_mul(channels * 4)).saturating_add(band.saturating_mul(band_bytes));
    crate::memory_gate::ensure("show the opened image", need)?;
    let mut px = Surface::new(fmt);
    photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
        photocraft_compose::render_fill_content_bands(l, canvas, patterns, space, mode, depth, &mut px);
    });
    px.prune();
    l.content = LayerContent::Raster(px);
    l.fill_cache = None;
    l.psd_blocks.retain(|(k, _)| !matches!(k, b"SoCo" | b"GdFl" | b"PtFl"));
    Ok(())
}

/// Whether a fill, or the pixels or effects of a layer, can show outside `canvas`: a pixel layer, type or smart object by
/// the bounds of its pixels, a shape by the bounds of its path and stroke (its cache is cut at the canvas), a group by its
/// effects (what it holds is looked at layer by layer), a filter layer always (it filters what is beneath it over the
/// whole canvas), any of them by its effects. An artboard is cut ([`cut_board`]), a frame's stroke is enclosed
/// ([`frame_stroke_reaches`]).
fn reaches_past(l: &Layer, canvas: Rect) -> bool {
    let pixels_reach = |surf: &Surface| {
        !surf.format().alpha || surf.default_pixel().last().is_some_and(|a| *a > 0.0) || outside(photocraft_compose::bounds::content_bounds(surf), canvas)
    };
    if photocraft_compose::effects::has_effects(l) {
        return true;
    }
    match &l.content {
        LayerContent::Fill(_) | LayerContent::Filter(_) => true,
        LayerContent::Raster(surf) => pixels_reach(surf),
        LayerContent::Text(_) | LayerContent::Smart(_) => l.surface().is_some_and(pixels_reach),
        // A filled shape inverted has no edge of its own either.
        LayerContent::Shape(sh) => (sh.path.inverted && sh.fill.is_some()) || photocraft_compose::shape_bounds(sh).is_some_and(|r| outside(r, canvas)),
        _ => false,
    }
}

/// The edge of `canvas` as a path.
fn edge(canvas: Rect) -> photocraft_doc::Path {
    photocraft_vector::shapes::rect(f64::from(canvas.x0), f64::from(canvas.y0), f64::from(canvas.width()), f64::from(canvas.height()))
}

/// Puts the layer at `at` into a group that ends at `canvas`, where it was, with the layers clipped to it: they blend with
/// it, under its effects, before it blends with what is beneath. The group takes its id and visibility, and the layers go
/// inside as they are. For what none of the layer's masks can carry the edge of: a frame's stroke, which they do not cut,
/// and effects that a mask of its own shapes.
fn enclose(layers: &mut Vec<Layer>, at: usize, canvas: Rect) {
    let Some(base) = layers.get_mut(at) else { return };
    let mut group = Layer::group(base.name.clone(), Vec::new());
    group.id = base.id;
    group.visible = base.visible;
    group.vector_mask = Some(VectorMask::new(edge(canvas)));
    base.id = LayerId::fresh();
    // Clipped here means that there is no base beneath it, and so nothing it is clipped to.
    let alone = std::mem::take(&mut base.clipped);
    let clipped = if alone { 0 } else { layers[at + 1..].iter().take_while(|l| l.clipped).count() };
    group.clipped = alone;
    let inner: Vec<Layer> = layers.drain(at..=at + clipped).collect();
    if let Some(children) = group.children_mut() {
        *children = inner;
    }
    layers.insert(at, group);
}

/// Hides what `l` shows outside `canvas`, effects included, and nothing inside it: its pixels stay, as a shadow that falls
/// inside can come from outside. The edge goes into a mask that hides the effects, which the layer does not use, or else
/// one it uses with the edge cut into it. The compositor builds a layer's effects from its content with the masks that
/// do not hide them, so a mask that carries the edge and shapes the effects would cut them at it: when no mask can carry
/// it, returns false and leaves the layer as it is.
#[must_use]
fn end_at(l: &mut Layer, canvas: Rect) -> bool {
    let (is_fill, effects) = (matches!(l.content, LayerContent::Fill(_)), photocraft_compose::effects::has_effects(l));
    let (hides_pixel, hides_vector) = (l.advanced.layer_mask_hides_effects, l.advanced.vector_mask_hides_effects);
    // Whether the vector mask is a plain path, which the edge can be intersected into.
    let plain = l.vector_mask.as_ref().filter(|m| m.enabled).map(|m| m.feather <= 0.0 && m.density >= 1.0 && !m.path.inverted);
    let Some(plain) = plain else {
        l.vector_mask = Some(VectorMask::new(edge(canvas)));
        l.advanced.vector_mask_hides_effects = !is_fill;
        if is_fill && effects {
            // A fill's effects follow the edge it was opened with, and one of the masks hides what they show past it.
            match l.mask.as_mut().filter(|m| m.enabled) {
                Some(pixel) => {
                    cut_mask(pixel, canvas);
                    l.advanced.vector_mask_hides_effects = !hides_pixel;
                }
                None => {
                    l.mask = Some(canvas_mask(canvas));
                    l.advanced.layer_mask_hides_effects = true;
                }
            }
        }
        return true;
    };
    let has_pixel = l.mask.as_ref().is_some_and(|m| m.enabled);
    let intersect = |l: &mut Layer| {
        if let Some(vector) = l.vector_mask.as_mut() {
            vector.path.subpaths.extend(edge(canvas).subpaths.into_iter().map(|s| s.with_op(PathOp::Intersect)));
        }
    };
    if is_fill {
        // Its gradient is laid out in the bounds of the path: the path stays whole.
        match l.mask.as_mut().filter(|m| m.enabled) {
            Some(pixel) => cut_mask(pixel, canvas),
            None => {
                l.mask = Some(canvas_mask(canvas));
                l.advanced.layer_mask_hides_effects = true;
            }
        }
        return true;
    }
    if !effects {
        if plain {
            intersect(l);
        } else if let Some(pixel) = l.mask.as_mut().filter(|m| m.enabled) {
            cut_mask(pixel, canvas);
        } else {
            l.mask = Some(canvas_mask(canvas));
            l.advanced.layer_mask_hides_effects = true;
        }
        return true;
    }
    if !has_pixel {
        l.mask = Some(canvas_mask(canvas));
        l.advanced.layer_mask_hides_effects = true;
    } else if hides_vector && plain {
        intersect(l);
    } else if hides_vector && !hides_pixel {
        // The vector mask hides the effects but is not a plain path, and the pixel mask shapes them: neither can take the
        // edge without cutting the effects' source or the vector mask's own shape.
        return false;
    } else if hides_pixel {
        // The pixel mask hides the effects: the edge goes into it, and the effects' source keeps what is outside.
        if let Some(pixel) = l.mask.as_mut() {
            cut_mask(pixel, canvas);
        }
    } else {
        // Neither hides them, and both shape them: both go into the pixel mask, and the edge into the vector mask, which
        // hides the effects. The pixel mask covers what lets pixels outside the canvas cast shadows into it.
        let room = effects_room(l);
        let area = canvas.inflate(room);
        l.mask = Some(bake(l.mask.as_ref().filter(|m| m.enabled), l.vector_mask.as_ref().filter(|m| m.enabled), area));
        l.vector_mask = Some(VectorMask::new(edge(canvas)));
        l.advanced.layer_mask_hides_effects = false;
        l.advanced.vector_mask_hides_effects = true;
    }
    true
}

/// How far from the canvas a mask of `l` can change what shows inside it: as far as its effects reach. The compositor
/// builds a feathered mask over the canvas only, and past it a mask has the value it has far outside its path, so a
/// feather leaves nothing outside the canvas to bring in.
fn effects_room(l: &Layer) -> i32 {
    if photocraft_compose::masks::has_feather(l) { 0 } else { photocraft_compose::effects::margin(l).max(0) }
}

/// A mask that shows `canvas` only.
fn canvas_mask(canvas: Rect) -> LayerMask {
    let mut mask = LayerMask::hide_all();
    mask.surface.fill_rect(canvas, &[1.0]);
    mask
}

/// One pixel mask that shows what `pixel` and `vector` show together, with their density and feather taken into it, so
/// density 1 and no feather give the same values. A feather or a vector mask is built over `area` only; outside it the
/// values are those far from any path and painted pixel.
fn bake(pixel: Option<&LayerMask>, vector: Option<&VectorMask>, area: Rect) -> LayerMask {
    let mut only = Layer::new("mask", LayerContent::Raster(Surface::new(PixelFormat::GRAY8)));
    only.mask = pixel.cloned();
    only.vector_mask = vector.cloned();
    let surface = photocraft_compose::masks::combined_mask(&only, area).unwrap_or_else(|| with_density(pixel));
    LayerMask { surface, enabled: true, linked: pixel.is_none_or(|m| m.linked), density: 1.0, feather: 0.0 }
}

/// The values of `pixel` with its density, as a surface that needs none.
fn with_density(pixel: Option<&LayerMask>) -> Surface {
    let format = PixelFormat::new(ColorMode::Grayscale, SampleType::U16, false);
    let Some(mask) = pixel else { return Surface::with_default(format, &[1.0]) };
    let untouched = mask.surface.default_pixel().first().copied().unwrap_or(1.0);
    let mut out = Surface::with_default(format, &[1.0 - mask.density * (1.0 - untouched)]);
    let mut values = Vec::new();
    for (at, _) in mask.surface.tiles() {
        mask.values_into(at.rect(), &mut values);
        out.write_region(at.rect(), &values);
    }
    out
}

/// Makes `pixel` hide everything outside `canvas`, and show what it showed inside: with its density and feather taken
/// into its values first, which would weaken the edge.
fn cut_mask(pixel: &mut LayerMask, canvas: Rect) {
    if pixel.density < 1.0 || photocraft_compose::masks::feather_sigma(pixel.feather) > 0.0 {
        // A feather is built over the canvas, as the compositor builds it.
        *pixel = bake(Some(&*pixel), None, canvas);
    }
    let mut cut = LayerMask::hide_all().surface.convert(pixel.surface.format());
    cut.fill_rect(canvas, &pixel.surface.default_pixel());
    for (at, _) in pixel.surface.tiles() {
        let r = at.rect().intersect(&canvas);
        if !r.is_empty() {
            cut.write_region(r, &pixel.surface.read_region(r));
        }
    }
    pixel.surface = cut;
}

/// Makes the Background a normal layer whose pixels end at the canvas: area a canvas change adds is transparent in
/// "before". Returns its id.
fn open_background(doc: &mut Document) -> Option<LayerId> {
    let canvas = doc.bounds();
    let bg = doc.background_mut()?;
    crate::extra_cmds::unlock_background(bg);
    if let LayerContent::Raster(surf) = &mut bg.content {
        *surf = clear_outside(surf, canvas);
    }
    Some(bg.id)
}

/// Gives the layer that was the Background its locks back, or takes them: a knockout layer reaches down to the Background,
/// which the compositor knows by them, while the canvas changes need a normal layer.
fn lock_background(doc: &mut Document, background: Option<LayerId>, locked: bool) {
    if let Some(l) = doc.layers.first_mut().filter(|l| Some(l.id) == background) {
        l.locks.transparency = locked;
        l.locks.position = locked;
    }
}

/// `surf` cut to `canvas`, with an alpha channel and nothing outside, also when it came without alpha or with an opaque
/// default pixel.
fn clear_outside(surf: &Surface, canvas: Rect) -> Surface {
    let default = surf.default_pixel();
    let fmt = surf.format();
    if fmt.alpha && default.last().is_none_or(|a| *a == 0.0) {
        return crop_shape_cache(surf, canvas);
    }
    let with_alpha = |px: &[f32]| -> Vec<f32> {
        if fmt.alpha { px.to_vec() } else { px.chunks_exact(fmt.channels().max(1)).flat_map(|p| p.iter().copied().chain([1.0])).collect() }
    };
    let mut out = Surface::new(PixelFormat::new(fmt.mode, fmt.sample, true));
    out.fill_rect(canvas, &with_alpha(&default));
    for (at, tile) in surf.tiles() {
        let r = at.rect().intersect(&canvas);
        if fmt.alpha && r == at.rect() {
            out.put_tiles([(*at, tile.clone())]);
        } else if !r.is_empty() {
            out.write_region(r, &with_alpha(&surf.read_region(r)));
        }
    }
    out
}

/// Refuses a new size in pixels that the command itself would refuse too, here for the memory a second image takes, with
/// `extra` bytes on top.
fn check_resample(doc: &Document, size: Size, extra: u64) -> Result<()> {
    image_cmds::check_resample_budget(CMD, doc, size.width, size.height, "")?;
    crate::memory_gate::ensure("show the opened image", crate::memory_gate::image_size_need(doc, size.width, size.height).saturating_add(extra))
}

/// What a Perspective Crop of the quad `corners` to `size` reads of `doc`: the box around the quad, which the command
/// reads wherever it lies, with the canvas when both fit the render limit; else the box alone, or the canvas when the
/// box is the one that does not fit. The room beside the quad is for the pixels a reduction blends.
fn crop_source(doc: &Document, corners: &[[f64; 2]; 4], size: Size) -> Result<Rect> {
    let fits = |r: Rect| u64::from(r.width()) * u64::from(r.height()) <= photocraft_compose::MAX_RENDER_PIXELS;
    let range = |axis: usize| corners.iter().fold((f64::MAX, f64::MIN), |(lo, hi), c| (lo.min(c[axis]), hi.max(c[axis])));
    let ((x0, x1), (y0, y1)) = (range(0), range(1));
    let scale = ((x1 - x0) / f64::from(size.width.max(1))).max((y1 - y0) / f64::from(size.height.max(1))).max(1.0);
    let room = 8.0 * scale + 16.0;
    let area = Rect::new((x0 - room).floor() as i32, (y0 - room).floor() as i32, (x1 + room).ceil() as i32, (y1 + room).ceil() as i32);
    let canvas = crate::file_cmds::check_flattenable(doc, CMD);
    let whole = area.union(&doc.bounds());
    if canvas.is_ok() && fits(whole) {
        Ok(whole)
    } else if fits(area) {
        Ok(area)
    } else {
        canvas.map(|()| doc.bounds())
    }
}

/// A Perspective Crop to a rectangle keeps the rectangle shapes as shapes and draws them again for the new canvas, so what
/// an earlier crop hid of them shows. They are drawn from their paths over `area`, as their pixels are cut at the canvas.
fn draw_rectangles(doc: &mut Document, area: Rect) {
    let (snapshot, fmt) = (doc.clone(), doc.pixel_format());
    image_cmds::for_each_layer(&mut doc.layers, &mut |l| {
        if let LayerContent::Shape(sh) = &mut l.content
            && matches!(sh.live, Some(photocraft_doc::LiveShape::Rect { .. }))
        {
            sh.cache = Some(photocraft_compose::shape_paint::render_shape(&snapshot, sh, fmt, area));
        }
    });
}

impl CanvasStep {
    /// Makes the change on `doc`, whose `background` is a normal layer ([`open_background`]).
    fn run(&self, doc: &mut Document, background: Option<LayerId>) -> Result<()> {
        // The filters are the ones the edits used: the step holds them, as the mode they were chosen by may not be this
        // image's (a conversion is no canvas step).
        match self {
            Self::Turn(turn) => canvas_geom::turn_canvas(doc, *turn),
            Self::Rotate { degrees, flush, interp, image_rotation, keep_guides, shift } => {
                crate::mode_cmds::turn_document(
                    doc,
                    *degrees,
                    crate::mode_cmds::Seat { flush: *flush, shift: *shift },
                    *interp,
                    [0.0; 4],
                    *image_rotation,
                    *keep_guides,
                )?;
            }
            Self::Resize { cmd, resolution, resample, scale_styles, noise } => {
                if let Some(dpi) = resolution {
                    canvas_geom::set_resolution(doc, *dpi);
                }
                if let Some((size, f)) = resample
                    && *size != doc.size
                {
                    // This image has other pixels than the one the command changed, so other needs.
                    let need = noise.map(|_| image_cmds::noise_need(doc, *size)).transpose()?;
                    check_resample(doc, *size, need.map_or(0, |(_, extra)| extra))?;
                    let noise = (*noise).zip(need.map(|(worker, _)| worker));
                    image_cmds::resample_doc_with_noise(doc, cmd, size.width, size.height, *f, *scale_styles, noise)?;
                }
            }
            Self::Canvas { offset: (dx, dy), size, cut_background } => {
                image_cmds::translate_doc(doc, CMD, *dx, *dy)?;
                let grows = size.width > doc.size.width || size.height > doc.size.height;
                doc.size = *size;
                if grows {
                    image_cmds::drop_fill_caches(&mut doc.layers);
                }
                canvas_geom::refresh(doc, canvas_geom::Refresh::Shapes);
                let canvas = doc.bounds();
                if *cut_background && let Some(surf) = background.and_then(|id| doc.layer_mut(id)).and_then(Layer::surface_mut) {
                    *surf = crop_shape_cache(surf, canvas);
                }
            }
            Self::Keep(area) => image_cmds::keep_area(doc, *area),
            Self::Crop { rect, delete, cut_board, resample, resolution } => {
                image_cmds::crop_doc(doc, CMD, *rect, *delete, [0.0; 4])?;
                if *cut_board {
                    // Cut, not fitted: area the canvas gains stays transparent.
                    let canvas = doc.bounds();
                    image_cmds::for_each_layer(&mut doc.layers, &mut |l| self::cut_board(l, canvas));
                }
                if let Some((size, f)) = resample {
                    check_resample(doc, *size, 0)?;
                    canvas_geom::keeping_count_points(doc, |doc| image_cmds::resample_doc(doc, "image.crop", size.width, size.height, *f))?;
                }
                if let Some(dpi) = resolution {
                    doc.resolution_dpi = *dpi;
                }
            }
            Self::Perspective { corners, map, size, interp, resolution } => {
                // Type, shapes and smart objects can't follow the map as they are: one picture does.
                let area = crop_source(doc, corners, *size)?;
                if crate::perspective_crop_cmds::is_rectangle(corners) {
                    draw_rectangles(doc, area);
                }
                // A knockout layer reaches down to the Background, which the steps before took its locks from.
                lock_background(doc, background, true);
                let merged = photocraft_compose::composite_to_surface(doc, area, doc.pixel_format(), None);
                let mut layer = Layer::new("Layer 0", LayerContent::Raster(merged));
                layer.id = background.unwrap_or(layer.id);
                doc.layers = vec![layer].into();
                crate::perspective_crop_cmds::apply(doc, corners, map, (size.width, size.height), *interp, [0.0; 4])?;
                if let Some(dpi) = resolution {
                    doc.resolution_dpi = *dpi;
                }
            }
        }
        Ok(())
    }
}

impl Session {
    /// The active document's [`DocState::before_image`], made with this session's file permission, as an edit is: a smart
    /// object drawn again for it can read a file the document names.
    pub fn before_image(&self) -> Result<Arc<Document>> {
        let st = self.active().ok_or(EngineError::NoDocument)?;
        let _authorization = crate::jobs::render_authorization_scope(self.authorize);
        let _document = crate::doc_path::scope(st.path.as_deref().map(std::path::Path::new));
        st.before_image()
    }
}

impl DocState {
    /// The document as it was opened or created, with the canvas changes the current one has had: rotation, flips,
    /// Image Size, Crop, Trim and Canvas Size. The area they added is transparent. It does not depend on the history or
    /// its snapshots, and without a canvas change it is the opened document itself.
    pub(crate) fn before_image(&self) -> Result<Arc<Document>> {
        self.before.at(self.doc.canvas_state)
    }

    /// The document as it was opened or created, also when its History panel snapshot is gone. `None` once it was released
    /// because the history needed its memory ([`DocState::trim_history`]).
    pub fn opened_document(&self) -> Option<&Arc<Document>> {
        self.before.opened()
    }

    /// The document as opened where something still holds it: the kept one, or else the first History panel snapshot.
    pub fn opened_or_first_snapshot(&self) -> Option<&Arc<Document>> {
        self.before.opened().or_else(|| self.snapshots().iter().find(|s| s.id == 0).map(|s| &s.doc))
    }
}

/// The `x` and `y` params, both or neither.
fn point(p: &Value) -> Result<Option<(i32, i32)>> {
    match (int_i32(CMD, p, "x")?, int_i32(CMD, p, "y")?) {
        (Some(x), Some(y)) => Ok(Some((x, y))),
        (None, None) => Ok(None),
        _ => Err(EngineError::BadParams { cmd: CMD.into(), msg: "`x` and `y` go together".into() }),
    }
}

fn read(s: &mut Session, p: &Value) -> Result<Value> {
    let at = point(p)?;
    let before = s.before_image()?;
    let mut out = json!({
        "width": before.size.width,
        "height": before.size.height,
        "resolution": before.resolution_dpi,
        "mode": before.mode,
        "depth": before.depth.bits(),
        "layers": before.layers.len(),
    });
    if let (Some((x, y)), Some(o)) = (at, out.as_object_mut()) {
        let generation = photocraft_raster::spill::read_error_generation();
        let pixel = photocraft_compose::render(&before, Rect::from_xywh(x, y, 1, 1)).px.first().copied().unwrap_or_default();
        // A tile that could not be read back renders as empty.
        photocraft_raster::spill::check_since(generation).and_then(|()| before.scratch_health()).map_err(EngineError::Other)?;
        o.insert("pixel".into(), json!(pixel));
    }
    Ok(out)
}

fn open(s: &mut Session, _: &Value) -> Result<Value> {
    let before = s.before_image()?;
    let mut doc = (*before).clone();
    // View and tool state of the opened file, not its picture.
    doc.selection = None;
    doc.quick_mask = None;
    let knocks_out = doc.walk().iter().any(|(_, _, l)| l.advanced.knockout != Knockout::None);
    if !knocks_out && s.active().is_some_and(|st| st.opened_document().is_none_or(|opened| !Arc::ptr_eq(opened, &before))) {
        // Its Background can have transparent area by now, which only a normal layer has. A knockout layer needs it to stay
        // the Background, or the copy shows a hole where "before" shows the Background.
        let background = doc.background().map(|l| l.id);
        lock_background(&mut doc, background, false);
    }
    doc.id = photocraft_doc::DocId::fresh();
    doc.name = format!("{} before", doc.name);
    image_cmds::reidentify_copied_layers(&mut doc);
    let name = doc.name.clone();
    let index = s.add_document(doc, None);
    if let Some(st) = s.active_mut() {
        // Never saved: closing it must ask first, as for Image > Duplicate.
        st.saved_revision = 0;
    }
    Ok(json!({ "document": index, "name": name }))
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: CMD,
            label: "Read Before Image",
            menu: &[],
            shortcut: None,
            params: r##"{"x":i32?,"y":i32?} → {width,height,resolution,mode,depth,layers,pixel?}: the document as it was opened or created, turned, resized and cropped along with the canvas since; pixel: its composite [r,g,b,a] at x, y (area the canvas gained is transparent)"##,
            enabled: has_doc,
            run: read,
            journal: false,
        },
        CommandSpec {
            id: "document.openBefore",
            label: "New Document from Before Image",
            menu: &[],
            shortcut: None,
            params: r##"{} → {document,name}: the image `document.before` describes as a new untitled document, to render or export"##,
            enabled: has_doc,
            run: open,
            journal: true,
        },
    ]
}
