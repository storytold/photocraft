//! Artboards: Layer › New › Artboard (from scratch, a group or the selected layers), artboard
//! properties (board rect, background, preset), artboard names and guides in the View menu, and
//! File › Export › Artboards to Files / to PDF.
//!
//! An artboard is a top-level group with [`photocraft_doc::Artboard`] set; the compositor clips
//! its children to the board and paints its background. Moving the group (Move tool,
//! `layer.translate`) moves the board with its contents. While the document's Auto-size Canvas
//! option is on, the canvas grows to fit every board, in every direction, like Photoshop's
//! auto-expanding artboard canvas ([`fit_canvas`]); it never shrinks, and with the option off
//! the canvas is left alone.

use std::collections::HashSet;

use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Artboard, ArtboardBackground, Document, Layer, LayerContent, LayerId, Size};
use photocraft_geom::{Affine, Rect};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, color_param, int, int_i32, parse_hex};
use crate::file_cmds::{SaveOpts, encode, f64_param, join, native_doc, sanitize, stem, str_param, write_file};
use crate::{EngineError, Result, Session};

/// Artboard size presets (name, width, height) in pixels, Photoshop's common devices and pages.
pub const PRESETS: &[(&str, u32, u32)] = &[
    ("iPhone 8/7/6", 750, 1334),
    ("iPhone 14", 390, 844),
    ("iPhone 14 Pro Max", 430, 932),
    ("Android 1080p", 360, 640),
    ("iPad Pro 12.9", 1024, 1366),
    ("Web 1280", 1280, 800),
    ("Web 1366", 1366, 768),
    ("Web 1920", 1920, 1080),
    ("Instagram Post", 1080, 1080),
    ("Letter", 612, 792),
    ("A4", 595, 842),
];

/// Gap Photoshop leaves between a new artboard and the rightmost existing one.
const GAP: i32 = 100;

/// Toggles the labels above artboards on the canvas.
pub const SHOW_NAMES_COMMAND: &str = "view.show.artboardNames";

/// Switches the active document's Auto-size Canvas (and linked Shrinkwrap Canvas on Save) option (#30865).
pub const AUTO_SIZE_CANVAS_COMMAND: &str = "layer.artboard.autoSizeCanvas";

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn has_artboards(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.doc.has_artboards() { Ok(()) } else { Err("the document has no artboards".into()) }
}

fn show_names(s: &mut Session, p: &Value) -> Result<Value> {
    let on = match p.get("on") {
        None | Some(Value::Null) => s.prefs().artboard_names_hidden,
        Some(value) => value.as_bool().ok_or_else(|| bad(SHOW_NAMES_COMMAND, "on must be a boolean"))?,
    };
    s.prefs.edit(|prefs| prefs.artboard_names_hidden = !on);
    Ok(json!(on))
}

/// Switches the active document's Auto-size Canvas and Shrinkwrap Canvas on Save options (#30865):
/// turning Auto-size Canvas off also unticks Shrinkwrap; turning it back on leaves Shrinkwrap as is;
/// ticking Shrinkwrap while Auto-size Canvas is off ticks Auto-size Canvas too. Marks the document
/// dirty when either option changes without adding a history step.
fn set_auto_size_canvas(s: &mut Session, p: &Value) -> Result<Value> {
    let on = match p.get("on") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(AUTO_SIZE_CANVAS_COMMAND, "`on` must be a boolean"))?),
    };
    let shrinkwrap = match p.get("shrinkwrapOnSave") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(AUTO_SIZE_CANVAS_COMMAND, "`shrinkwrapOnSave` must be a boolean"))?),
    };
    if on == Some(false) && shrinkwrap == Some(true) {
        return Err(bad(AUTO_SIZE_CANVAS_COMMAND, "`shrinkwrapOnSave` cannot be true when `on` is false"));
    }
    if let Some(job) = s.active_job() {
        return Err(EngineError::Disabled(
            AUTO_SIZE_CANVAS_COMMAND.into(),
            format!("“{}” is still running on this document; wait for it to finish or cancel it (Esc)", job.label),
        ));
    }
    // Read through `active()`: a call that changes nothing must not move the document's revision.
    let cur = s.active().ok_or(EngineError::NoDocument)?;
    let (cur_on, cur_sw) = (cur.doc.artboard_auto_size_canvas, cur.doc.artboard_shrinkwrap_on_save);
    let (next_on, next_sw) = match (on, shrinkwrap) {
        (Some(on), sw) => (on, if !on { false } else { sw.unwrap_or(cur_sw) }),
        (None, Some(sw)) => (if sw { true } else { cur_on }, sw),
        (None, None) => {
            let next = !cur_on;
            (next, if !next { false } else { cur_sw })
        }
    };
    if next_on != cur_on || next_sw != cur_sw {
        let st = s.active_mut().ok_or(EngineError::NoDocument)?;
        // A floating selection goes on floating: only the artboard option changed under it.
        let floats = crate::float_cmds::floating(st).is_some();
        let doc = std::sync::Arc::make_mut(st.doc_mut());
        doc.artboard_auto_size_canvas = next_on;
        doc.artboard_shrinkwrap_on_save = next_sw;
        st.bump_view_revision(false);
        let revision = st.revision;
        if let Some(piece) = st.floating.as_mut().filter(|_| floats) {
            piece.revision = revision;
        }
    }
    // Saving does not shrink the canvas to the artboards yet: the option is stored, not applied.
    Ok(json!({
        "autoSizeCanvas": next_on,
        "shrinkwrapOnSave": next_sw,
        "shrinkwrapApplied": false,
    }))
}

fn export_artboards(s: &Session) -> std::result::Result<(), String> {
    native_doc(s)?;
    has_artboards(s)
}

/// The active layer's artboard (the layer itself or its top-level ancestor).
fn active_artboard(s: &Session) -> Option<LayerId> {
    let d = s.active()?;
    d.doc.artboard_of(d.active_layer?)
}

pub(crate) fn has_active_artboard(s: &Session) -> std::result::Result<(), String> {
    active_artboard(s).map(|_| ()).ok_or_else(|| "select an artboard (or a layer inside one)".into())
}

fn has_plain_group(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    let id = d.active_layer.ok_or("no active layer")?;
    group_source(&d.doc, id).map_err(str::to_string)?;
    // More than one group selected greys it, as in the reference application (#14560).
    if d.selected_layers().iter().filter(|s| d.doc.layer(**s).is_some_and(Layer::is_group)).count() > 1 {
        return Err("select only one layer group".into());
    }
    Ok(())
}

/// Where Artboard from Group takes group `id` from: `None` for a top-level group, or the index of
/// the top-level layer a nested group moves out above (#14559); otherwise why it can't.
fn group_source(doc: &Document, id: LayerId) -> std::result::Result<Option<usize>, &'static str> {
    let l = doc.layer(id).ok_or("no active layer")?;
    if !l.is_group() || l.artboard().is_some() {
        return Err("select a layer group");
    }
    let path = doc.path_of(id).ok_or("no active layer")?;
    if path.len() == 1 {
        return Ok(None);
    }
    // Not measured in the reference: a hidden or fully locked nested group stays refused.
    if !doc.shown_at(&path) || doc.locks_at(&path).all {
        return Err("a hidden or fully locked group inside another group can't become an artboard");
    }
    Ok(path.first().copied())
}

fn has_free_layers(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    let sel = d.selected_layers();
    if sel.is_empty() {
        return Err("select one or more layers".into());
    }
    // Layers inside an artboard move out into the new board (#14573); an artboard itself can't go into one.
    if sel.iter().any(|id| d.doc.layer(*id).is_some_and(|l| l.artboard().is_some())) {
        return Err("an artboard is selected".into());
    }
    // Layers in two different artboards weren't measured: refused, as before.
    if boards_of(&d.doc, sel).len() > 1 {
        return Err("the selection is in more than one artboard".into());
    }
    Ok(())
}

/// The distinct artboards holding `ids`.
fn boards_of(doc: &photocraft_doc::Document, ids: &[LayerId]) -> Vec<LayerId> {
    let mut boards: Vec<LayerId> = ids.iter().filter_map(|id| doc.artboard_of(*id)).collect();
    boards.sort_by_key(|b| b.0);
    boards.dedup();
    boards
}

fn preset_size(name: &str) -> Option<(u32, u32)> {
    PRESETS.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(name)).map(|(_, w, h)| (*w, *h))
}

fn background_param(p: &Value, cmd: &str) -> Result<Option<ArtboardBackground>> {
    let custom = if p.get("color").is_some_and(|v| !v.is_null()) {
        let c = color_param(cmd, p, "color", [1.0; 4])?;
        Some(ArtboardBackground::Custom(Color::rgba(c[0], c[1], c[2], c[3])))
    } else {
        None
    };
    Ok(match p.get("background").and_then(Value::as_str) {
        None => custom,
        Some("white") => Some(ArtboardBackground::White),
        Some("black") => Some(ArtboardBackground::Black),
        Some("transparent") => Some(ArtboardBackground::Transparent),
        Some("custom" | "other") => Some(custom.unwrap_or(ArtboardBackground::White)),
        Some(o) => return Err(bad(cmd, format!("unknown background `{o}` (white|black|transparent|custom)"))),
    })
}

/// A board rect from `x, y, width, height`, or a bad-params error naming them when an edge falls
/// outside the 32-bit coordinate range. `Rect::from_xywh` would clamp the far edge to `i32::MAX`
/// (silently shrinking the board) and wrap a width past `i32::MAX` negative (#931).
fn board_rect(cmd: &str, [x, y, w, h]: [i64; 4]) -> Result<Rect> {
    if w <= 0 || h <= 0 {
        return Err(bad(cmd, format!("the artboard size must be positive (width = {w}, height = {h})")));
    }
    let span = |a: i64, len: i64| Some((i32::try_from(a).ok()?, i32::try_from(a.checked_add(len)?).ok()?));
    match (span(x, w), span(y, h)) {
        (Some((x0, x1)), Some((y0, y1))) => Ok(Rect::new(x0, y0, x1, y1)),
        _ => Err(bad(
            cmd,
            format!("the artboard [x, y, width, height] = [{x}, {y}, {w}, {h}] reaches outside the 32-bit coordinate range ({}..={})", i32::MIN, i32::MAX),
        )),
    }
}

/// `rect` as `[x, y, w, h]` or `x`/`y`/`width`/`height` keys over `base` (`[x, y, w, h]`, wide so
/// a default position past the edge reaches [`board_rect`] instead of overflowing).
fn rect_param(p: &Value, base: [i64; 4], cmd: &str) -> Result<Rect> {
    if let Some(Value::Array(a)) = p.get("rect") {
        let v: Vec<i64> = a.iter().filter_map(|x| x.as_i64().or_else(|| x.as_f64().filter(|f| f.is_finite()).map(|f| f.round() as i64))).collect();
        let Ok(v) = <[i64; 4]>::try_from(v) else {
            return Err(bad(cmd, "\"rect\" must be [x, y, width, height] with a positive size"));
        };
        return board_rect(cmd, v);
    }
    let x = int_i32(cmd, p, "x")?.map_or(base[0], i64::from);
    let y = int_i32(cmd, p, "y")?.map_or(base[1], i64::from);
    let w = int(p, "width").unwrap_or(base[2]);
    let h = int(p, "height").unwrap_or(base[3]);
    board_rect(cmd, [x, y, w, h])
}

/// `r` as `[x, y, w, h]` for [`rect_param`].
fn xywh(r: Rect) -> [i64; 4] {
    [i64::from(r.x0), i64::from(r.y0), i64::from(r.width()), i64::from(r.height())]
}

/// Moves a fresh artboard copy (`id`, just inserted above its original) beside its board without
/// fitting the canvas, so batch duplication can fit once after placing every copy (#30863).
/// Returns `true` if `id` is an artboard, `false` for any other layer.
pub(crate) fn place_copy_without_fit(doc: &mut Document, id: LayerId) -> Result<bool> {
    let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let Some(r) = l.artboard().map(|a| a.rect) else { return Ok(false) };
    let name = l.name.clone();
    let boards: Vec<Rect> = doc.artboards().iter().filter(|b| b.0 != id).map(|b| b.2.rect).collect();
    let (y0, y1, w) = (i64::from(r.y0), i64::from(r.y1), i64::from(r.width()));
    // In i64: `x1 + GAP` passes i32::MAX for a board at the far right edge (#931).
    let mut x = i64::from(r.x1) + i64::from(GAP);
    // Each round clears every board in the way, so one round per board settles it.
    for _ in 0..=boards.len() {
        let blocked =
            boards.iter().filter(|b| i64::from(b.x0) < x + w && i64::from(b.x1) > x && i64::from(b.y0) < y1 && i64::from(b.y1) > y0).map(|b| b.x1).max();
        match blocked {
            Some(edge) => x = i64::from(edge) + i64::from(GAP),
            None => break,
        }
    }
    let fits = x.checked_add(w).is_some_and(|x1| x1 <= i64::from(i32::MAX));
    let dx = i32::try_from(x - i64::from(r.x0)).ok().filter(|_| fits).ok_or_else(|| {
        EngineError::Other(format!("no room for a copy of artboard \"{name}\" right of it; duplicate it in place (\"inPlace\": true) and move it"))
    })?;
    let snapshot = doc.clone();
    let copy = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
    crate::commands::translate_layer(&snapshot, copy, dx, 0);
    crate::vector_cmds::translate_vectors(&snapshot, copy, f64::from(dx), 0.0);
    Ok(true)
}

/// Layer › Duplicate on an artboard (#1531): Photoshop never stacks the copy on the original,
/// it puts it right of the board, a [`GAP`] away, sliding further right past any board in the
/// way. Moves the copy, layer `id` (just inserted on top of its original), there with its
/// contents and, when Auto-size Canvas is on, grows the canvas to show it; anything that isn't an
/// artboard is left alone.
/// Returns [`fit_canvas_by_steps`]'s shift (a board already past the origin, as a PSD can hold, re-bases the
/// document), for [`follow_shift`].
pub(crate) fn place_copy(doc: &mut Document, id: LayerId) -> Result<(i32, i32)> {
    if !place_copy_without_fit(doc, id)? {
        return Ok((0, 0));
    }
    Ok(fit_canvas_by_steps(doc))
}

/// What `l` shows, for [`duplicate_shifts`]: a group's hidden layers don't count, as a hidden layer beside it doesn't.
/// Fill and adjustment layers have no extent of their own. A shape counts with what it draws past the canvas too, which
/// shows once the canvas grows.
fn shown_extent(l: &Layer, doc: &Document, paints: &photocraft_compose::shape_paint::ShapePaints<'_>) -> Option<Rect> {
    match &l.content {
        LayerContent::Fill(_) | LayerContent::Adjustment(_) => None,
        LayerContent::Group(g) => {
            let r = crate::layer_copy_cmds::shown_children(&g.children).filter_map(|c| shown_extent(c, doc, paints)).fold(Rect::EMPTY, |a, b| a.union(&b));
            (!r.is_empty()).then_some(r)
        }
        _ => crate::damage::align_bounds_with(l, doc, paints, doc.pixel_format().sample),
    }
}

/// How far each of `boards`, the rectangles of artboards duplicated from another document, moves to its place in `dest`,
/// as measured in the reference application (#28103). In a document without artboards each lands a [`GAP`] right of
/// where it was in the source, at the same height. In one with artboards they keep their places relative to each other
/// and land a [`GAP`] right of everything shown there, the boards and the visible layers beside them, centred on it
/// vertically. The Background doesn't count: it fills the canvas (not measured outside a board).
pub(crate) fn duplicate_shifts(dest: &Document, boards: &[Rect]) -> Result<Vec<(i32, i32)>> {
    let no_room = |_| EngineError::Other("no room for the copied artboards in the destination document".into());
    let paints = photocraft_compose::shape_paint::ShapePaints::new(dest);
    let there = crate::layer_copy_cmds::shown_children(&dest.layers)
        .filter(|l| l.artboard().is_none() && !dest.is_background(l.id))
        .filter_map(|l| shown_extent(l, dest, &paints));
    let mut there_boards = dest.artboards().into_iter().map(|b| b.2.rect).peekable();
    // In i64: a board can lie at either end of the coordinates (#931).
    let gap = i64::from(GAP);
    if there_boards.peek().is_none() {
        return boards.iter().map(|b| Ok((i32::try_from(i64::from(b.x1) - i64::from(b.x0) + gap).map_err(no_room)?, 0))).collect();
    }
    let there = there_boards.chain(there).fold(Rect::EMPTY, |a, b| a.union(&b));
    let all = boards.iter().fold(Rect::EMPTY, |a, b| a.union(b));
    let dx = i64::from(there.x1) + gap - i64::from(all.x0);
    let dy = (i64::from(there.y0) + i64::from(there.y1) - i64::from(all.y0) - i64::from(all.y1)).div_euclid(2);
    let shift = (i32::try_from(dx).map_err(no_room)?, i32::try_from(dy).map_err(no_room)?);
    Ok(vec![shift; boards.len()])
}

/// Record a Duplicate's `inPlace` only when a copy (the selection after it) is an artboard: for
/// any other layer it changes nothing, and Photoshop's Duplicate can't express it, so a recorded
/// Alt-drag copy of a plain layer must stay exportable to .atn (#7200).
pub(crate) fn recorded_duplicate(s: &Session, mut p: Value) -> Value {
    let Some(st) = s.active() else { return p };
    if st.selected_layers().iter().copied().any(|id| st.doc.layer(id).is_some_and(|l| l.artboard().is_some())) {
        return p;
    }
    if let Some(fields) = p.as_object_mut() {
        fields.remove("inPlace");
    }
    p
}

/// Pixel count at or below which artboard canvas growth steps by the pre-growth canvas width and
/// height; above it, both axes step by [`LARGE_CANVAS_GROWTH_STEP`] (#30863).
const LARGE_CANVAS_PIXELS: u64 = 1024 * 1024;
const LARGE_CANVAS_GROWTH_STEP: i64 = 1024;

/// [`fit_canvas`] for artboard commands, as the reference application grows the canvas (#14565,
/// #30863), when Auto-size Canvas is on (off: nothing changes): on each side where a board sticks
/// out by `over > 0` px, the canvas grows by `S * (over / S + 1)`, with `S` chosen once per change
/// from the pre-growth canvas (canvas width and height while the canvas has at most 1,048,576 px,
/// and 1024 px on both axes above that). Growth on the left or top shifts the document by that
/// amount. Falls back to [`fit_canvas`] when that growth would pass the largest canvas.
#[must_use = "pass the shift to `follow_shift`, or the Color Samplers and symmetry stay behind (#9302)"]
pub(crate) fn fit_canvas_by_steps(doc: &mut Document) -> (i32, i32) {
    grow_canvas_by_steps(doc, &[], true)
}

/// [`fit_canvas`] for artboards duplicated from another document (#28103), when Auto-size Canvas is on: past an edge the canvas grows by whole old
/// canvas widths or heights until the board is on it, one more when the board ends exactly on such a step (400 wide with
/// a board ending at 710 gives 800, at 800 gives 1200, at 1500 gives 1600).
#[must_use = "pass the shift to `follow_shift`, or the Color Samplers and symmetry stay behind (#9302)"]
pub(crate) fn fit_canvas_for_duplicated_boards(doc: &mut Document) -> (i32, i32) {
    grow_canvas_by_steps(doc, &[], false)
}

/// After a move in a document with artboards, when Auto-size Canvas is on, grow the canvas over the
/// moved top-level pixel layers (pixel layers and smart objects outside every board), as the
/// reference application's Auto-size Canvas does (#23473): a layer moved past an edge grows the canvas the way
/// [`fit_canvas_by_steps`] does for a board (800 x 600, a layer moved to 1100-1300 gives
/// 1600 x 600), so it is not cut off at the old edge. Moving it back keeps the larger canvas.
/// Layers inside a board are clipped by it and never grow the canvas; a document without
/// artboards keeps its canvas.
#[must_use = "pass the shift to `follow_shift`, or the Color Samplers and symmetry stay behind (#9302)"]
pub(crate) fn fit_canvas_for_moved_layers(doc: &mut Document, ids: &[LayerId]) -> (i32, i32) {
    fit_canvas_for_move(doc, ids, false)
}

/// [`fit_canvas_for_moved_layers`] combined with artboard fitting in a single pass, so moving a
/// mixed selection of artboards and loose layers picks its growth step once from the pre-move
/// canvas (#23473, #30863).
#[must_use = "pass the shift to `follow_shift`, or the Color Samplers and symmetry stay behind (#9302)"]
pub(crate) fn fit_canvas_for_move(doc: &mut Document, moved_whole: &[LayerId], moved_board: bool) -> (i32, i32) {
    if doc.artboards().is_empty() {
        return (0, 0);
    }
    let canvas = doc.bounds();
    let loose: Vec<Rect> = doc
        .layers
        .iter()
        .filter(|l| moved_whole.contains(&l.id) && !doc.is_background(l.id) && matches!(l.content, LayerContent::Raster(_) | LayerContent::Smart(_)))
        .filter_map(crate::layer_multi_cmds::layer_bounds)
        .collect();
    if !moved_board && loose.iter().all(|r| canvas.contains_rect(r)) {
        return (0, 0);
    }
    grow_canvas_by_steps(doc, &loose, true)
}

/// [`fit_canvas_by_steps`]'s growth over every board and the `extra` rects; without `cap_step`,
/// [`fit_canvas_for_duplicated_boards`]'s uncapped step.
fn grow_canvas_by_steps(doc: &mut Document, extra: &[Rect], cap_step: bool) -> (i32, i32) {
    if !doc.artboard_auto_size_canvas {
        return (0, 0);
    }
    let max = i64::from(crate::document_preset_cmds::MAX_DIMENSION);
    let boards: Vec<Rect> = doc.artboards().iter().map(|b| b.2.rect).chain(extra.iter().copied()).collect();
    let large = cap_step && u64::from(doc.size.width).saturating_mul(u64::from(doc.size.height)) > LARGE_CANVAS_PIXELS;
    // How far the canvas grows before and after its `len` on one axis, or `None` past the limit.
    let grow = |edges: &dyn Fn(&Rect) -> (i32, i32), len: u32| {
        let len = i64::from(len);
        let step = if large { LARGE_CANVAS_GROWTH_STEP } else { len.max(1) };
        let (lo, hi) = boards.iter().map(edges).fold((0, len), |(lo, hi), (a, b)| (lo.min(i64::from(a)), hi.max(i64::from(b))));
        // The growth on a side a board passes by `over`.
        let growth = |over: i64| -> Option<i64> { if over <= 0 { Some(0) } else { (over / step).checked_add(1)?.checked_mul(step) } };
        let (before, after) = (growth(-lo)?, growth(hi - len)?);
        let total = before.checked_add(len)?.checked_add(after)?;
        let total = u32::try_from(total).ok().filter(|t| i64::from(*t) <= max)?;
        Some((i32::try_from(before).ok()?, total))
    };
    let (Some((sx, w)), Some((sy, h))) = (grow(&|r| (r.x0, r.x1), doc.size.width), grow(&|r| (r.y0, r.y1), doc.size.height)) else {
        return fit_canvas_over(doc, extra);
    };
    // `translate_doc` checks before it moves anything, so a refusal leaves the document as is.
    if (sx, sy) != (0, 0) && crate::image_cmds::translate_doc(doc, "artboard", sx, sy).is_err() {
        return fit_canvas_over(doc, extra);
    }
    let size = Size::new(w, h);
    if size != doc.size {
        doc.size = size;
        // Shape pixels are cut at the canvas (#2389), as in `fit_canvas`.
        crate::canvas_geom::refresh(doc, crate::canvas_geom::Refresh::Shapes);
    }
    move_origin(doc, (sx, sy));
    (sx, sy)
}

#[cfg(test)]
#[path = "artboard_cmds/from_group_canvas_growth_tests.rs"]
mod from_group_canvas_growth_tests;

/// When the document's Auto-size Canvas option is on, grow the canvas so every artboard fits (with
/// the option off it changes nothing). Photoshop's artboard documents grow in every
/// direction: a board left of or above the origin shifts the whole document (boards, their
/// contents, guides, paths…) right/down by its overhang, then the canvas grows to show it. An
/// axis whose boards span more than the largest canvas, or a shift that would push pixels past
/// the 32-bit range, stays unshifted: the board stays partly off-canvas, as one past the size
/// limit does. Returns the shift, for [`follow_shift`]: `translate_doc` moves the document's own
/// geometry, but the session's Color Sampler points and painting symmetry stay behind unless the
/// caller passes it on.
#[must_use = "pass the shift to `follow_shift`, or the Color Samplers and symmetry stay behind (#9302)"]
pub(crate) fn fit_canvas(doc: &mut Document) -> (i32, i32) {
    fit_canvas_over(doc, &[])
}

/// [`fit_canvas`]'s exact growth over every board and the `extra` rects (moved loose layers,
/// when growing by whole canvas steps would pass the largest canvas).
fn fit_canvas_over(doc: &mut Document, extra: &[Rect]) -> (i32, i32) {
    if !doc.artboard_auto_size_canvas {
        return (0, 0);
    }
    let max = i64::from(crate::document_preset_cmds::MAX_DIMENSION);
    let boards: Vec<Rect> = doc.artboards().iter().map(|b| b.2.rect).chain(extra.iter().copied()).collect();
    // The canvas and every board, per axis (`lo` ≤ 0 is the canvas origin or a board past it).
    let span = |edges: &dyn Fn(&Rect) -> (i32, i32), len: u32| {
        boards.iter().map(edges).fold((0, i64::from(len)), |(lo, hi), (a, b)| (lo.min(i64::from(a)), hi.max(i64::from(b))))
    };
    let (x0, x1) = span(&|r| (r.x0, r.x1), doc.size.width);
    let (y0, y1) = span(&|r| (r.y0, r.y1), doc.size.height);
    let shift = |lo: i64, hi: i64| if hi - lo <= max { i32::try_from(-lo).unwrap_or(0) } else { 0 };
    let (mut sx, mut sy) = (shift(x0, x1), shift(y0, y1));
    // `translate_doc` checks before it moves anything, so a refusal leaves the document as is.
    if (sx, sy) != (0, 0) && crate::image_cmds::translate_doc(doc, "artboard", sx, sy).is_err() {
        (sx, sy) = (0, 0);
    }
    let size = Size::new((x1 + i64::from(sx)).clamp(1, max) as u32, (y1 + i64::from(sy)).clamp(1, max) as u32);
    if size != doc.size {
        doc.size = size;
        // Shape pixels are cut at the canvas: a board moved past the old edge rendered its
        // shapes against it, leaving them missing or clipped (#2389).
        crate::canvas_geom::refresh(doc, crate::canvas_geom::Refresh::Shapes);
    }
    move_origin(doc, (sx, sy));
    (sx, sy)
}

/// The artboards' zero point follows a shift that shows a board or a layer past the canvas corner, so every board keeps
/// the position Properties shows for it (#31362).
pub fn move_origin(doc: &mut Document, (dx, dy): (i32, i32)) {
    let [x, y] = doc.artboard_origin;
    doc.artboard_origin = [x.saturating_add(dx), y.saturating_add(dy)];
}

/// Keep the Color Sampler points and the painting symmetry on their pixels after an edit shifted
/// the document by `(dx, dy)` to show a board past the origin ([`fit_canvas`]), as Canvas Size's
/// sampler map does (#9302). Both move with the edit's step, so Undo puts them back. The canvas only grew, so every point stays on it. Call
/// right after the edit that shifted the document.
pub(crate) fn follow_shift(s: &mut Session, (dx, dy): (i32, i32)) {
    let Some(st) = s.active_mut().filter(|_| (dx, dy) != (0, 0)) else { return };
    let mut doc = st.doc.clone();
    st.before.note(std::sync::Arc::make_mut(&mut doc), None, (dx, dy));
    *st.doc_mut() = doc;
    let samplers = st.color_samplers.clone();
    for p in &mut st.color_samplers {
        *p = [p[0] + f64::from(dx), p[1] + f64::from(dy)];
    }
    st.note_moved_samplers(&samplers);
    let a = photocraft_geom::Affine::translate(f64::from(dx), f64::from(dy));
    let before = st.symmetry.clone();
    st.symmetry = st.symmetry.take().and_then(|sym| sym.transform(&a));
    st.last_symmetry = st.last_symmetry.take().and_then(|sym| sym.transform(&a));
    crate::symmetry_cmds::edit_moved(st, before);
}

fn next_artboard_name(doc: &Document) -> String {
    let highest = doc
        .artboards()
        .into_iter()
        .filter_map(|(_, name, _)| name.strip_prefix("Artboard "))
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|digit| digit.is_ascii_digit()))
        .map(|digits| digits.trim_start_matches('0'))
        .max_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)))
        .unwrap_or_default();
    // Names come from the document and can contain more digits than a fixed-size integer.
    let prefix = highest.trim_end_matches('9');
    let zeros = "0".repeat(highest.len() - prefix.len());
    match prefix.as_bytes().split_last() {
        Some((last, rest)) => format!("Artboard {}{}{zeros}", &prefix[..rest.len()], char::from(*last + 1)),
        None => format!("Artboard 1{zeros}"),
    }
}

/// Dialog defaults for a new artboard: the next numbered name and the topmost board's size,
/// falling back to the canvas when the document has no boards.
pub fn new_artboard_dialog_defaults(doc: &Document) -> (String, i64, i64) {
    let name = next_artboard_name(doc);
    let (width, height) = doc.artboards().last().map(|(_, _, board)| (board.rect.width(), board.rect.height())).unwrap_or((doc.size.width, doc.size.height));
    (name, i64::from(width), i64::from(height))
}

/// File › New with Artboards (#9086): one board over the whole canvas, its background the
/// document's (white, black, a colour or transparent), holding an empty Layer 1. As in Photoshop,
/// there is no Background layer.
pub fn new_artboard_document(name: String, size: Size, mode: ColorMode, depth: SampleType, background: Option<Color>) -> Document {
    let mut doc = Document::new(name, size, mode, depth);
    let background = match background {
        None => ArtboardBackground::Transparent,
        Some(c) if c == Color::WHITE => ArtboardBackground::White,
        Some(c) if c == Color::BLACK => ArtboardBackground::Black,
        Some(c) => ArtboardBackground::Custom(c),
    };
    let mut board = Layer::group("Artboard 1", vec![Layer::raster("Layer 1", doc.pixel_format())]);
    set_artboard(&mut board, Artboard { rect: doc.bounds(), background, preset: String::new() });
    doc.layers.push(board);
    doc
}

fn set_artboard(l: &mut Layer, a: Artboard) {
    if let LayerContent::Group(g) = &mut l.content {
        g.artboard = Some(a);
        g.expanded = true;
    }
    // Artboards composite like pass-through groups.
    l.clipped = false;
}

fn new_artboard(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "layer.new.artboard";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let preset = p.get("preset").and_then(Value::as_str).unwrap_or("").to_string();
    let (pw, ph) = match preset.as_str() {
        "" => (d.doc.size.width, d.doc.size.height),
        name => preset_size(name).ok_or_else(|| bad(cmd, format!("unknown preset `{name}`")))?,
    };
    // Default placement: right of the rightmost artboard, else the canvas origin.
    let right = d.doc.artboards().iter().map(|b| b.2.rect.x1).max();
    let top = d.doc.artboards().iter().map(|b| b.2.rect.y0).min().unwrap_or(0);
    // In i64: `x1 + GAP` passes i32::MAX for a board at the far right edge (#931).
    let base = match right {
        Some(x) => [i64::from(x) + i64::from(GAP), i64::from(top), i64::from(pw), i64::from(ph)],
        None => [0, 0, i64::from(pw), i64::from(ph)],
    };
    // With no room right of the rightmost board, ask for a position rather than pick another
    // spot that may overlap a board; an explicit `x` (or `rect`) still works.
    let explicit_x = p.get("rect").is_some() || p.get("x").is_some_and(|v| !v.is_null());
    if let Some(edge) = right.filter(|_| !explicit_x && base[0] > i64::from(i32::MAX)) {
        return Err(bad(cmd, format!("no room for a new artboard right of the rightmost one (its right edge is x = {edge}); pass \"x\" to place it")));
    }
    // A preset decides the size (dialogs send the canvas size alongside it).
    let rect = if preset.is_empty() || p.get("rect").is_some() {
        rect_param(p, base, cmd)?
    } else {
        rect_param(&json!({"x": p.get("x"), "y": p.get("y")}), base, cmd)?
    };
    let background = background_param(p, cmd)?.unwrap_or_default();
    let name = p.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).map(str::to_string);
    let take_background = match p.get("takeBackground") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`takeBackground` must be true or false"))?,
    };
    // `exactFit` keeps exact growth for callers that explicitly ask for it.
    let exact_fit = match p.get("exactFit") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`exactFit` must be true or false"))?,
    };
    let (id, shift) = s.edit("New Artboard", |doc, active| {
        let mut g = Layer::group(name.unwrap_or_else(|| next_artboard_name(doc)), vec![]);
        set_artboard(&mut g, Artboard { rect, background, preset });
        // Only the first board takes the Background in (decided before the board exists).
        let take = take_background && doc.artboards().is_empty() && doc.background().is_some();
        // Right above the active layer, or above the artboard holding it, since artboards stay
        // top-level (#25786). Any other nested layer, or none, keeps the top of the stack.
        // `insert_new` steps past layers clipped to the anchor, so their clipping group stays whole.
        let above = active.and_then(|a| doc.artboard_of(a).or_else(|| (doc.path_of(a)?.len() == 1).then_some(a)));
        let id = crate::layer_place::insert_new(doc, above, g, crate::layer_place::Place::Above);
        if take {
            move_background_into(doc, id, rect);
        }
        let shift = if exact_fit { fit_canvas(doc) } else { fit_canvas_by_steps(doc) };
        *active = Some(id);
        Ok((id, shift))
    })?;
    follow_shift(s, shift);
    crate::layer_multi_cmds::set_selection(s, vec![id], Some(id), Some(id))?;
    Ok(json!({"layer": id.0, "rect": [rect.x0, rect.y0, rect.width(), rect.height()]}))
}

/// Turns the Background into a normal layer ("Layer 0"). An artboard drawn wholly outside the
/// old canvas leaves the layer at the bottom of the stack, before fitting the canvas to the board.
fn move_background_into(doc: &mut Document, board: LayerId, rect: Rect) {
    if rect.intersect(&doc.bounds()).is_empty() {
        if let Some(id) = doc.background().map(|l| l.id) {
            crate::extra_cmds::background_to_layer(doc, id);
        }
        return;
    }
    let Some(bg) = doc.background().map(|l| l.id) else { return };
    let clear_artboard = crate::extra_cmds::is_transparent_index(doc);
    let Some(mut layer) = doc.remove(bg) else { return };
    crate::extra_cmds::unlock_background(&mut layer);
    if clear_artboard {
        layer.locks.artboard = false;
    }
    match doc.layer_mut(board).and_then(Layer::children_mut) {
        Some(children) => children.push(layer),
        // Unreachable for a group; put the layer back rather than lose it.
        None => doc.layers.insert(0, layer),
    }
}

/// Convert a plain group at its content bounds; recorded guide IDs are ignored session metadata.
fn artboard_from_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "layer.new.artboardFromGroup";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = crate::commands::layer_param(s, p)?;
    let preset = match p.get("preset") {
        None => String::new(),
        Some(value) => value.as_str().ok_or_else(|| bad(cmd, "preset must be text"))?.to_string(),
    };
    let apply_background = match p.get("changeBackground") {
        None | Some(Value::Bool(true)) => true,
        Some(value) => value.as_i64().and_then(|n| i32::try_from(n).ok()).ok_or_else(|| bad(cmd, "changeBackground must be an integer"))? == 1,
    };
    if let Some(guides) = p.get("guideIDs")
        && !guides.as_array().is_some_and(|ids| ids.iter().all(|id| id.as_i64().is_some_and(|n| i32::try_from(n).is_ok())))
    {
        return Err(bad(cmd, "guideIDs must be a list of integers"));
    }
    let canvas = d.doc.bounds();
    let background = if apply_background { background_param(p, cmd)?.unwrap_or_default() } else { ArtboardBackground::White };
    // A layer that is not there is an error, as for other layer commands.
    if d.doc.layer(id).is_none() {
        return Err(EngineError::NoLayer(id));
    }
    // Run directly (a script, a recorded action) on a layer that is not a group, or on an artboard,
    // it does nothing: no history step and no error, so playback goes on (#14560). A nested group
    // moves out to the top level (#14559), or is refused when hidden or fully locked.
    if !is_plain_group(&d.doc, id) {
        return Ok(json!({}));
    }
    let others = selected_with_group(s, &d.doc, id);
    let (rect, shift) = s.edit("Artboard From Layer Group", |doc, active| {
        // A nested group moves out to the top level, directly above its top-level ancestor. Clip
        // groups follow it as they follow `layer.moveTo`: layers clipped to the group stay behind,
        // released. It lands above the layers clipped to its ancestor, so that clip group stays
        // whole (not measured in the reference).
        if let Some(top) = group_source(doc, id).map_err(|e| EngineError::Other(e.into()))? {
            let before = crate::clip_group::Before::read(doc, &[id]);
            let g = doc.remove(id).ok_or(EngineError::NoLayer(id))?;
            let clipped = doc.layers.get(top).map_or(0, |t| crate::clip_group::clipped_above(doc, t.id).len());
            doc.layers.insert((top + 1 + clipped).min(doc.layers.len()), g);
            crate::clip_group::settle(doc, &[id], &before, false);
        }
        let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        let visible = l.visible;
        // A hidden group keeps today's measure (not measured in the reference).
        let own = if visible { shown_children_bounds(l) } else { crate::layer_multi_cmds::layer_bounds(l) };
        // The board covers the visible bounds of every selected layer it takes in (#14560, #14553).
        let bounds = others
            .iter()
            .filter_map(|o| doc.layer(*o).filter(|l| l.visible).and_then(shown_children_bounds))
            .fold(own, |acc, r| Some(acc.map_or(r, |a| a.union(&r))));
        let topmost = doc.artboards().last().map(|b| b.2.rect);
        // Nothing to cover: the board covers the canvas, or once there are boards, takes the slot
        // right of the topmost one (#14558). A hidden group keeps the canvas (not measured).
        let rect = match (bounds, topmost) {
            (Some(r), _) => r,
            (None, Some(board)) if visible => {
                right_of(board).ok_or_else(|| bad(cmd, format!("no room for an artboard right of the topmost one (its right edge is x = {})", board.x1)))?
            }
            (None, _) => canvas,
        };
        // The other selected layers move in, those above the group over its layers and those below
        // under them, keeping their order.
        // Positions are read before any removal shifts them.
        let root_at = |o: LayerId| doc.path_of(o).and_then(|path| path.first().copied()).ok_or(EngineError::NoLayer(o));
        let group_at = root_at(id)?;
        let at: Vec<usize> = others.iter().map(|o| root_at(*o)).collect::<Result<_>>()?;
        // Their clip groups, read before they leave the root, so a moved clipped layer that lands on
        // the group's own layers is released (as `layer.moveTo` releases it).
        let clips = crate::clip_group::Before::read(doc, &others);
        let (mut below, mut above) = (Vec::new(), Vec::new());
        for (o, at) in others.iter().zip(at) {
            let layer = doc.remove(*o).ok_or(EngineError::NoLayer(*o))?;
            if at < group_at { below.push(layer) } else { above.push(layer) }
        }
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        if let Some(children) = l.children_mut() {
            children.splice(0..0, below);
            children.extend(above);
        }
        set_artboard(l, Artboard { rect, background, preset });
        // As in the reference application, the new artboard is Normal at 100 % whatever the group had.
        l.blend = photocraft_color::BlendMode::Normal;
        l.opacity = 1.0;
        if !others.is_empty() {
            crate::clip_group::settle(doc, &others, &clips, false);
        }
        let shift = fit_canvas_by_steps(doc);
        *active = Some(id);
        Ok((rect, shift))
    })?;
    follow_shift(s, shift);
    crate::layer_multi_cmds::set_selection(s, vec![id], Some(id), Some(id))?;
    Ok(json!({"layer": id.0, "rect": [rect.x0, rect.y0, rect.width(), rect.height()]}))
}

/// Is `id` a layer group that is not an artboard, at the top level or nested (#14559): the layer
/// Artboard from Group converts?
fn is_plain_group(doc: &Document, id: LayerId) -> bool {
    doc.layer(id).is_some_and(|l| l.is_group() && l.artboard().is_none())
}

/// Does Artboard from Group, called directly with `p`, leave the document alone (its layer is not
/// a group it can convert: a no-op, an error when no layer has that id, or a hidden or fully locked
/// nested group it refuses)? `Session::dispatch`
/// then leaves a floating selection floating: no drop and no History step (#14560).
pub(crate) fn from_group_does_nothing(s: &Session, p: &Value) -> bool {
    p.is_object() && s.active().is_some_and(|d| crate::commands::layer_param(s, p).is_ok_and(|id| group_source(&d.doc, id).is_err()))
}

/// The selected layers Artboard from Group takes in with the group `id` (#14560), bottom to top:
/// the other selections at the document root when `id` is selected, leaving out the Background.
/// A selected layer inside an unselected group stays in it. With another group selected, an
/// artboard included (not measured in the reference), it takes none in, as before.
fn selected_with_group(s: &Session, doc: &Document, id: LayerId) -> Vec<LayerId> {
    let sel = crate::layer_multi_cmds::selected(s);
    // A hidden group keeps today's behaviour: it takes none in (they would vanish with it).
    if !sel.contains(&id) || !doc.layer(id).is_some_and(|l| l.visible) {
        return Vec::new();
    }
    // Checked on the whole selection, before `top_level` drops a subgroup inside a selected layer.
    if sel.iter().any(|o| *o != id && doc.layer(*o).is_some_and(Layer::is_group)) {
        return Vec::new();
    }
    let others: Vec<LayerId> = crate::layer_multi_cmds::top_level(doc, &sel).into_iter().filter(|o| *o != id).collect();
    let others: Vec<LayerId> = others.into_iter().filter(|o| doc.layers.iter().any(|t| t.id == *o) && !doc.is_background(*o)).collect();
    let mut ordered: Vec<(Vec<usize>, LayerId)> = others.into_iter().filter_map(|o| Some((doc.path_of(o)?, o))).collect();
    ordered.sort();
    ordered.into_iter().map(|(_, o)| o).collect()
}

/// A board the size of `board`, [`GAP`] right of it at the same top; `None` past the 32-bit range
/// (computed in i64, #931).
fn right_of(board: Rect) -> Option<Rect> {
    let x0 = i32::try_from(i64::from(board.x1) + i64::from(GAP)).ok()?;
    let x1 = i32::try_from(i64::from(x0) + i64::from(board.width())).ok()?;
    Some(Rect::new(x0, board.y0, x1, board.y1))
}

/// [`layer_multi_cmds::layer_bounds`](crate::layer_multi_cmds::layer_bounds) of what shows: a
/// group unions only its visible children, so hidden layers (and a hidden group's children) don't
/// size the board Artboard from Group makes (#14553).
fn shown_children_bounds(l: &Layer) -> Option<Rect> {
    match l.children() {
        Some(children) => children.iter().filter(|c| c.visible).filter_map(shown_children_bounds).reduce(|a, b| a.union(&b)),
        None => crate::layer_multi_cmds::layer_bounds(l),
    }
}

/// The layers' union bounds, or the canvas when they have none: the board Artboard from Layers
/// makes when no size is given.
fn union_bounds<'a>(layers: impl IntoIterator<Item = &'a Layer>, canvas: Rect) -> Rect {
    layers.into_iter().filter_map(crate::layer_multi_cmds::layer_bounds).reduce(|a, b| a.union(&b)).unwrap_or(canvas)
}

/// The start of a span `len` long centred on the span `start`, `start + span`: ceil(centre -
/// len / 2), so a half pixel rounds right or down (#14568). `len == span` gives `start` back.
/// Saturates: `board_rect` refuses anything past the 32-bit coordinates.
fn centred(start: i64, span: i64, len: i64) -> i64 {
    start.saturating_mul(2).saturating_add(span).saturating_sub(len).saturating_add(1).div_euclid(2)
}

#[cfg(test)]
#[path = "artboard_cmds/from_layers_centred_tests.rs"]
mod from_layers_centred_tests;

/// What Artboard from Layers' dialog opens with, as in the reference application: the name the
/// board would get and the selected top-level layers' size (`None` without a document).
pub fn from_layers_defaults(s: &Session) -> Option<(String, [i64; 2])> {
    let d = s.active()?;
    let ids = crate::layer_multi_cmds::top_level(&d.doc, &crate::layer_multi_cmds::selected(s));
    let [_, _, w, h] = xywh(union_bounds(ids.iter().filter_map(|id| d.doc.layer(*id)), d.doc.bounds()));
    Some((next_artboard_name(&d.doc), [w, h]))
}

/// The smallest width or height Artboard from Layers takes, in pixels (#14577).
pub const FROM_LAYERS_MIN: i64 = 4;
/// The largest width or height Artboard from Layers takes, in pixels (#14577).
pub const FROM_LAYERS_MAX: i64 = 32_000;

fn artboard_from_layers(s: &mut Session, p: &Value) -> Result<Value> {
    let sel = crate::layer_multi_cmds::selected(s);
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = d.doc.bounds();
    let name = p.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).map(str::to_string);
    let cmd = "layer.new.artboardFromLayers";
    let background = background_param(p, cmd)?.unwrap_or_default();
    // `int` rounds, so a small negative (-0.4) would pass as 0, "keep the bounds".
    if ["width", "height"].iter().any(|k| p.get(*k).and_then(Value::as_f64).is_some_and(|v| v < 0.0)) {
        return Err(bad(cmd, "the artboard width and height must not be negative"));
    }
    // A size of the user's own (a post, a story…) centred on the layers, a half pixel on the
    // left or top rounding up as in the reference application (#14568); 0 or none keeps their
    // bounds on that axis (#9087). As the dialog's fields do, a size outside 4..=32000 px is
    // clamped to it (#14577).
    let mut size = [int(p, "width"), int(p, "height")].map(|v| v.filter(|v| *v != 0).map(|v| v.clamp(FROM_LAYERS_MIN, FROM_LAYERS_MAX)));
    // A preset decides the size and its name is stored on the board; none, empty or Custom stores no name.
    let preset = match p.get("preset") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(name)) if name.is_empty() || name.eq_ignore_ascii_case("custom") => String::new(),
        Some(Value::String(name)) => {
            let (canonical, w, h) =
                PRESETS.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(name)).ok_or_else(|| bad(cmd, format!("unknown preset `{name}`")))?;
            size = [Some(i64::from(*w)), Some(i64::from(*h))];
            (*canonical).to_string()
        }
        Some(_) => return Err(bad(cmd, "preset must be text")),
    };
    let (gid, rect, shift) = s.edit("New Artboard From Layers", |doc, active| {
        let ids = crate::layer_multi_cmds::top_level(doc, &sel);
        if ids.is_empty() || ids.iter().any(|id| doc.layer(*id).is_some_and(|l| l.artboard().is_some())) || boards_of(doc, &ids).len() > 1 {
            return Err(EngineError::Other("select layers that are not artboards, in at most one artboard".into()));
        }
        // Layers taken out of an artboard (#14573): the new board goes where the topmost selected layer's top-level
        // layer is, above the old board when that layer stays (Photoshop's measured stacks). Otherwise on top, as before.
        let nested = ids.iter().any(|id| doc.artboard_of(*id).is_some());
        let top_index = |doc: &photocraft_doc::Document, id: &LayerId| doc.path_of(*id).and_then(|p| p.first().copied());
        let anchor = ids.iter().filter_map(|id| top_index(doc, id)).max();
        let removed_below = |anchor: usize| ids.iter().filter(|id| doc.path_of(**id).is_some_and(|p| p.len() == 1 && p[0] < anchor)).count();
        let place = anchor.filter(|_| nested).map(|a| {
            let anchor_moves = doc.layers.get(a).is_some_and(|l| ids.contains(&l.id));
            a - removed_below(a) + usize::from(!anchor_moves)
        });
        let clips = crate::clip_group::Before::read(doc, &ids);
        let mut children = Vec::with_capacity(ids.len());
        for id in &ids {
            children.push(doc.remove(*id).ok_or(EngineError::NoLayer(*id))?);
        }
        // The layers left clipped to a base that moved into the board are released (clip groups, rule 3).
        crate::clip_group::settle(doc, &[], &clips, false);
        let [x, y, w, h] = xywh(union_bounds(&children, canvas));
        let (bw, bh) = (size[0].unwrap_or(w), size[1].unwrap_or(h));
        let rect = board_rect(cmd, [centred(x, w, bw), centred(y, h, bh), bw, bh])?;
        let mut g = Layer::group(name.unwrap_or_else(|| next_artboard_name(doc)), children);
        set_artboard(&mut g, Artboard { rect, background, preset });
        let gid = match place.filter(|i| *i <= doc.layers.len()) {
            Some(mut i) => {
                // Past the clipped layers above the slot, so their clipping mask stays whole.
                while doc.layers.get(i).is_some_and(|above| above.clipped) {
                    i += 1;
                }
                let id = g.id;
                doc.layers.insert(i, g);
                id
            }
            None => doc.insert_above(None, g),
        };
        // The moved layers now sit in the board: one clipped to a base that stayed behind is released (clip groups).
        crate::clip_group::settle(doc, &ids, &clips, false);
        crate::layer_multi_cmds::check_group_depth(doc, "Artboard from Layers")?;
        let shift = fit_canvas_by_steps(doc);
        *active = Some(gid);
        Ok((gid, rect, shift))
    })?;
    follow_shift(s, shift);
    crate::layer_multi_cmds::set_selection(s, vec![gid], Some(gid), Some(gid))?;
    // The board as stored: a board past the origin moved with the document's shift.
    let rect = s.active().and_then(|d| d.doc.layer(gid)).and_then(Layer::artboard).map_or(rect, |a| a.rect);
    Ok(json!({"layer": gid.0, "rect": [rect.x0, rect.y0, rect.width(), rect.height()]}))
}

/// Properties panel / Artboard tool: board position and size, background, preset, name.
/// Changing X/Y moves the board with its contents; changing W/H resizes it from the top left.
fn set_props(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "layer.artboard.set";
    if p.get("layers").is_some_and(|v| !v.is_null()) && ["dx", "dy"].iter().any(|key| p.get(*key).is_some_and(|v| !v.is_null())) {
        return move_several(s, p);
    }
    let move_contents = p.get("moveContents").and_then(Value::as_bool).unwrap_or(true);
    // The Artboard tool's drag and a position edit in Properties share this command (#25455).
    let step = match p.get("historyName") {
        None | Some(Value::Null) => "Edit Artboard",
        Some(v) if v == "Move" => {
            let other_edits = ["layers", "rect", "width", "height", "preset", "background", "color", "name"];
            if !move_contents || (p["x"].is_null() && p["y"].is_null()) || other_edits.iter().any(|key| p.get(*key).is_some()) {
                return Err(bad(cmd, "`historyName` \"Move\" takes only a position change with contents"));
            }
            "Move"
        }
        Some(_) => return Err(bad(cmd, "`historyName` must be \"Move\" or null")),
    };
    if p.get("layers").is_some_and(|v| !v.is_null()) {
        return set_several(s, p);
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = crate::commands::explicit_layer(s, p)?.or_else(|| active_artboard(s)).ok_or_else(|| bad(cmd, "no artboard selected"))?;
    let old = d.doc.layer(id).and_then(Layer::artboard).cloned().ok_or_else(|| bad(cmd, "the layer is not an artboard"))?;
    let preset = p.get("preset").and_then(Value::as_str).map(str::to_string);
    let mut base = xywh(old.rect);
    if let Some(name) = preset.as_deref().filter(|n| !n.is_empty()) {
        let (w, h) = preset_size(name).ok_or_else(|| bad(cmd, format!("unknown preset `{name}`")))?;
        (base[2], base[3]) = (i64::from(w), i64::from(h));
    }
    let rect = rect_param(p, base, cmd)?;
    let background = background_param(p, cmd)?;
    let name = p.get("name").and_then(Value::as_str).map(str::to_string);
    // The offset between two in-range edges can need 33 bits (#931); layers move by i32 only.
    let (dx, dy) = (i64::from(rect.x0) - i64::from(old.rect.x0), i64::from(rect.y0) - i64::from(old.rect.y0));
    let (dx, dy) = match (i32::try_from(dx), i32::try_from(dy)) {
        (Ok(dx), Ok(dy)) => (dx, dy),
        _ if !move_contents => (0, 0),
        _ => {
            return Err(bad(
                cmd,
                format!(
                    "moving the artboard with its contents by ({dx}, {dy}) is outside the 32-bit range; move it in smaller steps or pass \"moveContents\": false"
                ),
            ));
        }
    };
    if move_contents && (dx, dy) != (0, 0) {
        let l = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        check_translated_layer_bounds(l, dx, dy, true, cmd)?;
    }
    let shift = s.edit(step, |doc, _| {
        if move_contents && (dx, dy) != (0, 0) {
            let snapshot = doc.clone();
            let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            crate::commands::translate_layer(&snapshot, l, dx, dy);
            crate::vector_cmds::translate_vectors(&snapshot, l, f64::from(dx), f64::from(dy));
        }
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        if let Some(n) = name {
            l.name = n;
        }
        let a = l.artboard_mut().ok_or(EngineError::NoLayer(id))?;
        a.rect = rect;
        if let Some(b) = background {
            a.background = b;
        }
        // The size list follows the current dimensions. Only an explicit preset changes the stored name.
        if let Some(pr) = preset {
            a.preset = pr;
        }
        Ok(fit_canvas_by_steps(doc))
    })?;
    follow_shift(s, shift);
    Ok(json!({"layer": id.0, "rect": [rect.x0, rect.y0, rect.width(), rect.height()]}))
}

/// `layer.artboard.set` with `layers` and a `dx`/`dy`: every listed board moves with its contents by the same offset in
/// one "Move" step, as `set_props` moves one board, and the canvas is fitted once afterwards by whole steps of the canvas
/// the move started on (#30863). Like a single board's move it checks no Lock Position, and it redraws no smart object.
/// All boards are checked before any moves, so a board that would leave the 32-bit range refuses the whole move.
fn move_several(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "layer.artboard.set";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let ids = parse_several_ids(&d.doc, p, cmd)?;
    if let Some(key) = ["layer", "x", "y", "rect", "width", "height", "preset", "background", "color", "name", "resizeLayers"]
        .iter()
        .find(|key| p.get(**key).is_some_and(|v| !v.is_null()))
    {
        return Err(bad(cmd, format!("`{key}` does not apply to a move of `layers` by `dx`/`dy`")));
    }
    if p.get("moveContents").and_then(Value::as_bool) == Some(false) {
        return Err(bad(cmd, "a move of `layers` by `dx`/`dy` moves the contents: `moveContents` must not be false"));
    }
    if !matches!(p.get("historyName"), None | Some(Value::Null)) && p.get("historyName") != Some(&Value::String("Move".into())) {
        return Err(bad(cmd, "`historyName` must be \"Move\" or null"));
    }
    let (dx, dy) = (int_i32(cmd, p, "dx")?.unwrap_or(0), int_i32(cmd, p, "dy")?.unwrap_or(0));
    let mut rects = Vec::with_capacity(ids.len());
    for id in &ids {
        let [x, y, w, h] = xywh(d.doc.layer(*id).and_then(Layer::artboard).ok_or(EngineError::NoLayer(*id))?.rect);
        rects.push(board_rect(cmd, [x + i64::from(dx), y + i64::from(dy), w, h])?);
    }
    let shift = s.edit("Move", |doc, _| {
        for (id, rect) in ids.iter().zip(&rects) {
            if (dx, dy) != (0, 0) {
                let snapshot = doc.clone();
                let l = doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?;
                crate::commands::translate_layer(&snapshot, l, dx, dy);
                crate::vector_cmds::translate_vectors(&snapshot, l, f64::from(dx), f64::from(dy));
            }
            doc.layer_mut(*id).and_then(Layer::artboard_mut).ok_or(EngineError::NoLayer(*id))?.rect = *rect;
        }
        Ok(fit_canvas_by_steps(doc))
    })?;
    follow_shift(s, shift);
    Ok(json!({"layers": ids.iter().map(|i| i.0).collect::<Vec<_>>()}))
}

/// `layer.artboard.set` with a `layers` array: edits every listed board in one undo step,
/// "Edit Artboard" for one board and "Edit Artboards" for several (used by the options bar and
/// Properties panel, #33254, #31354). `width`, `height`, `x`, `y`, `preset`, `background`, `color`
/// and `moveContents` apply to all listed boards; omitted axes keep each board's own value. A
/// preset uses the orientation of the lowest listed board in the layer stack for all boards (its
/// own width and height when that board is square). Moving contents refuses a listed board that
/// holds another listed board that it would move. A board is listed by id, or by name as a
/// recorded step names it, with its `occurrence` when several boards share the name. `width` and
/// `height` require `resizeLayers: true`.
fn set_several(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "layer.artboard.set";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let ids = parse_several_ids(&d.doc, p, cmd)?;
    if let Some(key) = ["layer", "rect", "name"].iter().find(|key| p.get(**key).is_some_and(|v| !v.is_null())) {
        return Err(bad(cmd, format!("`{key}` does not apply to `layers`")));
    }
    let move_contents = match p.get("moveContents") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(v)) => *v,
        Some(_) => return Err(bad(cmd, "`moveContents` must be true or false")),
    };
    let background = parse_several_background(p, cmd)?;
    let coord = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => int(p, key).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a number"))),
    };
    let (px, py, width, height) = (coord("x")?, coord("y")?, coord("width")?, coord("height")?);
    let preset = match p.get("preset") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) => Some(name.clone()),
        Some(_) => return Err(bad(cmd, "`preset` must be a string")),
    };
    let preset_dims = resolve_several_preset_dims(&d.doc, &ids, preset.as_deref(), cmd)?;
    let resize = width.is_some() || height.is_some();
    let has_geometry = resize || px.is_some() || py.is_some() || preset_dims.is_some();
    if background.is_none() && !has_geometry && preset.is_none() {
        return Err(bad(cmd, "`layers` needs a `width`, `height`, `x`, `y`, `preset`, `background` or `color`"));
    }
    if resize && p.get("resizeLayers") != Some(&Value::Bool(true)) {
        return Err(bad(cmd, "a `width` or `height` with `layers` needs \"resizeLayers\": true"));
    }
    let targets = plan_several_targets(&d.doc, &ids, [px, py, width, height], preset_dims, move_contents, cmd)?;
    if move_contents {
        // Moving a board moves every board nested in it with its contents, so a listed board inside
        // a listed board that moves would shift twice, and end away from its planned rect.
        for (id, (_, dx, dy)) in ids.iter().zip(&targets) {
            let nested = d.doc.layer(*id).and_then(|l| ids.iter().find(|other| *other != id && layer_contains(l, **other)));
            if (*dx, *dy) != (0, 0)
                && let Some(inner) = nested
            {
                return Err(bad(
                    cmd,
                    format!(
                        "artboard {} holds the listed artboard {} and would move it twice; list one of them, or pass \"moveContents\": false",
                        id.0, inner.0
                    ),
                ));
            }
        }
    }
    let label = if ids.len() == 1 { "Edit Artboard" } else { "Edit Artboards" };
    let shift = s.edit(label, |doc, _| {
        let needs_move = move_contents && targets.iter().any(|(_, dx, dy)| (*dx, *dy) != (0, 0));
        let snapshot = needs_move.then(|| doc.clone());
        for (id, (rect, dx, dy)) in ids.iter().zip(&targets) {
            if let Some(snap) = &snapshot
                && (*dx, *dy) != (0, 0)
            {
                let l = doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?;
                crate::commands::translate_layer(snap, l, *dx, *dy);
                crate::vector_cmds::translate_vectors(snap, l, f64::from(*dx), f64::from(*dy));
            }
            let a = doc.layer_mut(*id).and_then(Layer::artboard_mut).ok_or(EngineError::NoLayer(*id))?;
            a.rect = *rect;
            if let Some(b) = background {
                a.background = b;
            }
            if let Some(pr) = &preset {
                a.preset.clone_from(pr);
            }
        }
        Ok(if has_geometry { fit_canvas_by_steps(doc) } else { (0, 0) })
    })?;
    follow_shift(s, shift);
    Ok(json!({"layers": ids.iter().map(|i| i.0).collect::<Vec<_>>()}))
}

/// Whether layer `id` lies anywhere below `l`.
fn layer_contains(l: &Layer, id: LayerId) -> bool {
    l.children().is_some_and(|c| c.iter().any(|ch| ch.id == id || layer_contains(ch, id)))
}

fn parse_several_ids(doc: &Document, p: &Value, cmd: &str) -> Result<Vec<LayerId>> {
    let mut ids: Vec<LayerId> = Vec::new();
    let not_a_list = || bad(cmd, "`layers` must be an array of layer ids, names or {\"name\", \"occurrence\"}");
    for v in p.get("layers").and_then(Value::as_array).ok_or_else(not_a_list)? {
        let id = match v {
            Value::String(name) => artboard_named(doc, name).ok_or_else(|| bad(cmd, format!("no artboard named \"{name}\"")))?,
            Value::Object(o) if o.len() == 2 => {
                let (name, nth) = o.get("name").and_then(Value::as_str).zip(o.get("occurrence").and_then(Value::as_u64)).ok_or_else(not_a_list)?;
                let mut same = doc.walk().into_iter().map(|(_, _, l)| l).filter(|l| l.artboard().is_some() && l.name == name);
                same.nth(usize::try_from(nth).unwrap_or(usize::MAX))
                    .map(|l| l.id)
                    .ok_or_else(|| bad(cmd, format!("no artboard named \"{name}\" with occurrence {nth}")))?
            }
            _ => LayerId(v.as_u64().ok_or_else(not_a_list)?),
        };
        doc.layer(id).and_then(Layer::artboard).ok_or_else(|| bad(cmd, format!("layer {} is not an artboard", id.0)))?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err(bad(cmd, "`layers` is empty"));
    }
    Ok(ids)
}

fn parse_several_background(p: &Value, cmd: &str) -> Result<Option<ArtboardBackground>> {
    if p.get("background").is_some_and(|v| !v.is_null() && !v.is_string()) {
        return Err(bad(cmd, "`background` must be a string"));
    }
    let is_color = match p.get("color") {
        None | Some(Value::Null) => true,
        Some(Value::String(hex)) => crate::commands::parse_hex(hex).is_some(),
        Some(Value::Array(rgb)) => rgb.len() >= 3 && rgb.iter().all(Value::is_number),
        Some(_) => false,
    };
    if !is_color {
        return Err(bad(cmd, "`color` must be \"#rrggbb\" or [r, g, b]"));
    }
    background_param(p, cmd)
}

/// Resolves a preset's dimensions for `layers`, oriented to match the lowest listed board in
/// `doc.layers` (bottom-to-top), independent of the order in `ids` (#31354). A request that lists only
/// nested boards is oriented by the first of them in the document's depth-first order.
fn resolve_several_preset_dims(doc: &Document, ids: &[LayerId], preset: Option<&str>, cmd: &str) -> Result<Option<(i64, i64)>> {
    let Some(name) = preset.filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    let (pw, ph) = preset_size(name).ok_or_else(|| bad(cmd, format!("unknown preset `{name}`")))?;
    // A listed top-level board decides first; when only imported nested boards are listed, the first of them in
    // the depth-first walk does.
    let lowest = doc
        .layers
        .iter()
        .find_map(|l| ids.contains(&l.id).then(|| l.artboard()).flatten())
        .or_else(|| doc.walk().into_iter().find_map(|(_, _, l)| ids.contains(&l.id).then(|| l.artboard()).flatten()))
        .ok_or_else(|| bad(cmd, "no artboard selected"))?;
    let (short, long) = (i64::from(pw.min(ph)), i64::from(pw.max(ph)));
    Ok(Some(match lowest.rect.width().cmp(&lowest.rect.height()) {
        std::cmp::Ordering::Greater => (long, short),
        std::cmp::Ordering::Less => (short, long),
        std::cmp::Ordering::Equal => (i64::from(pw), i64::from(ph)),
    }))
}

fn check_translated_rect(rect: Rect, dx: i32, dy: i32, cmd: &str) -> Result<()> {
    if rect.is_empty() {
        return Ok(());
    }
    let ok = i32::try_from(i64::from(rect.x0) + i64::from(dx)).is_ok()
        && i32::try_from(i64::from(rect.y0) + i64::from(dy)).is_ok()
        && i32::try_from(i64::from(rect.x1) + i64::from(dx)).is_ok()
        && i32::try_from(i64::from(rect.y1) + i64::from(dy)).is_ok();
    if !ok {
        return Err(bad(
            cmd,
            format!(
                "moving the artboard contents by ({dx}, {dy}) puts pixels outside the 32-bit range; move it in smaller steps or pass \"moveContents\": false"
            ),
        ));
    }
    Ok(())
}

fn check_layer_attachments(l: &Layer, dx: i32, dy: i32, cmd: &str) -> Result<()> {
    use photocraft_compose::bounds::content_bounds;
    if let Some(m) = &l.mask
        && m.linked
    {
        check_translated_rect(content_bounds(&m.surface), dx, dy, cmd)?;
    }
    if let Some(v) = l.video.as_ref() {
        for f in v.frames.iter().chain(v.original_frames.iter().flatten()) {
            check_translated_rect(content_bounds(f), dx, dy, cmd)?;
        }
    }
    if let Some(g) = l.generative.as_ref() {
        for v in &g.variations {
            check_translated_rect(content_bounds(v), dx, dy, cmd)?;
        }
    }
    Ok(())
}

/// Refuses a content move that would push any moved surface or nested artboard rect outside the
/// 32-bit integer range, where `Rect::translate` would saturate and drop raster pixels.
fn check_translated_layer_bounds(l: &Layer, dx: i32, dy: i32, is_root: bool, cmd: &str) -> Result<()> {
    use photocraft_compose::bounds::content_bounds;
    if (dx, dy) == (0, 0) {
        return Ok(());
    }
    check_layer_attachments(l, dx, dy, cmd)?;
    match &l.content {
        LayerContent::Raster(s) => check_translated_rect(content_bounds(s), dx, dy, cmd)?,
        LayerContent::Text(t) => {
            if let Some(c) = &t.cache {
                check_translated_rect(content_bounds(c), dx, dy, cmd)?;
            }
        }
        LayerContent::Group(g) => {
            if !is_root && let Some(a) = &g.artboard {
                check_translated_rect(a.rect, dx, dy, cmd)?;
            }
            for c in &g.children {
                check_translated_layer_bounds(c, dx, dy, false, cmd)?;
            }
        }
        LayerContent::Smart(sm) => {
            if let Some(c) = &sm.cache {
                check_translated_rect(content_bounds(c), dx, dy, cmd)?;
            }
            if let Some(m) = &sm.filter_mask {
                check_translated_rect(content_bounds(&m.surface), dx, dy, cmd)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn plan_several_targets(
    doc: &Document,
    ids: &[LayerId],
    edits: [Option<i64>; 4],
    preset_dims: Option<(i64, i64)>,
    move_contents: bool,
    cmd: &str,
) -> Result<Vec<(Rect, i32, i32)>> {
    let [px, py, width, height] = edits;
    let has_geometry = edits.iter().any(Option::is_some) || preset_dims.is_some();
    let mut targets = Vec::with_capacity(ids.len());
    for id in ids {
        let layer = doc.layer(*id).ok_or(EngineError::NoLayer(*id))?;
        let old = layer.artboard().ok_or(EngineError::NoLayer(*id))?.rect;
        let [ox, oy, ow, oh] = xywh(old);
        let (bw, bh) = preset_dims.unwrap_or((ow, oh));
        let rect = if has_geometry { board_rect(cmd, [px.unwrap_or(ox), py.unwrap_or(oy), width.unwrap_or(bw), height.unwrap_or(bh)])? } else { old };
        let (dx, dy) = (i64::from(rect.x0) - i64::from(old.x0), i64::from(rect.y0) - i64::from(old.y0));
        let (dx, dy) = match (i32::try_from(dx), i32::try_from(dy)) {
            (Ok(dx), Ok(dy)) => (dx, dy),
            _ if !move_contents => (0, 0),
            _ => {
                return Err(bad(
                    cmd,
                    format!(
                        "moving the artboard with its contents by ({dx}, {dy}) is outside the 32-bit range; move it in smaller steps or pass \"moveContents\": false"
                    ),
                ));
            }
        };
        if move_contents && (dx, dy) != (0, 0) {
            check_translated_layer_bounds(layer, dx, dy, true, cmd)?;
        }
        targets.push((rect, dx, dy));
    }
    Ok(targets)
}

/// The topmost artboard of this name, else the topmost whose name matches regardless of case. Other layers
/// of that name are passed over.
fn artboard_named(doc: &Document, name: &str) -> Option<LayerId> {
    let layers = doc.walk();
    let mut boards = layers.iter().rev().map(|(_, _, l)| l).filter(|l| l.artboard().is_some());
    boards.clone().find(|l| l.name == name).or_else(|| boards.find(|l| l.name.to_lowercase() == name.to_lowercase())).map(|l| l.id)
}

/// The Artboard tool's "+" buttons: a board the size of board `layer` on one of its sides, a
/// [`GAP`] away (further out past any board in the way), empty or (`duplicate`, the ⌥-click) a
/// copy with its contents. A board left of or above the canvas origin shifts the whole document
/// right/down so the canvas can grow to show it. One undo step.
fn add_beside(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "layer.artboard.addBeside";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = crate::commands::explicit_layer(s, p)?.or_else(|| active_artboard(s)).ok_or_else(|| bad(cmd, "no artboard selected"))?;
    let src = d.doc.layer(id).and_then(Layer::artboard).cloned().ok_or_else(|| bad(cmd, "the layer is not an artboard"))?;
    let side = p.get("side").and_then(Value::as_str).unwrap_or("right");
    let duplicate = p.get("duplicate").and_then(Value::as_bool).unwrap_or(false);
    let [x0, y0, w, h] = xywh(src.rect);
    let gap = i64::from(GAP);
    // In i64: edges ± a board and a gap can pass the i32 range (#931); `board_rect` checks.
    let (mut x, mut y) = match side {
        "right" => (x0 + w + gap, y0),
        "left" => (x0 - gap - w, y0),
        "bottom" => (x0, y0 + h + gap),
        "top" => (x0, y0 - gap - h),
        o => return Err(bad(cmd, format!("unknown side `{o}` (left|right|top|bottom)"))),
    };
    let boards: Vec<Rect> = d.doc.artboards().iter().map(|b| b.2.rect).collect();
    // Each round clears every board in the way, so one round per board settles it.
    for _ in 0..=boards.len() {
        let blocked: Vec<&Rect> =
            boards.iter().filter(|b| i64::from(b.x0) < x + w && i64::from(b.x1) > x && i64::from(b.y0) < y + h && i64::from(b.y1) > y).collect();
        if blocked.is_empty() {
            break;
        }
        match side {
            "right" => x = blocked.iter().map(|b| i64::from(b.x1)).max().unwrap_or(x) + gap,
            "left" => x = blocked.iter().map(|b| i64::from(b.x0)).min().unwrap_or(x) - gap - w,
            "bottom" => y = blocked.iter().map(|b| i64::from(b.y1)).max().unwrap_or(y) + gap,
            _ => y = blocked.iter().map(|b| i64::from(b.y0)).min().unwrap_or(y) - gap - h,
        }
    }
    let rect = board_rect(cmd, [x, y, w, h])?;
    let (dx, dy) = (i64::from(rect.x0) - i64::from(src.rect.x0), i64::from(rect.y0) - i64::from(src.rect.y0));
    let (dx, dy) = if duplicate {
        let (Ok(dx), Ok(dy)) = (i32::try_from(dx), i32::try_from(dy)) else {
            return Err(bad(cmd, format!("no room for an artboard {side} of \"{}\"", d.doc.layer(id).map_or("", |l| l.name.as_str()))));
        };
        (dx, dy)
    } else {
        (0, 0)
    };
    let label = if duplicate { "Duplicate Artboard" } else { "New Artboard" };
    let add_copy = crate::commands::layer_panel_option(s, "addCopyToCopiedLayersAndGroups", true);
    let (nid, rect, shift) = s.edit(label, |doc, active| {
        let nid = if duplicate {
            let mut copy = crate::commands::layer_copy(doc, id, add_copy)?;
            // Only the copy's board is at its place for now: the canvas fit below sees where it goes,
            // and shifts the copy's contents with the rest of the document before they move, so a
            // left or top copy near the coordinate limit keeps the pixels a shift would bring back in range.
            if let LayerContent::Group(g) = &mut copy.content
                && let Some(a) = &mut g.artboard
            {
                a.rect = rect;
            }
            doc.insert_above(Some(id), copy)
        } else {
            let mut g = Layer::group(next_artboard_name(doc), vec![]);
            set_artboard(&mut g, Artboard { rect, background: src.background, preset: src.preset.clone() });
            doc.insert_above(Some(id), g)
        };
        let shift = fit_canvas_by_steps(doc);
        if duplicate {
            // The copy's contents still sit where the original's do (shifted with it); move them now. The
            // board is already on its place as the fit left it (a shift clamps a board's edges far out), so
            // it keeps that rect instead of moving a second time.
            let fitted = doc.layer(nid).and_then(Layer::artboard).map(|a| a.rect).ok_or(EngineError::NoLayer(nid))?;
            let snapshot = doc.clone();
            let l = doc.layer_mut(nid).ok_or(EngineError::NoLayer(nid))?;
            crate::commands::translate_layer(&snapshot, l, dx, dy);
            crate::vector_cmds::translate_vectors(&snapshot, l, f64::from(dx), f64::from(dy));
            if let LayerContent::Group(g) = &mut l.content
                && let Some(a) = &mut g.artboard
            {
                a.rect = fitted;
            }
        }
        let rect = doc.layer(nid).and_then(Layer::artboard).map_or(rect, |a| a.rect);
        *active = Some(nid);
        Ok((nid, rect, shift))
    })?;
    follow_shift(s, shift);
    crate::layer_multi_cmds::set_selection(s, vec![nid], Some(nid), Some(nid))?;
    Ok(json!({"layer": nid.0, "rect": [rect.x0, rect.y0, rect.width(), rect.height()]}))
}

fn clear_artboard_guides(s: &mut Session) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = active_artboard(s).ok_or(EngineError::Other("no artboard selected".into()))?;
    let r = d.doc.layer(id).and_then(Layer::artboard).map(|a| a.rect).ok_or(EngineError::NoLayer(id))?;
    let inside_x = |x: &f64| *x > f64::from(r.x0) && *x < f64::from(r.x1);
    let inside_y = |y: &f64| *y > f64::from(r.y0) && *y < f64::from(r.y1);
    let n = d.doc.guides.vertical.iter().filter(|x| inside_x(x)).count() + d.doc.guides.horizontal.iter().filter(|y| inside_y(y)).count();
    if n == 0 {
        return Ok(json!({"cleared": 0}));
    }
    s.edit("Clear Selected Artboard Guides", |doc, _| {
        doc.guides.vertical.retain(|x| !inside_x(x));
        doc.guides.horizontal.retain(|y| !inside_y(y));
        doc.guides.prune_colors();
        Ok(())
    })?;
    Ok(json!({"cleared": n}))
}

/// One artboard as its own document: the board's size, its group moved to the origin. `None`
/// when `id` is not an artboard; an error when the board is too far from the origin to move.
pub fn artboard_document(doc: &Document, id: LayerId) -> Result<Option<Document>> {
    let Some(l) = doc.layer(id) else { return Ok(None) };
    let Some(r) = l.artboard().map(|a| a.rect) else { return Ok(None) };
    // A board starting at i32::MIN needs an offset of 2^31 to reach the origin, one past
    // i32::MAX (#931).
    let (Some(dx), Some(dy)) = (r.x0.checked_neg(), r.y0.checked_neg()) else {
        return Err(EngineError::Other(format!("artboard `{}` at ({}, {}) is too far from the origin to export", l.name, r.x0, r.y0)));
    };
    let mut group = l.clone();
    group.visible = true;
    shift_for_export(doc, &mut group, dx, dy, Some(doc.bounds()));
    let mut one = doc.clone();
    one.name = l.name.clone();
    one.size = Size::new(r.width(), r.height());
    one.layers = vec![group].into();
    one.channels.clear();
    one.selection = None;
    one.quick_mask = None;
    one.layer_comps.clear();
    one.last_applied_comp = None;
    one.layout_comp = None;
    one.last_document_state = None;
    // Paths, notes, slices and Count/Ruler marks move with the board. This also shifts
    // `one.guides`, but they are rebuilt below from the source's, so nothing moves twice.
    crate::canvas_geom::transform_doc_marks(&mut one, &Affine::translate(f64::from(dx), f64::from(dy)));
    let shift = |v: &[f64], o: i32, len: u32| v.iter().map(|g| g - f64::from(o)).filter(|g| *g > 0.0 && *g < f64::from(len)).collect::<Vec<_>>();
    one.guides.vertical = shift(&doc.guides.vertical, r.x0, r.width());
    one.guides.horizontal = shift(&doc.guides.horizontal, r.y0, r.height());
    Ok(Some(one))
}

/// Include Overlapping Areas: what the document stacks above board `id` (at `rect`) that shows on
/// it, for the board's file, in source coordinates and bottom to top:
/// - each visible artboard above it that overlaps it, as the reference application writes it into
///   the board's file: a plain group (no longer an artboard) holding its layers over a new pixel
///   layer "Background for <board>" filled with the board's background where the two boards
///   overlap. A group whose layers reach past its own board (effects, pixels outside the board,
///   adjustments) gets a hard mask to its board, which the artboard clipped them to.
/// - each visible loose layer (in no artboard) above it that changes pixels on it, as
///   [`loose_layer`] keeps it (#22400): the document composites an adjustment or fill layer over
///   all boards, or a picture laid across them, over the board too.
///
/// The artboard painted its background beneath the group and then composited the group (its
/// blend mode, opacity, effects and masks) over it. A board with any of those keeps them on a
/// group of its own inside the plain group, above the background, so they still apply to its
/// layers only and its own mask keeps its feather and Layer Mask Hides Effects setting; the plain
/// group then carries nothing but the board clip.
fn overlapping_layers(doc: &Document, id: LayerId, rect: Rect) -> Result<Vec<Layer>> {
    let above = doc.layers.iter().skip_while(|l| l.id != id).skip(1);
    let mut out = Vec::new();
    // Whether the base a clipped loose layer clips to is in the file: at first the exported board
    // itself (an artboard in the file, or a plain group where a PSD does not preserve artboards).
    // A board above never is: as a plain group over its
    // added background it would clip the layer to more than its layers.
    let mut base_kept = true;
    for l in above {
        let Some(ab) = l.artboard().cloned() else {
            out.extend(loose_layer(doc, l, rect, &mut base_kept)?);
            continue;
        };
        base_kept = false;
        if !l.visible {
            continue;
        }
        let overlap = ab.rect.intersect(&rect);
        if overlap.is_empty() {
            continue;
        }
        let mut board = l.clone();
        // The board's own shadow or glow is built from all its layers, so they stay whole.
        let fx = photocraft_compose::effects::has_effects(&board);
        if let LayerContent::Group(g) = &mut board.content {
            g.artboard = None;
            if !fx {
                cut_pixels(&mut g.children, overlap, 0);
            }
        }
        let bg = ab.background.rgba();
        let mut group = if stacks_like_its_layers(&board) {
            board
        } else {
            board.clipped = false;
            let mut plain = Layer::group(l.name.clone(), vec![board]);
            plain.label = l.label;
            plain
        };
        if let (Some(bg), Some(children)) = (bg, group.children_mut()) {
            let fmt = doc.pixel_format();
            let mut surf = Surface::new(fmt);
            surf.fill_rect(overlap, &photocraft_raster::from_rgba(&fmt, bg));
            children.insert(0, Layer::new(format!("Background for {}", l.name), LayerContent::Raster(surf)));
        }
        // With the background in place: its pixels widen what the group's layers can reach.
        let reach = photocraft_compose::change_bounds(&group, doc.bounds());
        if reach.is_none_or(|r| !ab.rect.contains_rect(&r)) {
            let mut mask = photocraft_doc::LayerMask::reveal_all();
            mask.surface = Surface::with_default(PixelFormat::GRAY8, &[0.0]);
            mask.surface.fill_rect(ab.rect, &[1.0]);
            group.mask = Some(mask);
        }
        out.push(group);
    }
    Ok(out)
}

/// Loose layer `l` (a top-level layer in no artboard, above the exported board at `board`) for
/// the board's file, its pixels cut to the board, or `None` when the file leaves it out: hidden,
/// changing nothing on the board, or clipped to a base the file leaves out. `base_kept` says
/// whether the clip base below is in the file; an unclipped layer sets it for the layers clipped
/// to it. The file is the board's size, so nothing the layer does outside the board shows there.
/// Fails when there is not enough memory to keep a fill's layout ([`keep_fill_layout`]).
fn loose_layer(doc: &Document, l: &Layer, board: Rect, base_kept: &mut bool) -> Result<Option<Layer>> {
    if l.clipped {
        // A clipped layer only ever paints inside its base; one that misses the board stays out
        // even over the exported board.
        if !*base_kept || !l.visible || photocraft_compose::change_bounds(l, board).is_some_and(|r| r.is_empty()) {
            return Ok(None);
        }
    } else {
        // `None`: an adjustment layer, or a pass-through group holding one, reaches everything
        // beneath it.
        *base_kept = l.visible && photocraft_compose::change_bounds(l, board).is_none_or(|r| !r.is_empty());
        if !*base_kept {
            return Ok(None);
        }
    }
    let mut layer = l.clone();
    cut_pixels(std::slice::from_mut(&mut layer), board, 0);
    keep_fill_layout(doc, &mut layer, board, 0)?;
    Ok(Some(layer))
}

/// A loose fill layer's gradient or pattern (in `l` or in its groups) as the document lays it
/// out: on the canvas, or on the bounds of the layer's masks there. The board's file is the
/// board's size and would lay it out again on the board, so the fill keeps its rendering over
/// `board` in source coordinates as its cache, as a fill from a PSD keeps the pixels the file
/// stored, and the cache moves with the layer ([`shift_for_export`]). A solid colour looks the
/// same in any frame, and a fill whose cache is valid keeps it.
///
/// The effects of the fill and of the groups holding it are built from its pixels around the
/// board too, so the cache also covers the reach of those effects past the board (`reach`: the
/// reach of the groups above `l`): an edge where the cache ends would otherwise give an Inner
/// Shadow or a Stroke along the board's edge, which the canvas does not have. Fails when there is
/// not enough memory for the cache, rather than writing a file that lays the fill out again.
fn keep_fill_layout(doc: &Document, l: &mut Layer, board: Rect, reach: i32) -> Result<()> {
    let reach = if photocraft_compose::effects::has_effects(l) { reach.saturating_add(photocraft_compose::effects::margin(l)) } else { reach };
    if let LayerContent::Group(g) = &mut l.content {
        for c in &mut g.children {
            keep_fill_layout(doc, c, board, reach)?;
        }
        return Ok(());
    }
    let LayerContent::Fill(f) = &l.content else { return Ok(()) };
    let f = f.clone();
    if matches!(f, photocraft_doc::Fill::Solid(_)) || l.fill_cache.as_ref().is_some_and(|c| c.fill == f) {
        return Ok(());
    }
    let canvas = doc.bounds();
    // Past the canvas only as far as the effects reach: the compositor renders the fill there
    // for them, while the canvas itself shows nothing past its edge.
    let r = board.inflate(reach).intersect(&canvas.inflate(reach));
    let frame = photocraft_compose::fill_frame(l, canvas);
    // A CMYK document's colours are separated through its own profile, as the compositor reads the
    // cache back; the built-in profile would shift the colours of a document tagged with another.
    let space = photocraft_compose::cmyk_space(doc);
    let surface = photocraft_color::convert::with_cmyk_space(space.as_ref(), || -> Result<Surface> {
        let fmt = doc.pixel_format();
        let mut s = Surface::new(fmt);
        // A board wholly off the canvas gets an empty cache all the same: without one the
        // compositor would lay the fill out again on the board.
        if r.is_empty() {
            return Ok(s);
        }
        let no_memory = |e: &dyn std::fmt::Display| {
            EngineError::Other(format!("not enough memory to keep the layout of fill layer “{}” in an artboard's file ({e}); no file was written", l.name))
        };
        // Native CMYK samples, as the compositor and a PSD save render a CMYK document's fill
        // (`render_cmyk_fill`), written with the same fallible write as the other fills.
        let cmyk = if doc.mode == ColorMode::Cmyk {
            photocraft_compose::gradient_fill::try_render_cmyk_gradient(&f, r, frame, doc.depth).map_err(|e| no_memory(&e))?
        } else {
            None
        };
        let (vals, prune): (Vec<f32>, bool) = match cmyk {
            Some(px) => (flatten(px.iter().flatten().copied(), px.len() * 5).map_err(|e| no_memory(&e))?, true),
            None => {
                let px = match &f {
                    // Dithered to the document's depth, as the compositor renders it.
                    photocraft_doc::Fill::Gradient { .. } => {
                        photocraft_compose::gradient_fill::try_render_quantized(&f, r, frame, photocraft_compose::adjustment_quantum(doc.depth))
                            .map_err(|e| no_memory(&e))?
                    }
                    _ => pattern_pixels(doc, l, &f, r).map_err(|e| no_memory(&e))?,
                };
                (flatten(px.iter().flat_map(|p| photocraft_raster::from_rgba(&fmt, *p)), px.len() * fmt.channels()).map_err(|e| no_memory(&e))?, false)
            }
        };
        s.try_write_region(r, &vals).map_err(|e| no_memory(&e))?;
        if prune {
            s.prune();
        }
        Ok(s)
    })?;
    l.fill_cache = Some(photocraft_doc::FillCache { fill: f, surface });
    Ok(())
}

/// Pattern fill `f` of layer `l` over `r` (row-major RGBA), laid out as the document lays it out
/// (on the canvas, as a PSD save stores a fill layer's pixels), rendered over `r` alone. Fails
/// when the pixels cannot be allocated.
fn pattern_pixels(doc: &Document, l: &Layer, f: &photocraft_doc::Fill, r: Rect) -> std::result::Result<Vec<[f32; 4]>, photocraft_raster::AllocationError> {
    let space = photocraft_compose::pattern::PatternSpace::of_pixels(doc);
    Ok(photocraft_compose::try_render_fill_content_over(l, f, r, doc.bounds(), &doc.patterns, space)?.into_px())
}

/// The samples `it` yields (`len` of them) in one fallibly allocated vector.
fn flatten(it: impl Iterator<Item = f32>, len: usize) -> std::result::Result<Vec<f32>, std::collections::TryReserveError> {
    let mut v = Vec::new();
    v.try_reserve_exact(len)?;
    v.extend(it);
    Ok(v)
}

/// Moves layer `l` of `doc` by whole pixels into a board's file, where the whole canvas moves:
/// what the Move tool moves ([`crate::commands::translate_layer`],
/// [`crate::vector_cmds::translate_vectors`]), and what stays put there because it is in
/// document coordinates: masks whose link is off and fill layers' cached rendering, in groups too.
/// Each shape keeps the pixels it had, moved with it ([`keep_shape_pixels`], which says what
/// `canvas` is).
fn shift_for_export(doc: &Document, l: &mut Layer, dx: i32, dy: i32, canvas: Option<Rect>) {
    let old = l.clone();
    crate::commands::translate_layer(doc, l, dx, dy);
    crate::vector_cmds::translate_vectors(doc, l, f64::from(dx), f64::from(dy));
    shift_unmoved(l, dx, dy);
    keep_shape_pixels(canvas, &old, l, dx, dy);
}

/// The part of [`shift_for_export`] the Move tool leaves in place.
fn shift_unmoved(l: &mut Layer, dx: i32, dy: i32) {
    if let Some(m) = &mut l.mask
        && !m.linked
    {
        m.surface = crate::layer_multi_cmds::shift_surface(&m.surface, dx, dy);
    }
    if let Some(vm) = &mut l.vector_mask
        && !vm.linked
    {
        vm.path = vm.path.transform(&Affine::translate(f64::from(dx), f64::from(dy)));
    }
    if let Some(fc) = &mut l.fill_cache {
        fc.surface = crate::layer_multi_cmds::shift_surface(&fc.surface, dx, dy);
    }
    if let LayerContent::Group(g) = &mut l.content {
        for c in &mut g.children {
            shift_unmoved(c, dx, dy);
        }
    }
}

/// Whether artboard `board` (already a plain group) composites over its background exactly as
/// its layers stacked over that background in one pass-through group do: pass-through (a Normal
/// group renders its layers on their own first, so a Multiply or Screen layer in it never blends
/// with the background), and no effects, masks, opacity, Blend If or other blending options of
/// its own, nor a mask the board clip would replace.
fn stacks_like_its_layers(board: &Layer) -> bool {
    board.blend == photocraft_color::BlendMode::PassThrough
        && board.opacity >= 1.0
        && board.fill_opacity >= 1.0
        && board.mask.is_none()
        && board.vector_mask.is_none()
        && board.frame.is_none()
        && board.excluded_channels == 0
        && board.blend_if == photocraft_doc::BlendIf::default()
        && board.advanced == photocraft_doc::AdvancedBlending::default()
        && !photocraft_compose::effects::has_effects(board)
}

/// Cuts the pixel layers in `layers` (and in groups inside them, `depth` levels down so far) to
/// `keep`, as the reference application cuts an overlapping board's layers to the file. Layers
/// whose pixels can't be cut stay whole; the group's mask still hides what lies past its board.
/// A layer with effects, or inside a group with effects, stays whole too: pixels outside `keep`
/// can cast a shadow or glow into it.
fn cut_pixels(layers: &mut [Layer], keep: Rect, depth: usize) {
    const MAX_DEPTH: usize = 64;
    for l in layers {
        if photocraft_compose::effects::has_effects(l) {
            continue;
        }
        match &mut l.content {
            LayerContent::Group(g) if depth < MAX_DEPTH => cut_pixels(&mut g.children, keep, depth + 1),
            LayerContent::Raster(surf) => {
                let r = surf.content_bounds().intersect(&keep);
                let mut cut = Surface::with_default(surf.format(), &surf.default_pixel());
                if !r.is_empty() {
                    let Ok(px) = surf.try_read_region(r) else { continue };
                    if cut.try_write_region(r, &px).is_err() {
                        continue;
                    }
                }
                *surf = cut;
            }
            _ => {}
        }
    }
}

/// [`artboard_document`] for each chosen board, all built before any file is written so a
/// board that can't be exported fails the export without leaving a partial set behind. With
/// `overlapping`, each file also holds the boards and loose layers above that show on it
/// ([`overlapping_layers`]).
fn chosen_documents(doc: &Document, p: &Value, overlapping: bool) -> Result<Vec<Document>> {
    Ok(chosen_board_documents(doc, p, overlapping)?.into_iter().map(|(_, one)| one).collect())
}

/// [`chosen_documents`], each with the id of the board it was built from.
fn chosen_board_documents(doc: &Document, p: &Value, overlapping: bool) -> Result<Vec<(LayerId, Document)>> {
    let mut out = Vec::new();
    for id in chosen_artboards(doc, p) {
        let Some(mut one) = artboard_document(doc, id)? else { continue };
        if overlapping && let Some(r) = doc.layer(id).and_then(|l| l.artboard()).map(|a| a.rect) {
            // `artboard_document` has checked that the board's origin negates.
            let (dx, dy) = (r.x0.saturating_neg(), r.y0.saturating_neg());
            for mut group in overlapping_layers(doc, id, r)? {
                shift_for_export(doc, &mut group, dx, dy, Some(doc.bounds()));
                one.layers.push(group);
            }
        }
        out.push((id, one));
    }
    Ok(out)
}

/// `"content"`: `"overlapping"` (Include Overlapping Areas, the default) or `"artboard"` (Artboard
/// Content Only).
fn overlapping_param(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("content") {
        None | Some(Value::Null) => Ok(true),
        Some(v) => match v.as_str() {
            Some("overlapping") => Ok(true),
            Some("artboard") => Ok(false),
            _ => Err(bad(cmd, format!("`content` must be \"overlapping\" or \"artboard\", not {v}"))),
        },
    }
}

/// The artboards an export covers: `"artboards": [ids]`, else all, top of the Layers panel first.
fn chosen_artboards(doc: &Document, p: &Value) -> Vec<LayerId> {
    let all: Vec<LayerId> = doc.artboards().into_iter().rev().map(|b| b.0).collect();
    match p.get("artboards") {
        Some(Value::Array(a)) => {
            let want: Vec<u64> = a.iter().filter_map(Value::as_u64).collect();
            all.into_iter().filter(|id| want.contains(&id.0)).collect()
        }
        _ => all,
    }
}

/// Artboards to Files' Include Artboard Name and its Name Options (#13637).
struct NameBorder {
    /// `{"font", "fontStyle", "size", "color"}` for [`crate::type_cmds::apply_char_props`].
    style: Value,
    /// The Canvas Extension colour, sRGB with alpha.
    extension: [f32; 4],
}

/// Photoshop's largest type size, in points.
const NAME_SIZE_MAX_PT: f64 = 1296.0;

/// The Name Options of `file.export.artboardsToFiles`, or `None` with `includeName` off. A size
/// that is not a positive number fails the export, as in Photoshop ("the initial bounding
/// rectangle is empty"), before any file is written.
fn name_border_param(p: &Value, cmd: &str) -> Result<Option<NameBorder>> {
    if !p.get("includeName").and_then(Value::as_bool).unwrap_or(false) {
        return Ok(None);
    }
    // The dialog's Size field takes any text, so a numeric string counts as its number.
    let size = match p.get("fontSize") {
        None | Some(Value::Null) => Some(12.0),
        Some(Value::String(t)) => t.trim().parse::<f64>().ok(),
        Some(v) => v.as_f64(),
    };
    let Some(size) = size.filter(|v| v.is_finite() && *v > 0.0) else {
        return Err(bad(cmd, "the artboard name size must be a positive number of points"));
    };
    let font = p.get("font").and_then(Value::as_str).filter(|f| !f.trim().is_empty()).unwrap_or("Arial");
    let font_style = p.get("fontStyle").and_then(Value::as_str).filter(|f| !f.trim().is_empty()).unwrap_or("Regular");
    let white = [1.0, 1.0, 1.0, 1.0];
    let extension = match p.get("extension") {
        None | Some(Value::Null) => white,
        Some(Value::String(c)) if c.eq_ignore_ascii_case("white") => white,
        Some(Value::String(c)) if c.eq_ignore_ascii_case("black") => [0.0, 0.0, 0.0, 1.0],
        // The dialog's Other...: the colour picked in its swatch.
        Some(Value::String(c)) if c.eq_ignore_ascii_case("other") => color_param(cmd, p, "extensionColor", white)?,
        Some(Value::String(c)) => parse_hex(c).ok_or_else(|| bad(cmd, "`extension` must be \"white\", \"black\", \"#rrggbb\" or [r, g, b]"))?,
        Some(_) => color_param(cmd, p, "extension", white)?,
    };
    let text = color_param(cmd, p, "textColor", [0.0, 0.0, 0.0, 1.0])?.map(|c| c.clamp(0.0, 1.0));
    let style = json!({"font": font, "fontStyle": font_style, "size": size.min(NAME_SIZE_MAX_PT), "color": text});
    Ok(Some(NameBorder { style, extension: extension.map(|c| c.clamp(0.0, 1.0)) }))
}

/// The width of the name border on each side: a twentieth of width plus height, rounded. This
/// gives exactly Photoshop's measured borders: 18 px for 200 x 150, 20 for 200 x 200 and 60 for
/// 800 x 400.
fn name_border_width(w: u32, h: u32) -> u32 {
    ((f64::from(w) + f64::from(h)) / 20.0).round() as u32
}

/// Part of [`shift_for_export`] by whole pixels: each shape in `l` keeps the pixels it had (`old`,
/// the layer before the move), moved with it. The move renders a shape that reaches the edge of
/// the canvas again over the canvas it came from: into a board's file, a gradient laid out on the
/// canvas would then start again at the file's edge, and within the file (the name border) the
/// shape would be cut at the file's old size, cutting off the part of a loose shape (#22400) or of
/// the board's own shape that the larger file shows.
///
/// On the move out of the source document, `canvas` is the source canvas the pixels were rendered
/// against, and only a shape whose path (and stroke) lay within it keeps them: they are whole. A
/// shape reaching past it, or wholly off it (a board past the canvas edge), has a render cut at the
/// canvas or empty, so the render the move made stays. On a later move within the board's file
/// (the name border) `canvas` is `None` and every shape keeps the pixels the first move gave it:
/// the file's old size is not what they were rendered against.
fn keep_shape_pixels(canvas: Option<Rect>, old: &Layer, l: &mut Layer, dx: i32, dy: i32) {
    match (&old.content, &mut l.content) {
        (LayerContent::Shape(was), LayerContent::Shape(sh)) => {
            let pad = was.stroke.as_ref().filter(|s| s.opacity > 0.0).map_or(0.0, |s| f64::from(s.width.ceil()));
            let whole = canvas.is_none_or(|canvas| {
                was.path.control_bounds().is_some_and(|(x0, y0, x1, y1)| {
                    (x0 - pad) >= f64::from(canvas.x0)
                        && (y0 - pad) >= f64::from(canvas.y0)
                        && (x1 + pad) <= f64::from(canvas.x1)
                        && (y1 + pad) <= f64::from(canvas.y1)
                })
            });
            if let Some(c) = was.cache.as_ref().filter(|_| whole) {
                sh.cache = Some(crate::layer_multi_cmds::shift_surface(c, dx, dy));
            }
        }
        (LayerContent::Group(was), LayerContent::Group(g)) => {
            for (o, c) in was.children.iter().zip(g.children.iter_mut()) {
                keep_shape_pixels(canvas, o, c, dx, dy);
            }
        }
        _ => {}
    }
}

/// Include Artboard Name: extends `one` on all four sides by [`name_border_width`], fills the new
/// border with the Canvas Extension colour (a layer above the board's, which covers only the border)
/// and draws the board's name in the top border, its ink left-aligned with the board's left edge
/// and centred in the border's height.
fn add_name_border(one: &mut Document, o: &NameBorder, cmd: &str) -> Result<()> {
    let (w, h) = (one.size.width, one.size.height);
    let b = name_border_width(w, h);
    let grown = |len: u32| b.checked_mul(2).and_then(|d| len.checked_add(d)).and_then(|n| i32::try_from(n).ok().map(|i| (n, i)));
    let (Some((nw, nwi)), Some((nh, nhi)), Ok(bi)) = (grown(w), grown(h), i32::try_from(b)) else {
        return Err(bad(cmd, format!("artboard `{}` is too large to add a name border", one.name)));
    };
    let before = one.clone();
    for l in &mut one.layers {
        shift_for_export(&before, l, bi, bi, None);
    }
    crate::canvas_geom::transform_doc_marks(one, &Affine::translate(f64::from(bi), f64::from(bi)));
    one.size = Size::new(nw, nh);
    let fmt = one.pixel_format();
    let mut ring = Layer::raster("Canvas Extension", fmt);
    if let Some(surf) = ring.surface_mut() {
        let px = photocraft_raster::from_rgba(&fmt, o.extension);
        let (x1, y1) = (nwi - bi, nhi - bi);
        for r in [Rect::new(0, 0, nwi, bi), Rect::new(0, y1, nwi, nhi), Rect::new(0, bi, bi, y1), Rect::new(x1, bi, nwi, y1)] {
            if !r.is_empty() {
                surf.fill_rect(r, &px);
            }
        }
    }
    // The border is the Canvas Extension colour alone. The ring sits above the board's layers, not
    // beneath them, so a loose adjustment or fill layer over the board (#22400), which reaches past
    // it, cannot tint the border; where the colour is not opaque the ring cannot hide them, so
    // they are clipped to the board in a group of their own (the file is flat).
    if o.extension[3] < 1.0 {
        let mut clip = Layer::group(one.name.clone(), std::mem::take(&mut *one.layers));
        let mut mask = photocraft_doc::LayerMask::reveal_all();
        mask.surface = Surface::with_default(PixelFormat::GRAY8, &[0.0]);
        mask.surface.fill_rect(Rect::new(bi, bi, nwi - bi, nhi - bi), &[1.0]);
        clip.mask = Some(mask);
        one.layers = vec![clip].into();
    }
    one.layers.push(ring);
    let mut style = photocraft_doc::text::CharStyle::default();
    crate::type_cmds::apply_char_props(&mut style, &o.style);
    let mut t = photocraft_doc::TextLayer { text: one.name.clone(), ..Default::default() };
    t.runs = vec![photocraft_doc::text::TextRun { len: t.text.len(), style }];
    t.sync_summary();
    let dpi = one.resolution_dpi;
    let layout = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).layout(&t, dpi);
    if let Some([x0, y0, _, y1]) = photocraft_text::render::ink_bounds(&layout) {
        let (dx, dy) = ((f64::from(bi) - x0).round(), (f64::from(bi) / 2.0 - (y0 + y1) / 2.0).round());
        if dx.is_finite() && dy.is_finite() {
            t.transform = Affine::translate(dx, dy);
            crate::type_cmds::refresh_at(dpi, fmt, &mut t);
            // Only the top border takes the name: ink of a size taller than the border is cut
            // there, never drawn over the board (the file is flat, so the type need not stay
            // editable).
            if let Some(cache) = &t.cache {
                let r = cache.content_bounds().intersect(&Rect::new(0, 0, nwi, bi));
                if !r.is_empty() {
                    let px = cache.try_read_region(r).map_err(|e| bad(cmd, e.to_string()))?;
                    let mut clipped = Surface::new(cache.format());
                    clipped.write_region(r, &px);
                    one.layers.push(Layer::new(t.text.clone(), LayerContent::Raster(clipped)));
                }
            }
        }
    }
    Ok(())
}

/// File types Include Artboard Name leaves as they are: what it does there is not measured.
fn keeps_layers(format: &str) -> bool {
    matches!(format, "psd" | "psb" | "pdf" | "pcraft")
}

/// What an Artboards to Files `format` writes (the dialog's File Type list).
enum FileType {
    /// One file per board through the format's encoder, with this extension.
    Save(String),
    /// One indexed (palette) PNG per board, as PNG-8.
    Png8,
    /// One truecolour PNG per board, as PNG-24: a Grayscale or other non-RGB board becomes RGB.
    Png24,
    /// One multi-page PDF, a page per board, bottom artboard first.
    Pdf,
}

impl FileType {
    /// Any other token is an extension for the encoder to pick by. It must be one plain extension:
    /// `unknown.png` would name `<board>.unknown.png` and write a PNG, and a `/` would leave `dir`.
    fn of(format: &str, cmd: &str) -> Result<Self> {
        Ok(match format {
            "png8" | "png-8" => FileType::Png8,
            "png24" | "png-24" => FileType::Png24,
            "targa" => FileType::Save("tga".into()),
            "pdf" => FileType::Pdf,
            ext if !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric()) => FileType::Save(ext.into()),
            other => return Err(bad(cmd, format!("unknown file type `{other}`"))),
        })
    }
}

/// The formats Include Background in Export leaves the fill out of: those that keep transparency.
const TRANSPARENT_FORMATS: &[&str] = &["png", "tif", "tiff", "webp"];

/// Whether Artboards to Files keeps the boards' fill: yes unless `"includeBackground": false` asks
/// otherwise for PNG (PNG-24 included), TIFF or WebP. PSD, PNG-8, PDF and the formats without
/// alpha (JPEG, BMP, Targa) keep today's file, as #13631 asks: the reference application was not
/// measured there. [`drop_white_fill`] then leaves out only what was measured.
fn includes_background(p: &Value, file_type: &FileType) -> bool {
    let keeps_alpha = match file_type {
        FileType::Png24 => true,
        FileType::Save(ext) => TRANSPARENT_FORMATS.contains(&ext.as_str()),
        FileType::Png8 | FileType::Pdf => false,
    };
    p.get("includeBackground").and_then(Value::as_bool).unwrap_or(true) || !keeps_alpha
}

/// Formats whose file names Artboards to Files writes with a `-` for each space, as the reference
/// application does for PNG (and, per #13633, JPEG, BMP, Targa and TIFF). PSD keeps its spaces,
/// as do the formats the reference application was not measured with.
const HYPHENATED_FORMATS: &[&str] = &["png", "jpg", "jpeg", "bmp", "tga", "tif", "tiff"];

/// The file names (without extension) Artboards to Files writes for `names`, in export order:
/// `<prefix><artboard name>` with no separator or index between them, [`sanitize`]d as a whole,
/// and with each space turned into `-` when `hyphenate`.
///
/// A name equal to an earlier one ignoring letter case ([`collision_key`]), or equal once
/// sanitized, gets the first `-2`, `-3`… that no other board's own name and no earlier suffix
/// takes. Every board still gets a file of its own on case-insensitive file systems (#6613), and
/// the first board of a name, like every board whose name is unique, keeps the plain name.
fn artboard_file_stems(prefix: &str, names: &[&str], hyphenate: bool) -> Vec<String> {
    let plain: Vec<String> = names
        .iter()
        .map(|name| {
            let stem = sanitize(&format!("{prefix}{name}"));
            if hyphenate { stem.replace(' ', "-") } else { stem }
        })
        .collect();
    let mut taken: HashSet<String> = plain.iter().map(|stem| collision_key(stem)).collect();
    let mut seen = HashSet::new();
    plain
        .into_iter()
        .map(|stem| {
            if seen.insert(collision_key(&stem)) {
                return stem;
            }
            let mut n = 2u64;
            loop {
                let candidate = format!("{stem}-{n}");
                if taken.insert(collision_key(&candidate)) {
                    break candidate;
                }
                n += 1;
            }
        })
        .collect()
}

/// The key two file names are compared by to decide whether a case-insensitive file system would
/// take them for one file: lower case, then upper case. Upper case alone misses the Kelvin sign
/// `K`, which macOS folds into `K`; lower case alone misses `σ` and `ς`, which NTFS both reads as
/// `Σ`. Merging a few names a file system would keep apart only costs a `-2` suffix.
fn collision_key(stem: &str) -> String {
    stem.to_lowercase().to_uppercase()
}

/// File › Export › Artboards to Files: one `<prefix><artboard name>.<format>` per board, named by
/// [`artboard_file_stems`] (`abfiles-testRed-Board.png`, `abfiles-testRed Board.psd`), or for PDF one
/// `<prefix>.pdf`.
fn artboards_to_files(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export.artboardsToFiles";
    let dir = str_param(p, "dir", cmd).or_else(|_| str_param(p, "output", cmd))?.to_string();
    let format = p.get("format").and_then(Value::as_str).unwrap_or("png").trim_start_matches('.').to_ascii_lowercase();
    let (save, board) = export_options::parse(s, p, cmd)?;
    let border = name_border_param(p, cmd)?.filter(|_| !keeps_layers(&format));
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let prefix = p.get("prefix").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| stem(&d.doc.name));
    let overlapping = overlapping_param(p, cmd)?;
    let doc = d.doc.clone();
    let guard = ScratchGuard::new(&doc)?;
    let mut boards = chosen_documents(&doc, p, overlapping)?;
    if boards.is_empty() {
        return Err(bad(cmd, "no matching artboards"));
    }
    let file_type = FileType::of(&format, cmd)?;
    // Include Background in Export unticked (#13631): each board's white fill is left out of the
    // files that keep transparency, before the name border extends the canvas.
    if !includes_background(p, &file_type) {
        for one in &mut boards {
            drop_white_fill(one);
        }
    }
    if let Some(o) = &border {
        for one in &mut boards {
            add_name_border(one, o, cmd)?;
        }
    }
    let truecolour = matches!(file_type, FileType::Png24);
    let ext = match file_type {
        FileType::Pdf => {
            // The reference application's Multi-Page Document: the bottom artboard is page 1, and
            // each page is the board's pixel size at 72 ppi.
            let mut pages = Vec::new();
            for one in boards.iter().rev() {
                pages.push((one.size.width, one.size.height, 72.0, jpeg_page(one, save.quality.or(Some(10.0)), cmd)?));
            }
            let name = if prefix.is_empty() { stem(&doc.name) } else { prefix };
            let path = join(&dir, &format!("{}.pdf", sanitize(&name)));
            guard.check()?;
            write_file(&path, &raster_pdf(&pages))?;
            return Ok(json!({"files": [path], "warnings": []}));
        }
        FileType::Png8 => None,
        FileType::Png24 => Some("png".to_string()),
        FileType::Save(ext) => Some(ext),
    };
    let extension = ext.as_deref().unwrap_or("png");
    let names: Vec<&str> = boards.iter().map(|one| one.name.as_str()).collect();
    let stems = artboard_file_stems(&prefix, &names, HYPHENATED_FORMATS.contains(&extension));
    let mut files = Vec::new();
    let mut warnings = Vec::new();
    for (mut one, name) in boards.into_iter().zip(stems) {
        // Export Options of the file type (#13636): PNG-8 and PNG-24 take PNG's.
        board.apply(&mut one, extension);
        let path = join(&dir, &format!("{name}.{extension}"));
        let (bytes, warned) = match &ext {
            Some(_) if truecolour && one.mode != ColorMode::Rgb => encode(&rgb_copy(&one)?, &path, save.clone())?,
            Some(_) => encode(&one, &path, save.clone())?,
            // The PNG-8 writer does not interlace; say so, as the palette PNG path of a save does.
            None if save.png_interlaced == Some(true) => {
                (png8(&one, false, cmd)?, vec!["written without interlacing: the PNG-8 exporter does not interlace".to_owned()])
            }
            None => (png8(&one, false, cmd)?, Vec::new()),
        };
        guard.check()?;
        write_file(&path, &bytes)?;
        warnings.extend(warned.into_iter().map(|w| format!("{name}.{extension}: {w}")));
        files.push(path);
    }
    Ok(json!({"files": files, "warnings": warnings}))
}

/// The scratch state an export starts from. Building artboards copies their pixels (and the
/// PNG-8 and PDF paths flatten them), as Render Video's PNG frames are flattened and a Generate
/// Image Assets asset is built from a copy (#15259), before the encoder's own scratch check sees
/// them, and a tile that fails to read gives placeholder pixels: [`ScratchGuard::check`] refuses
/// them before a file is written, as the export pipeline does for a document it reads itself.
pub(crate) struct ScratchGuard<'a> {
    doc: &'a Document,
    generation: u64,
}

impl<'a> ScratchGuard<'a> {
    pub(crate) fn new(doc: &'a Document) -> Result<Self> {
        photocraft_compose::discard_unreadable_pixel_caches();
        doc.scratch_health().map_err(EngineError::Other)?;
        Ok(Self { doc, generation: photocraft_raster::spill::read_error_generation() })
    }

    /// An error when a scratch read failed since [`ScratchGuard::new`], or the document's own
    /// pixels are unreadable.
    pub(crate) fn check(&self) -> Result<()> {
        photocraft_raster::spill::check_since(self.generation).and_then(|()| self.doc.scratch_health()).map_err(EngineError::Other)
    }
}

/// `one` as an indexed PNG: Generate Assets' PNG-8 (selective palette, no dither, transparency kept).
/// With `embed_icc` the pixels stay in the document's colours and the file holds their profile, as a PNG-24 does; without,
/// they are converted to sRGB and the file holds none.
fn png8(one: &Document, embed_icc: bool, cmd: &str) -> Result<Vec<u8>> {
    use crate::web_cmds::{WebFormat, WebMetadata, WebSettings, optimize, web_document};
    let st = WebSettings {
        format: WebFormat::Png8,
        dither: photocraft_algo::quantize::Dither::None,
        matte: None,
        metadata: WebMetadata::None,
        embed_icc,
        convert_to_srgb: !embed_icc,
        ..WebSettings::default()
    };
    crate::file_cmds::check_flattenable(one, cmd)?;
    let (wdoc, _, _) = web_document(one, &json!({}), &st)?;
    let buf = photocraft_compose::flatten(&wdoc);
    let icc = embed_icc.then(|| crate::color_cmds::composite_profile(&wdoc).to_bytes());
    Ok(optimize(&buf.px, wdoc.size.width as usize, wdoc.bounds(), &st, icc.as_ref().map(|b| b.as_slice()), None, None, wdoc.resolution_dpi, false)?.bytes)
}

/// Writes `one` to `path` as an indexed PNG (PNG-8), as Layer Comps to Files' PNG-8 type does, with the profile of its
/// colours when `embed_icc`.
pub fn write_png8(one: &Document, path: &str, embed_icc: bool, cmd: &str) -> Result<()> {
    // The flatten here happens outside the checked export pipeline: a tile that fails to read gives
    // placeholder pixels, so refuse before a damaged file is written.
    let guard = ScratchGuard::new(one)?;
    let bytes = png8(one, embed_icc, cmd)?;
    guard.check()?;
    write_file(path, &bytes)
}

/// Writes `one` to `path` as a one-page PDF whose page is `one` flattened over white as a JPEG of `quality` (0-12), at
/// the document's resolution, as Layer Comps to Files' PDF type with JPEG encoding does (#13949). With
/// `embed_icc` the page keeps the document's colours and the PDF holds their profile (ICCBased). Without, the page is
/// untagged DeviceRGB, which viewers read as sRGB: a tagged document's colours are converted to sRGB first. A Duotone
/// document's page shows its inks, written as RGB as the flat exporter writes it; the returned warnings say so.
/// The page is one 8-bit RGB page: Layer Comps to Files sends a CMYK, Grayscale or Multichannel document, and an RGB one
/// with artboards, to the PDF writer instead.
pub fn write_jpeg_pdf(one: &Document, path: &str, quality: f64, embed_icc: bool, cmd: &str) -> Result<Vec<String>> {
    let guard = ScratchGuard::new(one)?;
    let save = SaveOpts { quality: Some(quality), embed_icc: Some(false), ..SaveOpts::default() };
    let mut warnings = Vec::new();
    // The grey samples of a Duotone document take their ink colours from a display adjustment (the gray profile can't
    // add them back), so the page is flattened from an RGB copy that has it.
    let shown = crate::mode_cmds::display_document(one).map(|mut shown| {
        warnings.push(format!("Duotone ({} inks) written as RGB", one.duotone.as_ref().map_or(0, |d| d.inks.len())));
        shown.mode = ColorMode::Rgb;
        shown.icc_profile = None;
        shown.duotone = None;
        shown
    });
    let source = shown.as_ref().unwrap_or(one);
    let colours = if embed_icc { PageColours::Jpeg } else { PageColours::Srgb };
    let page = jpeg_page_masked(source, save, colours, false, cmd)?.0;
    let icc = embed_icc.then(|| {
        let profile = crate::color_cmds::composite_profile(source);
        (profile.to_bytes(), profile.version)
    });
    guard.check()?;
    let page = (one.size.width, one.size.height, one.resolution_dpi, page, None);
    write_file(path, &raster_pdf_masked(&[page], icc.as_ref().map(|(bytes, version)| PdfRgbProfile { bytes: bytes.as_slice(), version: *version })))?;
    Ok(warnings)
}

/// Writes `one` to `path` as a truecolour PNG (PNG-24): a Grayscale or other non-RGB document becomes RGB first, as
/// Layer Comps to Files' PNG-24 type does. Returns the encoder's warnings (a PNG too big to interlace, for one).
pub fn write_png24(one: &Document, path: &str, save: SaveOpts) -> Result<Vec<String>> {
    let (bytes, warnings) = if one.mode == ColorMode::Rgb { encode(one, path, save)? } else { encode(&rgb_copy(one)?, path, save)? };
    write_file(path, &bytes)?;
    Ok(warnings)
}

/// `one` converted to RGB (its depth, layers and transparency kept), for a truecolour file.
fn rgb_copy(one: &Document) -> Result<Document> {
    use crate::web_cmds::{WebSettings, web_document};
    Ok(web_document(one, &json!({}), &WebSettings { convert_to_srgb: false, ..WebSettings::default() })?.0)
}

/// `one` flattened over white as a JPEG, for a PDF page. A board past the compositor's render
/// limit is refused before it is flattened (the flatten would be empty).
fn jpeg_page(one: &Document, quality: Option<f64>, cmd: &str) -> Result<Vec<u8>> {
    Ok(jpeg_page_masked(one, quality.into(), PageColours::Jpeg, false, cmd)?.0)
}

/// What [`jpeg_page_masked`] writes and in which colours.
#[derive(Clone, Copy, PartialEq)]
enum PageColours {
    /// A JPEG of the composite's samples as they are.
    Jpeg,
    /// The page's exact 8-bit RGB samples as a zlib stream (#13651).
    Zip,
    /// A JPEG of the composite converted to sRGB from a tagged document's profile; an untagged document's samples are
    /// written as they are (Layer Comps to Files, #13949).
    Srgb,
}

/// [`jpeg_page`], or the page as `colours` asks, and, when `masked`, the page's [`soft_mask`] taken from the composite
/// before it goes over white.
fn jpeg_page_masked(one: &Document, save: crate::file_cmds::SaveOpts, colours: PageColours, masked: bool, cmd: &str) -> Result<(Vec<u8>, Option<Vec<u8>>)> {
    crate::file_cmds::check_flattenable(one, cmd)?;
    let composite = photocraft_compose::flatten(one);
    let mask = if masked { soft_mask(&composite.px)? } else { None };
    let mut buf = composite.over_background([1.0, 1.0, 1.0]);
    if colours == PageColours::Srgb {
        page_to_srgb(one, &mut buf.px, cmd)?;
    }
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let mut flat = Document::new(&one.name, one.size, ColorMode::Rgb, SampleType::U8);
    let mut surf = Surface::new(fmt);
    let vals: Vec<f32> = buf.px.iter().flat_map(|px| photocraft_raster::from_rgba(&fmt, *px)).collect();
    surf.write_region(one.bounds(), &vals);
    if colours == PageColours::Zip {
        // Lossless (#13651): the exact 8-bit RGB samples, alpha dropped, Flate-compressed.
        let rgb: Vec<u8> = surf.to_interleaved(one.bounds()).as_chunks::<4>().0.iter().flat_map(|&[r, g, b, _]| [r, g, b]).collect();
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        let data = std::io::Write::write_all(&mut z, &rgb).and_then(|()| z.finish()).map_err(|e| EngineError::Other(format!("compressing a PDF page: {e}")))?;
        return Ok((data, mask));
    }
    flat.layers.push(Layer::new("Background", LayerContent::Raster(surf)));
    Ok((encode(&flat, "page.jpg", save)?.0, mask))
}

/// Converts the flattened pixels `px` of `one` from its embedded profile to sRGB, in place. An untagged document, or
/// one whose composite is sRGB already (CMYK and Lab flatten to sRGB), is left as it is.
fn page_to_srgb(one: &Document, px: &mut [[f32; 4]], cmd: &str) -> Result<()> {
    if crate::color_cmds::embedded_profile(one).is_none() {
        return Ok(());
    }
    let source = crate::color_cmds::composite_profile(one);
    let srgb = craft_cms::Builtin::Srgb.profile();
    if source.same_colors(srgb) {
        return Ok(());
    }
    let transform =
        craft_cms::cached(&source, srgb, craft_cms::TransformOptions::default()).map_err(|e| bad(cmd, format!("cannot convert the page to sRGB: {e}")))?;
    transform.apply(px.as_flattened_mut(), 4).map_err(|e| bad(cmd, format!("cannot convert the page to sRGB: {e}")))?;
    for p in px.iter_mut() {
        for v in &mut p[..3] {
            *v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        }
    }
    Ok(())
}

/// A minimal PDF with one page per image: (width px, height px, dpi, JPEG bytes or a zlib
/// stream of 8-bit RGB samples). Pages are sized so the image prints at its resolution.
pub fn raster_pdf(pages: &[(u32, u32, f32, Vec<u8>)]) -> Vec<u8> {
    let pages: Vec<PdfPage> = pages.iter().map(|(w, h, dpi, jpeg)| (*w, *h, *dpi, jpeg.clone(), None)).collect();
    raster_pdf_masked(&pages, None)
}

#[derive(Clone, Copy)]
struct PdfRgbProfile<'a> {
    bytes: &'a [u8],
    version: (u8, u8),
}

/// ISO 32000-1 Table 67 and ISO 32000-2 Table 66: use the PDF version
/// supporting this known ICC revision. PDF 2.0 permits newer v4 tags but
/// reader support for their processing varies; the stream retains DeviceRGB
/// as its Alternate. `artboards_to_pdf` passes only majors 2 and 4.
fn pdf_icc_version((major, minor_bugfix): (u8, u8)) -> &'static str {
    match (major, minor_bugfix >> 4) {
        (2, 3..=4) | (4, 0) => "1.5",
        (4, 1) => "1.6",
        (4, 2) => "1.7",
        (4, _) => "2.0",
        _ => "1.4",
    }
}

/// Whether every tag of an ICC profile lies inside its `bytes`.
fn icc_tags_in_range(bytes: &[u8]) -> bool {
    let u32_at = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?));
    let in_range = |i: u32| {
        let entry = 132 + i as usize * 12;
        let (offset, len) = (u32_at(entry + 4)?, u32_at(entry + 8)?);
        Some(u64::from(offset) + u64::from(len) <= bytes.len() as u64)
    };
    // A count past the table's end stops at the first entry that is not there.
    u32_at(128).is_some_and(|count| (0..count).all(|i| in_range(i) == Some(true)))
}

/// One page of [`raster_pdf_masked`]: width px, height px, dpi, JPEG bytes and, when the page
/// has transparency, its alpha as a Flate-compressed 8-bit DeviceGray image of the same size.
type PdfPage = (u32, u32, f32, Vec<u8>, Option<Vec<u8>>);

/// [`raster_pdf`] where a page may carry a soft mask (`/SMask`). The mask has `/Matte [1 1 1]`:
/// the page's colours are already composited over white, so a viewer that honours the mask
/// recovers the true colours, and one that ignores it shows today's white page. With `icc`, an RGB
/// ICC profile, every page maps its DeviceRGB image to it through a `DefaultRGB` colour space;
/// the profile is written once, last.
fn raster_pdf_masked(pages: &[PdfPage], icc: Option<PdfRgbProfile<'_>>) -> Vec<u8> {
    let version = icc.map_or("1.4", |profile| pdf_icc_version(profile.version));
    let mut out = format!("%PDF-{version}\n").into_bytes();
    out.extend_from_slice(b"%\xe2\xe3\xcf\xd3\n");
    let mut offsets: Vec<usize> = Vec::new();
    let mut obj = |out: &mut Vec<u8>, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offsets.len()).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    // Objects: 1 catalog, 2 page tree, then per page: page, contents, image and, when the page
    // has one, its soft mask; numbered in that order; then the profile, if any.
    let mut next = 3;
    let first: Vec<usize> = pages
        .iter()
        .map(|page| {
            let n = next;
            next += if page.4.is_some() { 4 } else { 3 };
            n
        })
        .collect();
    let color_space = icc.map_or(String::new(), |_| format!(" /ColorSpace << /DefaultRGB [/ICCBased {next} 0 R] >>"));
    let kids: Vec<String> = first.iter().map(|n| format!("{n} 0 R")).collect();
    obj(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
    obj(&mut out, format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()).as_bytes());
    for ((w, h, dpi, jpeg, mask), n) in pages.iter().zip(first) {
        let k = 72.0 / f64::from(dpi.max(1.0));
        let (pw, ph) = (f64::from(*w) * k, f64::from(*h) * k);
        let (contents, image, smask) = (n + 1, n + 2, n + 3);
        obj(
            &mut out,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.3} {ph:.3}] /Resources << /XObject << /Im0 {image} 0 R >>{color_space} >> /Contents {contents} 0 R >>"
            )
            .as_bytes(),
        );
        let stream = format!("q {pw:.3} 0 0 {ph:.3} 0 0 cm /Im0 Do Q");
        obj(&mut out, format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()).as_bytes());
        let soft = if mask.is_some() { format!(" /SMask {smask} 0 R") } else { String::new() };
        // JPEG data opens with the SOI marker FF D8; a zlib stream never starts with FF.
        let filter = if jpeg.starts_with(&[0xff, 0xd8]) { "DCTDecode" } else { "FlateDecode" };
        let mut img = format!(
            "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8{soft} /Filter /{filter} /Length {} >>\nstream\n",
            jpeg.len()
        )
        .into_bytes();
        img.extend_from_slice(jpeg);
        img.extend_from_slice(b"\nendstream");
        obj(&mut out, &img);
        if let Some(mask) = mask {
            let mut m = format!(
                "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceGray /BitsPerComponent 8 /Matte [1 1 1] /Filter /FlateDecode /Length {} >>\nstream\n",
                mask.len()
            )
            .into_bytes();
            m.extend_from_slice(mask);
            m.extend_from_slice(b"\nendstream");
            obj(&mut out, &m);
        }
    }
    if let Some(PdfRgbProfile { bytes: icc, .. }) = icc {
        let mut stream = format!("<< /N 3 /Alternate /DeviceRGB /Length {} >>\nstream\n", icc.len()).into_bytes();
        stream.extend_from_slice(icc);
        stream.extend_from_slice(b"\nendstream");
        obj(&mut out, &stream);
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    // ISO 32000-2 §§7.5.5, 14.4: both file identifiers match on the first write.
    let id = if version == "2.0" {
        let hash = blake3::hash(&out).to_hex();
        let id = &hash.as_str()[..32];
        format!(" /ID [<{id}> <{id}>]")
    } else {
        String::new()
    };
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R{id} >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    out
}

/// Leaves out `one`'s board fill for Artboards to PDF's Include Background in Export unticked
/// (#13648), so what the board's layers don't cover becomes transparent. Only what the reference
/// application was measured with: a white board with layers in an 8-bit RGB document. Anything
/// else (an empty board, another fill, other modes and depths) keeps today's opaque page; the
/// return value says whether the fill was left out.
fn drop_white_fill(one: &mut Document) -> bool {
    if one.mode != ColorMode::Rgb || one.depth != SampleType::U8 {
        return false;
    }
    let mut dropped = false;
    for board in &mut one.layers {
        if board.children().is_some_and(|layers| !layers.is_empty())
            && let Some(artboard) = board.artboard_mut()
            && artboard.background == ArtboardBackground::White
        {
            artboard.background = ArtboardBackground::Transparent;
            dropped = true;
        }
    }
    dropped
}

/// A page's soft mask: its alpha as 8-bit gray, Flate-compressed. `None` when the page is opaque
/// everywhere, so a board its layers cover entirely keeps today's page.
fn soft_mask(px: &[[f32; 4]]) -> Result<Option<Vec<u8>>> {
    let alpha: Vec<u8> = px.iter().map(|p| (p[3].clamp(0.0, 1.0) * 255.0).round() as u8).collect();
    if alpha.iter().all(|a| *a == 255) {
        return Ok(None);
    }
    let failed = |e: std::io::Error| EngineError::Other(format!("Artboards to PDF: soft mask: {e}"));
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    std::io::Write::write_all(&mut z, &alpha).map_err(failed)?;
    Ok(Some(z.finish().map_err(failed)?))
}

/// File › Export › Artboards to PDF: one page per board (flattened over white, JPEG-encoded),
/// all in one file at `path` (or `<dir>/<prefix>.pdf`), or with `"mode": "perArtboard"` one single-page file per board
/// named by [`pdf_file_stems`]. Every page is encoded before any file is written.
/// With `"includeBackground": false` a white board's fill is left out and the page gets a soft
/// mask, so a viewer shows its own background where the board has no pixels.
fn artboards_to_pdf(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export.artboardsToPdf";
    let per_artboard = match p.get("mode") {
        None | Some(Value::Null) => false,
        Some(Value::String(m)) if m == "multiPage" => false,
        Some(Value::String(m)) if m == "perArtboard" => true,
        Some(other) => return Err(bad(cmd, format!("\"mode\" must be \"multiPage\" or \"perArtboard\", not {other}"))),
    };
    // Scripts keep their explicit full path. The dialog instead supplies a destination folder
    // and prefix; those form the multi-page path only when no legacy path was supplied.
    let path = if per_artboard {
        p.get("path").and_then(Value::as_str).unwrap_or_default().to_string()
    } else if matches!(p.get("path"), None | Some(Value::Null)) {
        String::new()
    } else {
        str_param(p, "path", cmd)?.to_string()
    };
    let dir = match p.get("dir").and_then(Value::as_str).filter(|d| !d.is_empty()) {
        Some(d) if path.is_empty() && d.trim().is_empty() => return Err(bad(cmd, "choose a destination folder (`dir`), or supply a full `path`")),
        Some(d) => d.to_string(),
        None if path.is_empty() => return Err(bad(cmd, "choose a destination folder (`dir`), or supply a full `path`")),
        None => folder_of(&path),
    };
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let doc = d.doc.clone();
    let prefix = match p.get("prefix").and_then(Value::as_str) {
        Some(prefix) => prefix.to_string(),
        None if path.is_empty() => stem(&doc.name),
        None => stem(&path),
    };
    let path = if !per_artboard && path.is_empty() { join(&dir, &format!("{}.pdf", sanitize(&prefix))) } else { path };
    // The folder the files go to must exist: it is checked before any page is made, and no folder is created (#13657).
    // A bare file name (no folder) writes to the working directory as before.
    #[cfg(not(target_arch = "wasm32"))]
    {
        // The writer's own (native) parent of a file it writes: a `\` is part of a file name off Windows.
        let file = if per_artboard { join(&dir, "page.pdf") } else { path.clone() };
        let destination = std::path::Path::new(&file).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        if !destination.is_empty() && matches!(std::path::Path::new(&destination).try_exists(), Ok(false)) {
            return Err(EngineError::Other(format!("Destination does not exist: {destination}")));
        }
    }
    let quality = f64_param(p, "quality").or(Some(8.0));
    // Quality 12 writes the colour at full resolution; every other quality keeps the codec's 2x2 (#13652).
    let save = crate::file_cmds::SaveOpts { quality, jpeg_chroma_subsampling: quality.is_some_and(|q| q >= 12.0).then_some(false), ..Default::default() };
    let zip = match p.get("encoding") {
        None | Some(Value::Null) => false,
        Some(v) => match v.as_str() {
            Some("jpeg") => false,
            Some("zip") => true,
            _ => return Err(bad(cmd, format!("`encoding` must be \"jpeg\" or \"zip\", not {v}"))),
        },
    };
    let include_icc = match p.get("includeIcc") {
        None | Some(Value::Null) => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`includeIcc` must be true or false"))?,
    };
    // Only a readable RGB profile can describe the RGB page images (#13653); any other is left out.
    // A device link, abstract or named-colour profile is not a page colour space; a readable
    // header alone is also insufficient without an RGB-to-PCS mapping.
    let describes_rgb = |p: &craft_cms::Profile| {
        use craft_cms::ProfileClass::{ColorSpace, Display, Input, Output};
        p.color_space == craft_cms::ColorSpace::Rgb
            && matches!(p.class, Input | Display | Output | ColorSpace)
            && p.device_to_pcs(craft_cms::Intent::RelativeColorimetric).is_ok_and(|(_, pcs)| pcs == p.pcs)
    };
    // Non-RGB documents are converted/replicated into RGB by the compositor, so even an attached
    // RGB profile does not establish the space of those page samples. Keep those unmeasured modes untagged.
    let icc = doc.icc_profile.as_deref().and_then(|bytes| {
        if !include_icc || doc.mode != ColorMode::Rgb {
            return None;
        }
        // ICC.1:2022 §7.2.2: the declared profile size includes the header, tag
        // table and profile-owned padding. Do not validate or embed container bytes beyond it.
        let size = usize::try_from(u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?)).ok()?;
        let bytes = bytes.get(..size).filter(|profile| profile.len() >= 132)?;
        // ICC.1 §7.2.7: page profiles declare XYZ or Lab in the original header.
        // The CMS parse normalizes an unrecognized signature to XYZ.
        if !matches!(bytes.get(20..24), Some(b"XYZ " | b"Lab ")) {
            return None;
        }
        // The CMS drops a damaged optional tag, but the page would carry the original bytes.
        if !icc_tags_in_range(bytes) {
            return None;
        }
        let profile = craft_cms::Profile::parse(bytes).ok()?;
        // PDF's ICCBased spaces are defined for ICC major versions 2 and 4.
        if !matches!(profile.version.0, 2 | 4) {
            return None;
        }
        // F32 page samples are linear, even for older documents tagged with an encoded profile.
        // This writer quantizes the existing samples; do not tag them with an unproven transfer.
        let describes_samples = doc.depth != SampleType::F32 || crate::display_color::is_linear_rgb(&profile);
        (describes_samples && describes_rgb(&profile)).then_some(PdfRgbProfile { bytes, version: profile.version })
    });
    let background = p.get("includeBackground").and_then(Value::as_bool).unwrap_or(true);
    // Reverse Page Order (#13644): the default page order the other way round.
    let reverse = match p.get("reversePageOrder") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`reversePageOrder` must be true or false"))?,
    };
    let overlapping = overlapping_param(p, cmd)?;
    let guard = ScratchGuard::new(&doc)?;
    let mut pages = Vec::new();
    let mut names = Vec::new();
    // Pages go bottom artboard of the Layers panel first, as in the reference application (#13643);
    // `chosen_board_documents` lists them top first, the order Artboards to Files keeps.
    for (id, mut one) in chosen_board_documents(&doc, p, overlapping)?.into_iter().rev() {
        // A hidden board was not measured and keeps today's opaque page. `artboard_document`
        // shows the board, so its visibility is read from the source.
        let visible = doc.layer(id).is_some_and(|l| l.visible);
        let masked = !background && visible && drop_white_fill(&mut one);
        let colours = if zip { PageColours::Zip } else { PageColours::Jpeg };
        let (jpeg, mask) = jpeg_page_masked(&one, save.clone(), colours, masked, cmd)?;
        pages.push((one.size.width, one.size.height, doc.resolution_dpi, jpeg, mask));
        names.push(one.name);
    }
    if pages.is_empty() {
        return Err(bad(cmd, "no matching artboards"));
    }
    if reverse {
        pages.reverse();
        names.reverse();
    }
    guard.check()?;
    let icc_embedded = icc.is_some();
    // A profile was there and asked for, but can't describe the pages; without one nothing is left out.
    let icc_omitted = include_icc && doc.icc_profile.is_some() && !icc_embedded;
    if !per_artboard {
        write_file(&path, &raster_pdf_masked(&pages, icc))?;
        return Ok(json!({"path": path, "pages": pages.len(), "files": [path], "iccEmbedded": icc_embedded, "iccOmitted": icc_omitted}));
    }
    let mut files = Vec::new();
    for (page, name) in pages.iter().zip(pdf_file_stems(&prefix, &names)) {
        let file = join(&dir, &format!("{name}.pdf"));
        write_file(&file, &raster_pdf_masked(std::slice::from_ref(page), icc))?;
        files.push(file);
    }
    Ok(json!({"pages": pages.len(), "files": files, "iccEmbedded": icc_embedded, "iccOmitted": icc_omitted}))
}

/// The folder part of `path`: `""` for a bare file name, and the root itself for a file at
/// the root (`/x.pdf` gives `/`, not the working directory).
fn folder_of(path: &str) -> String {
    path.rfind(['/', '\\']).map_or(String::new(), |i| path[..i.max(1)].to_string())
}

/// Document Per Artboard's file names: `<prefix><artboard name>`, spaces kept and no separator
/// added, with characters a file name can't hold as `_`. A name an earlier board already took,
/// ignoring letter case, gets the first `-2`, `-3`… no other board's name takes, so every board
/// keeps a file of its own on case-insensitive file systems; the first board of a name keeps it.
fn pdf_file_stems(prefix: &str, names: &[String]) -> Vec<String> {
    // Upper case of lower case also folds `ß`/`ẞ` and `σ`/`ς`/`Σ` together, as NTFS does.
    let key = |stem: &str| stem.to_lowercase().to_uppercase();
    let plain: Vec<String> = names.iter().map(|name| sanitize(&format!("{prefix}{name}"))).collect();
    let mut taken: HashSet<String> = plain.iter().map(|stem| key(stem)).collect();
    let mut seen = HashSet::new();
    plain
        .into_iter()
        .map(|stem| {
            if seen.insert(key(&stem)) {
                return stem;
            }
            // At most 2 x names keys are taken, so one of these many suffixes is always free.
            let last = u64::try_from(names.len()).unwrap_or(u64::MAX).saturating_mul(2).saturating_add(2);
            (2..=last).map(|n| format!("{stem}-{n}")).find(|candidate| taken.insert(key(candidate))).unwrap_or(stem)
        })
        .collect()
}

pub fn specs() -> Vec<CommandSpec> {
    macro_rules! spec {
        ($id:expr, $label:expr, $menu:expr, $params:expr, $enabled:expr, $run:expr) => {
            CommandSpec { id: $id, label: $label, menu: $menu, shortcut: None, params: $params, enabled: $enabled, journal: true, run: $run }
        };
    }
    vec![
        CommandSpec {
            id: SHOW_NAMES_COMMAND,
            label: "Artboard Names",
            menu: &["View", "Show"],
            shortcut: None,
            params: r##"{"on":bool?} (omitted: toggle)"##,
            enabled: has_artboards,
            journal: false,
            run: show_names,
        },
        spec!(
            "layer.new.artboard",
            "Artboard…",
            &["Layer", "New"],
            r##"{"rect":[x,y,w,h]? | "x","y","width","height"? (default: canvas size, right of the last board),"preset":"iPhone 14|Web 1920|A4|…"?,"name":str?,"background":"white|black|transparent|custom"="white","color":[r,g,b]|"#rrggbb"? (custom),"takeBackground":bool=false (the first board in the document also takes in the Background as a normal layer "Layer 0"; the Artboard tool's drag sets it),"exactFit":bool=false (grow the canvas just far enough for the board instead of by whole canvas steps)} → {layer, rect}"##,
            crate::edit_cmds::layer_new_mode_enabled,
            new_artboard
        ),
        spec!(
            "layer.new.artboardFromGroup",
            "Artboard from Group",
            &["Layer", "New"],
            r##"{"layer":id? (a group; a nested one moves to the top level above its top-level ancestor; default active),"background":…?,"color":[r,g,b]|"#rrggbb"?,"preset":str? (tag only; does not resize),"guideIDs":[int]? (ignored recording metadata),"changeBackground":int? (1 or absent applies background/color; other integers give white; legacy true = 1),"recordedColor"? (ATN round-trip of the recorded color),"backgroundTypeOmitted":bool? (ATN: the descriptor omitted the background type)} → {layer, rect}"##,
            has_plain_group,
            artboard_from_group
        ),
        spec!(
            "layer.new.artboardFromLayers",
            "Artboard from Layers…",
            &["Layer", "New"],
            r##"{"name":text,"preset":text?,"background":"white|black|transparent|custom"="white","color":color,"width":px=0,"height":px=0} (the selected layers; name: empty gives Artboard N; preset: a name of the Artboard presets, which sets the size and is stored on the board, empty or Custom stores none, an unknown name is an error; color: for custom; width, height: the board's size centred on the layers, 4..32000 px, a size outside is clamped to it, 0 keeps their bounds) → {layer, rect}"##,
            has_free_layers,
            artboard_from_layers
        ),
        spec!(
            "layer.artboard.set",
            "Edit Artboard",
            &[],
            r##"{"layer":id? (default: the active artboard),"layers":[id|name|{"name":str,"occurrence":int},…]? (set width, height, x, y, preset and background on all listed artboards; layer, rect and name are refused; with moveContents, a listed board that holds another listed board and moves is refused),"dx":px?,"dy":px? (with layers: move every listed board with its contents by this offset in one Move step and fit the canvas once; no Lock Position is checked, and it takes no other edit),"resizeLayers":bool? (must be true with a width or height for layers),"x":px?,"y":px?,"width":px?,"height":px?,"rect":[x,y,w,h]? (takes precedence over x, y, width and height),"preset":str?,"background":"white|black|transparent|custom|other"?,"color":…?,"name":str?,"moveContents":bool=true,"historyName":"Move"? (x/y only, moving one board with its contents),"recordedPreset":str?,"recordedRect":[top,left,bottom,right]?,"recordedColor":[r,g,b]?,"guideIDs":[int,…]?,"changeSizes":int?,"changeBackground":int?,"backgroundTypeOmitted":bool?} → {layer, rect} or {layers} (recorded fields preserve imported action data and do not resize or move the artboard)"##,
            has_active_artboard,
            set_props
        ),
        spec!(
            "view.clearSelectedArtboardGuides",
            "Clear Selected Artboard Guides",
            &["View"],
            "{} (guides inside the active artboard)",
            |s| has_active_artboard(s).and_then(|()| crate::guide_layout::has_guide(s)),
            |s, _| clear_artboard_guides(s)
        ),
        spec!(
            "layer.artboard.addBeside",
            "Add Artboard Beside",
            &[],
            r##"{"layer":id? (default: the active artboard),"side":"left|right|top|bottom"="right","duplicate":bool=false (copy the board with its contents instead of an empty one)} → {layer, rect} (the Artboard tool's "+" buttons: same size, a 100 px gap away, past any board in the way)"##,
            has_active_artboard,
            add_beside
        ),
        CommandSpec {
            id: AUTO_SIZE_CANVAS_COMMAND,
            label: "Auto-size Canvas",
            menu: &[],
            shortcut: None,
            params: r##"{"on":bool? (omitted: toggle when shrinkwrapOnSave is also omitted),"shrinkwrapOnSave":bool? (setting true also turns Auto-size Canvas on; turning Auto-size Canvas off also turns Shrinkwrap off; saving does not shrink the canvas yet, so the flag is only stored)} → {autoSizeCanvas, shrinkwrapOnSave, shrinkwrapApplied (always false until saving honours shrinkwrapOnSave)}"##,
            enabled: crate::commands::has_doc,
            journal: false,
            run: set_auto_size_canvas,
        },
        spec!(
            "file.export.artboardsToFiles",
            "Artboards to Files…",
            &["File", "Export"],
            r##"{"dir":folder,"format":"png|png24|png8|jpg|bmp|tga|tiff|psd|pdf|…"="png" (png24 = truecolour .png, png8 = indexed .png, tga = Targa; pdf = one multi-page <prefix>.pdf, bottom artboard first, pages at 72 ppi),"prefix":str=document name ("" = none),"content":"overlapping|artboard"="overlapping" (Include Overlapping Areas: a board's file also shows the visible boards above it where they overlap it, each as a plain group with a \"Background for <board>\" layer, and the visible layers in no artboard above it that change it, such as an adjustment layer over all boards; artboard: Artboard Content Only),"artboards":[id]? (default all),"quality":0..12? (JPEG, and the PDF pages),"iccProfile":bool=true,"bmpBits":24|32? (16 unsupported),"tgaBits":24|32?,"tiffCompression":"none|lzw|zip"="none" ("jpeg" unsupported),"pngInterlaced":bool=false (PNG, PNG-24),"transparency":bool=true (PNG, PNG-8, PNG-24; false: over white, no alpha),"includeBackground":bool=true (false: each board's white fill is left out of PNG, PNG-24, TIFF and WebP files, so they come out transparent where the board's layers have no pixels; an empty board, other fills, documents other than 8-bit RGB, PSD, PNG-8, PDF and formats without alpha keep it),"maximizeCompatibility":bool? (PSD),"preserveArtboard":bool=true (PSD; false: a plain group),"includeName":bool=false (Include Artboard Name: a border of (w + h) / 20 px on each side, the name in the top one; psd and pdf keep their layers),"font":family="Arial","fontStyle":"Regular|Italic|Bold|Bold Italic|Black"="Regular","fontSize":pt|numeric str=12 (else an error),"extension":"white|black|other"|"#rrggbb"|[r,g,b]="white" (Canvas Extension; "other" takes extensionColor),"extensionColor":"#rrggbb"|[r,g,b]? (used when extension is "other"),"textColor":"#rrggbb"|[r,g,b]=black} → {files, warnings} (warnings: what a file could not hold, each "<file name>: <warning>"; one "<prefix><artboard name>.<extension>" per board, no separator or index added: spaces become "-" in PNG, JPEG, BMP, Targa and TIFF and stay in PSD and other formats, characters a file name can't hold become "_", and a name an earlier board already took, ignoring case, gets "-2", "-3"…)"##,
            export_artboards,
            artboards_to_files
        ),
        spec!(
            "file.export.artboardsToPdf",
            "Artboards to PDF…",
            &["File", "Export"],
            r##"{"path":str? (.pdf; an explicit path wins for multiPage; with perArtboard supplies dir/prefix defaults),"mode":"multiPage|perArtboard"="multiPage" (Multi-Page Document: one file at "path", else "<dir>/<prefix>.pdf" with portable filename characters; Document Per Artboard: one single-page file per board, "<dir>/<prefix><artboard name>.pdf", spaces kept, characters a file name can't hold become "_", a name an earlier board already took, ignoring case, gets "-2", "-3"…),"dir":folder? (required nonempty when path omitted; else folder of path; the folder written to must exist, it is not created),"prefix":str=file name of "path" without ".pdf", else the document name,"content":"overlapping|artboard"="overlapping" (Include Overlapping Areas: a board's page also shows the visible boards above it where they overlap it, and the visible layers in no artboard above it that change it; artboard: Artboard Content Only),"artboards":[id]?,"quality":0..12=8 (quality 12 writes the colour without chroma subsampling),"includeBackground":bool=true (false: a white board's fill is left out and the page gets a soft mask, so it is transparent where the board's layers have no pixels; an empty board, other fills and documents other than 8-bit RGB keep it),"reversePageOrder":bool=false (the default page order the other way round),"includeIcc":bool=true (include a usable RGB document ICC profile in every page),"encoding":"jpeg|zip"="jpeg" (zip: lossless Flate pages, quality ignored)} → {path (multi-page), pages, files, iccEmbedded, iccOmitted} (iccEmbedded: an ICC profile was written; iccOmitted: includeIcc was on, but the document's profile can't describe the RGB pages and was left out; one raster page per board, bottom artboard of the Layers panel first)"##,
            export_artboards,
            artboards_to_pdf
        ),
    ]
}

#[path = "artboard_cmds/export_options.rs"]
pub mod export_options;

#[cfg(test)]
#[path = "artboard_cmds/delete_history_name_tests.rs"]
mod delete_history_name_tests;
#[cfg(test)]
#[path = "artboard_cmds/export_options_tests.rs"]
mod export_options_tests;
#[cfg(test)]
#[path = "artboard_cmds/file_names_tests.rs"]
mod file_names_tests;
#[cfg(test)]
#[path = "artboard_cmds/file_types_tests.rs"]
mod file_types_tests;
#[cfg(test)]
#[path = "artboard_cmds/first_board_background_tests.rs"]
mod first_board_background_tests;
#[cfg(test)]
#[path = "artboard_cmds/first_board_outside_background_tests.rs"]
mod first_board_outside_background_tests;
#[cfg(test)]
#[path = "artboard_cmds/from_group_reset_props_tests.rs"]
mod from_group_reset_props_tests;
#[cfg(test)]
#[path = "artboard_cmds/include_background_tests.rs"]
mod include_background_tests;
#[cfg(test)]
#[path = "artboard_cmds/include_name_tests.rs"]
mod include_name_tests;
#[cfg(test)]
#[path = "artboard_cmds/new_artboard_stack_position_tests.rs"]
mod new_artboard_stack_position_tests;

#[cfg(test)]
#[path = "artboard_cmds/from_layers_history_name_tests.rs"]
mod from_layers_history_name_tests;

#[cfg(test)]
#[path = "artboard_cmds/from_layers_nested_tests.rs"]
mod from_layers_nested_tests;

#[cfg(test)]
#[path = "artboard_cmds/from_layers_size_range_tests.rs"]
mod from_layers_size_range_tests;

#[cfg(test)]
#[path = "artboard_cmds/from_group_hidden_bounds_tests.rs"]
mod from_group_hidden_bounds_tests;

#[cfg(test)]
#[path = "artboard_cmds/from_group_selection_tests.rs"]
mod from_group_selection_tests;

#[cfg(test)]
#[path = "artboard_cmds/from_group_nested_tests.rs"]
mod from_group_nested_tests;

#[cfg(test)]
#[path = "artboard_cmds/from_group_empty_placement_tests.rs"]
mod from_group_empty_placement_tests;

#[cfg(test)]
#[path = "artboard_cmds/loose_layers_tests.rs"]
mod loose_layers_tests;
#[cfg(test)]
#[path = "artboard_cmds/overlapping_areas_tests.rs"]
mod overlapping_areas_tests;
#[cfg(test)]
#[path = "artboard_cmds/pdf_destination_tests.rs"]
mod pdf_destination_tests;
#[cfg(test)]
#[path = "artboard_cmds/pdf_document_per_artboard_tests.rs"]
mod pdf_document_per_artboard_tests;

#[cfg(test)]
#[path = "artboard_cmds/pdf_overlapping_areas_tests.rs"]
mod pdf_overlapping_areas_tests;

#[cfg(test)]
#[path = "artboard_cmds/from_group_history_name_tests.rs"]
mod from_group_history_name_tests;
#[cfg(test)]
#[path = "artboard_cmds/pdf_page_order_tests.rs"]
mod pdf_page_order_tests;

#[cfg(test)]
#[path = "artboards_to_pdf_icc_tests.rs"]
mod artboards_to_pdf_icc_tests;

#[cfg(test)]
#[path = "artboard_cmds/pdf_quality_tests.rs"]
mod pdf_quality_tests;
#[cfg(test)]
#[path = "artboard_cmds/pdf_reverse_page_order_tests.rs"]
mod pdf_reverse_page_order_tests;
#[cfg(test)]
#[path = "artboard_cmds/pdf_zip_encoding_tests.rs"]
mod pdf_zip_encoding_tests;
#[cfg(test)]
#[path = "artboard_cmds/preset_name_kept_tests.rs"]
mod preset_name_kept_tests;
#[cfg(test)]
#[path = "artboard_cmds/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "artboard_cmds/new_artboard_defaults_tests.rs"]
mod new_artboard_defaults_tests;

#[cfg(test)]
#[path = "artboard_cmds/canvas_growth_step_tests.rs"]
mod canvas_growth_step_tests;

#[cfg(test)]
#[path = "artboard_cmds/auto_size_option_tests.rs"]
mod auto_size_option_tests;
