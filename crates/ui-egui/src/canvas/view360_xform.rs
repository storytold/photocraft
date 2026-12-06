//! Move, Free Transform (Ctrl+T) and Paste in View › 360° View (#15726).
//!
//! - Move: a drag turns the layer (or the selection's contents) across the sphere, from where
//!   the press points to where the pointer points; a live preview follows and the release
//!   commits `layer.projectedRotate`.
//! - Free Transform: handles in view space around the selection (or the layer's content) in
//!   the view: corners scale (proportionally; Shift frees), edges stretch, Ctrl/⌘-corner
//!   distorts (perspective), outside rotates, inside moves. Enter commits `layer.projectedPlace`
//!   (reprojected onto the equirect: seams and poles are just directions), Esc cancels. The
//!   view is held while transforming.
//! - Paste: the clipboard image as a new layer, upright and undistorted in the middle of the
//!   view, one image pixel per equirect pixel at the view centre (fitted to the view if larger).

use egui::{Color32, Pos2, Rect, Stroke, vec2};
use photocraft_engine::equirect::{Rot, ViewProjection, rotation_between};
use photocraft_engine::projected_transform::{XformPreview, apply_h, homography};
use serde_json::json;

use super::view360::SphereView as ProjectionView;
use super::view360_select::Pass;
use crate::PhotocraftApp;

/// A Move drag or a Free Transform in progress.
pub(crate) struct Xform {
    pub(crate) doc: usize,
    /// The pane (canvas) that draws and drives it: the first one to show it claims it, and no other pane of the
    /// document is held or cancelled by it.
    pane: Option<egui::Id>,
    /// The document as it was when it began: the preview is of that, so an edit since (a selection change, say) means
    /// the commit would differ from what was shown.
    doc_at: usize,
    /// The layer the preview shows, which the commit edits whatever is picked meanwhile.
    layer: Option<photocraft_doc::LayerId>,
    pub(crate) kind: Kind,
    preview: XformPreview,
    /// The view it was set up in (yaw, pitch, fov, w, h).
    view: serde_json::Value,
    pub(crate) texture: Option<egui::TextureHandle>,
    shown: Option<photocraft_geom::Rect>,
    dirty: bool,
    last: f64,
}

pub(crate) enum Kind {
    Move { start: [f64; 3], q: Rot },
    Transform { rect: [f64; 4], quad: [[f64; 2]; 4], drag: Option<Drag> },
}

#[derive(Clone, Copy)]
pub(crate) struct Drag {
    handle: Handle,
    from: [f64; 2],
    quad: [[f64; 2]; 4],
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Handle {
    Corner(usize),
    Edge(usize),
    Inside,
    Rotate,
}

fn view_json(cam: &ProjectionView, vp: &ViewProjection) -> serde_json::Value {
    json!({"yaw": cam.yaw, "pitch": cam.pitch, "fov": cam.fov, "width": vp.w, "height": vp.h})
}

/// The projection and size of view `idx` as last drawn.
fn current(app: &PhotocraftApp, ctx: &egui::Context, idx: usize) -> Option<(ProjectionView, ViewProjection)> {
    let cam = app.ui.views.get(idx)?.projection?;
    let doc = app.session.documents().get(idx)?.doc.id;
    let [w, h] = super::view360::pane_size(ctx, doc).unwrap_or_else(|| {
        let (r, ppp) = (app.last_canvas_rect, ctx.pixels_per_point());
        [f64::from(r.width() * ppp), f64::from(r.height() * ppp)]
    });
    Some((cam, ViewProjection::new(cam.camera(), w, h)))
}

/// The active layer of the active document.
fn active_layer(app: &PhotocraftApp) -> Option<photocraft_doc::LayerId> {
    app.session.active().and_then(|st| st.active_layer)
}

/// `params` with the layer the transform was set up on, when there is one.
fn on_layer(mut params: serde_json::Value, layer: Option<photocraft_doc::LayerId>) -> serde_json::Value {
    if let Some(id) = layer {
        params["layer"] = json!(id.0);
    }
    params
}

/// Edit › Paste and Edit › Free Transform while the active view is in projection.
pub(crate) fn intercept(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: &serde_json::Value) -> Option<Result<serde_json::Value, String>> {
    let idx = app.session.active_index()?;
    if !super::view360::is_on(app, idx) {
        return None;
    }
    match id {
        "edit.paste" if params.as_object().is_none_or(|o| o.is_empty()) => Some(paste(app, ctx, idx)),
        "edit.freeTransform" => Some(begin_transform(app, ctx, idx).map(|_| serde_json::Value::Null)),
        _ => None,
    }
}

fn paste(app: &mut PhotocraftApp, ctx: &egui::Context, idx: usize) -> Result<serde_json::Value, String> {
    app.import_os_clipboard()?;
    let (cam, vp) = current(app, ctx, idx).ok_or("no projection view")?;
    let b = {
        let clip: &Option<photocraft_engine::edit_cmds::Clip> = &app.session.clipboard;
        let clip = clip.as_ref().ok_or("the clipboard is empty")?;
        let b = clip.surface.content_bounds();
        if b.is_empty() { clip.bounds } else { b }
    };
    app.clip_read_for_paste = true;
    let iw = f64::from(app.session.documents()[idx].doc.size.width);
    // View px per equirect px at the view centre.
    let k = (vp.h / 2.0) / (f64::from(cam.fov).to_radians() / 2.0).tan() * std::f64::consts::TAU / iw;
    let (mut w, mut h) = (f64::from(b.width()) * k, f64::from(b.height()) * k);
    let fit = (vp.w * 0.9 / w).min(vp.h * 0.9 / h).min(1.0);
    (w, h) = (w * fit, h * fit);
    let (cx, cy) = (vp.w / 2.0, vp.h / 2.0);
    let quad = [[cx - w / 2.0, cy - h / 2.0], [cx + w / 2.0, cy - h / 2.0], [cx + w / 2.0, cy + h / 2.0], [cx - w / 2.0, cy + h / 2.0]];
    app.run("layer.projectedPlace", json!({"source": "clipboard", "quad": quad, "projection": view_json(&cam, &vp)}))
}

fn begin_transform(app: &mut PhotocraftApp, ctx: &egui::Context, idx: usize) -> Result<(), String> {
    let (cam, vp) = current(app, ctx, idx).ok_or("no projection view")?;
    let view = view_json(&cam, &vp);
    let preview = XformPreview::new(&app.session, &json!({"projection": view})).map_err(|e| e.to_string())?;
    let rect = preview.content_rect().filter(|r| r[0] < r[2] && r[1] < r[3]).ok_or("Nothing to transform in the view")?;
    let quad = corners(rect);
    let layer = active_layer(app);
    app.view360_xform = Some(Xform {
        doc: idx,
        doc_at: doc_at(app, idx),
        pane: None,
        layer,
        kind: Kind::Transform { rect, quad, drag: None },
        preview,
        view,
        texture: None,
        shown: None,
        dirty: false,
        last: 0.0,
    });
    app.ui.status = tl!("Free Transform: drag the handles (Shift: free scale, Ctrl: distort), outside to rotate; Enter applies, Esc cancels.").to_string();
    app.ui.status_error = false;
    Ok(())
}

fn corners(r: [f64; 4]) -> [[f64; 2]; 4] {
    [[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]]
}

/// Whether a Free Transform holds the view (no looking around while it is up).
pub(crate) fn holds_view(app: &PhotocraftApp, idx: usize, pane: egui::Id) -> bool {
    app.view360_xform.as_ref().is_some_and(|x| x.owned_by(idx, pane) && matches!(x.kind, Kind::Transform { .. }))
}

/// Whether a Free Transform or a Move drag in document `idx` holds the camera: both are worked out in the view they
/// began in.
pub(crate) fn holds_camera(app: &PhotocraftApp, idx: usize, pane: egui::Id) -> bool {
    app.view360_xform.as_ref().is_some_and(|x| x.owned_by(idx, pane))
}

impl Xform {
    /// Whether `pane` of document `idx` is the one this belongs to (a transform nobody drew yet belongs to any pane).
    fn owned_by(&self, idx: usize, pane: egui::Id) -> bool {
        self.doc == idx && self.pane.is_none_or(|p| p == pane)
    }

    fn redraw(&mut self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect, ppp: f32) {
        let now = ctx.input(|i| i.time);
        if self.dirty && now - self.last >= 0.05 {
            self.dirty = false;
            self.last = now;
            let o = match &self.kind {
                Kind::Move { q, .. } => self.preview.rotate(q),
                Kind::Transform { rect, quad, .. } => self.preview.place(*rect, *quad),
            };
            match o {
                Some(o) => {
                    let size = [o.rect.width() as usize, o.rect.height() as usize];
                    let img = egui::ColorImage::from_rgba_unmultiplied(size, o.px.as_flattened());
                    match &mut self.texture {
                        Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                        None => self.texture = Some(ctx.load_texture("pc-360-xform", img, egui::TextureOptions::LINEAR)),
                    }
                    self.shown = Some(o.rect);
                }
                None => self.shown = None,
            }
        }
        if self.dirty {
            ctx.request_repaint();
        }
        if let (Some(t), Some(r)) = (&self.texture, self.shown) {
            let min = rect.min + vec2(r.x0 as f32, r.y0 as f32) / ppp;
            let at = Rect::from_min_size(min, vec2(r.width() as f32, r.height() as f32) / ppp);
            painter.image(t.id(), at, Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
    }
}

/// The Move tool in the view of document `idx`: a drag turns the layer (or the selection's contents) across the
/// sphere, Shift only about the vertical axis.
pub(crate) fn move_tool(app: &mut PhotocraftApp, ctx: &egui::Context, response: &egui::Response, painter: &egui::Painter, idx: usize, pass: &Pass<'_>) {
    let (rect, ppp, cam, vp) = (pass.rect, pass.ppp, pass.look, pass.vp);
    let to_view = |p: Pos2| -> [f64; 2] { [f64::from((p.x - rect.min.x) * ppp), f64::from((p.y - rect.min.y) * ppp)] };
    if response.hovered() {
        ctx.set_cursor_icon(egui::CursorIcon::Move);
    }
    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some(p) = ctx.input(|i| i.pointer.press_origin()).or(response.interact_pointer_pos())
    {
        let [x, y] = to_view(p);
        let view = view_json(cam, vp);
        match XformPreview::new(&app.session, &json!({"projection": view})) {
            Ok(preview) => {
                let layer = active_layer(app);
                app.view360_xform = Some(Xform {
                    doc: idx,
                    doc_at: doc_at(app, idx),
                    pane: Some(pass.canvas),
                    layer,
                    kind: Kind::Move { start: vp.view_to_dir(x, y), q: photocraft_engine::equirect::IDENTITY },
                    preview,
                    view,
                    texture: None,
                    shown: None,
                    dirty: false,
                    last: 0.0,
                });
            }
            Err(e) => {
                app.ui.status = e.to_string();
                app.ui.status_error = true;
            }
        }
    }
    cancel_if_asked(app, ctx, (idx, pass.canvas), [f64::from(rect.width() * ppp), f64::from(rect.height() * ppp)]);
    let Some(x) = app.view360_xform.as_mut().filter(|x| x.owned_by(idx, pass.canvas) && matches!(x.kind, Kind::Move { .. })) else { return };
    // The release frame's position too: egui stops reporting the drag on it.
    if let (Some(p), Kind::Move { start, q }) = (response.interact_pointer_pos(), &mut x.kind)
        && (response.dragged() || response.drag_stopped())
    {
        let [vx, vy] = to_view(p);
        let end = vp.view_to_dir(vx, vy);
        // Shift: turn about the vertical axis only (a pure longitude shift, which the commit
        // also does fastest on a 20k latlong).
        let nq = if ctx.input(|i| i.modifiers.shift) {
            let a = end[0].atan2(end[2]) - start[0].atan2(start[2]);
            let (sn, cs) = a.sin_cos();
            [[cs, 0.0, sn], [0.0, 1.0, 0.0], [-sn, 0.0, cs]]
        } else {
            rotation_between(*start, end)
        };
        if nq != *q {
            *q = nq;
            x.dirty = true;
        }
    }
    x.redraw(ctx, painter, rect, ppp);
    let released = response.drag_stopped();
    if released || !ctx.input(|i| i.pointer.any_down()) {
        let Some(x) = app.view360_xform.take() else { return };
        // A release this pane never saw (the button came up elsewhere) ends the drag without turning anything.
        if !released {
            return;
        }
        if !current_doc(app, &x) {
            app.ui.status = tl!("The move was cancelled because the document changed under it").to_string();
            return;
        }
        if let Kind::Move { q, .. } = x.kind
            && q != photocraft_engine::equirect::IDENTITY
            && let Err(e) = app.run("layer.projectedRotate", on_layer(json!({"rotation": q.concat()}), x.layer))
        {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// Escape (or a pane that changed size) ends a Free Transform or Move that is up without drawing it, for the case
/// where no picture is drawn and `transform` / `move_tool` don't run.
pub(crate) fn cancel_if_asked(app: &mut PhotocraftApp, ctx: &egui::Context, (idx, pane): (usize, egui::Id), size: [f64; 2]) {
    let Some(x) = app.view360_xform.as_ref().filter(|x| x.owned_by(idx, pane)) else { return };
    let n = |k: &str| x.view[k].as_f64().unwrap_or(0.0);
    let resized = (n("width") - size[0]).abs() > 0.5 || (n("height") - size[1]).abs() > 0.5;
    if resized || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        app.view360_xform = None;
    }
}

const HANDLE: f32 = 5.0;

fn hit(quad: &[[f64; 2]; 4], p: [f64; 2], tol: f64) -> Handle {
    let d = |a: [f64; 2]| ((a[0] - p[0]).powi(2) + (a[1] - p[1]).powi(2)).sqrt();
    // The nearest handle within reach, a corner before an edge middle at the same distance.
    let mut best: Option<(f64, Handle)> = None;
    let mut consider = |dist: f64, h: Handle| {
        if dist <= tol && best.is_none_or(|(b, _)| dist < b) {
            best = Some((dist, h));
        }
    };
    for (i, c) in quad.iter().enumerate() {
        consider(d(*c), Handle::Corner(i));
    }
    for i in 0..4 {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        consider(d([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]), Handle::Edge(i));
    }
    if let Some((_, h)) = best {
        return h;
    }
    if inside_quad(quad, p) { Handle::Inside } else { Handle::Rotate }
}

fn inside_quad(q: &[[f64; 2]; 4], p: [f64; 2]) -> bool {
    let mut sign = 0.0;
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let c = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        if c != 0.0 {
            if sign != 0.0 && c.signum() != sign {
                return false;
            }
            sign = c.signum();
        }
    }
    true
}

/// The new quad for dragging `d.handle` from `d.from` to `p`, or none where the pointer can't be mapped or a corner
/// can't be placed: the box then stays as the last good drag left it.
fn dragged(rect: [f64; 4], d: &Drag, p: [f64; 2], shift: bool, ctrl: bool) -> Option<[[f64; 2]; 4]> {
    let q = d.quad;
    if !p.iter().all(|v| v.is_finite()) {
        return None;
    }
    let centre = [q.iter().map(|c| c[0]).sum::<f64>() / 4.0, q.iter().map(|c| c[1]).sum::<f64>() / 4.0];
    match d.handle {
        Handle::Inside => Some(q.map(|c| [c[0] + p[0] - d.from[0], c[1] + p[1] - d.from[1]])),
        Handle::Rotate => {
            let a = (p[1] - centre[1]).atan2(p[0] - centre[0]) - (d.from[1] - centre[1]).atan2(d.from[0] - centre[0]);
            let (s, c) = a.sin_cos();
            Some(q.map(|v| {
                let (x, y) = (v[0] - centre[0], v[1] - centre[1]);
                [centre[0] + x * c - y * s, centre[1] + x * s + y * c]
            }))
        }
        Handle::Corner(i) if ctrl => {
            let mut n = q;
            n[i] = [q[i][0] + p[0] - d.from[0], q[i][1] + p[1] - d.from[1]];
            Some(n)
        }
        Handle::Corner(_) | Handle::Edge(_) => {
            // In the source rect's own space, so rotated or perspective quads scale along their sides.
            let src = corners(rect);
            let h = homography(src, q)?;
            let hi = homography(q, src)?;
            // The handle moves as far as the pointer does from where it was pressed, so a press beside the handle
            // keeps its offset.
            let (Some(now), Some(was)) = (apply_h(&hi, p[0], p[1]), apply_h(&hi, d.from[0], d.from[1])) else { return None };
            let handle = match d.handle {
                Handle::Corner(i) => src[i],
                Handle::Edge(i) => {
                    let (a, b) = (src[i], src[(i + 1) % 4]);
                    [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]
                }
                _ => was,
            };
            let s = [handle[0] + now[0] - was[0], handle[1] + now[1] - was[1]];
            let mut r = rect;
            match d.handle {
                Handle::Corner(i) => {
                    let (ax, ay) = (if i == 0 || i == 3 { rect[2] } else { rect[0] }, if i < 2 { rect[3] } else { rect[1] });
                    let (mut sx, mut sy) = ((s[0] - ax) / (src[i][0] - ax), (s[1] - ay) / (src[i][1] - ay));
                    if !shift {
                        // One factor for both axes that moves smoothly with the pointer: no jump where the larger one changes.
                        let k = (sx + sy) / 2.0;
                        (sx, sy) = (k, k);
                    }
                    let (nx, ny) = (ax + (src[i][0] - ax) * sx, ay + (src[i][1] - ay) * sy);
                    if i == 0 || i == 3 {
                        r[0] = nx
                    } else {
                        r[2] = nx
                    }
                    if i < 2 { r[1] = ny } else { r[3] = ny }
                }
                Handle::Edge(0) => r[1] = s[1],
                Handle::Edge(1) => r[2] = s[0],
                Handle::Edge(2) => r[3] = s[1],
                _ => r[0] = s[0],
            }
            // A corner that can't be placed rejects the whole candidate: the last good quad stays.
            let placed: Vec<[f64; 2]> = corners(r).iter().filter_map(|c| apply_h(&h, c[0], c[1])).filter(|c| c.iter().all(|v| v.is_finite())).collect();
            <[[f64; 2]; 4]>::try_from(placed).ok()
        }
    }
}

/// Which state of document `idx` this is (it changes with every edit), for telling a draft that its picture is stale.
fn doc_at(app: &PhotocraftApp, idx: usize) -> usize {
    app.session.documents().get(idx).map_or(0, |st| std::sync::Arc::as_ptr(&st.doc) as usize)
}

/// Whether the document of `x` is still the one it was drawn from.
fn current_doc(app: &PhotocraftApp, x: &Xform) -> bool {
    app.session.active_index() == Some(x.doc) && x.doc_at == doc_at(app, x.doc)
}

/// Whether a Move drag is under way in `pane` of document `idx`. It keeps the Move tool to its release, even if Space
/// is pressed meanwhile.
pub(crate) fn moving(app: &PhotocraftApp, idx: usize, pane: egui::Id) -> bool {
    app.view360_xform.as_ref().is_some_and(|x| x.owned_by(idx, pane) && matches!(x.kind, Kind::Move { .. }))
}

/// Whether a transform or Move is open on document `idx` (a camera change would leave it on the old projection).
pub(crate) fn open_on(app: &PhotocraftApp, idx: usize) -> bool {
    app.view360_xform.as_ref().is_some_and(|x| x.doc == idx)
}

/// Free Transform in the view: handles, drags, Enter / Esc. Returns whether it took the pointer this frame.
pub(crate) fn transform(app: &mut PhotocraftApp, ctx: &egui::Context, response: &egui::Response, painter: &egui::Painter, pass: &Pass<'_>, idx: usize) -> bool {
    let (rect, ppp) = (pass.rect, pass.ppp);
    if !holds_view(app, idx, pass.canvas) {
        return false;
    }
    // Enter and Escape are for the document being worked on: a pane of another document, still drawn beside it,
    // leaves the transform and the keys alone, since the commit runs on the active document.
    if app.session.active_index() != Some(idx) {
        return false;
    }
    if let Some(x) = app.view360_xform.as_mut() {
        x.pane.get_or_insert(pass.canvas);
    }
    let to_view = |p: Pos2| -> [f64; 2] { [f64::from((p.x - rect.min.x) * ppp), f64::from((p.y - rect.min.y) * ppp)] };
    let to_screen = |q: [f64; 2]| -> Pos2 { rect.min + vec2(q[0] as f32, q[1] as f32) / ppp };
    // The transform was set up for one pane size; a pane that changed since no longer matches its quad.
    let size = [f64::from(rect.width() * ppp), f64::from(rect.height() * ppp)];
    let resized = app.view360_xform.as_ref().is_some_and(|x| {
        let n = |k: &str| x.view[k].as_f64().unwrap_or(0.0);
        (n("width") - size[0]).abs() > 0.5 || (n("height") - size[1]).abs() > 0.5
    });
    if resized {
        app.view360_xform = None;
        app.ui.status = tl!("Free Transform cancelled because the view changed size").to_string();
        return true;
    }
    let (enter, esc, m) = ctx.input_mut(|i| {
        let enter = i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        let esc = i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
        (enter, esc, i.modifiers)
    });
    if esc {
        app.view360_xform = None;
        app.ui.status = tl!("Free Transform cancelled").to_string();
        return true;
    }
    if enter {
        let Some(x) = app.view360_xform.take() else { return true };
        if !current_doc(app, &x) {
            app.ui.status = tl!("Free Transform cancelled because the document changed under it").to_string();
            return true;
        }
        if let Kind::Transform { rect: r, quad, .. } = x.kind
            && quad != corners(r)
        {
            let p = on_layer(json!({"source": "layer", "rect": r, "quad": quad, "projection": x.view}), x.layer);
            if let Err(e) = app.run("layer.projectedPlace", p) {
                // Still up, to be put right.
                app.ui.status = e;
                app.ui.status_error = true;
                app.view360_xform = Some(x);
            }
        }
        return true;
    }
    let Some(x) = app.view360_xform.as_mut() else { return true };
    let Kind::Transform { rect: r, quad, drag } = &mut x.kind else { return true };
    let tol = f64::from(HANDLE * 2.0 * ppp);
    if let Some(h) = response.hover_pos() {
        let icon = match drag.map(|d| d.handle).unwrap_or_else(|| hit(quad, to_view(h), tol)) {
            Handle::Inside => egui::CursorIcon::Move,
            Handle::Rotate => egui::CursorIcon::Alias,
            _ => egui::CursorIcon::Crosshair,
        };
        ctx.set_cursor_icon(icon);
    }
    // The arrow keys nudge the box a device pixel (ten with Shift), through the same check a drag goes through.
    if drag.is_none() && response.has_focus() {
        let step = if m.shift { 10.0 } else { 1.0 };
        for (key, d) in [
            (egui::Key::ArrowLeft, [-step, 0.0]),
            (egui::Key::ArrowRight, [step, 0.0]),
            (egui::Key::ArrowUp, [0.0, -step]),
            (egui::Key::ArrowDown, [0.0, step]),
        ] {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key) || i.consume_key(egui::Modifiers::SHIFT, key)) {
                let n = quad.map(|c| [c[0] + d[0], c[1] + d[1]]);
                if photocraft_engine::projected_transform::Warp::new(*r, n).is_some() {
                    *quad = n;
                    x.dirty = true;
                }
            }
        }
    }
    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some(p) = ctx.input(|i| i.pointer.press_origin())
    {
        let v = to_view(p);
        *drag = Some(Drag { handle: hit(quad, v, tol), from: v, quad: *quad });
    }
    if let (Some(d), Some(p)) = (*drag, response.interact_pointer_pos())
        && (response.dragged() || response.drag_stopped())
    {
        // Only a quad the commit takes: convex (a flip is fine) and not collapsed. Otherwise the last good one stays.
        if let Some(n) = dragged(*r, &d, to_view(p), m.shift, m.command || m.ctrl)
            && n != *quad
            && photocraft_engine::projected_transform::Warp::new(*r, n).is_some()
        {
            *quad = n;
            x.dirty = true;
        }
    }
    if response.drag_stopped() {
        *drag = None;
    }
    let q = *quad;
    x.redraw(ctx, painter, rect, ppp);
    // The box and its handles.
    let pts: Vec<Pos2> = q.iter().map(|c| to_screen(*c)).collect();
    let colors = super::view360::colors(ctx);
    for (w, c) in [(3.0, colors.halo), (1.0, colors.line)] {
        painter.add(egui::Shape::closed_line(pts.clone(), Stroke::new(w, c)));
    }
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        for c in [a, [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]] {
            let r = Rect::from_center_size(to_screen(c), vec2(HANDLE * 2.0, HANDLE * 2.0));
            painter.rect_filled(r, 0.0, colors.line);
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, colors.halo), egui::StrokeKind::Inside);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where a corner and an edge middle are both in reach, the nearer one is grabbed.
    #[test]
    fn the_nearest_handle_is_the_one_grabbed() {
        let q = corners([0.0, 0.0, 100.0, 100.0]);
        // Just right of the top-left corner: the corner is nearer than the middle of the top edge.
        assert_eq!(hit(&q, [3.0, 0.0], 60.0), Handle::Corner(0));
        assert_eq!(hit(&q, [97.0, 0.0], 60.0), Handle::Corner(1));
        assert_eq!(hit(&q, [50.0, 1.0], 10.0), Handle::Edge(0));
    }

    /// A scale that can't be placed leaves the box where it was.
    #[test]
    fn a_scale_that_cannot_be_placed_keeps_the_box() {
        let rect = [0.0, 0.0, 100.0, 100.0];
        let d = Drag { handle: Handle::Corner(2), from: [100.0, 100.0], quad: corners(rect) };
        assert!(dragged(rect, &d, [f64::NAN, 50.0], false, false).is_none());
    }

    /// An edge pressed beside its handle moves as far as the pointer does, not to where the pointer is.
    #[test]
    fn a_scale_drag_keeps_the_grab_offset() {
        let rect = [0.0, 0.0, 100.0, 100.0];
        let d = Drag { handle: Handle::Edge(1), from: [95.0, 50.0], quad: corners(rect) };
        let q = dragged(rect, &d, [85.0, 50.0], false, false).unwrap();
        assert!((q[1][0] - 90.0).abs() < 1e-9, "the right edge moved 10 px: {q:?}");
    }
}
