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
use photocraft_color::{ColorMode, PixelFormat};
use photocraft_doc::{BlendMode, CanvasState, Document, Fill, FillCache, Layer, LayerContent, LayerId, Size, SmartSource, VectorMask};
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
    Rotate { degrees: f64, flush: bool, interp: Interp, image_rotation: bool },
    /// A new resolution, then with `resample` a new size in pixels (`scale_styles`: layer effects follow it). `cmd`: the
    /// command that made it, as Image Size resamples layer edges by a rule of its own. `noise`: how much noise Image Size
    /// took out while it enlarged.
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
    /// The layer that was the Background, which the canvas changes treat as a normal layer.
    background: Option<LayerId>,
    /// [`end_at_canvas`] ran.
    ended: bool,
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
    opened: Arc<Document>,
    /// [`CanvasState`] n is the nth of these; 0 is the document as opened.
    nodes: Vec<CanvasNode>,
    /// The canvas state the file holds, which Revert goes back to.
    pub(crate) saved: CanvasState,
    held: Held,
}

impl BeforeImage {
    pub(crate) fn new(opened: Arc<Document>) -> Self {
        Self { opened, nodes: Vec::new(), saved: CanvasState::default(), held: Held::default() }
    }

    /// The document as opened or created, without the canvas changes.
    pub(crate) fn opened(&self) -> &Arc<Document> {
        &self.opened
    }

    /// The type layers of the opened document were drawn again: their font arrived late.
    pub(crate) fn redrawn(&mut self, opened: Arc<Document>) {
        self.opened = opened;
        self.held.set(None);
    }

    /// Drops the last image made, which can be made again.
    pub(crate) fn release(&self) {
        self.held.set(None);
    }

    /// Whether it keeps the last image made.
    pub(crate) fn is_held(&self) -> bool {
        self.held.get().is_some()
    }

    /// The documents it keeps in memory.
    pub(crate) fn documents(&self) -> Vec<Arc<Document>> {
        std::iter::once(self.opened.clone()).chain(self.held.get().map(|p| p.doc)).collect()
    }

    fn node(&self, at: CanvasState) -> Option<&CanvasNode> {
        self.nodes.get((at.0 as usize).checked_sub(1)?)
    }

    fn size(&self, at: CanvasState) -> Size {
        self.node(at).map_or(self.opened.size, |n| n.size)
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

    /// The opened document with the canvas changes that lead to `at`.
    fn at(&self, at: CanvasState) -> Result<Arc<Document>> {
        if self.node(at).is_none() {
            self.release();
            self.opened.scratch_health().map_err(EngineError::Other)?;
            return Ok(self.opened.clone());
        }
        // One with unreadable tiles is made again from the opened document.
        let held = self.held.get().filter(|p| p.doc.scratch_health().is_ok());
        let mut steps = Vec::new();
        let mut from = at;
        while held.as_ref().is_none_or(|p| p.at.0 != from.0)
            && let Some(node) = self.node(from)
        {
            steps.push(&node.step);
            from = node.parent;
        }
        // Unreadable tiles read as placeholder pixels, which new tiles would keep as real ones.
        let scratch = crate::artboard_cmds::ScratchGuard::new(&self.opened)?;
        let (mut doc, background, mut ended) = match held {
            Some(p) if p.at.0 == from.0 => {
                if steps.is_empty() {
                    return Ok(p.doc);
                }
                ((*p.doc).clone(), p.background, p.ended)
            }
            _ => {
                let mut doc = (*self.opened).clone();
                // View and tool state of the opened file, not its picture.
                doc.selection = None;
                doc.quick_mask = None;
                keep_as_opened(&mut doc);
                draw_unaligned_gradients(&mut doc);
                let background = open_background(&mut doc);
                (doc, background, false)
            }
        };
        for step in steps.into_iter().rev() {
            // The other steps take the canvas's edge along exactly, so they show nothing from outside it.
            if !ended && !matches!(step, CanvasStep::Turn(_) | CanvasStep::Resize { .. }) {
                end_at_canvas(&mut doc, background);
                ended = true;
            }
            step.run(&mut doc, background)?;
        }
        scratch.check()?;
        doc.scratch_health().map_err(EngineError::Other)?;
        let doc = Arc::new(doc);
        self.held.set(Some(Placed { at, doc: doc.clone(), background, ended }));
        Ok(doc)
    }
}

/// Ends what would not stay as it was opened: a fill has no edge of its own, so it ends at the canvas; a smart object
/// linked to a file outside the document keeps its pixels, as that file can have changed since, and may not be one this
/// session can open: without pixels it stays empty.
fn keep_as_opened(doc: &mut Document) {
    let (canvas, fmt) = (doc.bounds(), doc.pixel_format());
    let metadata = &doc.metadata;
    image_cmds::for_each_layer(&mut doc.layers, &mut |l| match &mut l.content {
        LayerContent::Fill(_) if l.vector_mask.as_ref().is_none_or(|m| !m.enabled) => {
            l.vector_mask = Some(canvas_mask(canvas));
            // What its effects show past the canvas ends with the whole picture ([`end_at_canvas`]).
            l.advanced.vector_mask_hides_effects = false;
        }
        LayerContent::Smart(sm) if matches!(&sm.source, SmartSource::Linked { path } if photocraft_io::linked::embedded_payload(metadata, path).is_none()) => {
            let px = sm.cache.take().unwrap_or_else(|| Surface::new(fmt));
            l.content = LayerContent::Raster(if px.format() == fmt { px } else { px.convert(fmt) });
            l.psd_blocks.retain(|(k, _)| !matches!(k, b"SoLd" | b"SoLE" | b"PlLd"));
        }
        _ => {}
    });
}

/// Whether the file stored, or [`draw_unaligned_gradients`] drew, the pixels of the fill layer `l`.
fn has_fill_pixels(l: &Layer) -> bool {
    matches!(&l.content, LayerContent::Fill(fill) if l.fill_cache.as_ref().is_some_and(|c| c.fill == *fill))
}

/// A gradient that is not aligned with its layer spans the canvas, so a new canvas size would lay it out again: it keeps
/// the pixels it has on the opened canvas. A canvas too large to draw whole leaves it as it is.
fn draw_unaligned_gradients(doc: &mut Document) {
    let canvas = doc.bounds();
    if u64::from(canvas.width()) * u64::from(canvas.height()) > photocraft_compose::MAX_RENDER_PIXELS {
        return;
    }
    let mut fills = Vec::new();
    image_cmds::for_each_layer(&mut doc.layers, &mut |l| {
        if let LayerContent::Fill(fill @ Fill::Gradient { align: false, .. }) = &l.content
            && !has_fill_pixels(l)
        {
            fills.push((l.id, fill.clone()));
        }
    });
    for (id, fill) in fills {
        let mut alone = doc.clone();
        alone.layers = vec![Layer::new("Fill", LayerContent::Fill(fill.clone()))].into();
        let surface = photocraft_compose::composite_to_surface(&alone, canvas, doc.pixel_format(), None);
        if let Some(l) = doc.layer_mut(id) {
            l.fill_cache = Some(FillCache { fill, surface });
        }
    }
}

/// A new size that changes the proportions draws these again.
fn is_pattern(fill: &Fill) -> bool {
    matches!(fill, Fill::Pattern { .. })
}

/// Makes `change`, which draws the fills that `redrawn` names again from their settings, on `doc`: here the pixels they
/// have take the change along.
fn with_fill_pixels(doc: &mut Document, redrawn: fn(&Fill) -> bool, change: impl Fn(&mut Document) -> Result<()>) -> Result<()> {
    let (mut ids, mut pixels) = (Vec::new(), Vec::new());
    image_cmds::for_each_layer(&mut doc.layers, &mut |l| {
        if has_fill_pixels(l)
            && matches!(&l.content, LayerContent::Fill(fill) if redrawn(fill))
            && let Some(stored) = &l.fill_cache
        {
            ids.push(l.id);
            pixels.push(Layer::new("Fill", LayerContent::Raster(stored.surface.clone())));
        }
    });
    let changed = if pixels.is_empty() {
        None
    } else {
        let mut alone = doc.clone();
        alone.layers = pixels.into();
        change(&mut alone)?;
        Some(alone)
    };
    change(doc)?;
    for (id, from) in ids.into_iter().zip(changed.iter().flat_map(|d| d.layers.iter())) {
        if let (LayerContent::Raster(surface), Some(l)) = (&from.content, doc.layer_mut(id))
            && let LayerContent::Fill(fill) = &l.content
        {
            l.fill_cache = Some(FillCache { fill: fill.clone(), surface: surface.clone() });
        }
    }
    Ok(())
}

/// Ends the whole picture at the canvas: layers can hold pixels, masks and effects past it, which a canvas change would
/// bring into view. They go into one group masked to the canvas, so an effect of pixels outside still shows inside. A
/// lone Background ends there already ([`open_background`]), and artboards clip their own layers.
fn end_at_canvas(doc: &mut Document, background: Option<LayerId>) {
    if doc.has_artboards() || matches!(&doc.layers[..], [only] if Some(only.id) == background) {
        return;
    }
    let mut all = Layer::group("Original", doc.layers.to_vec());
    // Isolated, over nothing: it composites as the layers did by themselves.
    all.blend = BlendMode::Normal;
    all.vector_mask = Some(canvas_mask(doc.bounds()));
    doc.layers = vec![all].into();
}

/// A mask that shows `canvas`.
fn canvas_mask(canvas: Rect) -> VectorMask {
    VectorMask::new(photocraft_vector::shapes::rect(f64::from(canvas.x0), f64::from(canvas.y0), f64::from(canvas.width()), f64::from(canvas.height())))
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

/// What a Perspective Crop of the quad `corners` to `size` reads of `doc`: the canvas, or around the quad when the canvas
/// is too large to draw whole. The room beside it is for the pixels a reduction blends.
fn crop_source(doc: &Document, corners: &[[f64; 2]; 4], size: Size) -> Result<Rect> {
    let Err(refused) = crate::file_cmds::check_flattenable(doc, CMD) else { return Ok(doc.bounds()) };
    let range = |axis: usize| corners.iter().fold((f64::MAX, f64::MIN), |(lo, hi), c| (lo.min(c[axis]), hi.max(c[axis])));
    let ((x0, x1), (y0, y1)) = (range(0), range(1));
    let scale = ((x1 - x0) / f64::from(size.width.max(1))).max((y1 - y0) / f64::from(size.height.max(1))).max(1.0);
    let room = 8.0 * scale + 16.0;
    let area = Rect::new((x0 - room).floor() as i32, (y0 - room).floor() as i32, (x1 + room).ceil() as i32, (y1 + room).ceil() as i32);
    let area = area.intersect(&doc.bounds());
    if u64::from(area.width()) * u64::from(area.height()) > photocraft_compose::MAX_RENDER_PIXELS { Err(refused) } else { Ok(area) }
}

impl CanvasStep {
    /// Makes the change on `doc`, whose `background` is a normal layer ([`open_background`]).
    fn run(&self, doc: &mut Document, background: Option<LayerId>) -> Result<()> {
        // Those modes hold only their own colours, so no blends of them.
        let filter = |doc: &Document, f: Resample| if matches!(doc.mode, ColorMode::Indexed | ColorMode::Bitmap) { Resample::Nearest } else { f };
        match self {
            Self::Turn(turn) => canvas_geom::turn_canvas(doc, *turn),
            Self::Rotate { degrees, flush, interp, image_rotation } => {
                with_fill_pixels(
                    doc,
                    |_| true,
                    |doc| crate::mode_cmds::turn_document(doc, *degrees, *flush, *interp, [0.0; 4], *image_rotation, true).map(|_| ()),
                )?;
            }
            Self::Resize { cmd, resolution, resample, scale_styles, noise } => {
                if let Some(dpi) = resolution {
                    canvas_geom::set_resolution(doc, *dpi);
                }
                if let Some((size, f)) = resample
                    && *size != doc.size
                {
                    let f = filter(doc, *f);
                    // This image has other pixels than the one the command changed, so other needs. An
                    // Indexed one is not smoothed, as Image Size itself would not.
                    let noise = noise.filter(|_| f == Resample::PreserveDetails);
                    let need = noise.map(|_| image_cmds::noise_need(doc, *size)).transpose()?;
                    check_resample(doc, *size, need.map_or(0, |(_, extra)| extra))?;
                    let noise = noise.zip(need.map(|(worker, _)| worker));
                    with_fill_pixels(doc, is_pattern, |doc| image_cmds::resample_doc_with_noise(doc, cmd, size.width, size.height, f, *scale_styles, noise))?;
                }
            }
            Self::Canvas { offset: (dx, dy), size, cut_background } => {
                image_cmds::translate_doc(doc, CMD, *dx, *dy)?;
                // A fill keeps the pixels the file stored for it: it does not reach into the added area here.
                doc.size = *size;
                canvas_geom::refresh(doc, canvas_geom::Refresh::Shapes);
                let canvas = doc.bounds();
                if *cut_background && let Some(surf) = background.and_then(|id| doc.layer_mut(id)).and_then(Layer::surface_mut) {
                    *surf = crop_shape_cache(surf, canvas);
                }
            }
            Self::Keep(area) => image_cmds::keep_area(doc, *area),
            Self::Crop { rect, delete, cut_board, resample, resolution } => {
                image_cmds::crop_before(doc, CMD, *rect, *delete)?;
                if *cut_board {
                    // Cut, not fitted: area the canvas gains stays transparent.
                    let canvas = doc.bounds();
                    image_cmds::for_each_layer(&mut doc.layers, &mut |l| {
                        if let Some(board) = l.artboard_mut() {
                            board.rect = board.rect.intersect(&canvas);
                            board.preset.clear();
                        }
                    });
                }
                if let Some((size, f)) = resample {
                    // The Crop tool resamples a Bitmap document with its own filter.
                    let f = if doc.mode == ColorMode::Indexed { Resample::Nearest } else { *f };
                    check_resample(doc, *size, 0)?;
                    canvas_geom::keeping_count_points(doc, |doc| {
                        with_fill_pixels(doc, is_pattern, |doc| image_cmds::resample_doc(doc, "image.crop", size.width, size.height, f))
                    })?;
                }
                if let Some(dpi) = resolution {
                    doc.resolution_dpi = *dpi;
                }
            }
            Self::Perspective { corners, map, size, interp, resolution } => {
                // Type, shapes and smart objects can't follow the map as they are: one picture does.
                let area = crop_source(doc, corners, *size)?;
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

    /// The document as it was opened or created, also when its History panel snapshot is gone.
    pub fn opened_document(&self) -> &Arc<Document> {
        self.before.opened()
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
        let scratch = crate::artboard_cmds::ScratchGuard::new(&before)?;
        let pixel = photocraft_compose::render(&before, Rect::from_xywh(x, y, 1, 1)).px.first().copied().unwrap_or_default();
        scratch.check()?;
        o.insert("pixel".into(), json!(pixel));
    }
    Ok(out)
}

fn open(s: &mut Session, _: &Value) -> Result<Value> {
    let mut doc = (*s.before_image()?).clone();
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
