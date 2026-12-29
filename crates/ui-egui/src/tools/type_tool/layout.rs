use craft::behavior::kurbo;
use photocraft_text::warp::Warp;

use super::{Affine, Arc, Document, LayerContent, LayerId, PhotocraftApp, Point, PoisonError, TextLayer, TextLayout, text_layer};

/// Layout of a type layer (cached per document revision and shared font generation, every layer's: the hit test and an open edit's claimed regions
/// visit all of them each frame, #5400) and its text → document transform.
pub fn layout(app: &mut PhotocraftApp, id: LayerId) -> Option<(Arc<TextLayout>, Affine, String)> {
    let dragged = crate::type_transform::current_transform(app, id);
    // Borrows the document in place (no clone): the canvas hover hit-tests type every frame.
    let st = app.session.active()?;
    let t = text_layer(&st.doc, id)?;
    let transform = dragged.unwrap_or(t.transform);
    // A font registered later (served or installed) changes layouts without moving the revision.
    let key = (st.doc.id.0, st.revision, photocraft_text::fonts::shared_generation());
    if let Some((k, laid)) = &app.type_layout
        && *k == key
        && let Some(l) = laid.get(&id.0)
    {
        return Some((l.clone(), transform, t.text.clone()));
    }
    let l = Arc::new(photocraft_text::shared().lock().ok()?.layout(t, st.doc.resolution_dpi));
    let text = t.text.clone();
    // Another document, revision or font set: its layouts are stale.
    if app.type_layout.as_ref().is_none_or(|(k, _)| *k != key) {
        app.type_layout = Some((key, Default::default()));
    }
    if let Some((_, laid)) = &mut app.type_layout {
        laid.insert(id.0, l.clone());
    }
    Some((l, transform, text))
}

pub(super) fn to_text(aff: &Affine, x: f64, y: f64) -> (f32, f32) {
    let p = aff.inverse().unwrap_or(Affine::IDENTITY).apply(Point::new(x, y));
    (p.x as f32, p.y as f32)
}

/// The shown type layer (it and every group around it visible, #4320) the document point lands on.
/// The press and the canvas hover (`hover_path_target`) share it, so the pointer never promises a
/// path click that the press would turn into editing this layer. The text under the point wins
/// over a layer it is only near (#16612): the topmost layer with a laid-out line there, else the
/// topmost whose text or shown pixels' bounds hold the point, else the nearest within the slop.
pub(crate) fn hit_layer(app: &mut PhotocraftApp, x: f64, y: f64) -> Option<LayerId> {
    hit_layer_by(app, x, y, |app, id| layout(app, id).map(|(l, aff, _)| (l, aff)))
}

/// The layouts the canvas hover keeps, one per type layer, for one document revision and shared font generation (an
/// installed font can change a layout the revision does not see): the hover asks every frame, and lays out no layer
/// while the font scan still runs.
#[derive(Debug, Default)]
pub(super) struct HoverLayouts {
    key: Option<(u64, u64, u64)>,
    layouts: std::collections::HashMap<LayerId, Arc<TextLayout>>,
}

/// [`hit_layer`] for the canvas hover: each type layer's layout is kept in `cache` for the document revision, and none is
/// laid out while the font scan still runs (`try_shared`, so the hover never waits for it): the shown pixels answer then.
pub(super) fn hover_hit_layer(app: &mut PhotocraftApp, cache: &mut HoverLayouts, x: f64, y: f64) -> Option<LayerId> {
    let key = app.session.active().map(|st| (st.doc.id.0, st.revision, photocraft_text::fonts::shared_generation()));
    if cache.key != key {
        cache.key = key;
        cache.layouts.clear();
    }
    hit_layer_by(app, x, y, |app, id| {
        let kept = cache.layouts.get(&id).cloned();
        let l = match kept {
            Some(l) => l,
            None => {
                photocraft_text::try_shared()?;
                let (l, _, _) = layout(app, id)?;
                cache.layouts.insert(id, l.clone());
                l
            }
        };
        let t = text_layer(&app.session.active()?.doc, id)?;
        let aff = crate::type_transform::current_transform(app, id).unwrap_or(t.transform);
        Some((l, aff))
    })
}

/// [`hit_layer`] with the layout of a layer, and its text → document transform, from `lay`.
fn hit_layer_by(
    app: &mut PhotocraftApp,
    x: f64,
    y: f64,
    mut lay: impl FnMut(&mut PhotocraftApp, LayerId) -> Option<(Arc<TextLayout>, Affine)>,
) -> Option<LayerId> {
    let slop = hit_slop(app);
    let mut best: Option<(Hit, LayerId)> = None;
    for id in hit_candidates(app)? {
        let Some(hit) = hit_of(app, &mut lay, id, x, y, slop) else { continue };
        if hit == Hit::Line {
            return Some(id);
        }
        // Strictly better only, so a tie keeps the layer above.
        if best.is_none_or(|(b, _)| hit < b) {
            best = Some((hit, id));
        }
    }
    best.map(|(_, id)| id)
}

/// How a point lands on a type layer, best first.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Hit {
    /// On one of its laid-out lines.
    Line,
    /// In the bounds of its text or of the pixels it shows, off its lines.
    Bounds,
    /// Outside both, this far from the nearer, in document units.
    Near(f64),
}

/// How document point (`x`, `y`) lands on layer `id`, `None` further than `slop` from it.
fn hit_of(
    app: &mut PhotocraftApp,
    lay: &mut impl FnMut(&mut PhotocraftApp, LayerId) -> Option<(Arc<TextLayout>, Affine)>,
    id: LayerId,
    x: f64,
    y: f64,
    slop: f32,
) -> Option<Hit> {
    // The pixels shown count too: a PSD's type keeps Photoshop's rendering until edited,
    // which can sit off our layout when fonts are substituted (#123).
    let shown_area = shown_bounds(app, id, 0.0);
    let shown = shown_area.map(|r| rect_distance(r, x, y));
    // In reach within the slop around each area, square at its corners: the areas `hit_quads` draws.
    let s = f64::from(slop);
    let mut reached = shown_area.is_some_and(|r| x >= r.x0 - s && x <= r.x1 + s && y >= r.y0 - s && y <= r.y1 + s);
    let layed = lay(app, id);
    let (by_pixels, off_layout, covered) = app.session.active().and_then(|st| text_layer(&st.doc, id)).map_or((false, false, false), |t| {
        let l = layed.as_ref().map(|(l, _)| &**l);
        let laid = layed.as_ref().map(|(l, aff)| (&**l, aff));
        let off_layout = photocraft_text::warp::shown_off_layout(t, laid);
        let deformed = photocraft_text::warp::deforms(t);
        let covered = if off_layout { photocraft_text::warp::covers_imported_line(t, l, x, y) } else { deformed && photocraft_text::warp::covers(t, x, y) };
        (off_layout || deformed, off_layout, covered)
    });
    if covered {
        return Some(Hit::Line);
    }
    // Imported type whose pixels sit off its layout draws nothing there: only the pixels it shows are its areas.
    let mut laid = None;
    if let Some((l, aff)) = layed.filter(|_| !off_layout) {
        let (tx, ty) = to_text(&aff, x, y);
        if !by_pixels && photocraft_text::text_point_on_line(&l, tx, ty) {
            return Some(Hit::Line);
        }
        // A corrupt size lays out non-finite lines, which `max` would read as a hit.
        laid = l.bounds().filter(|b| b.iter().all(|v| v.is_finite())).and_then(|b| {
            let (sx, sy) = text_slop(&aff, slop);
            let (px, py) = (f64::from(tx), f64::from(ty));
            reached |= px >= f64::from(b[0]) - sx && px <= f64::from(b[2]) + sx && py >= f64::from(b[1]) - sy && py <= f64::from(b[3]) + sy;
            if tx >= b[0] && tx <= b[2] && ty >= b[1] && ty <= b[3] {
                return Some(0.0);
            }
            // Outside, the distance to the text box's edges in the document, so a scaled or skewed layer compares
            // with the rest.
            let rect = kurbo::Rect::new(f64::from(b[0]), f64::from(b[1]), f64::from(b[2]), f64::from(b[3]));
            let quad = crate::type_transform::quad_of(rect, &aff)?;
            let p = kurbo::Point::new(x, y);
            Some((0..4).map(|k| segment_distance(p, quad[k], quad[(k + 1) % 4])).fold(f64::INFINITY, f64::min))
        });
    }
    let d = [shown, laid].into_iter().flatten().fold(f64::INFINITY, f64::min);
    if d == 0.0 { Some(Hit::Bounds) } else { reached.then_some(Hit::Near(d)) }
}

/// The slop in text units along each axis of `aff`: a side of the text box moved this far moves `slop` away from the
/// opposite one in the document, as `hit_of` measures it, whatever the layer's scale or skew.
fn text_slop(aff: &Affine, slop: f32) -> (f64, f64) {
    let [xx, xy, yx, yy, _, _] = aff.m;
    let det = aff.determinant().abs();
    let s = f64::from(slop);
    if det > 0.0 { (s * yx.hypot(yy) / det, s * xx.hypot(xy) / det) } else { (s, s) }
}

/// How far from a type layer's text a press still lands on it, in document units: 6 screen points.
fn hit_slop(app: &PhotocraftApp) -> f32 {
    6.0 / app.point_zoom().max(0.01)
}

/// The type layers a press can land on, topmost first: the shown ones, and a Type Mask session's text, a hidden layer
/// that is still the text being edited.
fn hit_candidates(app: &PhotocraftApp) -> Option<Vec<LayerId>> {
    let editing = app.ui.text_edit.as_ref().filter(|ed| ed.mask).map(|ed| LayerId(ed.layer));
    let doc = &app.session.active()?.doc;
    let mut ids: Vec<LayerId> = doc
        .walk()
        .into_iter()
        .filter(|(path, _, l)| matches!(l.content, LayerContent::Text(_)) && (editing == Some(l.id) || doc.shown_at(path)))
        .map(|(_, _, l)| l.id)
        .collect();
    ids.reverse(); // walk() is bottom-up; hit the topmost first
    Some(ids)
}

/// The bounds of the pixels `id` shows, grown by `slop`, in document units; `None` with nothing shown.
fn shown_bounds(app: &PhotocraftApp, id: LayerId, slop: f32) -> Option<kurbo::Rect> {
    let r = text_layer(&app.session.active()?.doc, id)?.cache.as_ref()?.content_bounds();
    let s = f64::from(slop);
    (!r.is_empty()).then(|| kurbo::Rect::new(f64::from(r.x0) - s, f64::from(r.y0) - s, f64::from(r.x1) + s, f64::from(r.y1) + s))
}

/// How far (`x`, `y`) lies outside `r`; zero inside or on its edge.
fn rect_distance(r: kurbo::Rect, x: f64, y: f64) -> f64 {
    let dx = (r.x0 - x).max(x - r.x1).max(0.0);
    let dy = (r.y0 - y).max(y - r.y1).max(0.0);
    dx.hypot(dy)
}

/// How far `p` lies from the segment `a`-`b`.
fn segment_distance(p: kurbo::Point, a: kurbo::Point, b: kurbo::Point) -> f64 {
    p.distance(nearest_on_segment(p, a, b))
}

/// The point of the segment `a`-`b` nearest `p`.
fn nearest_on_segment(p: kurbo::Point, a: kurbo::Point, b: kurbo::Point) -> kurbo::Point {
    let ab = b - a;
    let len2 = ab.hypot2();
    let t = if len2 > 0.0 { ((p - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    a + ab * t
}

/// The two areas [`hit_layer`] finds `id` in, as document quads: its shown pixels' bounds and its layout's bounds
/// through its transform (`text_point_inside`), each grown by `slop` document units. Imported type shown off its layout
/// ([`photocraft_text::warp::shown_off_layout`]) has only the first.
fn hit_quads(app: &mut PhotocraftApp, id: LayerId, slop: f32) -> Vec<[kurbo::Point; 4]> {
    let mut quads = Vec::new();
    if let Some(r) = shown_bounds(app, id, slop) {
        quads.push([kurbo::Point::new(r.x0, r.y0), kurbo::Point::new(r.x1, r.y0), kurbo::Point::new(r.x1, r.y1), kurbo::Point::new(r.x0, r.y1)]);
    }
    let laid = layout(app, id);
    let off_layout = app
        .session
        .active()
        .and_then(|st| text_layer(&st.doc, id))
        .is_some_and(|t| photocraft_text::warp::shown_off_layout(t, laid.as_ref().map(|(l, aff, _)| (&**l, aff))));
    let laid = laid.filter(|_| !off_layout).and_then(|(l, aff, _)| Some((l.bounds()?, aff)));
    if let Some((b, aff)) = laid {
        let (sx, sy) = text_slop(&aff, slop);
        let text = kurbo::Rect::new(f64::from(b[0]) - sx, f64::from(b[1]) - sy, f64::from(b[2]) + sx, f64::from(b[3]) + sy);
        quads.extend(crate::type_transform::quad_of(text, &aff));
    }
    quads
}

/// The visible lines of layer `id` as document quads: where [`hit_layer`] finds a [`Hit::Line`].
/// Imported off-layout type uses raster line bands; deformed glyphs are handled separately.
fn line_quads(app: &mut PhotocraftApp, id: LayerId) -> Vec<[kurbo::Point; 4]> {
    let laid = layout(app, id);
    let Some(t) = app.session.active().and_then(|st| text_layer(&st.doc, id)) else { return Vec::new() };
    if photocraft_text::warp::deforms(t) {
        return Vec::new();
    }
    if photocraft_text::warp::shown_off_layout(t, laid.as_ref().map(|(l, aff, _)| (&**l, aff))) {
        let Some(bands) = photocraft_text::warp::imported_line_bands(t, laid.as_ref().map(|(l, ..)| &**l)) else { return Vec::new() };
        return bands
            .iter()
            .map(|r| {
                let (x0, y0, x1, y1) = (f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1));
                [kurbo::Point::new(x0, y0), kurbo::Point::new(x1, y0), kurbo::Point::new(x1, y1), kurbo::Point::new(x0, y1)]
            })
            .collect();
    }
    let Some((l, aff, _)) = laid else { return Vec::new() };
    l.lines
        .iter()
        .filter_map(|ln| {
            let (ax, ay) = l.to_text(ln.x0, ln.baseline - ln.ascent);
            let (bx, by) = l.to_text(ln.x1, ln.baseline + ln.descent);
            let rect = kurbo::Rect::new(f64::from(ax.min(bx)), f64::from(ay.min(by)), f64::from(ax.max(bx)), f64::from(ay.max(by)));
            rect.is_finite().then(|| crate::type_transform::quad_of(rect, &aff)).flatten()
        })
        .collect()
}

/// Whether `id` is picked by individual glyph pixels, which have no line quads.
fn by_glyph_pixels(app: &mut PhotocraftApp, id: LayerId) -> bool {
    let laid = layout(app, id);
    app.session.active().and_then(|st| text_layer(&st.doc, id)).is_some_and(|t| {
        photocraft_text::warp::deforms(t)
            || (photocraft_text::warp::shown_off_layout(t, laid.as_ref().map(|(l, aff, _)| (&**l, aff)))
                && photocraft_text::warp::imported_line_bands(t, laid.as_ref().map(|(l, ..)| &**l)).is_none())
    })
}

/// Where layer `id` shows ink inside `within`, as document rectangles to cut an area by (`photocraft_text::warp::covers`
/// is `hit_layer`'s hit of deformed text). Cells of `cell` document units, from the corner of the ink's bounds, that
/// hold a covered pixel or touch one that does, their runs along a row joined down the rows where they repeat. So the
/// cut is no finer than the pointer (`cell` is its reach): an area left beside it keeps a pixel of ink a reach away, as
/// the canvas grows a part thinner than its target to it. And the rectangles stay few.
fn glyph_quads(app: &PhotocraftApp, id: LayerId, within: kurbo::Rect, cell: i32) -> Vec<[kurbo::Point; 4]> {
    let Some(t) = app.session.active().and_then(|st| text_layer(&st.doc, id)) else { return Vec::new() };
    let Some(c) = &t.cache else { return Vec::new() };
    let r = c.content_bounds();
    if r.is_empty() || !within.is_finite() {
        return Vec::new();
    }
    let cell = cell.max(1);
    let clamp = |v: f64| v.clamp(-1e9, 1e9) as i32;
    let (x0, x1) = (r.x0.max(clamp(within.x0.floor())), r.x1.min(clamp(within.x1.ceil())));
    let (y0, y1) = (r.y0.max(clamp(within.y0.floor())), r.y1.min(clamp(within.y1.ceil())));
    if x0 >= x1 || y0 >= y1 {
        return Vec::new();
    }
    let alpha = c.format().alpha;
    let last = c.channels() - 1;
    // The cells of ink, with a ring of empty ones around for the dilation below.
    let (cols, rows) = (((x1 - x0 + cell - 1) / cell + 2) as usize, ((y1 - y0 + cell - 1) / cell + 2) as usize);
    let mut ink = vec![false; cols * rows];
    for y in y0..y1 {
        for x in x0..x1 {
            let (col, row) = (((x - x0) / cell + 1) as usize, ((y - y0) / cell + 1) as usize);
            if !ink[row * cols + col] && (!alpha || c.sample_channel(x, y, last) > 0.0) {
                ink[row * cols + col] = true;
            }
        }
    }
    let near = |col: usize, row: usize| {
        (row.saturating_sub(1)..=(row + 1).min(rows - 1)).any(|r| (col.saturating_sub(1)..=(col + 1).min(cols - 1)).any(|c| ink[r * cols + c]))
    };
    let cut: Vec<bool> = (0..cols * rows).map(|k| near(k % cols, k / cols)).collect();
    let (ox, oy) = (x0 - cell, y0 - cell);
    let quad = |(a, b, top): (usize, usize, usize), bottom: usize| {
        let (a, b) = (f64::from(ox) + (a * cell as usize) as f64, f64::from(ox) + (b * cell as usize) as f64);
        let (top, bottom) = (f64::from(oy) + (top * cell as usize) as f64, f64::from(oy) + (bottom * cell as usize) as f64);
        [kurbo::Point::new(a, top), kurbo::Point::new(b, top), kurbo::Point::new(b, bottom), kurbo::Point::new(a, bottom)]
    };
    let mut quads = Vec::new();
    // The runs of the row of cells above, each with the row it began on.
    let mut open: Vec<(usize, usize, usize)> = Vec::new();
    for row in 0..=rows {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut start = None;
        for col in 0..=cols {
            let on = row < rows && col < cols && cut[row * cols + col];
            match (on, start) {
                (true, None) => start = Some(col),
                (false, Some(s)) => {
                    runs.push((s, col));
                    start = None;
                }
                _ => {}
            }
        }
        let mut next = Vec::with_capacity(runs.len());
        for &(a, b) in &runs {
            match open.iter().position(|&(oa, ob, _)| (oa, ob) == (a, b)) {
                Some(k) => next.push(open.swap_remove(k)),
                None => next.push((a, b, row)),
            }
        }
        quads.extend(open.drain(..).map(|run| quad(run, row)));
        open = next;
    }
    quads
}

/// The areas where a plain press, with an edit open, is the Type tool's press that commits the edit rather than the
/// edit's (its move reach, its caret, its box), in document units. Production's order of checks for that press
/// (pc-prod-e76 tools/type_tool/pointer.rs:117-150, tools/type_transform.rs:185-196, 303-330): a handle of the
/// edited paragraph box first (`box_handle_at`, pointer.rs:31-52), then a type layer other than the edited one that
/// [`hit_layer`] finds there (it commits, and is never the move reach), then the edited text or the inside of
/// its box (the caret). So the areas are where `hit_layer` ranks another layer over the edited one (its lines, its
/// bounds, its slop where it is nearer), less the edited box and its handle squares. They are kept to the edited frame
/// (for warped type, with the area it is drawn in) grown by the move reach:
/// further out nothing of the edit takes a press, which is the tool's anyway.
pub(crate) fn claimed_regions(app: &mut PhotocraftApp) -> Vec<Vec<kurbo::Point>> {
    let Some(ed) = app.ui.text_edit.clone() else { return Vec::new() };
    if super::editing::edit_home(app, &ed) != app.session.active_index() {
        return Vec::new();
    }
    let id = LayerId(ed.layer);
    let Some((frame, aff)) = crate::type_transform::source_rect(app, id) else { return Vec::new() };
    let Some(edited_frame) = crate::type_transform::quad_of(frame, &aff) else { return Vec::new() };
    // Where the edit can take a press, before the move reach: warped type's editor reaches past its frame.
    let Some(edit_area) = drawn_frame(app, id).and_then(|(rect, aff)| crate::type_transform::quad_of(rect, &aff)) else { return Vec::new() };
    let zoom = f64::from(app.point_zoom().max(0.01));
    let reach_out = crate::type_transform::MOVE_REACH_PT / zoom;
    let slop = hit_slop(app);
    let Some(ids) = hit_candidates(app) else { return Vec::new() };
    // Where the edited layer stacks among them; a hidden one is no hit.
    let edited_at = ids.iter().position(|&other| other == id);
    // The edited box and its handle squares (pointer.rs:31-52: 6 points around each corner and side middle, the
    // enlarged corner of an overflowing box half a diagonal of its 11-point square).
    let mut cuts: Vec<[kurbo::Point; 4]> = Vec::new();
    if super::pointer::box_shape(app, id).is_some() {
        cuts.push(edited_frame);
        let tol = 6.0 / zoom;
        cuts.extend(edited_frame.iter().map(|&corner| square(corner, tol)));
        cuts.extend((0..4).map(|k| square(edited_frame[k].midpoint(edited_frame[(k + 1) % 4]), tol)));
        if app.ui.type_box_overflow {
            cuts.push(square(edited_frame[2], 11.0 / 2.0 * std::f64::consts::SQRT_2 / zoom));
        }
    }
    // The edited text's areas, bare and grown by the slop, and its lines; a hidden one has none.
    let (edited, edited_grown, edited_lines) =
        if edited_at.is_some() { (hit_quads(app, id, 0.0), hit_quads(app, id, slop), line_quads(app, id)) } else { Default::default() };
    let edited_by_pixels = by_glyph_pixels(app, id);
    // What `hit_layer` finds the edited text on: its lines, or for pixel-hit text the pixels its glyphs cover (kept to
    // the edit area, the drawn frame, which is all the areas are kept to). Only a layer above it is cut by them.
    let mut edited_cover = edited_lines.clone();
    let xs = edit_area.map(|p| p.x);
    let ys = edit_area.map(|p| p.y);
    let fold = |v: [f64; 4], f: fn(f64, f64) -> f64, init: f64| v.into_iter().fold(init, f);
    // The edit area grown by the move reach: all the areas are kept to it.
    let window = kurbo::Rect::new(
        fold(xs, f64::min, f64::INFINITY) - reach_out,
        fold(ys, f64::min, f64::INFINITY) - reach_out,
        fold(xs, f64::max, f64::NEG_INFINITY) + reach_out,
        fold(ys, f64::max, f64::NEG_INFINITY) + reach_out,
    );
    let cell = app.tool_reach().ceil() as i32;
    if edited_by_pixels && edited_at.is_some_and(|at| at > 0) {
        // Only where a layer above has its areas do they cut anything.
        let above = ids[..edited_at.unwrap_or(0)].to_vec();
        let quads: Vec<[kurbo::Point; 4]> = above.iter().flat_map(|&other| hit_quads(app, other, 0.0)).collect();
        let reached = bounding_rect(quads.iter().flatten());
        let window = window.intersect(reached);
        if window.x0 < window.x1 && window.y0 < window.y1 {
            edited_cover.extend(glyph_quads(app, id, window, cell));
        }
    }
    // Where the edited cover cuts a layer above it, within the window: the only place a pixel-hit layer above has to
    // win back its glyphs.
    let cover_window = window.intersect(bounding_rect(edited_cover.iter().flatten()));
    let mut regions = Vec::new();
    for (at, &other) in ids.iter().enumerate() {
        if other == id {
            continue;
        }
        let above_edited = edited_at.is_some_and(|edited_at| at < edited_at);
        let below_edited = edited_at.is_some_and(|edited_at| edited_at < at);
        let bounds = hit_quads(app, other, 0.0);
        let other_lines = line_quads(app, other);
        // `hit_layer`'s ranking against the edited text. In the slop band of both, the nearer text wins.
        let mut pieces: Vec<Vec<kurbo::Point>> = Vec::new();
        for (area, grown) in bounds.iter().zip(hit_quads(app, other, slop)) {
            let mut near = vec![grown.to_vec()];
            for (cut, cut_grown) in edited.iter().zip(&edited_grown) {
                near = near.iter().flat_map(|piece| nearer(piece, area, cut, cut_grown, above_edited)).collect();
            }
            pieces.extend(near);
        }
        // Its bounds beat the edited slop. Against the edited bounds a tie goes to the layer above, and the edited lines
        // beat them. A deformed layer has no lines: there its glyphs' pixels are its hit, and the rest of its bounds a
        // Bounds hit.
        let over = if above_edited { &edited_cover } else { &edited };
        for area in &bounds {
            pieces.extend(over.iter().fold(vec![area.to_vec()], |kept, cut| kept.iter().flat_map(|piece| minus(piece, cut)).collect()));
        }
        // Its own lines it keeps, off the lines of edited text above it. Pixel-hit edited glyphs can sit off their
        // laid-out lines, so below such text nothing is kept.
        if !below_edited {
            pieces.extend(other_lines.iter().map(|line| line.to_vec()));
        } else if !edited_by_pixels {
            for line in &other_lines {
                pieces.extend(edited_lines.iter().fold(vec![line.to_vec()], |kept, cut| kept.iter().flat_map(|piece| minus(piece, cut)).collect()));
            }
        }
        // A pixel-hit layer above the edited text is hit first wherever its glyphs cover a pixel, over the edited lines.
        // Its bounds less the edited cover already hold the rest of its glyphs, so only the cover is scanned.
        if above_edited && other_lines.is_empty() && cover_window.x0 < cover_window.x1 && cover_window.y0 < cover_window.y1 && by_glyph_pixels(app, other) {
            pieces.extend(glyph_quads(app, other, cover_window, cell).iter().map(|q| q.to_vec()));
        }
        let mut pieces: Vec<Vec<kurbo::Point>> = pieces.iter().map(|piece| clip_outset(piece, &edit_area, reach_out)).collect();
        for cut in &cuts {
            pieces = pieces.iter().flat_map(|piece| minus(piece, cut)).collect();
        }
        // A cut that runs along another's edge leaves a piece without area, which the canvas would grow to the pointer's size.
        regions.extend(pieces.into_iter().filter(|piece| piece.len() >= 3 && area(piece) > 1e-6));
    }
    regions
}

/// The smallest rectangle holding `points`; an empty, inverted one for none.
fn bounding_rect<'a>(points: impl IntoIterator<Item = &'a kurbo::Point>) -> kurbo::Rect {
    points.into_iter().fold(kurbo::Rect::new(f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY), |r, p| {
        kurbo::Rect::new(r.x0.min(p.x), r.y0.min(p.y), r.x1.max(p.x), r.y1.max(p.y))
    })
}

/// The part of the convex `piece`, in the slop band of `area`, where `area` is nearer than the edited text's area
/// `edited` (`edited_grown` with its slop): on `area`'s side of the two areas' bisector (exact between facing parallel
/// sides) all of it, whole, so no thin piece is left that the canvas would grow to the pointer's size; beyond, what
/// lies outside `edited_grown`. Areas that touch tie: `area` above the edited text keeps the band off `edited`, below
/// it the band outside `edited_grown`.
fn nearer(
    piece: &[kurbo::Point],
    area: &[kurbo::Point; 4],
    edited: &[kurbo::Point; 4],
    edited_grown: &[kurbo::Point; 4],
    above: bool,
) -> Vec<Vec<kurbo::Point>> {
    let Some((a, e)) = closest(area, edited) else { return minus(piece, if above { edited } else { edited_grown }) };
    let (mid, n) = (a.midpoint(e), e - a);
    let mut out: Vec<Vec<kurbo::Point>> = vec![clip(piece, |p| -(p - mid).dot(n))];
    out.extend(minus(&clip(piece, |p| (p - mid).dot(n)), edited_grown));
    out.retain(|piece| piece.len() >= 3);
    out
}

/// The nearest points of the convex quads `a` and `b`, `None` where they touch or overlap.
fn closest(a: &[kurbo::Point; 4], b: &[kurbo::Point; 4]) -> Option<(kurbo::Point, kurbo::Point)> {
    let apart = |p: &[kurbo::Point; 4], q: &[kurbo::Point; 4]| (0..4).any(|k| q.iter().all(|&v| inside_side(p, k, v) < 0.0));
    if !apart(a, b) && !apart(b, a) {
        return None;
    }
    let on = |p: kurbo::Point, q: [kurbo::Point; 4]| (0..4).map(move |k| nearest_on_segment(p, q[k], q[(k + 1) % 4]));
    let pairs = a.iter().flat_map(|&p| on(p, *b).map(move |q| (p, q))).chain(b.iter().flat_map(|&q| on(q, *a).map(move |p| (p, q))));
    pairs.min_by(|x, y| x.0.distance(x.1).total_cmp(&y.0.distance(y.1))).filter(|(p, q)| p.distance(*q) > 1e-9)
}

/// The area of the polygon `poly`.
fn area(poly: &[kurbo::Point]) -> f64 {
    (0..poly.len()).map(|i| poly[i].to_vec2().cross(poly[(i + 1) % poly.len()].to_vec2())).sum::<f64>().abs() / 2.0
}

/// The document square of half side `half` around `at`.
fn square(at: kurbo::Point, half: f64) -> [kurbo::Point; 4] {
    [(-half, -half), (half, -half), (half, half), (-half, half)].map(|(dx, dy)| kurbo::Point::new(at.x + dx, at.y + dy))
}

/// How far `p` lies inside side `k` of the convex polygon `poly`, scaled by the side's length: positive inside.
fn inside_side(poly: &[kurbo::Point], k: usize, p: kurbo::Point) -> f64 {
    let area: f64 = (0..poly.len()).map(|i| poly[i].to_vec2().cross(poly[(i + 1) % poly.len()].to_vec2())).sum();
    let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
    (b - a).cross(p - a) * area.signum()
}

/// The part of the convex `piece` where `keep` is at least zero (one side of a line, as a linear function of the
/// point).
fn clip(piece: &[kurbo::Point], keep: impl Fn(kurbo::Point) -> f64) -> Vec<kurbo::Point> {
    let mut out = Vec::new();
    for (i, &here) in piece.iter().enumerate() {
        let before = piece[(i + piece.len() - 1) % piece.len()];
        let (a, b) = (keep(before), keep(here));
        if (a >= 0.0) != (b >= 0.0) {
            out.push(before + (here - before) * (a / (a - b)));
        }
        if b >= 0.0 {
            out.push(here);
        }
    }
    out
}

/// The convex `piece` within `distance` outside every side of the convex quad `quad`.
fn clip_outset(piece: &[kurbo::Point], quad: &[kurbo::Point; 4], distance: f64) -> Vec<kurbo::Point> {
    (0..4).fold(piece.to_vec(), |piece, k| {
        let length = (quad[(k + 1) % 4] - quad[k]).hypot();
        if piece.len() < 3 || length <= 0.0 {
            return piece;
        }
        clip(&piece, |p| inside_side(quad, k, p) + distance * length)
    })
}

/// The convex `piece` less the convex quad `cut`, as convex pieces: for each side of `cut`, the part of what is left
/// that lies outside that side.
fn minus(piece: &[kurbo::Point], cut: &[kurbo::Point; 4]) -> Vec<Vec<kurbo::Point>> {
    let area: f64 = (0..4).map(|i| cut[i].to_vec2().cross(cut[(i + 1) % 4].to_vec2())).sum();
    if piece.len() < 3 || area.abs() < 1e-12 {
        return vec![piece.to_vec()];
    }
    let mut rest = piece.to_vec();
    let mut out = Vec::new();
    for k in 0..4 {
        let outside = clip(&rest, |p| -inside_side(cut, k, p));
        if outside.len() >= 3 {
            out.push(outside);
        }
        rest = clip(&rest, |p| inside_side(cut, k, p));
        if rest.len() < 3 {
            break;
        }
    }
    out
}

/// True when the layer's pixels are what our engine draws for it. A PSD's type layer keeps
/// Photoshop's pixels until it is edited, and with substituted fonts or a different line layout
/// they sit somewhere else than the glyphs the caret and selection are placed on.
pub(crate) fn shows_own_layout(doc: &Document, t: &TextLayer) -> bool {
    let Some(cache) = &t.cache else { return false };
    let mut eng = photocraft_text::shared().lock().unwrap_or_else(PoisonError::into_inner);
    let ours = eng.render(t, doc.resolution_dpi, doc.pixel_format()).1.surface.content_bounds();
    let have = cache.content_bounds();
    [(ours.x0, have.x0), (ours.y0, have.y0), (ours.x1, have.x1), (ours.y1, have.y1)].iter().all(|(a, b)| (a - b).abs() <= 1)
}

/// Whether layer `id` runs its text vertically.
pub(super) fn is_vertical(app: &PhotocraftApp, id: LayerId) -> bool {
    app.session.active().and_then(|s| text_layer(&s.doc, id)).is_some_and(|t| t.orientation == photocraft_doc::text::Orientation::Vertical)
}

/// How layer `id` is drawn off its laid-out lines, as the renderer draws it: along the path it is set on, or bent by
/// its Warp Text style (#9701). `None` for any other text. Carets, selections and hits go through it, so they stay on
/// the glyphs shown.
pub(super) fn deform(app: &PhotocraftApp, id: LayerId, l: &TextLayout) -> Option<Warp> {
    let t = text_layer(&app.session.active()?.doc, id)?;
    photocraft_text::render::layout_deform(l, t)
}

/// The frame of layer `id` in text space, grown for type bent by Warp Text to hold the area its glyphs are drawn in as
/// well as its laid-out frame, and the layer's transform to the document. Any other text keeps its laid-out frame
/// ([`crate::type_transform::source_rect`]). While the type is edited, presses in it are the editor's.
pub(super) fn drawn_frame(app: &mut PhotocraftApp, id: LayerId) -> Option<(kurbo::Rect, Affine)> {
    let (mut frame, aff) = crate::type_transform::source_rect(app, id)?;
    let (l, _, _) = layout(app, id)?;
    let t = text_layer(&app.session.active()?.doc, id)?;
    if Warp::on_path(&t.shape).is_none()
        && let Some(warp) = photocraft_text::render::layout_warp(&l, t)
        && let (Some(b), Some(lines)) = (photocraft_text::render::warp_box(&l, t), l.bounds())
    {
        // The caret, the selection and accents reach past the warp's box, up to the line's.
        let [x0, y0, x1, y1] = [b[0].min(lines[0]), b[1].min(lines[1]), b[2].max(lines[2]), b[3].max(lines[3])].map(f64::from);
        // Sampled inside as well as along the edges: a bulging style bends the middle out.
        const STEPS: u32 = 32;
        for i in 0..=STEPS {
            for j in 0..=STEPS {
                let (x, y) = warp.apply(x0 + (x1 - x0) * f64::from(i) / f64::from(STEPS), y0 + (y1 - y0) * f64::from(j) / f64::from(STEPS));
                if x.is_finite() && y.is_finite() {
                    frame = frame.union_pt(kurbo::Point::new(x, y));
                }
            }
        }
    }
    Some((frame, aff))
}

/// A line-space point (along the line, across it) in document space: the line turns to text space, bends along the
/// path or by the warp when there is one, and the layer's transform places it.
pub(super) fn doc_point(l: &TextLayout, aff: &Affine, warp: Option<&Warp>, x: f32, y: f32) -> Point {
    doc_point_on_line(l, aff, warp, x, y, y)
}

/// [`doc_point`] for a point of the line whose baseline is at `baseline` (line space), which may differ from `y`: a
/// caret or a selection reaching up or down into the next line's box stays on its own line's half of the path.
pub(super) fn doc_point_on_line(l: &TextLayout, aff: &Affine, warp: Option<&Warp>, x: f32, y: f32, baseline: f32) -> Point {
    let (tx, ty) = l.to_text(x, y);
    // Only horizontal type has a lower half; the baseline is its text-space y.
    let text_baseline = if l.vertical { ty } else { baseline };
    let (tx, ty) = match warp {
        Some(w) => {
            let (wx, wy) = w.apply_on_line(f64::from(tx), f64::from(ty), f64::from(text_baseline));
            (wx as f32, wy as f32)
        }
        None => (tx, ty),
    };
    aff.apply(Point::new(f64::from(tx), f64::from(ty)))
}

/// The character offset of the caret position nearest document point (`x`, `y`) in layer `id`, and the laid-out
/// line the point is on.
pub(super) fn hit_at(app: &mut PhotocraftApp, id: LayerId, x: f64, y: f64) -> (usize, usize) {
    let Some((l, aff, text)) = layout(app, id) else { return (0, 0) };
    let (tx, ty) = to_text(&aff, x, y);
    let (tx, ty) = match deform(app, id, &l) {
        Some(warp) => match warp.unapply(f64::from(tx), f64::from(ty)) {
            // Warped type: the glyph drawn at the point is the one whose unbent place the warp takes there (#9701).
            Some((ux, uy)) => (ux as f32, uy as f32),
            // Type on a path (or a point that is not finite): the point's place along the path is the position in the
            // (single) line, or, with a lower half of a closed path (`lowerHalf`), in the line the point is on.
            None => match warp.path_hit_near_text(f64::from(tx), f64::from(ty), &l) {
                Some((offset, Some(line))) => return photocraft_text::hit_char_on_line(&l, &text, offset as f32, line),
                Some((offset, None)) => l.to_text(offset as f32, -1.0),
                None => (tx, ty),
            },
        },
        None => (tx, ty),
    };
    photocraft_text::hit_char(&l, &text, tx, ty)
}

/// The character offset of the caret position nearest document point (`x`, `y`) in layer `id`.
pub(crate) fn offset_at(app: &mut PhotocraftApp, id: LayerId, x: f64, y: f64) -> usize {
    hit_at(app, id, x, y).0
}
