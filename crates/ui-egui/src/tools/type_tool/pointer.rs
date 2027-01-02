//! The Type tool on the canvas host: a press on shown type edits it and its drag selects (type set in a font that
//! is not installed asks the missing-font question first), a press elsewhere starts new text on release (a point, a
//! paragraph box dragged out, or text on or in a path).
//!
//! While a session is open the text editor, the text frame and the type transform's move zone take their
//! presses first (`controls.rs`, shown before the tool runs); the editor commits on a background press.
//! A press that reaches the tool with a session open is therefore not the tool's, and the tool does nothing
//! with it.

use craft::behavior::geometry::SnapLine;
use craft::behavior::kurbo;
use craft::behavior::{Axis, CancelReason, Cursor, CursorIcon, PaintedCursor};
use craft::keymap::Mods;
use craft::ui::canvas::{CanvasTool, GestureSnap, Snap, ToolAction, ToolContext, ToolPath, ToolPointer, ToolRegion};
use craft::ui::primitives::{Draw, PaintShape, StrokeColor, StrokeWidth};
use craft::ui::style::DataColor;

use super::defaults::{default_style_params, mask_style_from_active_layer, type_style_from_active_layer};
use super::editing::begin_edit;
use super::layout::{HoverLayouts, hit_layer, hover_hit_layer, offset_at};

use super::{LayerId, MaskSelectionMode, PARAGRAPH_PLACEHOLDER, PLACEHOLDER, PhotocraftApp, Point, TextEdit, active_doc_id, json, session_key, text_layer};
use crate::canvas::tools::{FamilyTool, ToolScope};

#[cfg(test)]
#[path = "box_drag_snap_tests.rs"]
mod box_drag_snap_tests;

#[cfg(test)]
#[path = "alt_drag_from_centre_tests.rs"]
mod alt_drag_from_centre_tests;

pub(crate) fn box_shape(app: &PhotocraftApp, id: LayerId) -> Option<(f32, f32, f32, f32)> {
    match app.session.active().and_then(|s| text_layer(&s.doc, id).map(|t| t.shape.clone()))? {
        photocraft_doc::text::TextShape::Box { x, y, width, height } => Some((x, y, width, height)),
        _ => None,
    }
}

/// The Type family's state between passes, kept in `CanvasTools::type_tool`.
#[derive(Debug, Default)]
pub(crate) struct TypeState {
    /// Where the running press began, in document units: the corner of the box a drag makes (its centre with ⌥,
    /// `from_centre`), or the point of a click. Set by a press that starts new text, taken by its release.
    pub(super) press: Option<kurbo::Point>,
    /// Whether ⌥ was held at the press of the running gesture. Set with `press`, taken by its release: an Alt+drag
    /// opens the Paragraph Text Size dialog instead of making the box (#12044), the modifier read at the press.
    pub(super) press_alt: bool,
    /// Whether ⇧ alone was held at the press of the running gesture. Set with `press`, taken by its release: a
    /// Shift-only click can place new point text above the selection, and with a Type Mask tool it adds the mask's
    /// glyphs to the selection at its commit (#12508).
    press_shift: bool,
    /// Whether ⇧ and ⌥ were held together at the press of the running gesture. Set with `press`, taken by its
    /// release: a Type Mask started so is not measured and keeps replacing the selection (#12508), and the Horizontal
    /// Type tool's box is a square while both stay held (#29444).
    press_shift_alt: bool,
    /// The press of the running gesture began editing the type under it: its drag selects from the press to the
    /// pointer, as a drag on type already being edited does (#27103). The editor takes only presses made after it
    /// shows, so the tool follows this one. Set by that press, taken by its release, cleared by a cancel or `drain`.
    selecting: Option<EditDrag>,
    /// The press of this pass ended an open session (the editor commits on a background press): it starts no new
    /// text, as in Photoshop. Set by the canvas controls before the tool runs, taken by the press, cleared by `drain`.
    pub(super) began_with_session: bool,
    /// The press that ended a session held ⇧ with the Type tool: it starts new text at its release, in the same click
    /// (#17917), as a plain click there would (point text, or area text inside a closed work path; the path case is
    /// not measured). A drag from it (not measured) still makes nothing. Set with `press`, taken by its release.
    pub(super) shift_after_commit: bool,
    /// The pointer moved a box's least size from that press at some point of the gesture: a drag, even one that comes
    /// back to its start before release. Set by `drag`, taken by the release.
    pub(super) shift_after_commit_moved: bool,
    /// Where a secondary press on the text editor was released and the modifiers held then, taken once by the canvas
    /// body for the canvas menu (the editor's part takes the press, so the host never reports it).
    pub(super) context: Option<(egui::Pos2, Mods)>,
    /// The last hover type hit test ([`hover_hit`]): its key and the layer it found. The cursor asks every frame, and
    /// a miss lays out each type layer; this keeps a still pointer over an unchanged document from doing it again.
    hover_hit: std::cell::Cell<Option<(HoverKey, Option<LayerId>)>>,
    /// The layout of each type layer for the hover, so a moving pointer lays out no layer twice per revision.
    hover_layouts: std::cell::RefCell<HoverLayouts>,
    /// The glyph alternates flyout of a one-character mouse selection (`glyph_alternates`), from the drag that made
    /// the selection until the selection changes or the flyout closes.
    pub(super) glyph_flyout: super::glyph_alternates::FlyoutState,
    /// The text editor last shown over the open edit: the keypad Enter commits only while it has the keyboard
    /// (`editing::keypad_enter_commits`, #15084).
    pub(super) editor: Option<egui::Id>,
    /// Spell check as you type (`spell_underline`): the misspelled words of the edited text, the words Ignore All
    /// took this run, and the notice for languages without a dictionary.
    pub(super) spell: super::spell_underline::SpellState,
    /// The selection highlight and the line under the text that View › Extras hid in the open edit (`edit_marks`).
    pub(super) hidden_marks: Option<super::edit_marks::HiddenMarks>,
}

/// A press that began an edit, while its button is held.
#[derive(Debug)]
struct EditDrag {
    /// The edit session it began: the drag selects in no other.
    session: String,
    /// The pointer moved past the click distance. Until then the press is a click, which leaves a bare caret.
    moved: bool,
}

/// What a hover type hit depends on: the document and its revision, the document point, the zoom (the hit slop),
/// whether the font scan is done (the hover lays out no text before), and the shared font generation.
type HoverKey = (u64, u64, [u64; 2], u32, bool, u64);

impl TypeState {
    /// The text editor last shown over an edit.
    pub(crate) fn editor(&self) -> Option<egui::Id> {
        self.editor
    }

    pub(crate) fn take_context(&mut self) -> Option<(egui::Pos2, Mods)> {
        self.context.take()
    }
}

/// The Type tool for a pass (`tools::run`), for the four type tools.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut TypeState, snap: Option<Snap>) -> FamilyTool<'a> {
    Box::new(TypeTool { scope, state, snap })
}

/// Clears what no gesture is left to take: the press of a gesture that ended some other way, and the flag of a
/// press that never reached the tool.
pub(crate) fn drain(state: &mut TypeState, in_gesture: bool) {
    state.began_with_session = false;
    if !in_gesture {
        state.press = None;
        state.press_alt = false;
        state.shift_after_commit = false;
        state.shift_after_commit_moved = false;
        state.press_shift = false;
        state.press_shift_alt = false;
        state.selecting = None;
    }
}

/// The Type tool as the host runs it: the pass's scope over the app, and the family's state.
pub(crate) struct TypeTool<'a> {
    scope: &'a ToolScope<'a>,
    state: &'a mut TypeState,
    snap: Option<Snap>,
}

/// What a Type tool click on a path does, like Photoshop: inside a closed path, area type;
/// on a path's outline, type on the path from that point.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PathClick {
    Area { source: PathSource },
    OnPath { source: PathSource, subpath: usize, start: f64 },
}

/// The path a [`PathClick`] uses: the work path, a shape layer's path or a saved path.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PathSource {
    Work,
    Shape(u64),
    Saved(String),
}

impl PathSource {
    /// `params` with the key that names this path to `type.attachToPath` and `type.fillPath`.
    fn add_to(&self, mut params: serde_json::Value) -> serde_json::Value {
        match self {
            PathSource::Work => {}
            PathSource::Shape(id) => params["shape"] = json!(id),
            PathSource::Saved(name) => params["path"] = json!(name),
        }
        params
    }
}

/// Arc length (px) along `sub` from its first anchor to segment `seg` at curve parameter `t`.
fn arc_length_to(sub: &photocraft_doc::Subpath, seg: usize, t: f64) -> f64 {
    const PIECES: usize = 32;
    let eval = photocraft_vector::edit::eval;
    let length = |s: &[Point; 4], upto: f64| {
        (1..=PIECES)
            .fold((0.0, eval(s, 0.0)), |(len, prev), j| {
                let q = eval(s, upto * j as f64 / PIECES as f64);
                (len + (q.x - prev.x).hypot(q.y - prev.y), q)
            })
            .0
    };
    let segs = sub.segments();
    let whole: f64 = segs.iter().take(seg).map(|s| length(s, 1.0)).sum();
    whole + segs.get(seg).map_or(0.0, |s| length(s, t.clamp(0.0, 1.0)))
}

/// The path a Type tool click at document `(x, y)` would use: on the outline (within 6 screen px)
/// of the active shape layer's path, else of the path selected in the Paths panel (a saved path
/// or the work path), type on that path; inside a closed one, area type. The work path counts only
/// while the canvas draws it (selected in the Paths panel, #6551): a hidden Work Path left after
/// Load as Selection must not turn a plain click into type on or in it (#12704). None while
/// View › Show › Target Path (or Extras) hides paths.
pub(crate) fn path_target(app: &PhotocraftApp, x: f64, y: f64) -> Option<PathClick> {
    use photocraft_vector::edit::{Hit, hit};
    if !app.ui.view.shows(app.active_show().target_path) {
        return None;
    }
    let shape_path = crate::vector_ui::active_shape_path(app);
    let doc = &app.session.active()?.doc;
    // Only the horizontal Type tool starts type on a path: vertical type on a path is not laid
    // out yet.
    let vertical = app.ui.tool.is_vertical_type();
    let selected = match app.ui.selected_path.as_deref() {
        Some("work") => doc.work_path.as_ref().map(|w| (w, PathSource::Work)),
        // The vertical type tools on a saved path are not measured yet (#12704): they keep
        // making point text there.
        Some(_) if vertical => None,
        Some(name) => doc.paths.iter().find(|n| n.name == name).map(|n| (&n.path, PathSource::Saved(name.to_owned()))),
        None => None,
    };
    // The canvas hover runs this every frame and `hit` samples every segment, so a path with more
    // anchors than this is not a click target (the click and the pointer agree: plain point
    // text). 4096 anchors is far beyond hand-drawn paths and shapes yet keeps a frame cheap, and
    // it is the most `type.fillPath` accepts, so every area click target can be filled.
    const MAX_TARGET_KNOTS: usize = photocraft_text::area::MAX_AREA_KNOTS;
    let small = |path: &photocraft_doc::vector::Path| path.subpaths.iter().map(|s| s.knots.len()).fold(0usize, usize::saturating_add) <= MAX_TARGET_KNOTS;
    let tol = 6.0 / app.point_zoom().max(0.01) as f64;
    let outline = |path: &photocraft_doc::vector::Path, source: &PathSource| {
        let on_path = |sp: usize, k: usize, t: f64| {
            // Type on a path needs a segment to run along (`type.attachToPath` rejects one anchor).
            let sub = path.subpaths.get(sp).filter(|s| !vertical && s.knots.len() >= 2)?;
            Some(PathClick::OnPath { source: source.clone(), subpath: sp, start: arc_length_to(sub, k, t) })
        };
        match hit(path, Point::new(x, y), tol, &[]) {
            Some(Hit::Segment([sp, k], t)) => on_path(sp, k, t),
            Some(Hit::Anchor([sp, k])) => on_path(sp, k, 0.0),
            _ => None,
        }
    };
    let inside = |path: &photocraft_doc::vector::Path| photocraft_text::area::AreaShape::new(path, false).is_some_and(|a| a.contains(x as f32, y as f32));
    let shape = shape_path.as_ref().map(|(id, p)| (p, PathSource::Shape(*id)));
    for (path, source) in [shape, selected].into_iter().flatten().filter(|(p, _)| small(p)) {
        if let Some(c) = outline(path, &source) {
            return Some(c);
        }
        if inside(path) {
            return Some(PathClick::Area { source });
        }
    }
    None
}

/// What the Type tool's pointer over document `(x, y)` shows (#218): the path click a press there
/// would make, unless the press edits the type layer under it instead (an unshifted press on shown
/// type), where Photoshop keeps the plain I-beam. The type hit is only tested over a path, so a
/// hover elsewhere lays out nothing. Nothing while a type edit is open (a click then commits rather
/// than starting new type). While the button is held (`press` is where it went down) it is what the
/// release makes: nothing once the drag is a text box, else the path click at the press. The type hit is the
/// remembered [`hover_hit`], so a still pointer over a path lays out nothing again.
pub(crate) fn hover_path_target(
    app: &mut PhotocraftApp,
    state: &TypeState,
    x: f64,
    y: f64,
    shift: bool,
    press: Option<[f64; 2]>,
    point_zoom: f64,
) -> Option<PathClick> {
    if app.ui.text_edit.is_some() {
        return None;
    }
    if let Some(start) = press {
        // The press already passed over editing type (`press_at`), so no type hit test.
        return if makes_box(point_zoom, start, [x, y]) { None } else { path_target(app, start[0], start[1]) };
    }
    let target = path_target(app, x, y)?;
    (shift || hover_hit(app, state, x, y).is_none()).then_some(target)
}

/// The type layer a plain press at document `(x, y)` would edit ([`hit_layer`]), remembered in `state` for the same
/// document revision, point, zoom and shared font generation.
fn hover_hit(app: &mut PhotocraftApp, state: &TypeState, x: f64, y: f64) -> Option<LayerId> {
    let fonts = photocraft_text::try_shared().is_some();
    let generation = photocraft_text::fonts::shared_generation();
    let key = app.session.active().map(|st| (st.doc.id.0, st.revision, [x.to_bits(), y.to_bits()], app.point_zoom().to_bits(), fonts, generation));
    if let Some((k, hit)) = state.hover_hit.get()
        && Some(k) == key
    {
        return hit;
    }
    let hit = hover_hit_layer(app, &mut state.hover_layouts.borrow_mut(), x, y);
    if let Some(key) = key {
        state.hover_hit.set(Some((key, hit)));
    }
    hit
}

/// Whether a Horizontal Type press at document `(x, y)` (or the running press) starts new text rather than editing
/// the type under it (#12060): no edit open, and a running new-text press, ⇧ (it starts new text over old, as
/// `press_at` does), or no type layer a plain press would edit.
fn starts_new_text(app: &mut PhotocraftApp, state: &TypeState, x: f64, y: f64, shift: bool, pressing: bool) -> bool {
    app.ui.text_edit.is_none() && (pressing || shift || hover_hit(app, state, x, y).is_none())
}

/// The Horizontal Type tool's new-text pointer (#12060): an upright I-beam with a tick across its stem at the
/// baseline, inside a dotted box, as strokes around the hotspot, which sits on the I-beam's baseline point.
pub(crate) fn new_text_rings() -> Vec<Vec<egui::Pos2>> {
    use egui::pos2;
    // The I-beam: 14 points tall, 3 above the hotspot's baseline below it, serifs 6 wide.
    let mut rings = vec![
        vec![pos2(-3.0, -10.0), pos2(3.0, -10.0)],
        vec![pos2(0.0, -10.0), pos2(0.0, 4.0)],
        vec![pos2(-3.0, 4.0), pos2(3.0, 4.0)],
        vec![pos2(-2.0, 0.0), pos2(2.0, 0.0)],
    ];
    // The box, clear of the serifs, as dashes 2 points long with 1 point gaps.
    let (x0, y0, x1, y1) = (-9.0f32, -13.0f32, 9.0f32, 7.0f32);
    let mut dashes = |a: egui::Pos2, b: egui::Pos2| {
        let len = (b - a).length();
        let dir = (b - a) / len;
        let mut t = 0.0;
        while t < len {
            rings.push(vec![a + dir * t, a + dir * (t + 2.0).min(len)]);
            t += 3.0;
        }
    };
    dashes(pos2(x0, y0), pos2(x1, y0));
    dashes(pos2(x1, y0), pos2(x1, y1));
    dashes(pos2(x1, y1), pos2(x0, y1));
    dashes(pos2(x0, y1), pos2(x0, y0));
    rings
}

/// Whether a press at `start` released at `end` drags out a paragraph box rather than clicking
/// (at least 4 screen points both ways).
fn makes_box(point_zoom: f64, start: [f64; 2], end: [f64; 2]) -> bool {
    let (w, h) = ((end[0] - start[0]).abs(), (end[1] - start[1]).abs());
    let min = box_min(point_zoom);
    w >= min && h >= min
}

/// The least drag on each axis, in document units: 4 points on the receiving canvas.
fn box_min(point_zoom: f64) -> f64 {
    4.0 / point_zoom.max(0.01)
}

/// Whether the pointer moved from `start` to `end` by a box's least size on either axis: a drag, flat or thin too.
fn moved(point_zoom: f64, start: [f64; 2], end: [f64; 2]) -> bool {
    let min = box_min(point_zoom);
    (end[0] - start[0]).abs() >= min || (end[1] - start[1]).abs() >= min
}

/// The modifiers held at a gesture's press.
#[derive(Clone, Copy)]
struct PressKeys {
    alt: bool,
    shift: bool,
    shift_alt: bool,
}

struct BoxDrag {
    /// The drawn rectangle, not rounded: opposite corners, the first one at the press unless the box is drawn from
    /// its centre.
    corners: [kurbo::Point; 2],
    params: [f64; 4],
    lines: Vec<SnapLine>,
}

/// Whether the running drag draws its box from the press point as the centre (#29444), as `mods` stand now: the
/// Horizontal Type tool with ⌥ held, whenever it went down, and the Vertical Type Mask tool with ⌥ held since the press
/// and no selection (#12090). The other type tools and a drag up or to the left are not measured and draw from the corner.
fn from_centre(app: &PhotocraftApp, start: kurbo::Point, end: kurbo::Point, keys: PressKeys, mods: Mods) -> bool {
    mods.alt
        && end.x >= start.x
        && end.y >= start.y
        && match app.ui.tool {
            crate::state::Tool::Type => true,
            crate::state::Tool::VerticalTypeMask => keys.alt && !crate::canvas::tool_feedback::has_selection(app),
            _ => false,
        }
}

/// The raw motion decides if there is a box. Snap only its moving corner, using the live
/// modifiers (Control suspends snapping while held). The raw press point stays the corner or the centre. A
/// snapped axis saves both corners exactly. Round an unsnapped axis unless that would collapse its
/// span to zero. A drag [`from_centre`] mirrors the moving corner over the press; ⇧ held with ⌥ since the press makes the
/// Horizontal Type tool's box a square of twice the shorter axis.
fn box_drag(app: &PhotocraftApp, start: kurbo::Point, end: kurbo::Point, keys: PressKeys, mods: Mods, snap: Option<&Snap>, point_zoom: f64) -> Option<BoxDrag> {
    if !makes_box(point_zoom, [start.x, start.y], [end.x, end.y]) {
        return None;
    }
    let (target, mut lines) = snap
        .filter(|_| !keys.alt && app.ui.tool == crate::state::Tool::Type)
        .map_or_else(|| (end, Vec::new()), |snap| snap.point(end, mods, GestureSnap::default()));
    // A target at the anchor (or beyond it) must not collapse or reverse an otherwise valid drag.
    let accepted = |axis, anchor: f64, raw: f64, target: f64| {
        let directed_span = ((target - anchor) * (raw - anchor).signum()) as f32;
        directed_span > 0.0 && lines.iter().any(|line| line.along == axis)
    };
    let x = accepted(Axis::Y, start.x, end.x, target.x);
    let y = accepted(Axis::X, start.y, end.y, target.y);
    lines.retain(|line| if line.along == Axis::Y { x } else { y });
    let end = kurbo::Point::new(if x { target.x } else { end.x }, if y { target.y } else { end.y });
    let corners = if from_centre(app, start, end, keys, mods) {
        let mut half = end - start;
        if keys.shift_alt && mods.shift && app.ui.tool == crate::state::Tool::Type {
            let side = half.x.min(half.y);
            half = kurbo::Vec2::new(side, side);
        }
        [start - half, start + half]
    } else {
        [start, end]
    };
    let outline = kurbo::Rect::from_points(corners[0], corners[1]);
    let saved_axis = |origin: f64, span: f64, snapped| {
        let rounded = span.round();
        if snapped || rounded == 0.0 { (origin, span) } else { (origin.round(), rounded) }
    };
    let (left, width) = saved_axis(outline.x0, outline.width(), x);
    let (top, height) = saved_axis(outline.y0, outline.height(), y);
    let params = [left, top, width, height];
    Some(BoxDrag { corners, params, lines })
}

/// A press at document `(x, y)`: edits the type under it, or answers `Claimed` for a press that makes new text on
/// release. Type set in a font that is not installed is not edited at once: the press opens the missing-font question
/// and answers `Done`, and the answer starts the edit or not. With a session open the press is not the tool's (the editor, the frame or the move zone had it first).
/// With no session open a ⌘ press is the Move stand-in's (`Ignored`): ⌘ is the Move tool once the text is committed.
fn press_at(app: &mut PhotocraftApp, ctx: &egui::Context, x: f64, y: f64, mods: Mods) -> ToolAction {
    if app.ui.text_edit.is_some() {
        return ToolAction::Done;
    }
    if mods.cmd {
        return ToolAction::Ignored;
    }
    app.ui.type_insertion_style = None;
    // A ⇧-click starts new text over old, as in Photoshop. A Type Mask click on a text layer's
    // glyphs edits it as the Type tool does (#12075), unless ⇧ is held or the layer is only partly
    // locked: neither is measured, so those keep starting a new mask.
    let hit = hit_layer(app, x, y);
    let partly_locked = |id| app.session.active().map(|st| st.doc.effective_locks(id)).is_some_and(|l| l.any() && !l.all);
    if mods.shift || (app.ui.tool.is_type_mask() && hit.is_some_and(partly_locked)) {
        return ToolAction::Claimed;
    }
    let Some(id) = hit else { return ToolAction::Claimed };
    // Lock All (the layer's own or a group's) refuses the edit before it starts, as the engine
    // would refuse the first keystroke; the reference application says so in an alert (#12040).
    if app.session.active().is_some_and(|st| st.doc.effective_locks(id).all) {
        let _ = app.session.select_layer(id);
        crate::dialogs::alerts::alert(app, tl!("Could not use the type tool because the layer is locked."));
        return ToolAction::Done;
    }
    // Type set in a font that is not installed asks first (#21057); the answer starts the edit or not.
    // A Type Mask click keeps editing as before: the missing-font question is not measured for it.
    if !app.ui.tool.is_type_mask() && super::missing_font_alert::ask(app, id, x, y) {
        return ToolAction::Done;
    }
    start_edit_at(app, ctx, id, x, y, false);
    ToolAction::Done
}

/// Starts editing type layer `id` with a bare caret at document `(x, y)`, as a press on shown type does. With
/// `replace_missing` (the missing-font alert's Replace, #21057) the layer's missing fonts become the default font
/// first, inside the edit's own history step, and that step is named "Edit Type Layer".
pub(super) fn start_edit_at(app: &mut PhotocraftApp, ctx: &egui::Context, id: LayerId, x: f64, y: f64, replace_missing: bool) {
    let key = session_key(app);
    // The caret goes where the click landed in the layout the user saw: a replaced font moves the glyphs. The
    // replacement changes no characters, so the offset still names the same place.
    let seen = replace_missing.then(|| offset_at(app, id, x, y));
    // The layer is active before the replacement opens the edit's history step, so undo, redo and cancel return to
    // a step that has it active.
    let _ = app.session.select_layer(id);
    if replace_missing && !super::missing_font_alert::replace_in_session(app, id, &key) {
        return;
    }
    if begin_edit(app, ctx, id, &key).is_err() {
        return;
    }
    let off = seen.unwrap_or_else(|| offset_at(app, id, x, y));
    app.ui.text_edit = Some(TextEdit {
        layer: id.0,
        document: active_doc_id(app),
        caret: off,
        anchor: off,
        session: key,
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    // The frame commits an edit that is no mask while a Type Mask tool is in hand: edit with
    // the Type tool, as Move's double-click does, and give the mask tool back at the end.
    app.ui.text_edit_return_tool = app.ui.tool.is_type_mask().then_some(app.ui.tool);
    if app.ui.text_edit_return_tool.is_some() {
        let vertical =
            app.session.active().and_then(|st| text_layer(&st.doc, id)).is_some_and(|t| t.orientation == photocraft_doc::text::Orientation::Vertical);
        app.ui.tool = if vertical { crate::state::Tool::VerticalType } else { crate::state::Tool::Type };
    }
    // The reference application names the one step of Replace, typing and commit "Edit Type Layer" (#21057).
    if replace_missing {
        super::editing::name_edit_history(app);
    }
}

/// The settings a `type.create` is built from: the tool in hand (horizontal or vertical, and which
/// Type Mask), the options bar's type settings and the placeholder preference. A plain drag or a
/// click reads them live at its release, through [`TypeSnapshot::live`]. The Paragraph Text Size
/// dialog instead takes the snapshot when it opens and hands it to its OK (#12044): that dialog is
/// modal in the reference application, so nothing can change the tool or its options between the
/// Alt+drag and OK, and the box it makes uses what was active at the drag even when a control
/// changes them while the dialog is open.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeSnapshot {
    pub tool: crate::state::Tool,
    pub options: crate::state::ToolOptions,
    pub placeholder: bool,
    /// #12508: how the mask this gesture starts combines with the selection at its commit, read from
    /// the modifiers held at its press. The Paragraph Text Size dialog carries it with the rest of
    /// the snapshot, so the mask its OK creates combines the way the drag started.
    #[serde(default)]
    pub mask_start_mode: Option<MaskSelectionMode>,
}

impl TypeSnapshot {
    /// Read from the app as it stands at this moment: today's live reading, what the plain drag and
    /// the click create with. The start's mask mode comes from the press, so the caller sets it.
    #[cfg(test)]
    pub(crate) fn live(app: &PhotocraftApp) -> Self {
        Self::at_zoom(app, app.current_zoom())
    }

    /// `live` for the view the gesture ran in: the computed new-type size follows that view's zoom.
    pub(crate) fn at_zoom(app: &PhotocraftApp, zoom: f32) -> Self {
        let mut options = (*app.ui.tool_options).clone();
        // Only the gesture's snapshot takes the computed size: displaying it never rewrites saved tool defaults.
        // The active-layer inheritance in create_params still wins, and the other type tools keep their defaults.
        if let Some(size) = super::options_bar::creation_size_at_zoom(app, zoom) {
            options.type_size = size;
        }
        Self { tool: app.ui.tool, options, placeholder: app.session.prefs().type_.fill_new_type_layers_with_placeholder, mask_start_mode: None }
    }
}

/// #12508: the selection mode the modifiers held at the gesture's press give the mask's commit.
/// Measured: ⇧ at a click adds its glyphs to the existing selection, ⌥ at the start of a drag
/// subtracts them from it. The cases the issue marks *not measured* keep today's replace (no mode):
/// ⌥ at a click without a drag, ⇧⌥ at the start (no intersect was ever seen), ⇧ at the start of a
/// box drag, and ⌥ at a drag that found no selection to subtract from. `shift_at_press` is ⇧ alone,
/// `shift_alt_at_press` ⇧ and ⌥ together.
fn mask_start_mode(app: &PhotocraftApp, is_box: bool, alt_at_press: bool, shift_at_press: bool, shift_alt_at_press: bool) -> Option<MaskSelectionMode> {
    if !app.ui.tool.is_type_mask() || shift_alt_at_press {
        return None;
    }
    if shift_at_press && !is_box {
        return Some(MaskSelectionMode::Add);
    }
    (alt_at_press && is_box && crate::canvas::tool_feedback::has_selection(app)).then_some(MaskSelectionMode::Subtract)
}

/// The `type.create` parameters a Type-tool gesture ending now starts from: the placeholder or
/// empty text, the tool's orientation and the options bar's styles. The caller adds the geometry
/// (`box` for a dragged paragraph, `x`/`y` for point text), and [`create_layer`] adds the session's
/// `coalesce` key. `is_box` says whether the gesture that ends was a paragraph drag, which #12077's
/// mask style applies only to a click; `s` names the tool and settings to create with.
pub(crate) fn create_params(app: &PhotocraftApp, is_box: bool, s: &TypeSnapshot) -> serde_json::Value {
    let mask = s.tool.is_type_mask();
    // Preferences ▸ Type: "Fill new type layers with placeholder text" (on by default). The
    // Horizontal Type Mask gets the Type tool's placeholder, as Photoshop's does (#12072); the
    // vertical mask's placeholder is not measured yet, so it keeps starting empty.
    let placeholder = s.tool != crate::state::Tool::VerticalTypeMask && s.placeholder;
    // A dragged box gets the whole Lorem ipsum paragraph (#12046); the Horizontal Type Mask's box follows the Type
    // tool's, as #12072 measured.
    let text = match (placeholder, is_box) {
        (false, _) => "",
        (true, true) => PARAGRAPH_PLACEHOLDER,
        (true, false) => PLACEHOLDER,
    };
    let mut p = default_style_params(app, &s.options);
    // #12077: the measured case - a click, not a paragraph box, with the Horizontal Type Mask over
    // a horizontal text layer - starts the mask in that layer's font, style and size, as the
    // options bar shows them for the layer. The vertical mask and a box drag are not measured in
    // the issue, so they keep today's tool options. #17913: a Type tool click does the same.
    let style = match s.tool {
        _ if is_box => None,
        crate::state::Tool::HorizontalTypeMask if mask => mask_style_from_active_layer(app),
        crate::state::Tool::Type => type_style_from_active_layer(app),
        _ => None,
    };
    if let Some(style) = style
        && let (Some(params), Some(style)) = (p.as_object_mut(), style.as_object())
    {
        params.extend(style.clone());
    }
    p["text"] = json!(text);
    // #12047: the reference application shows a new type layer under the document's generic
    // "Layer N" name while its text is still being edited, and names it after the text only at
    // the first commit (`commit_here` in editing.rs sends `type.edit` with `name`). A name given
    // here is the tool's, not one its text derived: `provisionalName` makes the engine leave it
    // alone while typing, even when the text reads "Layer 1" too.
    if let Some(st) = app.session.active() {
        p["name"] = json!(st.doc.next_layer_name("Layer"));
        p["provisionalName"] = json!(true);
    }
    p["orientation"] = json!(if s.tool.is_vertical_type() { "vertical" } else { "horizontal" });
    p
}

/// Create the type layer `p` describes, and finish what a released Type-tool gesture does with it:
/// the path target of a click, the options bar's antialiasing, the Type Mask tools' hidden working
/// layer, and the edit session with the placeholder selected. `s` is the snapshot `p` was built
/// from, so the antialiasing and the Type Mask handling follow those settings and not the live ones.
/// The id of the new layer, or why creating it failed (the status bar already says so, since
/// [`PhotocraftApp::run`] reported it).
pub(crate) fn create_layer(app: &mut PhotocraftApp, mut p: serde_json::Value, target: Option<PathClick>, s: &TypeSnapshot) -> Result<u64, String> {
    let o = &s.options;
    let mask = s.tool.is_type_mask();
    let vertical_mask = s.tool == crate::state::Tool::VerticalTypeMask;
    let n = p.get("text").and_then(serde_json::Value::as_str).unwrap_or("").chars().count();
    let key = session_key(app);
    p["coalesce"] = json!(key);
    // The tool's method, Sharp unless changed, is the new layer's (#9938), set in the creation itself so that a recorded
    // action folds the typed text into that step. A Type Mask still starts Smooth when the tool is at Sharp: its method is
    // not measured (#28616).
    if !(mask && o.type_aa == "sharp") {
        p["antialias"] = json!(o.type_aa);
    }
    let from_preset = super::chosen_preset::in_force(app);
    let before = app.session.active().filter(|_| mask).map(|st| (st.active_layer, st.selected_layers.clone(), st.layer_anchor));
    // #17921: `type.create` is refused in Indexed Color, Bitmap and Multichannel documents, but the
    // tools still edit and show their text on this working layer there; the commit decides what it
    // becomes. Only this call makes it past the refusal.
    // The document a Type Mask starts from: History may list another state before the mask's first (non-linear
    // History moves the later states in between), so Cancel and Undo compare with this one (#33252).
    let start = app.session.active().filter(|_| mask).map(|st| st.doc.clone());
    app.session.type_tool_working_layer = true;
    let made = app.run("type.create", p);
    app.session.type_tool_working_layer = false;
    let v = made?;
    let Some(id) = v.get("layer").and_then(serde_json::Value::as_u64) else {
        return Err("type.create returned no layer".to_string());
    };
    // A failed follow-up leaves point text; say why instead of passing over it.
    let follow_up = match &target {
        Some(PathClick::Area { source }) => app.run("type.fillPath", source.add_to(json!({"layer": id, "coalesce": key}))),
        Some(PathClick::OnPath { source, subpath, start }) => {
            app.run("type.attachToPath", source.add_to(json!({"layer": id, "subpath": subpath, "start": start, "coalesce": key})))
        }
        None => Ok(serde_json::Value::Null),
    };
    if let Err(e) = follow_up {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    // A Type Mask's text is a hidden working layer: the canvas shows the mask overlay
    // instead, and committing turns it into the selection.
    if mask {
        let _ = app.run("layer.setProps", json!({"layer": id, "visible": false, "coalesce": key}));
        if let Some((active, selected, anchor)) = &before {
            let _ = app.session.restore_layer_selection(*active, selected, *anchor);
        }
        app.ui.type_mask_layer_changes = Some(app.session.active_layer_changes());
        app.ui.type_mask_start = start;
        // The session's one state is the mask's from the start, not a New Type Layer (#12071); the
        // Vertical Type Mask tool's state is named after that tool (#29460).
        if let Some(st) = app.session.active_mut() {
            st.history.set_current_label(if vertical_mask {
                photocraft_engine::type_mask_cmds::VERTICAL_TYPE_MASK_LABEL
            } else {
                photocraft_engine::type_mask_cmds::TYPE_MASK_LABEL
            });
        }
    }
    if from_preset {
        super::chosen_preset::new_text_started(app, &key);
    }
    // Like Photoshop: the placeholder is selected, so typing replaces it.
    app.ui.text_edit = Some(TextEdit {
        layer: id,
        document: active_doc_id(app),
        caret: n,
        anchor: 0,
        session: key,
        created: true,
        mask,
        mask_start_mode: s.mask_start_mode,
        vertical_mask,
    });
    app.ui.text_edit_return_tool = None;
    Ok(id)
}

/// A release that makes new text: from `start` to `end` in document units. A drag of at least 4 screen points both
/// ways makes a paragraph box; anything less is a click, which makes point text, or text on or in the path under it.
/// `keys` are the modifiers held at the press of the gesture; `zoom` is the device-pixel zoom of the view it ran in.
fn create_text(app: &mut PhotocraftApp, start: [f64; 2], end: [f64; 2], drag: Option<BoxDrag>, keys: PressKeys, zoom: f32) {
    let PressKeys { alt: alt_at_press, shift: shift_at_press, shift_alt: shift_alt_at_press } = keys;
    let is_box = drag.is_some();
    // A plain drag or click reads the tool, its options and the placeholder preference as they
    // stand at its release, as they always have (#12044). The Paragraph Text Size dialog below
    // takes this same snapshot, so the mask it creates combines the way this gesture started
    // (#12508).
    let mut snapshot = TypeSnapshot::at_zoom(app, zoom);
    snapshot.mask_start_mode = mask_start_mode(app, is_box, alt_at_press, shift_at_press, shift_alt_at_press);
    // The reference application (#12044, #29448): Alt+drag sizes the new paragraph box in the
    // Paragraph Text Size dialog instead of committing the drag, and its OK creates the text. A
    // drag up or to the left of its start is measured for the Horizontal Type tool only, so the
    // Vertical Type, Horizontal Type Mask and Vertical Type Mask tools keep the plain box there.
    // Alt+click (a drag too small for a box) stays point text. The dialog prefills the rectangle the
    // drag drew, from the centre or the corner (`box_drag`), and OK keeps its top-left (#29444).
    let right_and_down = end[0] >= start[0] && end[1] >= start[1];
    let sizes_in_dialog = match app.ui.tool {
        crate::state::Tool::Type => true,
        crate::state::Tool::VerticalType | crate::state::Tool::HorizontalTypeMask | crate::state::Tool::VerticalTypeMask => right_and_down,
        _ => false,
    };
    if let Some(drag) = drag.as_ref().filter(|_| alt_at_press && sizes_in_dialog) {
        let drawn = kurbo::Rect::from_points(drag.corners[0], drag.corners[1]);
        crate::paragraph_text_size::open(app, [drawn.x0, drawn.y0], drawn.width(), drawn.height(), end, &snapshot);
        return;
    }
    let mask = app.ui.tool.is_type_mask();
    // A click (not a drag) with the Type tool on a path: area type inside a closed path, type
    // on the path on its outline. The Type Mask tools ignore paths.
    let target = if !mask && !is_box { path_target(app, start[0], start[1]) } else { None };
    let mut p = create_params(app, is_box, &snapshot);
    if let Some(drag) = drag {
        p["box"] = json!(drag.params);
    } else {
        p["x"] = json!(start[0].round());
        p["y"] = json!(start[1].round());
        if shift_at_press && snapshot.tool == crate::state::Tool::Type && target.is_none() {
            p["aboveSelected"] = json!(true);
        }
    }
    let _ = create_layer(app, p, target, &snapshot);
}

impl TypeTool<'_> {
    /// Puts the caret of the edit this gesture began at the character under `pointer`; the anchor stays at the press.
    fn select_to(&self, pointer: &ToolPointer, cx: &ToolContext<'_>) {
        let (Some(drag), Some(space)) = (self.state.selecting.as_ref(), cx.space()) else { return };
        let at = space.view.to_doc(pointer.pos);
        self.scope.with_app(|app| {
            let Some(layer) = app.ui.text_edit.as_ref().filter(|ed| ed.session == drag.session).map(|ed| LayerId(ed.layer)) else { return };
            let caret = offset_at(app, layer, at.x, at.y);
            if let Some(ed) = app.ui.text_edit.as_mut() {
                ed.caret = caret;
            }
        });
    }

    fn current_box(&self, cx: &ToolContext<'_>) -> Option<BoxDrag> {
        cx.gesture_id()?;
        let start = self.state.press?;
        let space = cx.space()?;
        let end = space.view.to_doc(cx.pointer?.pos);
        // Shift drags after committing text keep the ordinary outline.
        let snap = self.snap.as_ref().filter(|_| !self.state.shift_after_commit);
        let mods = Mods { alt: cx.mods.alt && !self.state.shift_after_commit, ..cx.mods };
        let keys = PressKeys { alt: self.state.press_alt, shift: self.state.press_shift, shift_alt: self.state.press_shift_alt };
        self.scope.with_app(|app| box_drag(app, start, end, keys, mods, snap, space.view.zoom))
    }
}

impl CanvasTool for TypeTool<'_> {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let Some(space) = cx.space() else { return ToolAction::Ignored };
        // The press that ended a session (the editor's commit on a background press) only commits, unless ⇧ is held
        // with the Type tool: then it also starts new text at the click, as in the reference (#17917). The
        // vertical and mask tools are not measured and keep committing only.
        let ended = std::mem::take(&mut self.state.began_with_session);
        let shift_new = ended && pointer.mods.shift && self.scope.with_app(|app| app.ui.tool == crate::state::Tool::Type && app.ui.text_edit.is_none());
        if ended && !shift_new {
            return ToolAction::Done;
        }
        let at = space.view.to_doc(pointer.pos);
        let ctx = self.scope.ctx().clone();
        let (action, began) = self.scope.with_app(|app| {
            let idle = app.ui.text_edit.is_none();
            let action = press_at(app, &ctx, at.x, at.y, pointer.mods);
            let began = app.ui.text_edit.as_ref().filter(|_| idle).map(|ed| EditDrag { session: ed.session.clone(), moved: false });
            (action, began)
        });
        self.state.shift_after_commit = shift_new && action == ToolAction::Claimed;
        self.state.shift_after_commit_moved = false;
        self.state.press = (action == ToolAction::Claimed).then_some(at);
        self.state.press_alt = action == ToolAction::Claimed && pointer.mods.alt;
        self.state.press_shift = action == ToolAction::Claimed && pointer.mods.shift && !pointer.mods.alt && !pointer.mods.cmd && !pointer.mods.ctrl;
        self.state.press_shift_alt = action == ToolAction::Claimed && pointer.mods.shift && pointer.mods.alt;
        self.state.selecting = began;
        // A press that began an edit keeps its gesture, so its drag selects.
        if self.state.selecting.is_some() { ToolAction::Claimed } else { action }
    }

    /// With an edit open and the type box hidden, another type layer is the tool's over the edit's move reach and
    /// caret: a press there commits the edit (`claimed_regions`). With ⌘ held the box shows, and its own reach rules.
    fn regions(&self) -> Vec<ToolRegion> {
        let mods = craft::ui::runtime::pointer::mods(self.scope.ctx());
        let regions = self.scope.with_app(|app| {
            let box_shown = app.ui.tool.is_type() && crate::type_transform::whole_box(app, mods);
            if crate::type_transform::active(app) || box_shown {
                return Vec::new();
            }
            super::layout::claimed_regions(app)
        });
        regions.into_iter().map(ToolRegion::polygon).collect()
    }

    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        if self.snap.is_none() {
            return;
        }
        if let Some(drag) = self.current_box(cx) {
            cx.add_snapped(drag.lines);
        }
    }

    /// The ⇧-press that committed follows every move until it has moved, so a drag out and back within one pass still
    /// reads as a drag, not a click.
    fn takes_every_move(&self) -> bool {
        self.state.shift_after_commit && !self.state.shift_after_commit_moved
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(drag) = self.state.selecting.as_mut() {
            drag.moved = true;
            self.select_to(pointer, cx);
            return;
        }
        let (Some(start), Some(space)) = (self.state.press, cx.space()) else { return };
        if !self.state.shift_after_commit || self.state.shift_after_commit_moved {
            return;
        }
        let at = space.view.to_doc(pointer.pos);
        self.state.shift_after_commit_moved = moved(space.view.zoom, [start.x, start.y], [at.x, at.y]);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if self.state.selecting.as_ref().is_some_and(|drag| drag.moved) {
            self.select_to(pointer, cx);
        }
        if let Some(drag) = self.state.selecting.take() {
            if drag.moved {
                self.state.glyph_flyout.tool_drag_ended(drag.session);
                craft::ui::runtime::frame::request_repaint(self.scope.ctx());
            }
            return;
        }
        let Some(start) = self.state.press.take() else { return };
        let alt = std::mem::take(&mut self.state.press_alt);
        let after_commit = std::mem::take(&mut self.state.shift_after_commit);
        let dragged = std::mem::take(&mut self.state.shift_after_commit_moved);
        let shift_alt = std::mem::take(&mut self.state.press_shift_alt);
        let shift = std::mem::take(&mut self.state.press_shift);
        let Some(space) = cx.space() else { return };
        let end = space.view.to_doc(pointer.pos);
        let ctx = self.scope.ctx().clone();
        let zoom = (space.view.zoom * f64::from(ctx.pixels_per_point())) as f32;
        self.scope.with_app(|app| {
            // A ⇧-drag from the press that committed is not measured: it makes nothing, as before, whether or not it
            // is big enough for a box, and also when it comes back near its start before release.
            if after_commit && (dragged || moved(space.view.zoom, [start.x, start.y], [end.x, end.y])) {
                return;
            }
            let keys = PressKeys { alt, shift, shift_alt };
            let drag = box_drag(app, start, end, keys, pointer.mods, self.snap.as_ref(), space.view.zoom);
            create_text(app, [start.x, start.y], [end.x, end.y], drag, keys, zoom);
            // The new session's editor takes the keyboard from the pass it opens, as an edit of existing text does.
            if app.ui.text_edit.is_some() {
                super::editing::focus_editor(&ctx);
            }
        });
    }

    fn cancel(&mut self, _reason: CancelReason, _cx: &mut ToolContext<'_>) {
        self.state.press = None;
        self.state.press_alt = false;
        self.state.press_shift = false;
        self.state.press_shift_alt = false;
        self.state.selecting = None;
        self.state.began_with_session = false;
        self.state.shift_after_commit = false;
        self.state.shift_after_commit_moved = false;
    }

    /// The box a drag makes, in document axes (#7063): a white line under a black dashed one, so it reads on any
    /// image. Nothing paints without a drag, and a drag too small to make a box makes none.
    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let (Some(drag), Some(space)) = (self.current_box(cx), cx.space()) else { return };
        let [start, end] = drag.corners;
        let corner = |x: f64, y: f64| space.view.to_screen(kurbo::Point::new(x, y));
        let ring = [corner(start.x, start.y), corner(end.x, start.y), corner(end.x, end.y), corner(start.x, end.y)];
        draw.stroke(&PaintShape::Polygon(ring.to_vec()), StrokeWidth::Thin, StrokeColor::Data(DataColor::new(egui::Color32::WHITE)));
        let closed = [ring[0], ring[1], ring[2], ring[3], ring[0]];
        draw.dashed(&closed, draw.dashes(), StrokeWidth::Thin, StrokeColor::Data(DataColor::new(egui::Color32::BLACK)));
    }

    /// With no text being edited `press_at` leaves a ⌘ press to the Move stand-in, so ⌘ shows its pointer too (#28294).
    fn lends(&self, cx: &ToolContext<'_>) -> bool {
        cx.mods.cmd && self.scope.with_app(|app| app.ui.text_edit.is_none())
    }

    /// The I-beam (turned in vertical type) and the path cursor over what a click would start text on or in. The
    /// Horizontal Type tool's I-beam sits in a dotted box where a click starts new text, and is plain over type a click
    /// would edit (#12060). The type transform's box (the move cursor in its move reach just outside the text being
    /// typed) and the text frame set their own cursors over their parts. Type is not among the Other Cursors tools
    /// production swaps for the precise cursor (cw.C9).
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        let (Some(pointer), Some(space)) = (cx.pointer, cx.space()) else { return Cursor::System(CursorIcon::Text) };
        let at = space.view.to_doc(pointer.pos);
        let press = self.state.press.filter(|_| cx.gesture_id().is_some()).map(|p| [p.x, p.y]);
        self.scope.with_app(|app| match hover_path_target(app, self.state, at.x, at.y, cx.mods.shift, press, space.view.zoom) {
            Some(PathClick::Area { .. }) => Cursor::from(PaintedCursor::type_on(false)),
            Some(PathClick::OnPath { .. }) => Cursor::from(PaintedCursor::type_on(true)),
            // The Vertical Type tool's I-beam lies on its side inside a dotted box, over text too; the
            // Vertical Type Mask tool's has no box (#12063).
            None if app.ui.tool == crate::state::Tool::VerticalType => Cursor::from(PaintedCursor::strokes(super::vertical_cursor::rings())),
            None if app.ui.tool.is_vertical_type() => Cursor::System(CursorIcon::VerticalText),
            None if app.ui.tool == crate::state::Tool::Type && starts_new_text(app, self.state, at.x, at.y, cx.mods.shift, press.is_some()) => {
                Cursor::from(PaintedCursor::strokes(new_text_rings()))
            }
            None => Cursor::System(CursorIcon::Text),
        })
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the type.create command")
    }
}

#[cfg(test)]
#[path = "mask_placeholder_tests.rs"]
mod mask_placeholder_tests;

#[cfg(test)]
#[path = "paragraph_placeholder_tests.rs"]
mod paragraph_placeholder_tests;

#[cfg(test)]
#[path = "mask_click_text_layer_tests.rs"]
mod mask_click_text_layer_tests;

#[cfg(test)]
#[path = "mask_active_layer_style_tests.rs"]
mod mask_active_layer_style_tests;

#[cfg(test)]
#[path = "new_text_active_style_tests.rs"]
mod new_text_active_style_tests;

#[cfg(test)]
#[path = "new_text_default_type_styles_tests.rs"]
mod new_text_default_type_styles_tests;

#[cfg(test)]
#[path = "new_text_topmost_selected_tests.rs"]
mod new_text_topmost_selected_tests;

#[cfg(test)]
#[path = "../../canvas/type_cursor_tests.rs"]
mod type_cursor_tests;
