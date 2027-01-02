//! Web slices: the Slice tool (`slice.new`, Slices From Guides), the Slice Select tool (`slice.set`
//! = Slice Options, promote, divide, delete, arrange), Layer › New Layer Based Slice, View › Lock Slices and
//! View › Clear Slices.
//!
//! The document stores user and layer-based slices (`Document::slices`); auto slices are derived
//! (`photocraft_doc::slices::resolve`). Layer-based slices follow their layer: after every
//! command [`refresh`] re-fits them to the layer's bounds including layer effects, plus outsets,
//! without a history step of their own (the change is implied by the edit that moved the layer).
//! Slices are addressed by stored id (`"slice"`) or by their displayed number (`"number"`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use photocraft_doc::slices::{self, ResolvedSlice, Slice, SliceKind, SliceOrigin};
use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, layer_param};
use crate::{EngineError, Result, Session};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn exhausted_id() -> EngineError {
    EngineError::Other("slice id space exhausted".into())
}

// ---------- predicates ----------

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

impl Session {
    /// Whether View › Lock Slices is on for the active document.
    pub fn slices_locked(&self) -> bool {
        self.active().is_some_and(|d| self.slices_locked_in(d.doc.id))
    }

    /// Whether View › Lock Slices is on for `document`.
    pub fn slices_locked_in(&self, document: photocraft_doc::DocId) -> bool {
        self.file_menu.slices_locked.contains(&document)
    }

    /// The documents with View › Lock Slices on.
    pub fn documents_with_locked_slices(&self) -> &craft_tracked::Tracked<Vec<photocraft_doc::DocId>> {
        &self.file_menu.slices_locked
    }
}

/// The refusal the slice tools and New Layer Based Slice explain with the same alert.
pub const SLICES_LOCKED: &str = "slices are locked (View › Lock Slices)";

fn unlocked(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    if s.slices_locked() { Err(SLICES_LOCKED.into()) } else { Ok(()) }
}

fn has_slices(s: &Session) -> std::result::Result<(), String> {
    unlocked(s)?;
    if s.active().is_some_and(|d| !d.doc.slices.is_empty()) { Ok(()) } else { Err("the document has no user or layer-based slices".into()) }
}

/// The lock refusal for New Layer Based Slice in automation listings and command execution.
/// The menu stays available on eligible layers so it can explain how to unlock slices (#30831).
pub(crate) fn layer_slice_lock_reason(s: &Session, id: &str) -> Option<&'static str> {
    (id == "layer.newLayerBasedSlice" && s.slices_locked()).then_some(SLICES_LOCKED)
}

fn has_layer_for_slice(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    let id = d.active_layer.ok_or("no active layer")?;
    let l = d.doc.layer(id).ok_or("no active layer")?;
    if matches!(l.content, LayerContent::Adjustment(_)) {
        return Err("adjustment layers have no bounds to slice".into());
    }
    if d.doc.is_background(id) {
        return Err("the Background layer can't have a layer-based slice".into());
    }
    if d.doc.slices.list.iter().any(|s| s.layer == Some(id)) {
        return Err("the layer already has a layer-based slice".into());
    }
    Ok(())
}

// ---------- geometry ----------

/// Bounds of a layer's visible pixels plus its layer effects (groups: the union of their children).
/// Measures surfaces by opacity (`painted_bounds`) so erased clear pixels that keep their colour
/// are not included (#29295).
pub fn layer_bounds(l: &Layer) -> Rect {
    layer_bounds_with_light(l, &photocraft_doc::GlobalLight::default())
}

fn layer_bounds_with_light(l: &Layer, light: &photocraft_doc::GlobalLight) -> Rect {
    slice_bounds(l, light, Reach::Standalone)
}

/// How the bounds of a layer are used.
#[derive(Clone, Copy, PartialEq)]
enum Reach {
    /// The slice of this layer itself.
    Standalone,
    /// A descendant of a styled layer whose ordinary shadow only follows the descendants' painted
    /// pixels: a descendant with such a shadow keeps its fitted bounds.
    Fitted,
    /// A descendant of a styled layer that samples the compositor's conservative source window:
    /// its bounds are what it paints, with a distant shadow placed by the document light.
    Conservative,
    /// A descendant of a layer whose shadow can paint its whole map window (a contour that paints
    /// at zero coverage): its bounds are the compositor's window, whatever the light.
    Window,
}

/// Outward-rounded bounds of a path's outline.
fn outline_rect((x0, y0, x1, y1): (f64, f64, f64, f64)) -> Rect {
    Rect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32)
}

/// Bounds of the curve of the components that add area: handles outside the curve and subtracted
/// or intersected components (which only take area away) do not count.
fn painted_bounds(path: &photocraft_doc::vector::Path) -> Option<(f64, f64, f64, f64)> {
    use photocraft_doc::vector::{Path, PathOp};
    let kept = path
        .components()
        .into_iter()
        .filter(|c| !matches!(path.effective_op(c.start), PathOp::Subtract | PathOp::Intersect))
        .flat_map(|c| path.subpaths[c].iter().cloned())
        .collect();
    Path { subpaths: kept, fill_rule: path.fill_rule, inverted: path.inverted }.curve_bounds()
}

/// Whether the shadow's contour paints even at zero coverage, so that it can fill its whole map window.
fn paints_at_zero_coverage(shadow: &photocraft_doc::Shadow) -> bool {
    photocraft_compose::effects::ranged_lut(&shadow.contour, 1.0).is_some_and(|lut| lut.first() != Some(&0.0))
}

/// The only effect of a layer whose slice follows its shadow: a single zero-spread Drop Shadow on
/// a layer whose shape is its content, with an offset and a contour that paints nothing at zero coverage.
fn fitted_shadow<'a>(l: &'a Layer, light: &photocraft_doc::GlobalLight) -> Option<(&'a photocraft_doc::Shadow, photocraft_compose::effects::DropShadowOffset)> {
    let mut enabled = l.effects.items.iter().filter(|e| e.enabled());
    let (Some(photocraft_doc::Effect::DropShadow(shadow)), None) = (enabled.next(), enabled.next()) else { return None };
    (shadow.spread == 0.0
        // The frame stroke and shapeless effects can extend beyond the content.
        && l.frame.is_none()
        && photocraft_compose::shape_split::frame_shape(l).is_none()
        && !photocraft_compose::advanced::shapeless(l)
        && shadow.distance.abs() < i32::MAX as f32
        // If zero coverage itself paints, the whole compositor window can be visible.
        && !paints_at_zero_coverage(shadow))
    .then_some(())?;
    Some((shadow, photocraft_compose::effects::DropShadowOffset::new(shadow, light)?))
}

/// `source` (the shape the shadow is built from) plus its translated shadow, without the
/// compositor's safety padding. A local shadow ends at the compositor's map window: `window`
/// (the conservative source bounds, which are wider than `source` for a group whose children
/// were fitted) padded by the local margin.
fn fitted_bounds(l: &Layer, shadow: &photocraft_doc::Shadow, offset: photocraft_compose::effects::DropShadowOffset, source: Rect, window: Rect) -> Rect {
    use photocraft_compose::effects::{aa_shift, bounded_distant_shadow, spread_split};
    let s = bounded_distant_shadow(shadow);
    let radius = s.size.ceil() as i32;
    let mut bounds = source.inflate(radius);
    if aa_shift(s.anti_alias, &s.contour, s.size, s.spread) < 0.0 {
        // The shifted source reaches one more sample to the top and left.
        // Two box passes double the end tap index (see effects::blur::box_weights).
        // Compute just the reach since slices refresh after every command.
        let (_, width) = spread_split(s.size, s.spread);
        let reach = 2 * (width * 0.5 - 0.5).ceil() as i32 + 1;
        if reach > radius {
            bounds.x0 = source.x0.saturating_sub(reach);
            bounds.y0 = source.y0.saturating_sub(reach);
        }
    }
    let mut fitted = offset.destination(bounds);
    if !photocraft_compose::effects::distant_drop_shadow(shadow) {
        fitted = fitted.intersect(&window.inflate(photocraft_compose::effects::local_margin(l)));
    }
    source.union(&fitted)
}

fn slice_bounds(l: &Layer, light: &photocraft_doc::GlobalLight, reach: Reach) -> Rect {
    let styled = photocraft_compose::effects::has_effects(l);
    let fitted = if styled { fitted_shadow(l, light) } else { None };
    // Group effects sample the conservative output of every descendant, unless the group's own
    // ordinary shadow only follows their painted pixels. A contour that paints even at zero
    // coverage can reveal that entire source window.
    let reveals_window =
        styled && l.effects.items.iter().filter(|e| e.enabled()).any(|e| matches!(e, photocraft_doc::Effect::DropShadow(s) if paints_at_zero_coverage(s)));
    let child_reach = match reach {
        Reach::Window => Reach::Window,
        _ if reveals_window => Reach::Window,
        Reach::Conservative => Reach::Conservative,
        _ if !styled => reach,
        _ if fitted.is_some() => Reach::Fitted,
        _ => Reach::Conservative,
    };
    let children = |reach: Reach| match &l.content {
        LayerContent::Group(g) if g.artboard.is_none() => {
            g.children.iter().filter(|c| c.visible).map(|c| slice_bounds(c, light, reach)).fold(Rect::EMPTY, |a, b| {
                if a.is_empty() {
                    b
                } else if b.is_empty() {
                    a
                } else {
                    a.union(&b)
                }
            })
        }
        _ => Rect::EMPTY,
    };
    let own = match &l.content {
        LayerContent::Group(g) => g.artboard.as_ref().map_or_else(|| children(child_reach), |a| a.rect),
        LayerContent::Adjustment(_) | LayerContent::Fill(_) => Rect::EMPTY,
        _ => {
            let painted = l.surface().map_or(Rect::EMPTY, photocraft_compose::bounds::painted_bounds);
            photocraft_compose::with_effect_outline(l, painted)
        }
    };
    // Where the effects take their shape from: unlike the effect layout frame, the outline's
    // coverage includes partially filled edge pixels. Other effect stacks and the standalone
    // fallback keep the pixel bounds. The compositor's window covers every anchor and handle
    // (`control`); what the layer paints ends at the curve of the components that add area
    // (`painted`).
    let outline = styled.then(|| photocraft_compose::effect_outline(l)).flatten().filter(|_| reach != Reach::Standalone || fitted.is_some());
    let with_outline = |bounds: Option<(f64, f64, f64, f64)>| match bounds.map(outline_rect) {
        Some(outline) => match (own.is_empty(), outline.is_empty()) {
            (_, true) => own,
            (true, false) => outline,
            (false, false) => own.union(&outline),
        },
        None => own,
    };
    let control = with_outline(outline.and_then(|p| p.control_bounds()));
    let painted = with_outline(outline.and_then(painted_bounds));
    let source = if reach == Reach::Window { control } else { painted };
    if source.is_empty() || !styled {
        return own;
    }
    // The compositor builds a group's shadow over its children's conservative output bounds, also
    // on the sides where a fitted child's own shadow does not reach.
    let window = || {
        let wide = if child_reach == Reach::Fitted { children(Reach::Window) } else { Rect::EMPTY };
        if wide.is_empty() { control } else { control.union(&wide) }
    };
    match (reach, fitted) {
        (Reach::Standalone, Some((shadow, offset))) => {
            let fitted = fitted_bounds(l, shadow, offset, source, window());
            if own.is_empty() { fitted } else { own.union(&fitted) }
        }
        (Reach::Standalone, None) => own.inflate(photocraft_compose::effects::margin(l)),
        (Reach::Fitted, Some((shadow, offset))) => fitted_bounds(l, shadow, offset, source, window()),
        // The compositor's own window is placed without the light.
        (Reach::Window, _) => photocraft_compose::effects::output_bounds(l, source),
        // What is returned: a distant shadow that follows the document light reaches one side.
        (Reach::Conservative | Reach::Fitted, _) => photocraft_compose::effects::output_bounds_with_light(l, source, Some(light)),
    }
}

fn layer_slice_rect(doc: &Document, s: &Slice) -> Option<Rect> {
    let l = doc.layer(s.layer?)?;
    let b = layer_bounds_with_light(l, &doc.global_light);
    let [t, le, bo, r] = s.outsets;
    Some(if b.is_empty() { b } else { Rect::new(b.x0.saturating_sub(le), b.y0.saturating_sub(t), b.x1.saturating_add(r), b.y1.saturating_add(bo)) })
}

/// Re-fits layer-based slices of the active document to their layers; drops slices whose layer
/// was deleted (as Photoshop does). Not a history step. Runs after every command, so it reads through `active` and
/// borrows the document to change only when a slice moves: the borrow moves its `Tracked` revision.
pub(crate) fn refresh(s: &mut Session) {
    let Some(st) = s.active() else { return };
    if !st.doc.slices.list.iter().any(|sl| sl.origin == SliceOrigin::Layer) {
        return;
    }
    let doc = &st.doc;
    let mut changes: Vec<(u32, Option<Rect>)> = Vec::new();
    for sl in doc.slices.list.iter().filter(|sl| sl.origin == SliceOrigin::Layer) {
        let r = layer_slice_rect(doc, sl);
        if r != Some(sl.rect) {
            changes.push((sl.id, r));
        }
    }
    if changes.is_empty() {
        return;
    }
    let Some(st) = s.active_mut() else { return };
    let doc = Arc::make_mut(st.doc_mut());
    for (id, r) in changes {
        match r {
            Some(r) => {
                if let Some(sl) = doc.slices.get_mut(id) {
                    sl.rect = r;
                }
            }
            None => doc.slices.list.retain(|sl| sl.id != id),
        }
    }
}

/// The slice stops following its layer and keeps its rectangle and options.
fn detach(sl: &mut Slice) {
    sl.origin = SliceOrigin::User;
    sl.layer = None;
}

/// Turns the layer-based slices of shown layers into user slices, for an edit that is about to
/// merge those layers away (Flatten Image). Call it inside that edit, before the layers go; the
/// slice of a hidden or empty layer is left for [`refresh`] to drop with its layer.
pub(crate) fn keep_layer_slices(doc: &mut Document) {
    let kept: Vec<u32> = doc
        .slices
        .list
        .iter()
        .filter(|sl| sl.origin == SliceOrigin::Layer && !sl.rect.is_empty())
        .filter(|sl| sl.layer.and_then(|l| doc.path_of(l)).is_some_and(|path| doc.shown_at(&path)))
        .map(|sl| sl.id)
        .collect();
    for id in kept {
        if let Some(sl) = doc.slices.get_mut(id) {
            detach(sl);
        }
    }
}

// ---------- params ----------

pub(crate) fn rect_param(p: &Value) -> Option<Rect> {
    let f = |v: &Value| v.as_f64().filter(|x| x.is_finite()).map(|x| x.round() as i32);
    let rect = |x: i32, y: i32, w: i32, h: i32| {
        if w <= 0 || h <= 0 {
            return None;
        }
        Some(Rect::new(x, y, x.checked_add(w)?, y.checked_add(h)?))
    };
    if let Some(a) = p.get("rect").and_then(Value::as_array).filter(|a| a.len() == 4) {
        let v: Vec<i32> = a.iter().filter_map(f).collect();
        if v.len() == 4 {
            return rect(v[0], v[1], v[2], v[3]);
        }
        return None;
    }
    rect(f(p.get("x")?)?, f(p.get("y")?)?, f(p.get("width")?)?, f(p.get("height")?)?)
}

fn hex_color(s: &str) -> Option<[u8; 4]> {
    let s = s.trim_start_matches('#');
    let b = |i: usize| u8::from_str_radix(s.get(i..i + 2)?, 16).ok();
    match s.len() {
        6 => Some([255, b(0)?, b(2)?, b(4)?]),
        _ => None,
    }
}

/// Slice Options fields present in `p` applied to `sl`.
fn apply_options(sl: &mut Slice, p: &Value, cmd: &str) -> Result<()> {
    let text = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
    if let Some(v) = text("name") {
        sl.name = v;
    }
    if let Some(v) = text("kind").or_else(|| text("type")) {
        sl.kind = SliceKind::from_id(&v).ok_or_else(|| bad(cmd, format!("unknown slice type `{v}` (image|noImage|table)")))?;
    }
    for (k, slot) in [("url", &mut sl.url), ("target", &mut sl.target), ("message", &mut sl.message), ("alt", &mut sl.alt), ("cellText", &mut sl.cell_text)] {
        if let Some(v) = text(k) {
            *slot = v;
        }
    }
    if let Some(b) = p.get("cellTextIsHtml").and_then(Value::as_bool) {
        sl.cell_text_is_html = b;
    }
    for (k, slot) in [("horizontalAlign", &mut sl.horizontal_align), ("verticalAlign", &mut sl.vertical_align)] {
        if let Some(v) = crate::commands::int(p, k).filter(|v| *v >= 0).map(|v| v as u64) {
            *slot = v.min(4) as u32;
        }
    }
    if let Some(c) = p.get("background").and_then(Value::as_str) {
        (sl.background, sl.matte) = match c {
            "none" | "" => (None, false),
            "matte" => (None, true),
            c => (Some(hex_color(c).ok_or_else(|| bad(cmd, "background is \"none\", \"matte\" or \"#rrggbb\""))?), false),
        };
    }
    if let Some(a) = p.get("outsets").and_then(Value::as_array).filter(|a| a.len() == 4) {
        for (i, v) in a.iter().enumerate() {
            sl.outsets[i] = v.as_i64().unwrap_or(0).clamp(-10_000, 10_000) as i32;
        }
    }
    if let Some(r) = rect_param(p) {
        if sl.origin == SliceOrigin::Layer {
            // Editing a layer-based slice's geometry promotes it to a user slice.
            detach(sl);
        }
        sl.rect = r;
    }
    Ok(())
}

/// What `"slice"` (id) or `"number"` addresses: a stored slice, or an auto slice that isn't
/// stored yet (its rectangle).
#[derive(Clone, Copy)]
enum Target {
    Stored(u32),
    Auto(Rect),
}

fn find(s: &Session, p: &Value, cmd: &str) -> Result<Target> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if let Some(id) = crate::commands::u32_id_param(cmd, p, "slice")? {
        return d.doc.slices.get(id).map(|sl| Target::Stored(sl.id)).ok_or_else(|| bad(cmd, format!("no slice with id {id}")));
    }
    let n = crate::commands::int(p, "number").filter(|v| *v > 0).ok_or_else(|| bad(cmd, "give \"slice\" (id) or \"number\""))? as usize;
    let r = slices::resolve(&d.doc).into_iter().find(|r| r.number == n).ok_or_else(|| bad(cmd, format!("no slice number {n}")))?;
    Ok(match r.id {
        Some(id) => Target::Stored(id),
        None => Target::Auto(r.rect),
    })
}

/// The stored slice's id; an auto slice is promoted to a user slice in `doc` first. Call it inside
/// the command's own edit, so promoting and the rest of the command are one history step and a
/// rejected command changes nothing.
fn store(doc: &mut Document, t: Target) -> Result<u32> {
    match t {
        Target::Stored(id) => Ok(id),
        Target::Auto(rect) => {
            let id = doc.slices.next_id().ok_or_else(exhausted_id)?;
            doc.slices.list.push(Slice { id, rect, ..Default::default() });
            Ok(id)
        }
    }
}

/// The stored slice addressed by `p`; an auto slice is an error.
fn stored(s: &Session, p: &Value, cmd: &str) -> Result<u32> {
    match find(s, p, cmd)? {
        Target::Stored(id) => Ok(id),
        Target::Auto(_) => Err(bad(cmd, "that is an auto slice")),
    }
}

/// A slice's background as `slice.set` takes it; `None` without one.
fn background_text(s: &Slice) -> Option<String> {
    if s.matte {
        return Some("matte".into());
    }
    s.background.map(|c| format!("#{:02x}{:02x}{:02x}", c[1], c[2], c[3]))
}

pub fn resolved_json(doc: &Document, r: &ResolvedSlice) -> Value {
    let s = r.id.and_then(|id| doc.slices.get(id));
    json!({
        "number": r.number,
        "id": r.id,
        "origin": r.origin.id(),
        // A covered slice's later pieces show as `<name>-NN`; the slice itself keeps its name.
        "name": s.map(|s| s.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(&r.name),
        "rect": [r.rect.x0, r.rect.y0, r.rect.width(), r.rect.height()],
        "kind": r.kind.id(),
        "layer": s.and_then(|s| s.layer).map(|l| l.0),
        "url": s.map_or("", |s| s.url.as_str()),
        "target": s.map_or("", |s| s.target.as_str()),
        "message": s.map_or("", |s| s.message.as_str()),
        "alt": s.map_or("", |s| s.alt.as_str()),
        "cellText": s.map_or("", |s| s.cell_text.as_str()),
        "background": s.and_then(background_text),
    })
}

/// A stored slice as `slice.list` and `slice.set` report it: once, with its own (canvas-clipped)
/// rectangle, the one `slice.set` takes back, and the visible `pieces` a later slice cuts it into,
/// which are numbered and exported separately (#7770). `number` is its first piece's, `null` when
/// later slices cover it wholly. `None` for an unknown id.
fn stored_json(doc: &Document, id: u32, resolved: &[ResolvedSlice]) -> Option<Value> {
    let sl = doc.slices.get(id)?;
    let pieces: Vec<&ResolvedSlice> = resolved.iter().filter(|r| r.id == Some(id)).collect();
    let first = pieces.first();
    let whole = ResolvedSlice {
        number: first.map_or(0, |r| r.number),
        id: Some(id),
        origin: sl.origin,
        rect: sl.rect.intersect(&doc.bounds()),
        name: first.map_or_else(|| sl.name.clone(), |r| r.name.clone()),
        kind: sl.kind,
    };
    let mut v = resolved_json(doc, &whole);
    if first.is_none() {
        v["number"] = Value::Null;
    }
    v["pieces"] = pieces.iter().map(|r| json!({"number": r.number, "name": r.name, "rect": [r.rect.x0, r.rect.y0, r.rect.width(), r.rect.height()]})).collect();
    Some(v)
}

// ---------- commands ----------

fn new_slice(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "slice.new";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let rect = rect_param(p).ok_or_else(|| bad(cmd, "give \"rect\":[x,y,w,h] (or x, y, width, height)"))?.intersect(&d.doc.bounds());
    if rect.is_empty() {
        return Err(bad(cmd, "the slice is outside the canvas"));
    }
    let id = s.edit("New Slice", |doc, _| {
        let id = doc.slices.next_id().ok_or_else(exhausted_id)?;
        let mut sl = Slice { id, rect, ..Default::default() };
        apply_options(&mut sl, p, cmd)?;
        sl.rect = rect;
        doc.slices.list.push(sl);
        Ok(id)
    })?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let number = slices::resolve(doc).iter().find(|r| r.id == Some(id)).map(|r| r.number);
    Ok(json!({"slice": id, "number": number}))
}

fn from_guides(s: &mut Session) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let b = d.doc.bounds();
    let mut xs: Vec<i32> = vec![b.x0, b.x1];
    let mut ys: Vec<i32> = vec![b.y0, b.y1];
    xs.extend(d.doc.guides.vertical.iter().map(|g| g.round() as i32).filter(|x| *x > b.x0 && *x < b.x1));
    ys.extend(d.doc.guides.horizontal.iter().map(|g| g.round() as i32).filter(|y| *y > b.y0 && *y < b.y1));
    if xs.len() == 2 && ys.len() == 2 {
        return Err(EngineError::Other("the document has no guides inside the canvas".into()));
    }
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();
    let mut rects = Vec::new();
    for yw in ys.windows(2) {
        for xw in xs.windows(2) {
            rects.push(Rect::new(xw[0], yw[0], xw[1], yw[1]));
        }
    }
    let n = rects.len();
    s.edit("Slices From Guides", |doc, _| {
        // Photoshop replaces every existing slice.
        doc.slices.list.clear();
        for r in rects {
            let id = doc.slices.next_id().ok_or_else(exhausted_id)?;
            doc.slices.list.push(Slice { id, rect: r, ..Default::default() });
        }
        Ok(())
    })?;
    Ok(json!({"slices": n}))
}

/// `slice.set` with `"slices"` and `"offset"` (and `"coalesce"`, no other key): every named user slice moves by the
/// same whole pixels in one history step, "Drag Slices" (#26902; one slice: "Drag Slice"). Nothing moves unless every
/// slice can: each one exists, is a user slice, keeps representable corners and stays on the canvas.
fn move_slices(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "slice.set";
    let usage = "give \"slices\":[id…] with \"offset\":[dx,dy] and nothing else but \"coalesce\"";
    // The history-coalescing key is no slice option. "target" is one (the link target) and the move has none.
    let own = |k: &str| matches!(k, "slices" | "offset" | "coalesce");
    if p.as_object().is_some_and(|fields| fields.keys().any(|k| !own(k))) {
        return Err(bad(cmd, usage));
    }
    let listed = p.get("slices").and_then(Value::as_array).ok_or_else(|| bad(cmd, usage))?;
    let mut ids: Vec<u32> = Vec::new();
    for v in listed {
        let id = crate::commands::u32_id(cmd, "slices", v)?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let whole = |v: &Value| v.as_f64().map(f64::round).filter(|d| d.abs() <= f64::from(i32::MAX)).map(|d| d as i32);
    let offset = p.get("offset").and_then(Value::as_array).filter(|a| a.len() == 2).and_then(|a| Some((whole(&a[0])?, whole(&a[1])?)));
    let (dx, dy) = offset.ok_or_else(|| bad(cmd, "\"offset\" is [dx,dy] in whole pixels"))?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if ids.is_empty() {
        return Err(bad(cmd, usage));
    }
    let canvas = d.doc.bounds();
    let mut moved = Vec::with_capacity(ids.len());
    for &id in &ids {
        let sl = d.doc.slices.get(id).ok_or_else(|| bad(cmd, format!("no slice with id {id}")))?;
        if sl.origin != SliceOrigin::User {
            return Err(bad(cmd, format!("slice with id {id} is not a user slice")));
        }
        let r = sl.rect;
        let to = (|| Some(Rect::new(r.x0.checked_add(dx)?, r.y0.checked_add(dy)?, r.x1.checked_add(dx)?, r.y1.checked_add(dy)?)))()
            .ok_or_else(|| bad(cmd, format!("slice with id {id} cannot move that far")))?;
        if to.intersect(&canvas).is_empty() {
            return Err(bad(cmd, format!("slice with id {id} would be off the canvas")));
        }
        moved.push((id, to));
    }
    if (dx, dy) != (0, 0) {
        s.edit(if moved.len() > 1 { "Drag Slices" } else { "Drag Slice" }, |doc, _| {
            for &(id, to) in &moved {
                doc.slices.get_mut(id).ok_or_else(|| bad(cmd, "slice vanished"))?.rect = to;
            }
            Ok(())
        })?;
    }
    Ok(json!({"slices": ids, "moved": if (dx, dy) == (0, 0) { 0 } else { ids.len() }}))
}

fn set_slice(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "slice.set";
    if p.get("slices").is_some() || p.get("offset").is_some() {
        return move_slices(s, p);
    }
    let geometry = ["rect", "x", "y", "width", "height"];
    let rect = rect_param(p);
    if rect.is_none() && geometry.iter().any(|key| p.get(key).is_some()) {
        return Err(bad(cmd, "give a finite rectangle with positive dimensions and representable corners"));
    }
    let t = find(s, p, cmd)?;
    // Slice Select sends just the address and new geometry. Compare against the stored
    // slice, since the visible piece under the pointer can be smaller than the slice.
    let geometry_only = p.as_object().is_some_and(|fields| fields.keys().all(|k| matches!(k.as_str(), "slice" | "number") || geometry.contains(&k.as_str())));
    let label = if geometry_only
        && let (Target::Stored(id), Some(after)) = (t, rect)
        && let Some(sl) = s.active().and_then(|d| d.doc.slices.get(id))
        && sl.origin == SliceOrigin::User
        && sl.rect != after
    {
        if sl.rect.size() == after.size() { "Drag Slice" } else { "Resize Slices" }
    } else if geometry_only {
        "Slice Options"
    } else {
        // OK in Slice Options sends option fields: one step named as in the reference, for a user slice and for an
        // auto slice it promotes (#29410).
        "Edit Slice Options"
    };
    // Promoting an auto slice and its options are one user action (one history step), and
    // nothing is committed unless every option is valid and the slice stays on the canvas.
    let id = s.edit(label, |doc, _| {
        let id = store(doc, t)?;
        let canvas = doc.bounds();
        let sl = doc.slices.get_mut(id).ok_or_else(|| bad(cmd, "slice vanished"))?;
        apply_options(sl, p, cmd)?;
        if sl.rect.intersect(&canvas).is_empty() {
            return Err(bad(cmd, "slice is off the canvas"));
        }
        Ok(id)
    })?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    stored_json(&d.doc, id, &slices::resolve(&d.doc)).ok_or_else(|| bad(cmd, "slice vanished"))
}

/// Bring to Front, Bring Forward, Send Backward and Send to Back with Slice Select (#26575): moves the user slice
/// addressed by `p` in the stacking order of the user slices (the later slice wins where slices overlap), by
/// `"direction"`. Slice numbers follow the canvas, not the order: they stay while the slices are apart, but where two
/// slices overlap, a change of which is on top changes the pieces that are numbered, so a number from before may then
/// address the other slice (address the slice by `"slice"`, or read the numbers again, after arranging overlapping
/// ones). A slice already at that end changes nothing.
fn arrange(s: &mut Session, p: &Value) -> Result<Value> {
    let Arrangement { label, id, moves } = arrangement(s, p)?;
    let Some((from, into)) = moves else {
        return Ok(json!({"slice": id, "moved": false}));
    };
    s.edit(label, |doc, _| {
        // Taken out and put back at the other slice's place: above it going up, below it going down.
        let slice = doc.slices.list.remove(from);
        doc.slices.list.insert(into, slice);
        Ok(())
    })?;
    Ok(json!({"slice": id, "moved": true}))
}

/// What Arrange Slice does for a call: its history name, the slice, and the positions of the stored list it moves the
/// slice from and into (`None` when the slice is already at that end).
struct Arrangement {
    label: &'static str,
    id: u32,
    moves: Option<(usize, usize)>,
}

/// Judges an Arrange Slice call on the active document without changing anything: an unknown direction, a missing,
/// auto or layer-based slice is an error. [`arrange`], its enabled check and the floating-selection check before
/// dispatch share it, so each sees a refusal and an endpoint no-op alike.
fn arrangement(s: &Session, p: &Value) -> Result<Arrangement> {
    let cmd = "slice.arrange";
    let direction = p.get("direction").and_then(Value::as_str).ok_or_else(|| bad(cmd, "give \"direction\": front|forward|backward|back"))?;
    let label = match direction {
        "front" => "Bring Slice to Front",
        "forward" => "Bring Slice Forward",
        "backward" => "Send Slice Backward",
        "back" => "Send Slice to Back",
        other => return Err(bad(cmd, format!("unknown direction `{other}` (front|forward|backward|back)"))),
    };
    let id = stored(s, p, cmd)?;
    let list = &s.active().ok_or(EngineError::NoDocument)?.doc.slices.list;
    // The list positions of the user slices, bottom of the stacking order first.
    let users: Vec<usize> = list.iter().enumerate().filter(|(_, sl)| sl.origin == SliceOrigin::User).map(|(i, _)| i).collect();
    let at = users.iter().position(|&i| list[i].id == id).ok_or_else(|| bad(cmd, "only a user slice changes its stacking order"))?;
    let top = users.len() - 1;
    let to = match direction {
        "front" => top,
        "forward" => (at + 1).min(top),
        "backward" => at.saturating_sub(1),
        _ => 0,
    };
    Ok(Arrangement { label, id, moves: (to != at).then(|| (users[at], users[to])) })
}

/// Arrange Slice asked about the call it would run (`p` an object): greyed with the reason when the call is refused,
/// so the check before dispatch drops a floating selection refuses it first and leaves the piece floating. `None`
/// for other commands and for the menu-wide query (no params), which `has_slices` judges.
pub(crate) fn arrange_enabled(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    if id != "slice.arrange" || !p.is_object() {
        return None;
    }
    Some(unlocked(s).and_then(|()| {
        arrangement(s, p).map(|_| ()).map_err(|e| match e {
            EngineError::BadParams { msg, .. } => msg,
            other => other.to_string(),
        })
    }))
}

/// Whether a valid Arrange Slice call changes nothing (the slice is already at that end): dispatch keeps a floating
/// selection floating for it, as the call neither edits the document nor adds a History step.
pub(crate) fn arrange_does_nothing(s: &Session, id: &str, p: &Value) -> bool {
    id == "slice.arrange" && !s.slices_locked() && arrangement(s, p).is_ok_and(|a| a.moves.is_none())
}

fn promote(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "slice.promote";
    let t = find(s, p, cmd)?;
    // Layer-based slices promote too: they stop following their layer.
    let promotes = match t {
        Target::Auto(_) => true,
        Target::Stored(id) => s.active().and_then(|d| d.doc.slices.get(id)).is_some_and(|sl| sl.origin == SliceOrigin::Layer),
    };
    let id = match t {
        Target::Stored(id) if !promotes => id,
        _ => s.edit("Promote to User Slice", |doc, _| {
            let id = store(doc, t)?;
            if let Some(sl) = doc.slices.get_mut(id) {
                detach(sl);
            }
            Ok(id)
        })?,
    };
    Ok(json!({"slice": id}))
}

fn ids_param(s: &mut Session, p: &Value, cmd: &str) -> Result<Vec<u32>> {
    if let Some(a) = p.get("slices").and_then(Value::as_array) {
        let d = s.active().ok_or(EngineError::NoDocument)?;
        let ids: Vec<u32> = a.iter().map(|v| crate::commands::u32_id(cmd, "slices", v)).collect::<Result<Vec<_>>>()?;
        let ids: Vec<u32> = ids.into_iter().filter(|id| d.doc.slices.get(*id).is_some()).collect();
        if ids.is_empty() {
            return Err(bad(cmd, "none of the slices exist"));
        }
        return Ok(ids);
    }
    Ok(vec![stored(s, p, cmd)?])
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = ids_param(s, p, "slice.delete")?;
    let n = ids.len();
    s.edit("Delete Slice", |doc, _| {
        doc.slices.list.retain(|sl| !ids.contains(&sl.id));
        Ok(())
    })?;
    Ok(json!({"deleted": n}))
}

fn has_slices_to_combine(s: &Session) -> std::result::Result<(), String> {
    unlocked(s)?;
    let users = s.active().map_or(0, |d| d.doc.slices.list.iter().filter(|sl| sl.origin == SliceOrigin::User).count());
    if users >= 2 { Ok(()) } else { Err("Combine Slices needs two user slices".into()) }
}

/// What Combine Slices makes of the slices `ids`: the id of the lower of two user slices in the
/// stacking order, which keeps its id and place, and the bounding box of both (#26579). Layer-based
/// slices and three or more slices weren't measured, so they're refused and change nothing. So is
/// a list of more than two ids or one that names a slice twice, whichever slices it resolves to.
fn combined(doc: &Document, ids: &[u32]) -> std::result::Result<(u32, Rect), String> {
    if ids.len() > 2 {
        return Err("Combine Slices combines two slices at a time".into());
    }
    let mut picked: Vec<usize> = Vec::new();
    for &id in ids {
        let at = doc.slices.list.iter().position(|sl| sl.id == id).ok_or_else(|| format!("no slice with id {id}"))?;
        if doc.slices.list[at].origin != SliceOrigin::User {
            return Err(format!("slice {id} is not a user slice; only user slices combine"));
        }
        if picked.contains(&at) {
            return Err(format!("slice {id} is given twice; Combine Slices needs two different user slices"));
        }
        picked.push(at);
    }
    picked.sort_unstable();
    match picked[..] {
        [lower, upper] => {
            let (lower, upper) = (&doc.slices.list[lower], &doc.slices.list[upper]);
            Ok((lower.id, lower.rect.union(&upper.rect)))
        }
        [] | [_] => Err("Combine Slices needs two user slices".into()),
        _ => Err("Combine Slices combines two slices at a time".into()),
    }
}

/// Combine Slices asked about the slices it would combine (`"slices"`, the selected ones): greyed
/// unless they are two user slices, so the right-click entry is greyed with one slice selected.
/// A call without them is refused here too, before dispatch drops a floating piece. `None` for
/// other commands and for the menu-wide query (no params), which [`has_slices_to_combine`] judges.
pub(crate) fn combine_enabled(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    if id != "slice.combine" || !p.is_object() {
        return None;
    }
    Some((|| {
        unlocked(s)?;
        let ids = p.get("slices").and_then(Value::as_array).ok_or("give \"slices\":[id, id]")?;
        let ids: Vec<u32> = ids
            .iter()
            .map(|v| v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| format!("`slices` = {v} is not a slice id")))
            .collect::<std::result::Result<_, _>>()?;
        combined(&s.active().ok_or("no document open")?.doc, &ids).map(|_| ())
    })())
}

/// Combine Slices without its `"slices"` is refused with the params, before dispatch drops a
/// floating piece: a call with no params passes the menu-wide check in [`combine_enabled`].
pub(crate) fn precheck_combine(p: &Value) -> Result<()> {
    if p.get("slices").is_some_and(Value::is_array) { Ok(()) } else { Err(bad("slice.combine", "give \"slices\":[id, id]")) }
}

fn combine(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "slice.combine";
    let ids = p.get("slices").and_then(Value::as_array).ok_or_else(|| bad(cmd, "give \"slices\":[id, id]"))?;
    let ids: Vec<u32> = ids.iter().map(|v| crate::commands::u32_id(cmd, "slices", v)).collect::<Result<_>>()?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let (id, rect) = combined(&d.doc, &ids).map_err(|e| bad(cmd, e))?;
    s.edit("Combine Slices", |doc, _| {
        doc.slices.list.retain(|sl| sl.id == id || !ids.contains(&sl.id));
        doc.slices.get_mut(id).ok_or_else(|| bad(cmd, "slice vanished"))?.rect = rect;
        Ok(())
    })?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let number = slices::resolve(doc).iter().find(|r| r.id == Some(id)).map(|r| r.number);
    Ok(json!({"slice": id, "number": number}))
}

/// The most parts one Divide Slice makes. Resolving the slice list is quadratic in the slice count
/// (`slices::resolve`), so a 1000 x 1000 division, a million slices, left every later list or
/// export with ~5e11 steps of work (#1020).
const MAX_DIVIDE_PARTS: i32 = 10_000;

/// How one axis of a slice is cut: into a number of even parts, or into parts of a pixel size with
/// the last taking what is left.
#[derive(Clone, Copy)]
enum Cut {
    Count(i32),
    Size(u32),
}

impl Cut {
    /// The axis's cut from `count_key` or `size_key`; both is an error, neither is one part.
    fn param(p: &Value, cmd: &str, count_key: &str, size_key: &str) -> Result<Cut> {
        match (crate::commands::int(p, count_key), crate::commands::int(p, size_key)) {
            (Some(_), Some(_)) => Err(bad(cmd, format!("give \"{count_key}\" or \"{size_key}\", not both"))),
            (None, Some(size)) if size < 1 => Err(bad(cmd, format!("\"{size_key}\" is a whole number of pixels, at least 1"))),
            (None, Some(size)) => Ok(Cut::Size(size.min(i64::from(u32::MAX)) as u32)),
            (count, None) => Ok(Cut::Count(count.unwrap_or(1).clamp(1, 1000) as i32)),
        }
    }

    /// The parts the cut makes of an axis `len` pixels long.
    fn parts(self, len: u32) -> i64 {
        match self {
            Cut::Count(n) => i64::from(n),
            Cut::Size(size) => i64::from(len.div_ceil(size)),
        }
    }

    /// The edges of the parts of the axis `from..from + len`, first and last included.
    fn edges(self, from: i32, len: u32) -> Vec<i32> {
        let (from, len) = (i64::from(from), i64::from(len));
        match self {
            // Products can exceed i32 even when every interpolated edge fits the rect.
            // Each edge goes to the nearest pixel, and one exactly on half a pixel rounds down.
            Cut::Count(n) => (0..=i64::from(n)).map(|k| (from + (2 * len * k + i64::from(n) - 1) / (2 * i64::from(n))) as i32).collect(),
            Cut::Size(size) => {
                // Sizes and lengths are positive; signed div_ceil is unstable.
                let size_l = i64::from(size);
                let parts = (len + size_l - 1) / size_l;
                (0..parts).map(|k| (from + i64::from(size) * k) as i32).chain(std::iter::once((from + len) as i32)).collect()
            }
        }
    }
}

fn divide(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "slice.divide";
    let t = find(s, p, cmd)?;
    let down = Cut::param(p, cmd, "horizontal", "horizontalSize")?;
    let across = Cut::param(p, cmd, "vertical", "verticalSize")?;
    let r = match t {
        Target::Auto(r) => r,
        Target::Stored(id) => s.active().and_then(|d| d.doc.slices.get(id)).map(|sl| sl.rect).ok_or_else(|| bad(cmd, "no such slice"))?,
    };
    let (down_parts, across_parts) = (down.parts(r.height()), across.parts(r.width()));
    if down_parts == 1 && across_parts == 1 {
        return Err(bad(
            cmd,
            "give \"horizontal\" or \"horizontalSize\" (slices down) and/or \"vertical\" or \"verticalSize\" (slices across) that make more than one part",
        ));
    }
    let total = down_parts.saturating_mul(across_parts);
    if total > i64::from(MAX_DIVIDE_PARTS) {
        return Err(bad(cmd, format!("{down_parts} x {across_parts} = {total} parts is more than one division makes ({MAX_DIVIDE_PARTS})")));
    }
    if down_parts > i64::from(r.height()) || across_parts > i64::from(r.width()) {
        return Err(bad(cmd, "the slice is too small to divide that many times"));
    }
    let rows = down.edges(r.y0, r.height());
    let columns = across.edges(r.x0, r.width());
    let n = total as usize;
    // An auto slice is promoted inside the same step: one undo restores it.
    let ids = s.edit("Divide Slices", |doc, _| {
        let id = store(doc, t)?;
        let src = doc.slices.get(id).cloned().ok_or_else(|| bad(cmd, "no such slice"))?;
        let pos = doc.slices.list.iter().position(|sl| sl.id == id).unwrap_or(0);
        doc.slices.list.retain(|sl| sl.id != id);
        let mut ids = Vec::new();
        let mut parts = Vec::new();
        let mut next_id = doc.slices.next_id();
        for ys in rows.windows(2) {
            for xs in columns.windows(2) {
                let (x0, x1) = (xs[0], xs[1]);
                let (y0, y1) = (ys[0], ys[1]);
                let nid = if ids.is_empty() {
                    id
                } else {
                    let mut candidate = next_id.ok_or_else(exhausted_id)?;
                    if candidate == id {
                        candidate = candidate.checked_add(1).ok_or_else(exhausted_id)?;
                    }
                    next_id = candidate.checked_add(1);
                    candidate
                };
                ids.push(nid);
                // The first part keeps the original's options; the others start fresh.
                let base = if parts.is_empty() { Slice { origin: SliceOrigin::User, layer: None, ..src.clone() } } else { Slice::default() };
                parts.push(Slice { id: nid, rect: Rect::new(x0, y0, x1, y1), ..base });
            }
        }
        for (k, sl) in parts.into_iter().enumerate() {
            doc.slices.list.insert((pos + k).min(doc.slices.list.len()), sl);
        }
        Ok(ids)
    })?;
    Ok(json!({"slices": ids, "count": n}))
}

/// Which edge or centre of the selected slices Align and Distribute line up, on which axis.
#[derive(Clone, Copy)]
struct Anchor {
    /// `true` for left, horizontal centre and right (moves along x).
    horizontal: bool,
    /// 0 the start edge (left, top), 1 the centre, 2 the end edge (right, bottom).
    at: i64,
}

impl Anchor {
    fn parse(edge: &str) -> Option<Anchor> {
        let (horizontal, at) = match edge {
            "left" => (true, 0),
            "horizontalCenter" => (true, 1),
            "right" => (true, 2),
            "top" => (false, 0),
            "verticalCenter" => (false, 1),
            "bottom" => (false, 2),
            _ => return None,
        };
        Some(Anchor { horizontal, at })
    }

    /// The slice's extent along the anchor's axis.
    fn span(self, r: Rect) -> (i64, i64) {
        if self.horizontal { (i64::from(r.x0), i64::from(r.x1)) } else { (i64::from(r.y0), i64::from(r.y1)) }
    }

    /// Twice the anchor's coordinate on `r`, so centres stay whole numbers.
    fn key2(self, r: Rect) -> i64 {
        let (lo, hi) = self.span(r);
        match self.at {
            0 => 2 * lo,
            1 => lo + hi,
            _ => 2 * hi,
        }
    }

    /// `r` moved along the axis so twice its anchor coordinate is `num / den` (`den > 0`); half
    /// pixels round down, as the reference application does (112.5 becomes 112). How it rounds a
    /// negative position that is not a whole pixel was not measured, so that move is refused.
    fn moved(self, r: Rect, num: i64, den: i64) -> std::result::Result<Rect, Unmoved> {
        let (lo, hi) = self.span(r);
        let offset = self.key2(r) - 2 * lo;
        let n = num.checked_sub(offset.checked_mul(den).ok_or(Unmoved::Range)?).ok_or(Unmoved::Range)?;
        let q = den.checked_mul(2).ok_or(Unmoved::Range)?;
        if n < 0 && n % q != 0 {
            return Err(Unmoved::NegativeFraction);
        }
        let new_lo = n.div_euclid(q);
        let new_hi = new_lo.checked_add(hi - lo).ok_or(Unmoved::Range)?;
        let (a, b) = (i32::try_from(new_lo).map_err(|_| Unmoved::Range)?, i32::try_from(new_hi).map_err(|_| Unmoved::Range)?);
        Ok(if self.horizontal { Rect::new(a, r.y0, b, r.y1) } else { Rect::new(r.x0, a, r.x1, b) })
    }
}

/// Why a slice could not be moved to its aligned or distributed place.
#[derive(Clone, Copy)]
enum Unmoved {
    /// The new rectangle leaves the 32-bit coordinate range.
    Range,
    /// The exact new place is a negative coordinate that is not a whole pixel (a half, or a third
    /// when four slices are distributed), whose rounding was not measured in the reference
    /// application.
    NegativeFraction,
}

impl Unmoved {
    fn error(self, cmd: &str, what: &str) -> EngineError {
        match self {
            Unmoved::Range => bad(cmd, format!("the {what} slices leave the 32-bit coordinate range")),
            Unmoved::NegativeFraction => {
                bad(cmd, "unsupported: rounding a negative position that is not a whole pixel is not supported yet; the slices are unchanged")
            }
        }
    }
}

/// The stored user slices `"slices"` names, at least `min` of them, with their rectangles, in the
/// order given (repeats dropped). An unknown id, an auto slice or a layer-based slice is an error:
/// how the reference application aligns those was not measured, so they stay as they are.
fn user_slices(s: &Session, p: &Value, cmd: &str, min: usize) -> Result<Vec<(u32, Rect)>> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let a = p.get("slices").and_then(Value::as_array).ok_or_else(|| bad(cmd, "give \"slices\":[id…] (the selected user slices)"))?;
    let mut by_id = HashMap::new();
    for slice in &d.doc.slices.list {
        by_id.entry(slice.id).or_insert(slice);
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for v in a {
        let id = crate::commands::u32_id(cmd, "slices", v)?;
        let sl = by_id.get(&id).ok_or_else(|| bad(cmd, format!("no slice with id {id}")))?;
        if sl.origin != SliceOrigin::User {
            return Err(bad(cmd, format!("slice {id} is not a user slice; promote it first")));
        }
        if seen.insert(id) {
            out.push((id, sl.rect));
        }
    }
    if out.len() < min {
        return Err(bad(cmd, format!("select at least {min} user slices (got {})", out.len())));
    }
    Ok(out)
}

/// The new rectangles, unless one leaves the canvas (as with `slice.set`): then nothing moves.
fn on_canvas(s: &Session, moved: Vec<(u32, Rect)>, cmd: &str) -> Result<Vec<(u32, Rect)>> {
    let canvas = s.active().ok_or(EngineError::NoDocument)?.doc.bounds();
    match moved.iter().find(|(_, r)| r.intersect(&canvas).is_empty()) {
        Some((id, _)) => Err(bad(cmd, format!("slice {id} would leave the canvas; the slices are unchanged"))),
        None => Ok(moved),
    }
}

/// Writes the new rectangles as one history step named `label`; reports each slice's rectangle.
fn apply_rects(s: &mut Session, label: &str, moved: Vec<(u32, Rect)>, cmd: &str) -> Result<Value> {
    let report: Vec<Value> = moved.iter().map(|(id, r)| json!({"slice": id, "rect": [r.x0, r.y0, r.width(), r.height()]})).collect();
    s.edit(label, |doc, _| {
        let mut pending: HashMap<_, _> = moved.into_iter().collect();
        for slice in &mut doc.slices.list {
            if let Some(rect) = pending.remove(&slice.id) {
                slice.rect = rect;
            }
        }
        if !pending.is_empty() {
            return Err(bad(cmd, "slice vanished"));
        }
        Ok(())
    })?;
    Ok(json!({"slices": report}))
}

fn edge_param<'a>(p: &'a Value, cmd: &str) -> Result<&'a str> {
    p.get("edge").and_then(Value::as_str).ok_or_else(|| bad(cmd, "give \"edge\""))
}

/// Align: every selected slice's edge or centre goes to the same edge or centre of their union.
fn align(s: &mut Session, p: &Value) -> Result<Value> {
    let moved = aligned(s, p)?;
    apply_rects(s, "Align Slices", moved, "slice.align")
}

/// Where Align puts each selected slice, or why the call is refused; changes nothing.
fn aligned(s: &Session, p: &Value) -> Result<Vec<(u32, Rect)>> {
    let cmd = "slice.align";
    let edge = edge_param(p, cmd)?;
    let anchor = Anchor::parse(edge).ok_or_else(|| bad(cmd, format!("unknown edge `{edge}` (left|horizontalCenter|right|top|verticalCenter|bottom)")))?;
    let sel = user_slices(s, p, cmd, 2)?;
    let union = sel.iter().map(|(_, r)| *r).fold(Rect::EMPTY, |a, b| a.union(&b));
    let target = anchor.key2(union);
    let moved = sel
        .into_iter()
        .map(|(id, r)| anchor.moved(r, target, 1).map(|m| (id, m)))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| e.error(cmd, "aligned"))?;
    on_canvas(s, moved, cmd)
}

/// Distribute: the outermost selected slices stay; the others move so their edges or centres are
/// evenly spaced between them.
fn distribute(s: &mut Session, p: &Value) -> Result<Value> {
    let moved = distributed(s, p)?;
    apply_rects(s, "Distribute Slices", moved, "slice.distribute")
}

/// Where Distribute puts each selected slice, or why the call is refused; changes nothing.
fn distributed(s: &Session, p: &Value) -> Result<Vec<(u32, Rect)>> {
    let cmd = "slice.distribute";
    let edge = edge_param(p, cmd)?;
    let Some(anchor) = Anchor::parse(edge) else {
        // The options bar's two Distribute buttons and the Distribute Spacing icons changed
        // nothing in the reference application; until that is understood they are refused, never
        // reported as done.
        return Err(match edge {
            "vertical" | "horizontal" | "spacingVertical" | "spacingHorizontal" => {
                bad(cmd, format!("unsupported: distributing slices by `{edge}` is not supported yet; the slices are unchanged"))
            }
            _ => bad(
                cmd,
                format!(
                    "unknown edge `{edge}` (top|verticalCenter|bottom|left|horizontalCenter|right; vertical|horizontal|spacingVertical|spacingHorizontal are not supported yet)"
                ),
            ),
        });
    };
    let mut sel = user_slices(s, p, cmd, 3)?;
    // Stable: slices with the same edge keep the order they were given in.
    sel.sort_by_key(|(_, r)| anchor.key2(*r));
    let (Some(first), Some(last)) = (sel.first().map(|(_, r)| anchor.key2(*r)), sel.last().map(|(_, r)| anchor.key2(*r))) else {
        return Err(bad(cmd, "select at least 3 user slices"));
    };
    let gaps = i64::try_from(sel.len() - 1).map_err(|_| bad(cmd, "too many slices"))?;
    let moved = sel
        .into_iter()
        .enumerate()
        .map(|(i, (id, r))| {
            // Twice the i-th evenly spaced coordinate is `num / gaps`.
            let i = i64::try_from(i).map_err(|_| Unmoved::Range)?;
            let num = first.checked_mul(gaps).and_then(|f| f.checked_add((last - first).checked_mul(i)?)).ok_or(Unmoved::Range)?;
            anchor.moved(r, num, gaps).map(|m| (id, m))
        })
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| e.error(cmd, "distributed"))?;
    on_canvas(s, moved, cmd)
}

/// Align Slices and Distribute Slices are planned with the params, before dispatch drops a floating
/// piece: a call the plan refuses (no `"slices"`, an unknown edge or slice, a move that is not
/// supported or leaves the canvas) fails here as the parameter error the plan gives and leaves the
/// piece floating. Locked slices and a document without slices are left to `has_slices`, which
/// refuses them as a disabled command.
pub(crate) fn precheck_position(s: &Session, id: &str, p: &Value) -> Result<()> {
    let plan = match id {
        "slice.align" => aligned,
        "slice.distribute" => distributed,
        _ => return Ok(()),
    };
    if has_slices(s).is_err() {
        return Ok(());
    }
    if !p.get("slices").is_some_and(Value::is_array) {
        return Err(bad(id, "give \"slices\":[id…] (the selected user slices)"));
    }
    plan(s, p).map(|_| ())
}

fn list(s: &mut Session) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    // One entry per slice, in reading order of its first piece: auto slices as they resolve, a
    // stored slice once with its pieces; slices wholly covered by later ones follow.
    let resolved = slices::resolve(&d.doc);
    let mut listed = std::collections::HashSet::new();
    let mut all: Vec<Value> = Vec::new();
    for r in &resolved {
        match r.id {
            None => all.push(resolved_json(&d.doc, r)),
            Some(id) if listed.insert(id) => all.extend(stored_json(&d.doc, id, &resolved)),
            Some(_) => {}
        }
    }
    let canvas = d.doc.bounds();
    for sl in d.doc.slices.list.iter().filter(|sl| !listed.contains(&sl.id) && !sl.rect.intersect(&canvas).is_empty()) {
        all.extend(stored_json(&d.doc, sl.id, &resolved));
    }
    let warnings: Vec<String> = slices::overflow_warning(&d.doc).into_iter().collect();
    Ok(json!({"slices": all, "locked": s.slices_locked(), "warnings": warnings}))
}

/// The layers New Layer Based Slice makes a slice for, with their bounds: the active layer first,
/// then the other targets when every one of them can take a slice, else the active layer alone.
pub fn layer_based_bounds(s: &Session, p: &Value) -> Result<Vec<(LayerId, Rect)>> {
    let cmd = "layer.newLayerBasedSlice";
    let layer = layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let l = d.doc.layer(layer).ok_or(EngineError::NoLayer(layer))?;
    if d.doc.slices.list.iter().any(|sl| sl.layer == Some(layer)) {
        return Err(bad(cmd, "the layer already has a layer-based slice"));
    }
    let rect = layer_bounds_with_light(l, &d.doc.global_light);
    if rect.is_empty() {
        return Err(EngineError::Other("Could not create a layer based slice because the layer is empty".into()));
    }
    // Keep the active slice first so the returned id and bounds still describe it.
    let mut bounds = vec![(layer, rect)];
    for other in crate::layer_multi_cmds::targets(s, p)? {
        if other == layer {
            continue;
        }
        let l = d.doc.layer(other).ok_or(EngineError::NoLayer(other))?;
        let r = layer_bounds_with_light(l, &d.doc.global_light);
        // Mixed selections with an ineligible layer retain the single-layer behaviour.
        if r.is_empty() || d.doc.is_background(other) || d.doc.slices.list.iter().any(|sl| sl.layer == Some(other)) {
            bounds.truncate(1);
            break;
        }
        bounds.push((other, r));
    }
    Ok(bounds)
}

fn layer_based(s: &mut Session, p: &Value) -> Result<Value> {
    let bounds = layer_based_bounds(s, p)?;
    let rect = bounds[0].1;
    let label = if bounds.len() > 1 { "New Slices From Layers" } else { "New Slice From Layer" };
    let id = s.edit(label, |doc, _| {
        let first = doc.slices.next_id().ok_or_else(exhausted_id)?;
        let text = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let mut ids = first..=u32::MAX;
        for (layer, rect) in bounds {
            doc.slices.list.push(Slice {
                id: ids.next().ok_or_else(exhausted_id)?,
                origin: SliceOrigin::Layer,
                layer: Some(layer),
                rect,
                name: text("name"),
                url: text("url"),
                alt: text("alt"),
                ..Default::default()
            });
        }
        Ok(first)
    })?;
    Ok(json!({"slice": id, "rect": [rect.x0, rect.y0, rect.width(), rect.height()]}))
}

fn lock(s: &mut Session, p: &Value) -> Result<Value> {
    let id = s.active().ok_or(EngineError::NoDocument)?.doc.id;
    let was = s.slices_locked();
    let on = p.get("on").and_then(Value::as_bool).unwrap_or(!was);
    if on && !was {
        s.file_menu.slices_locked.push(id);
    } else if was && !on {
        s.file_menu.slices_locked.retain(|locked| *locked != id);
    }
    Ok(json!({"locked": on}))
}

fn clear(s: &mut Session) -> Result<Value> {
    let n = s.active().map_or(0, |d| d.doc.slices.list.len());
    s.edit("Clear Slices", |doc, _| {
        doc.slices.list.clear();
        Ok(())
    })?;
    Ok(json!({"cleared": n}))
}

pub fn specs() -> Vec<CommandSpec> {
    macro_rules! slice_options_schema {
        ($address:literal, $result:literal) => {
            concat!(
                "{",
                $address,
                r##""rect":[x,y,w,h]? (takes precedence) or "x":number?,"y":number?,"width":number?,"height":number? (supply these four together),"##,
                r##""name":text?,"kind"|"type":"image|img|noImage|none|no-image|table"? (kind takes precedence),"url":text?,"target":text?,"##,
                r##""message":text?,"alt":text?,"##,
                r##""cellText":text?,"cellTextIsHtml":bool?,"horizontalAlign":n? (nonnegative, capped at 4),"verticalAlign":n? (nonnegative, capped at 4),"##,
                r##""background":text? (none, empty, matte, or six hex digits with optional #),"outsets":int[4]? (top, left, bottom, right; clamped to ±10000)} "##,
                $result
            )
        };
    }
    macro_rules! spec {
        ($id:expr, $label:expr, $menu:expr, $params:expr, $enabled:expr, $run:expr) => {
            CommandSpec { id: $id, label: $label, menu: $menu, shortcut: None, params: $params, enabled: $enabled, journal: true, run: $run }
        };
    }
    vec![
        spec!(
            "slice.new",
            "Slice Tool",
            &[],
            slice_options_schema!("", "(requires a rectangle with positive dimensions) → {slice, number}"),
            unlocked,
            new_slice
        ),
        spec!("slice.fromGuides", "Slices From Guides", &[], "{} (replaces every slice by the grid of the canvas guides) → {slices}", unlocked, |s, _| {
            from_guides(s)
        }),
        spec!(
            "slice.set",
            "Slice Options…",
            &[],
            slice_options_schema!(
                r##""slice":id? or "number":n? (positive resolved slice number),"slices":[id…]?,"offset":[dx,dy]?,"##,
                "(give a slice ID or number; an auto slice is promoted, and changing geometry promotes a layer slice) → the slice; or only \"slices\" with \"offset\": those user slices all move by the offset in whole pixels as one history step, or none does → {slices, moved}"
            ),
            unlocked,
            set_slice
        ),
        spec!(
            "slice.promote",
            "Promote",
            &[],
            r##"{"slice":id? or "number":n? (positive resolved slice number)} (give a slice ID or number; auto or layer-based becomes user slice) → {slice}"##,
            unlocked,
            promote
        ),
        spec!("slice.delete", "Delete Slice", &[], r##"{"slice":id | "number":n | "slices":[id…]} → {deleted}"##, has_slices, delete),
        spec!(
            "slice.combine",
            "Combine Slices",
            &[],
            r##"{"slices":[id,id]} (two user slices become one of their bounding box, with the lower one's id and place) → {slice, number}"##,
            has_slices_to_combine,
            combine
        ),
        spec!(
            "slice.divide",
            "Divide Slice…",
            &[],
            r##"{"slice":id? or "number":n? (positive resolved slice number),"horizontal":n?=1 (slices down, clamped to 1–1000) or "horizontalSize":n? (height in pixels, at least 1),"vertical":n?=1 (slices across, clamped to 1–1000) or "verticalSize":n? (width in pixels, at least 1)} (give a slice ID or number; use either count or size per axis; the last sized part takes the rest; at most 10000 parts) → {slices,count}"##,
            unlocked,
            divide
        ),
        spec!(
            "slice.align",
            "Align Slices",
            &[],
            r##"{"slices":[id…] (at least 2 user slices),"edge":"left|horizontalCenter|right|top|verticalCenter|bottom"} (each slice's edge or centre goes to that of their union; a positive fractional start position rounds down; a negative fractional start position is refused and no slices move) → {slices:[{slice,rect:[x,y,w,h]}]}"##,
            has_slices,
            align
        ),
        spec!(
            "slice.distribute",
            "Distribute Slices",
            &[],
            r##"{"slices":[id…] (at least 3 user slices),"edge":"top|verticalCenter|bottom|left|horizontalCenter|right"} (the outer slices stay, the others' edges or centres are evenly spaced; a positive fractional start position (a half, or a third when four or more slices are distributed) rounds down; a negative fractional start position is refused and no slices move; "vertical", "horizontal", "spacingVertical" and "spacingHorizontal" are refused as not supported yet) → {slices:[{slice,rect:[x,y,w,h]}]}"##,
            has_slices,
            distribute
        ),
        spec!(
            "slice.arrange",
            "Arrange Slice",
            &[],
            r##"{"slice":id? or "number":n? (positive resolved slice number),"direction":"front|forward|backward|back"} (moves a user slice in the stacking order of the user slices; the slice on top wins where slices overlap; numbers follow the canvas, so they stay for slices that don't overlap, and for overlapping ones address the slice by id or read the numbers again after arranging) → {slice, moved}"##,
            has_slices,
            arrange
        ),
        CommandSpec {
            id: "slice.list",
            label: "List Slices",
            menu: &[],
            shortcut: None,
            params: "{} → {slices:[{number,id,origin:auto|layer|user,name,rect:[x,y,w,h],kind,layer,url,alt,…,pieces?:[{number,name,rect}] (a stored slice's visible parts; number null when wholly covered)}], locked}",
            enabled: has_doc,
            journal: false,
            run: |s, _| list(s),
        },
        spec!(
            "layer.newLayerBasedSlice",
            "New Layer Based Slice",
            &["Layer"],
            r##"{"layer":id?,"name":str?,"url":str?,"alt":str?} (follows the layer's bounds with effects) → {slice, rect}"##,
            has_layer_for_slice,
            layer_based
        ),
        spec!("view.lockSlices", "Lock Slices", &["View"], r##"{"on":bool? (default: toggle)} → {locked}"##, has_doc, lock),
        spec!("view.clearSlices", "Clear Slices", &["View"], "{} (deletes every user and layer-based slice) → {cleared}", has_slices, |s, _| clear(s)),
    ]
}

#[cfg(test)]
#[path = "slice_cmds/tests.rs"]
mod tests;

#[cfg(test)]
mod layer_slice_effect_bounds_tests;

#[cfg(test)]
#[path = "slice_cmds/divide_rounding_tests.rs"]
mod divide_rounding_tests;

#[cfg(test)]
#[path = "slice_cmds/history_name_tests.rs"]
mod history_name_tests;

#[cfg(test)]
#[path = "slice_cmds/matte_background_tests.rs"]
mod matte_background_tests;

#[cfg(test)]
#[path = "slice_cmds/select_history_names_tests.rs"]
mod select_history_names_tests;

#[cfg(test)]
#[path = "slice_cmds/align_tests.rs"]
mod align_tests;

#[cfg(test)]
#[path = "slices_from_layers_tests.rs"]
mod slices_from_layers_tests;

#[cfg(test)]
#[path = "slice_cmds/options_history_name_tests.rs"]
mod options_history_name_tests;

#[cfg(test)]
#[path = "slice_cmds/combine_tests.rs"]
mod combine_tests;

#[cfg(test)]
#[path = "slice_cmds/arrange_tests.rs"]
mod arrange_tests;

#[cfg(test)]
#[path = "slice_cmds/flatten_keeps_slices_tests.rs"]
mod flatten_keeps_slices_tests;

#[cfg(test)]
#[path = "slice_cmds/lock_per_document_tests.rs"]
mod lock_per_document_tests;
