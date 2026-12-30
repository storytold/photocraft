//! What the Crop tool's default mode shows past the canvas (#27079): the layers' pixels inside a frame that reaches
//! out of it, as the commit leaves them. The document's own picture, on the GPU and on the CPU, stops at the canvas, so
//! the ring between the canvas and the frame is composited here and drawn beside it.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use craft::behavior::CanvasView;
use craft::behavior::kurbo::Point;
use craft::ui::canvas::PixelRect;
use egui::{ColorImage, Shape, TextureFilter, TextureHandle, TextureOptions, pos2};
use photocraft_doc::effects::FxPaint;
use photocraft_doc::{Adjustment, Effect, Fill, Layer, LayerContent};
use photocraft_engine::Session;
use photocraft_engine::document_preset_cmds::MAX_DIMENSION;
use photocraft_geom::Rect as DRect;
use photocraft_raster::Surface;
use serde_json::json;

use super::channel_view::Overlay;
use super::display::{canvas_display, display_doc, display_image};
use super::document_display::CanvasHost;
use super::document_windows;
use super::{Document, PhotocraftApp};

#[cfg(test)]
#[path = "crop_past_canvas_tests.rs"]
mod tests;

/// The most texels the ring's pictures hold together: past it they are reduced further than the zoom asks for.
const MAX_TEXELS: u64 = 16 << 20;
/// The most document pixels composited at full size for a reduced picture. Past it the document is reduced before the
/// crop, its effects with it.
const MAX_COMPOSITED: u64 = 64 << 20;
/// A composite that took longer than this (ms) makes the dragged frame keep its last pictures until it rests, as the
/// Properties panel's live drag does: about three frames at 60 Hz, so a machine that keeps up draws every step.
const SLOW_MS: f64 = 50.0;
/// How long (s) the frame rests during a slow drag before the ring is composited for it.
const SETTLE_S: f64 = 0.25;

/// The kept pictures of every canvas.
type Kept = HashMap<CanvasHost, PastCanvas>;

/// The ring's pictures, kept per canvas while the frame reaches past the document.
#[derive(Clone)]
struct PastCanvas {
    snapshot: Weak<Document>,
    look: Look,
    /// The canvas the pixels were composited on: the frame, or while it is dragged an area around it.
    area: DRect,
    /// Empty where the crop refuses `area`.
    bands: Vec<Band>,
    /// The composite took longer than [`SLOW_MS`]: a drag keeps these pictures until the frame rests.
    slow: bool,
    /// The frame the canvas was last asked for, and the time (s) it was first asked for.
    moved: (DRect, f64),
}

/// What besides the document and the area decides the ring's pixels.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    /// The document preview, the display and the channel view.
    key: u64,
    /// The colour the commit extends the Background with; `None` leaves the new area transparent.
    fill: Option<[f32; 4]>,
    /// The crop cuts the layers at the frame (Delete Cropped Pixels).
    delete: bool,
    /// Document pixels per texel.
    factor: u32,
    /// View › Pixel Art Preview: texels are single pixels, not averages.
    sampled: bool,
    /// The frame is dragged: a reduced picture may take single pixels where the resting one averages them.
    draft: bool,
}

/// One side of the ring: the document area `rect` it shows, from a texture whose first texel starts at `origin`.
#[derive(Clone)]
struct Band {
    rect: DRect,
    origin: [i32; 2],
    texture: TextureHandle,
}

fn kept_id() -> egui::Id {
    egui::Id::unique("crop-past-canvas")
}

/// Drops the pictures no canvas draws any more: the Crop preview shows the active document as it is now, in the views
/// it has now, or nothing.
pub(crate) fn drop_stale(app: &PhotocraftApp) {
    let shown = app.session.active().filter(|_| crate::crop_ui::shows_beyond_canvas(app)).map(|st| (st.doc.id, Arc::downgrade(&st.doc)));
    let views = shown.as_ref().map_or_else(Vec::new, |(doc, _)| document_windows::views_of(app, *doc));
    // The canvases that draw a view now: a view in a hidden tab keeps no picture.
    let mut drawn: Vec<CanvasHost> = views.iter().filter_map(|key| document_windows::host_of(app, *key)).collect();
    // A full-screen mode puts the floating windows away: the main canvas draws the active document's front view.
    if shown.is_some() && document_windows::full_screen_shows_active(app) {
        let main = super::document_area::single_canvas_key(app)
            .filter(|key| views.contains(key))
            .and_then(|key| super::tabs::document_index(app, key.doc).map(|idx| CanvasHost { view: key.view, ..CanvasHost::main(idx) }));
        drawn.extend(main);
    }
    app.ctx().data_mut(|d| {
        let kept = d.get_temp_mut_or_default::<Kept>(kept_id());
        kept.retain(|host, past| shown.as_ref().is_some_and(|(_, doc)| past.snapshot.ptr_eq(doc)) && drawn.contains(host));
    });
}

/// The layers' pixels of document `host.idx` between its canvas and `region`, the Crop frame's area, as shapes for the
/// picture slot of the canvas `host` shows through `view`. None without a region, or for one inside the canvas.
pub(super) fn shapes(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    host: CanvasHost,
    output: Option<u32>,
    view: &CanvasView,
    region: Option<PixelRect>,
) -> Vec<Shape> {
    // A canvas that is hidden or closed draws no more, so another one drops what it kept.
    drop_stale(app);
    let current = app.session.documents().get(host.idx).map(|st| Arc::clone(&st.doc));
    let wanted = region.map(|r| DRect::new(r.x0, r.y0, r.x1, r.y1)).zip(current);
    let Some((region, committed)) = wanted.filter(|(region, doc)| !region.is_empty() && !doc.bounds().contains_rect(region)) else {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Kept>(kept_id()).remove(&host));
        return Vec::new();
    };
    let canvas = committed.bounds();
    let (doc, preview_key) = display_doc(app, host.idx);
    let (display, display_key) = canvas_display(app, &doc, output);
    let overlay_key = Overlay::of(app, host.idx, &doc, output).map_or(0, |overlay| overlay.key.rotate_left(23));
    let factor = factor(region, canvas, view.zoom * f64::from(ctx.pixels_per_point()), ctx.input(|i| i.max_texture_side));
    let dragging = app.canvas_tools.crop.tool.dragging();
    let look = Look {
        key: crate::scratch_reads::with(preview_key ^ display_key ^ overlay_key),
        fill: crate::crop_ui::grown_fill(app, &committed),
        delete: crate::crop_ui::preview_deletes(app, &committed),
        factor,
        sampled: app.ui.view.pixel_art_preview,
        draft: dragging && factor > 1,
    };
    // Room around a dragged frame would lay out paint that follows the canvas for the wrong canvas.
    let roomed = dragging && !paints_by_canvas(&doc.layers);
    let snapshot = Arc::downgrade(&committed);
    let covers = |kept: &PastCanvas| {
        // A frame around a refused one is refused as well.
        let refused = kept.bands.is_empty() && region.contains_rect(&kept.area);
        refused || if roomed && !kept.bands.is_empty() { kept.area.contains_rect(&region) } else { kept.area == region }
    };
    let cached =
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Kept>(kept_id()).get(&host).cloned()).filter(|kept| kept.snapshot.ptr_eq(&snapshot) && kept.look == look);
    let now = ctx.input(|i| i.time);
    let moved = cached.as_ref().map_or((region, now), |kept| if kept.moved.0 == region { kept.moved } else { (region, now) });
    let wait = moved.1 + SETTLE_S - now;
    // A drag whose last composite was slow keeps its pictures (`Band::shape` clips them to the frame) until the frame
    // rests or the button is up; the same document and look only.
    let hit = cached.clone().filter(covers);
    let lagging = hit.is_none() && dragging && wait > 0.0;
    let held = cached.clone().filter(|kept| lagging && kept.slow && !kept.bands.is_empty());
    if held.is_some() {
        // A frame when the frame will have rested, though no input comes: asked through the frame runtime, which runs
        // the memoized canvas again at that time.
        craft::ui::runtime::frame::request_repaint_after(ctx, wait.min(SETTLE_S));
    }
    let mut past = hit.or(held).unwrap_or_else(|| {
        let started = crate::gpu_canvas::now_ms();
        // A dragged frame changes with every move: composite some room around it, so most moves find their pixels.
        // The room may pass the largest canvas a crop makes; the frame alone may not.
        let room = roomed.then(|| roomy(region, canvas));
        let scratch = room.into_iter().chain([region]).find_map(|area| Scratch::new(&doc, area, canvas, look).map(|scratch| (area, scratch)));
        let area = scratch.as_ref().map_or(region, |(area, _)| *area);
        let bands = scratch.map_or_else(Vec::new, |(area, scratch)| {
            let overlay = Overlay::of(app, host.idx, &scratch.doc, output);
            let images = scratch.images(&ring(area, canvas), look, |buf| display_image(display.as_deref(), buf), overlay.as_ref());
            let magnification = TextureFilter::Nearest;
            let options = if look.sampled { TextureOptions::NEAREST } else { TextureOptions { magnification, ..TextureOptions::LINEAR } };
            images.into_iter().map(|(rect, origin, image)| Band { rect, origin, texture: ctx.load_texture("crop-past-canvas", image, options) }).collect()
        });
        let took = crate::gpu_canvas::now_ms() - started;
        app.perf.span("crop-past-canvas", took);
        PastCanvas { snapshot, look, area, bands, slow: took > SLOW_MS, moved }
    });
    past.moved = moved;
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Kept>(kept_id()).insert(host, past.clone()));
    past.bands.iter().filter_map(|band| band.shape(view, region, look.factor)).collect()
}

/// `doc` as Crop leaves it on the canvas `area`: the command itself on a copy, so masks, fills, shapes, effects and the
/// Background's new area come out as they do when the frame is applied. `None` when the command refuses the area.
fn cropped(mut doc: Document, area: DRect, look: Look) -> Option<Arc<Document>> {
    // Neither shows in the picture, and opening a document with stamps reads its linked files' metadata.
    doc.metadata.linked_stamps.clear();
    doc.selection = None;
    let mut session = Session::new();
    session.add_document(doc, None);
    if let Some(color) = look.fill {
        session.tools.background = color;
    }
    let params = json!({"x": area.x0, "y": area.y0, "width": area.width(), "height": area.height(), "deleteCroppedPixels": look.delete});
    session.execute("image.crop", params).ok()?;
    session.active().map(|st| Arc::clone(&st.doc))
}

/// Whether some visible paint among `layers` is laid out from the canvas, so another canvas changes its pixels.
fn paints_by_canvas(layers: &[Layer]) -> bool {
    let laid_out = |fill: &Fill| matches!(fill, Fill::Gradient { .. } | Fill::Pattern { .. });
    layers.iter().filter(|layer| layer.visible).any(|layer| {
        let styled = layer.effects.enabled && !layer.effects.items.is_empty();
        let content = match &layer.content {
            // The effects of a fill layer and of a group take the canvas for the layer's bounds.
            LayerContent::Fill(fill) => styled || laid_out(fill),
            LayerContent::Shape(shape) => shape.fill.iter().chain(shape.stroke.as_ref().map(|stroke| &stroke.paint)).any(laid_out),
            LayerContent::Group(group) => styled || group.artboard.is_some() || paints_by_canvas(&group.children),
            LayerContent::Adjustment(Adjustment::Grain { .. }) => true,
            _ => false,
        };
        content
            || layer.effects.items.iter().any(|effect| match effect {
                Effect::PatternOverlay { link, .. } => !link,
                Effect::Stroke(stroke) => matches!(stroke.paint, FxPaint::Pattern { .. }) && !stroke.fill.link,
                Effect::BevelEmboss(bevel) => bevel.texture.is_some(),
                _ => false,
            })
    })
}

/// Cuts the pixel layers, their masks and the channels of `doc` down to the tiles the ring of `area` around `canvas` shows
/// at `factor` document pixels per texel, so neither the crop nor a reduction works through the rest of the document.
/// The tiles are shared, not copied. Only where each pixel comes from the pixels at its own place: effects and filters
/// reach further, and read their layer's bounds.
fn keep_ring(doc: &mut Document, area: DRect, canvas: DRect, factor: u32) {
    if !photocraft_compose::proxy::proxy_faithful(doc) {
        return;
    }
    // The texels along the canvas's edge reach under it.
    let margin = i32::try_from(factor).unwrap_or(i32::MAX).saturating_mul(2);
    let grown = |r: DRect| DRect::new(r.x0.saturating_sub(margin), r.y0.saturating_sub(margin), r.x1.saturating_add(margin), r.y1.saturating_add(margin));
    let keep: Vec<DRect> = ring(area, canvas).into_iter().map(|band| grown(band).intersect(&area)).collect();
    let cut = |surface: &mut Surface| {
        let mut out = Surface::with_default(surface.format(), &surface.default_pixel());
        let shown = |at: DRect| keep.iter().any(|part| !part.intersect(&at).is_empty());
        out.put_tiles(surface.tiles().filter(|(at, _)| shown(at.rect())).map(|(at, tile)| (*at, Arc::clone(tile))));
        *surface = out;
    };
    photocraft_engine::image_cmds::for_each_layer(&mut doc.layers, &mut |layer| {
        if let LayerContent::Raster(surface) = &mut layer.content {
            cut(surface);
            // A feather reads the mask around each pixel.
            if let Some(mask) = layer.mask.as_mut().filter(|mask| mask.feather <= 0.0) {
                cut(&mut mask.surface);
            }
        }
    });
    for channel in doc.channels.iter_mut().chain(doc.quick_mask.as_mut()) {
        cut(&mut channel.surface);
    }
}

/// `outer` in cells of `k` document pixels: every cell it touches.
fn cells(outer: DRect, k: i32) -> DRect {
    let up = |v: i32| v.div_euclid(k) + i32::from(v.rem_euclid(k) != 0);
    DRect::new(outer.x0.div_euclid(k), outer.y0.div_euclid(k), up(outer.x1), up(outer.y1))
}

/// The cropped copy the ring's pictures are composited from.
struct Scratch {
    doc: Arc<Document>,
    /// The document pixel at the copy's origin.
    origin: [i32; 2],
    /// The copy holds one pixel per texel instead of the document's own.
    reduced: bool,
}

impl Scratch {
    /// `doc` as Crop leaves it on the canvas `area`, for the ring around `canvas`. `None` when the command refuses it.
    fn new(doc: &Document, area: DRect, canvas: DRect, look: Look) -> Option<Self> {
        // The command's own limit, which a reduced area would slip under.
        if area.width().max(area.height()) > MAX_DIMENSION {
            return None;
        }
        let k = i32::try_from(look.factor).unwrap_or(i32::MAX).max(1);
        let mut doc = doc.clone();
        keep_ring(&mut doc, area, canvas, look.factor);
        if k > 1 && ring(area, canvas).iter().map(pixels).sum::<u64>() > MAX_COMPOSITED {
            let small = cells(area, k);
            let doc = cropped(super::background_redraw::preview_document(&doc, look.factor), small, look)?;
            return Some(Self { doc, origin: [small.x0 * k, small.y0 * k], reduced: true });
        }
        let whole = cropped(doc, area, look)?;
        let reduced = k > 1 && look.draft && !look.sampled && photocraft_compose::proxy::proxy_faithful(&whole);
        let doc = if reduced { Arc::new(super::background_redraw::preview_document(&whole, look.factor)) } else { whole };
        Some(Self { doc, origin: [area.x0, area.y0], reduced })
    }

    /// The pictures of `bands`: the document area each shows, the document pixel its first texel starts at, and its
    /// texels.
    fn images(
        &self,
        bands: &[DRect],
        look: Look,
        display: impl Fn(&photocraft_compose::Buffer) -> ColorImage,
        overlay: Option<&Overlay>,
    ) -> Vec<(DRect, [i32; 2], ColorImage)> {
        let k = i32::try_from(look.factor).unwrap_or(i32::MAX).max(1);
        let [x0, y0] = self.origin;
        let picture = |band: &DRect| {
            // Whole texels, counted from the copy's corner. They may reach under the canvas, never past the copy.
            let cells = cells(band.translate(-x0, -y0), k);
            let (rect, factor) = if self.reduced {
                (cells, 1)
            } else {
                let whole = DRect::new(cells.x0 * k, cells.y0 * k, cells.x1.saturating_mul(k), cells.y1.saturating_mul(k));
                (whole.intersect(&self.doc.bounds()), look.factor)
            };
            let over = overlay.and_then(|overlay| overlay.render(&self.doc, rect, factor));
            // A plate preview takes the picture's place inside the canvas, and a channel or mask view covers it: so they do here.
            let image = if overlay.is_some_and(Overlay::replaces_composite) {
                let size = [rect.width(), rect.height()].map(|side| side.div_ceil(factor.max(1)) as usize);
                ColorImage::new(size, over.unwrap_or_else(|| vec![egui::Color32::TRANSPARENT; size[0] * size[1]]))
            } else {
                let render = if look.sampled { photocraft_compose::render_sampled_by } else { photocraft_compose::render_reduced_by };
                let mut image = display(&render(&self.doc, rect, factor));
                for (under, over) in image.pixels.iter_mut().zip(over.into_iter().flatten()) {
                    *under = under.blend(over);
                }
                image
            };
            (*band, [x0 + cells.x0 * k, y0 + cells.y0 * k], image)
        };
        bands.iter().map(picture).collect()
    }
}

impl Band {
    /// The part of the band inside `region`, on the picture's place in `view` (turned and mirrored with it).
    fn shape(&self, view: &CanvasView, region: DRect, factor: u32) -> Option<Shape> {
        let r = self.rect.intersect(&region);
        if r.is_empty() {
            return None;
        }
        let [w, h] = self.texture.size().map(|side| side.max(1) as f64 * f64::from(factor));
        let mut mesh = egui::Mesh::with_texture(self.texture.id());
        for (x, y) in [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)] {
            let pos = view.to_screen(Point::new(f64::from(x), f64::from(y)));
            let uv = pos2(((f64::from(x) - f64::from(self.origin[0])) / w) as f32, ((f64::from(y) - f64::from(self.origin[1])) / h) as f32);
            mesh.vertices.push(egui::epaint::Vertex { pos, uv, color: egui::Color32::WHITE });
        }
        mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        Some(Shape::mesh(mesh))
    }
}

/// Document pixels per texel for `region`'s ring around `canvas` at `zoom` device pixels per document pixel: a power of
/// two, so a zoom gesture seldom changes it, with no more detail than the screen shows and the limits allow.
fn factor(region: DRect, canvas: DRect, zoom: f64, max_side: usize) -> u32 {
    let area = roomy(region, canvas);
    let ring_pixels: u64 = ring(area, canvas).iter().map(pixels).sum();
    let side = u64::from(area.width().max(area.height()));
    let mut k = 1u32;
    while k < 1 << 20
        && (f64::from(k) * 2.0 * zoom <= 1.0
            // One texel to spare: the area may start inside one.
            || side.div_ceil(u64::from(k)) >= max_side.max(1) as u64
            || ring_pixels / (u64::from(k) * u64::from(k)) > MAX_TEXELS)
    {
        k *= 2;
    }
    k
}

/// `region` with room to grow on every side: out to the next multiple of an eighth of the canvas's longer side.
fn roomy(region: DRect, canvas: DRect) -> DRect {
    let step = i32::try_from(canvas.width().max(canvas.height()) / 8).unwrap_or(i32::MAX).max(64);
    let down = |v: i32| v.div_euclid(step).saturating_mul(step);
    let up = |v: i32| down(v).saturating_add(step);
    DRect::new(down(region.x0), down(region.y0), up(region.x1), up(region.y1))
}

fn pixels(r: &DRect) -> u64 {
    u64::from(r.width()) * u64::from(r.height())
}

/// `outer` without `inner`: the bands above, below, left and right of it.
fn ring(outer: DRect, inner: DRect) -> Vec<DRect> {
    let i = inner.intersect(&outer);
    if i.is_empty() {
        return if outer.is_empty() { Vec::new() } else { vec![outer] };
    }
    [
        DRect::new(outer.x0, outer.y0, outer.x1, i.y0),
        DRect::new(outer.x0, i.y1, outer.x1, outer.y1),
        DRect::new(outer.x0, i.y0, i.x0, i.y1),
        DRect::new(i.x1, i.y0, outer.x1, i.y1),
    ]
    .into_iter()
    .filter(|r| !r.is_empty())
    .collect()
}
