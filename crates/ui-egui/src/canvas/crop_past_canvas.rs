//! What the Crop tool's default mode shows past the canvas (#27079): the layers' pixels inside a frame that reaches
//! out of it, as the commit leaves them. The document's own picture, on the GPU and on the CPU, stops at the canvas, so
//! the ring between the canvas and the frame is composited here and drawn beside it.

use std::sync::{Arc, Weak};

use craft::behavior::CanvasView;
use craft::behavior::kurbo::Point;
use craft::ui::canvas::PixelRect;
use egui::{ColorImage, Shape, TextureFilter, TextureHandle, TextureOptions, pos2};
use photocraft_engine::Session;
use photocraft_geom::Rect as DRect;
use serde_json::json;

use super::channel_view::Overlay;
use super::display::{canvas_display, display_doc, display_image};
use super::document_display::CanvasHost;
use super::{Document, PhotocraftApp};

#[cfg(test)]
#[path = "crop_past_canvas_tests.rs"]
mod tests;

/// The most texels the ring's pictures hold together: past it they are reduced further than the zoom asks for.
const MAX_TEXELS: u64 = 16 << 20;
/// The most document pixels composited at full size for a reduced picture. Past it the picture comes from a downsampled
/// copy of the document, also where its effects do not scale exactly.
const MAX_COMPOSITED: u64 = 64 << 20;

/// The ring's pictures, kept per canvas while the frame reaches past the document.
#[derive(Clone)]
struct PastCanvas {
    snapshot: Weak<Document>,
    look: Look,
    /// The canvas the pixels were composited on: the frame, or while it is dragged an area around it.
    area: DRect,
    bands: Vec<Band>,
}

/// What besides the document and the area decides the ring's pixels.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    /// The document preview, the display and the channel view.
    key: u64,
    /// The colour the commit extends the Background with; `None` leaves the new area transparent.
    fill: Option<[f32; 4]>,
    /// Document pixels per texel.
    factor: u32,
    /// View › Pixel Art Preview: texels are single pixels, not averages.
    sampled: bool,
}

/// One side of the ring: the document area `rect` it shows, from a texture whose first texel starts at `origin`.
#[derive(Clone)]
struct Band {
    rect: DRect,
    origin: [i32; 2],
    texture: TextureHandle,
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
    let id = egui::Id::unique(("crop-past-canvas", host.canvas_id()));
    let current = app.session.documents().get(host.idx).map(|st| Arc::clone(&st.doc));
    let wanted = region.map(|r| DRect::new(r.x0, r.y0, r.x1, r.y1)).zip(current);
    let Some((region, committed)) = wanted.filter(|(region, doc)| !region.is_empty() && !doc.bounds().contains_rect(region)) else {
        ctx.data_mut(|d| d.remove::<PastCanvas>(id));
        return Vec::new();
    };
    let canvas = committed.bounds();
    let (doc, preview_key) = display_doc(app, host.idx);
    let (display, display_key) = canvas_display(app, &doc, output);
    let overlay_key = Overlay::of(app, host.idx, &doc, output).map_or(0, |overlay| overlay.key.rotate_left(23));
    let look = Look {
        key: preview_key ^ display_key ^ overlay_key,
        fill: crate::crop_ui::grown_fill(app, &committed),
        factor: factor(region, canvas, view.zoom * f64::from(ctx.pixels_per_point()), ctx.input(|i| i.max_texture_side)),
        sampled: app.ui.view.pixel_art_preview,
    };
    let dragging = app.canvas_tools.crop.tool.dragging();
    let snapshot = Arc::downgrade(&committed);
    let kept = ctx
        .data(|d| d.get_temp::<PastCanvas>(id))
        .filter(|kept| kept.snapshot.ptr_eq(&snapshot) && kept.look == look && if dragging { kept.area.contains_rect(&region) } else { kept.area == region });
    let past = kept.unwrap_or_else(|| {
        let started = crate::gpu_canvas::now_ms();
        // A dragged frame changes with every move: composite some room around it, so most moves find their pixels.
        // The room may pass the largest canvas a crop makes; the frame alone may not.
        let room = dragging.then(|| roomy(region, canvas));
        let cropped = room.into_iter().chain([region]).find_map(|area| cropped(&doc, area, look.fill).map(|cropped| (area, cropped)));
        let area = cropped.as_ref().map_or(region, |(area, _)| *area);
        let bands = cropped.map_or_else(Vec::new, |(area, cropped)| {
            let overlay = Overlay::of(app, host.idx, &cropped, output);
            let images = images(&cropped, area, canvas, look, |buf| display_image(display.as_deref(), buf), overlay.as_ref());
            let magnification = TextureFilter::Nearest;
            let options = if look.sampled { TextureOptions::NEAREST } else { TextureOptions { magnification, ..TextureOptions::LINEAR } };
            images.into_iter().map(|(rect, origin, image)| Band { rect, origin, texture: ctx.load_texture("crop-past-canvas", image, options) }).collect()
        });
        app.perf.span("crop-past-canvas", crate::gpu_canvas::now_ms() - started);
        let past = PastCanvas { snapshot, look, area, bands };
        ctx.data_mut(|d| d.insert_temp(id, past.clone()));
        past
    });
    past.bands.iter().filter_map(|band| band.shape(view, region, look.factor)).collect()
}

/// `doc` as Crop leaves it on the canvas `area`: the command itself on a copy, so masks, fills, shapes, effects and the
/// Background's new area come out as they do when the frame is applied. Without a `fill` the crop keeps the pixels
/// outside, which leaves the new area transparent. `None` when the command refuses the area.
fn cropped(doc: &Document, area: DRect, fill: Option<[f32; 4]>) -> Option<Arc<Document>> {
    let mut session = Session::new();
    session.add_document(doc.clone(), None);
    if let Some(color) = fill {
        session.tools.background = color;
    }
    let params = json!({"x": area.x0, "y": area.y0, "width": area.width(), "height": area.height(), "deleteCroppedPixels": fill.is_some()});
    session.execute("image.crop", params).ok()?;
    session.active().map(|st| Arc::clone(&st.doc))
}

/// The pictures of `area` outside `canvas`: the document area each shows, the document pixel its first texel starts at,
/// and its texels. `cropped` holds `area` from (0, 0).
fn images(
    cropped: &Document,
    area: DRect,
    canvas: DRect,
    look: Look,
    display: impl Fn(&photocraft_compose::Buffer) -> ColorImage,
    overlay: Option<&Overlay>,
) -> Vec<(DRect, [i32; 2], ColorImage)> {
    let bands = ring(area, canvas);
    let k = i32::try_from(look.factor).unwrap_or(i32::MAX).max(1);
    let composited: u64 = bands.iter().map(pixels).sum();
    let small = look.factor > 1 && (composited > MAX_COMPOSITED || (!look.sampled && photocraft_compose::proxy::proxy_faithful(cropped)));
    let proxy = small.then(|| photocraft_compose::proxy::proxy_document(cropped, look.factor));
    let up = |v: i32| v.div_euclid(k) + i32::from(v.rem_euclid(k) != 0);
    bands
        .into_iter()
        .map(|band| {
            let own = band.translate(-area.x0, -area.y0);
            // Whole texels, counted from the area's corner. They may reach under the canvas, never past the area.
            let cells = DRect::new(own.x0.div_euclid(k), own.y0.div_euclid(k), up(own.x1), up(own.y1));
            let (doc, rect, factor) = match &proxy {
                Some(proxy) => (proxy, cells, 1),
                None => {
                    let whole = DRect::new(cells.x0 * k, cells.y0 * k, cells.x1.saturating_mul(k), cells.y1.saturating_mul(k));
                    (cropped, whole.intersect(&cropped.bounds()), look.factor)
                }
            };
            let buf =
                if look.sampled { photocraft_compose::render_sampled_by(doc, rect, factor) } else { photocraft_compose::render_reduced_by(doc, rect, factor) };
            let mut image = display(&buf);
            // A channel or mask view covers the picture inside the canvas, so it does here.
            if let Some(over) = overlay.and_then(|overlay| overlay.render(doc, rect, factor)) {
                for (under, over) in image.pixels.iter_mut().zip(over) {
                    *under = under.blend(over);
                }
            }
            (band, [area.x0 + cells.x0 * k, area.y0 + cells.y0 * k], image)
        })
        .collect()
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
            || side.div_ceil(u64::from(k)) > max_side.max(1) as u64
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
