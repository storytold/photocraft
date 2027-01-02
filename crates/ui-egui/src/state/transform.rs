use super::{Deserialize, Serialize};

use craft::behavior::geometry::TransformMode;
use craft::behavior::geometry::quad::{BoxDrag, BoxPart, BoxState};
use craft::behavior::kurbo::{Point, Rect, Vec2};
use craft::draw::ui::transform::{TransformPhase, TransformSession, TransformSettings, TransformWarp};
use craft::imaging::ui::warp::{CylinderValues, WarpMesh};
use craft::keymap::Mods;
use photocraft_algo::transform::Homography;
use photocraft_geom::warp::BezierMesh;
use serde_json::{Value, json};

/// The source frame as `[x0, y0, x1, y1]`, the form the engine commands and the record take.
fn rect_array(r: Rect) -> [f64; 4] {
    [r.x0, r.y0, r.x1, r.y1]
}

/// A box's corners as `[[x, y]; 4]`, the form the engine commands and the record take.
fn quad_array(q: [Point; 4]) -> [[f64; 2]; 4] {
    q.map(|p| [p.x, p.y])
}

/// The camelCase name the record gives a mode.
fn mode_name(mode: TransformMode) -> &'static str {
    match mode {
        TransformMode::Scale => "scale",
        TransformMode::Rotate => "rotate",
        TransformMode::Skew => "skew",
        TransformMode::Distort => "distort",
        TransformMode::Perspective => "perspective",
        _ => "free",
    }
}

/// The app's warp as the framework session holds it in the Warp phase: PhotoCraft's [`Warp`](photocraft_geom::warp::Warp)
/// with the control mesh the imaging warp grid edits, copied once when the warp is made.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionWarp {
    /// The warp before [`moved`](Self::moved); [`applied`](Self::applied) is the one the engine commands take.
    pub warp: photocraft_geom::warp::Warp,
    /// The warp's control mesh in the imaging library's form, where the canvas shows it: moved by
    /// [`moved`](Self::moved).
    pub mesh: WarpMesh,
    /// The warp is Warp Text on an editable type layer: committing it changes the style even when it is the
    /// identity warp (a Warp Text set back to None).
    pub on_type: bool,
    /// The session takes the warp's bounds as its frame while in Warp mode, and gives back the frame and box it
    /// had on leaving: a smart object's stored warp, edited over its unwarped source (not the render's bounds),
    /// or a warp from a smart object's [`Placed`] box, made in document space.
    pub stored: bool,
    /// The session edits a smart object's stored warp over its unwarped source, so a flat warp removes the stored one:
    /// it is an edit, not an untouched session (#27783). Every later warp of the session keeps this.
    pub replaces_stored: bool,
    /// The warp the session opened with, when that is flat in the document but the stored one is not flat over the
    /// source (an upright grid on a flipped object). As opened it is untouched, and any other warp replaces it. Reset
    /// replaces it for good and clears this: a later warp that equals the opening one is then an edit too.
    pub flat_over_stored: Option<photocraft_geom::warp::Warp>,
    /// The box the warp was entered from, when it had been changed: Properties keeps showing its bounds in Warp
    /// mode (#17888), where a [`stored`](Self::stored) warp's session has put its own frame in the box's place.
    pub entered_from: Option<[Point; 4]>,
    /// How far the arrow keys (#27831) and drags inside a preset (#29968) moved the whole warp, as shown and committed:
    /// whole pixels over type. Kept beside the warp, since a preset style is defined over its box and has no place of its
    /// own.
    pub moved: Vec2,
    /// The exact sum of those moves, which [`moved`](Self::moved) is made from: over type the sum is rounded,
    /// not each step, so in a turned view the warp keeps to the arrow's direction.
    pub nudged: Vec2,
    /// The grid with no edits, where the box (or a smart object's placement) holds it. It may have other patches than
    /// the warp, and like the warp it is without [`moved`](Self::moved) ([`flat_grid`](Self::flat_grid) has both).
    pub flat: BezierMesh,
}

impl SessionWarp {
    /// The session warp of `warp`; `on_type` for Warp Text.
    pub fn new(warp: photocraft_geom::warp::Warp, on_type: bool) -> Self {
        let source = warp.to_mesh(1, 1);
        let points = source.points.iter().map(|p| Point::new(p[0], p[1])).collect();
        let bounds = Rect::new(warp.bounds[0], warp.bounds[1], warp.bounds[2], warp.bounds[3]);
        let flat = BezierMesh::identity(warp.bounds, 1, 1);
        let mesh = WarpMesh::new(source.us, source.vs, points).unwrap_or_else(|| WarpMesh::identity(bounds, 1, 1));
        Self {
            warp,
            mesh,
            on_type,
            stored: false,
            replaces_stored: false,
            flat_over_stored: None,
            entered_from: None,
            moved: Vec2::ZERO,
            nudged: Vec2::ZERO,
            flat,
        }
    }
}

impl SessionWarp {
    /// Whether Warp draws its grid over this warp: not for a cylinder (its own editor) and not over type (#12499).
    pub fn draws_grid(&self) -> bool {
        self.warp.style != photocraft_geom::warp::WarpStyle::Cylinder && !self.on_type
    }

    /// This warp over its own bounds ([`stored`](Self::stored)).
    pub fn stored(mut self) -> Self {
        self.stored = true;
        self
    }

    /// This warp moved by `by` in all ([`nudged`](Self::nudged)). Steps in a turned view are not whole numbers, so
    /// arrows that cancel out end a rounding error away from no move: that is no move.
    pub fn moved_by(mut self, by: Vec2) -> Self {
        let moved = if self.on_type || by.hypot() < 1e-9 { by.round() } else { by };
        self.mesh = Self::new(self.warp.clone(), self.on_type).mesh;
        self.mesh.points.iter_mut().for_each(|p| *p += moved);
        self.moved = moved;
        self.nudged = by;
        self
    }

    /// The warp with its move in it: a cylinder stays one, a moved preset is the custom warp of its shape.
    pub fn applied(&self) -> photocraft_geom::warp::Warp {
        use photocraft_geom::warp::Warp;
        let by = self.moved;
        if by == Vec2::ZERO {
            return self.warp.clone();
        }
        self.cylinder().and_then(|v| Warp::cylinder(&v.to_array(), self.warp.bounds)).unwrap_or_else(|| {
            Warp::custom(self.warp.to_mesh(1, 1).map_points(|p| [p[0] + by.x, p[1] + by.y]), self.warp.bounds).with_corners(&self.warp.corners)
        })
    }

    /// The seven values of a cylinder where the canvas shows it; `None` for any other warp.
    pub fn cylinder(&self) -> Option<CylinderValues> {
        crate::transform_tool::cylinder_values(&self.warp).map(|v| cylinder_moved(v, self.moved))
    }

    /// This warp as an edit of the layer's stored warp ([`replaces_stored`](Self::replaces_stored)).
    pub fn replacing_stored(mut self) -> Self {
        self.replaces_stored = true;
        self
    }

    /// This warp as entered from (or edited since it was entered from) the changed box `quad`
    /// ([`entered_from`](Self::entered_from)).
    pub fn entered_from(mut self, quad: Option<[Point; 4]>) -> Self {
        self.entered_from = quad;
        self
    }

    /// This warp with `flat` as its grid with no edits ([`flat`](Self::flat)).
    pub fn flat_at(mut self, flat: BezierMesh) -> Self {
        self.flat = flat;
        self
    }

    /// The grid with no edits in this warp's own patches, moved as the arrow keys moved the warp: that is no edit of the
    /// grid.
    pub fn flat_grid(&self) -> BezierMesh {
        BezierMesh::fit(&|s, t| self.flat.eval(s, t), self.mesh.us.clone(), self.mesh.vs.clone()).map_points(|p| [p[0] + self.moved.x, p[1] + self.moved.y])
    }
}

/// The cylinder `v` moved by `by`.
pub fn cylinder_moved(mut v: CylinderValues, by: Vec2) -> CylinderValues {
    v.left += by.x;
    v.right += by.x;
    v.top += by.y;
    v.bottom += by.y;
    v
}

impl TransformWarp for SessionWarp {
    fn frame(&self) -> Option<Rect> {
        self.stored.then(|| Rect::new(self.warp.bounds[0], self.warp.bounds[1], self.warp.bounds[2], self.warp.bounds[3]))
    }

    fn is_identity(&self) -> bool {
        !self.on_type && !self.replaces_stored && self.moved == Vec2::ZERO && self.warp.is_identity()
    }
}

/// The box a smart object opens on: its corners where its placement puts the source's own rect,
/// with the reference point at the mean of the four corners, as the reference application opens it (#25396; on a
/// distorted box that is not where the diagonals cross). The Free Transform session and the Move tool's controls both
/// start from it.
pub fn placed_state(quad: [[f64; 2]; 4]) -> BoxState {
    let points = quad.map(|[x, y]| Point::new(x, y));
    let (x, y) = points.iter().fold((0.0, 0.0), |(x, y), p| (x + p.x, y + p.y));
    BoxState::new(points, Point::new(x / 4.0, y / 4.0))
}

/// A smart object's box that keeps referencing the object's own bounds (its source rect, as the
/// session's frame), so it reopens aligned to a rotated object and its fields are relative to the
/// original placement. The session's quad is then the placement of the source rect, in document
/// space, while the preview texture still covers the document-space rect [`frame`](Self::frame).
/// In Warp mode the session's frame is that rect instead, with the warp in document space; this stays,
/// for the box Undo or leaving Warp returns to.
#[derive(Clone, Copy, Debug)]
pub struct Placed {
    /// Document to source: the placement the box opened with, inverted.
    pub inverse: Homography,
    /// The box as it opened. The session is untouched while its quad is this.
    pub quad: [Point; 4],
    /// The axis-aligned rect the preview texture covers, in document space.
    pub frame: Rect,
}

/// What the document-space map of a placed box does to points: the box's changes since it opened.
#[derive(Clone, Copy, Debug)]
pub struct DocMap {
    h: Homography,
    frame: [f64; 4],
}

impl DocMap {
    /// `p` carried through the map.
    pub fn apply(&self, p: Point) -> Point {
        let (x, y) = self.h.apply(p.x, p.y);
        Point::new(x, y)
    }

    /// [`apply`](Self::apply) for a point on the front side of the map's horizon (the side the
    /// frame lies on); `None` behind it.
    pub fn apply_in_front(&self, p: Point) -> Option<Point> {
        (self.h.w(p.x, p.y) * self.h.front_side(self.frame) > 0.0).then(|| self.apply(p))
    }
}

/// Free Transform in progress: the framework session (box, mode, warp, undo steps) and what PhotoCraft
/// adds to say what the box moves.
#[derive(Clone, Debug)]
pub struct FreeTransform {
    /// The box, its mode, the Warp phase and the session's own undo steps.
    pub session: TransformSession<SessionWarp>,
    /// Clean opening state for the first Warp phase, retained if the user leaves and re-enters.
    /// Used only by the app's unsaved-change prompt; commit keeps the framework's semantics.
    pub(crate) warp_opening: Option<WarpOpening>,
    /// The session's id (the canvas key of its preview document derives from it).
    pub id: u64,
    /// A newly opened layer box can take the keyboard when its primary canvas has registered its stop.
    pub(crate) canvas_focus_pending: bool,
    /// The active layer.
    pub layer: u64,
    /// Free Transform of several selected layers (#6501): every layer the box moves, in
    /// `edit.transform`'s `layers` order. Empty when it moves `layer` alone. `layer` stays the
    /// active layer, which need not be one of them (a selected group carries its selected
    /// children).
    pub layers: Vec<u64>,
    /// Select › Transform Selection: the box transforms the selection outline, not pixels.
    pub selection: bool,
    /// `edit.transform`'s `"target"` when the box moves an unlinked layer mask, an alpha channel or
    /// the Quick Mask by itself (`None`: the layer, with its linked masks).
    pub target: Option<Value>,
    /// Free Transform Path: `path.transform`'s `name` (and `layer`) when the box moves a
    /// path's anchors and handles instead of pixels.
    pub path: Option<Value>,
    /// The layer was made for this session (⌥⌘T's copy, #352; a file dropped on the canvas), so
    /// Cancel takes it back and OK folds it into one history step with the transform.
    pub made: Option<MadeLayer>,
    /// Edit › Content-Aware Scale (#3096): the box only scales and moves, and OK runs
    /// `edit.contentAwareScale` with these options instead of `edit.transform`.
    pub content_aware: Option<ContentAwareOptions>,
    /// A smart object's box over its own bounds ([`Placed`]); `None` for the document-space box every
    /// other layer gets.
    pub placed: Option<Placed>,

    /// Warp mode was entered with the warp toggle of an untouched Free Transform box, not with
    /// Edit › Transform › Warp: on a pixel layer the commit is one "Free Transform" History step,
    /// as in the reference (#17579).
    pub free_transform_warp: bool,

    /// The box part the canvas's open press holds and what its drag does; `None` between presses
    /// ([`note_press`](Self::note_press)).
    pub(crate) drag: Option<(BoxPart, Option<BoxDrag>)>,

    /// The part of the Content-Aware Scale box the open press holds, else the one a press at the pointer would take,
    /// as the canvas last reported it: the box's Info hint follows it (#30956). `None` off the box and its handles,
    /// and for every other box. The pass that ends a press is the exception ([`note_pointed`](Self::note_pointed)).
    pub(crate) pointed: Option<BoxPart>,
}

/// What the Info panel's hint says about an open box ([`FreeTransform::hint_state`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TransformHint {
    /// No drag runs on the box; for Content-Aware Scale, also the pointer is off the box and its handles.
    Idle,
    /// Content-Aware Scale with the pointer where a drag moves the box.
    Move,
    /// A corner or an edge is dragged in Skew, Distort or Perspective mode.
    Skew,
    /// A corner is dragged to scale the box.
    ScaleCorner,
    /// The box is being turned.
    Rotate,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WarpOpening {
    pub warp: SessionWarp,
    pub quad: [[f64; 2]; 4],
    pub rect: [f64; 4],
    pub interpolation: String,
}

impl FreeTransform {
    /// Keeps what the canvas's open press holds, and what dragging it with `mods` does.
    pub(crate) fn note_press(&mut self, held: Option<BoxPart>, mods: Mods, settings: &TransformSettings) {
        self.drag = held.map(|part| (part, self.session.box_rules(settings).drag_kind(part, mods)));
    }

    /// Keeps the part of the Content-Aware Scale box this canvas pass reported ([`pointed`](Self::pointed)). The pass
    /// that ends a press (a release, or Escape) reports none although the pointer may be on one, so the hint keeps its
    /// line, and `true` asks for another pass to read the hover. `was_dragging` is from before this pass's edits.
    /// Call before [`note_press`](Self::note_press).
    pub(crate) fn note_pointed(&mut self, pointed: Option<BoxPart>, was_dragging: bool) -> bool {
        let hover_unread = self.content_aware.is_some() && self.drag.is_some() && pointed.is_none();
        if !hover_unread {
            self.pointed = pointed;
        } else if was_dragging {
            // A drag's line was the tool's, as on the reference point; the pointer may have left the part it held.
            self.pointed = Some(BoxPart::Pivot);
        }
        hover_unread
    }

    /// What the Info panel's hint describes (#25382, #30956). `None` for what was not measured in the reference
    /// application, which leaves the line to the active tool: Warp, Content-Aware Scale during a drag or with the
    /// pointer on a handle or the reference point, and the other drags (an edge scale, a move, the reference point, a
    /// corner or edge that Ctrl or Command distorts or skews in Free mode). Where the box refuses to distort
    /// (editable type) those keys do nothing and the corner drag is a plain scale, so it is named so.
    pub(crate) fn hint_state(&self) -> Option<TransformHint> {
        if self.session.phase() == TransformPhase::Warp {
            return None;
        }
        if self.content_aware.is_some() {
            if self.session.dragging() {
                return None;
            }
            return match self.pointed {
                Some(BoxPart::Inside) => Some(TransformHint::Move),
                Some(BoxPart::Corner(_) | BoxPart::Edge(_) | BoxPart::Pivot) => None,
                _ => Some(TransformHint::Idle),
            };
        }
        // A press that has not moved is not a drag yet, and a field's scrub holds no part of the box.
        let Some((part, kind)) = self.drag.filter(|_| self.session.dragging()) else { return Some(TransformHint::Idle) };
        let skews = matches!(self.session.current_mode(), TransformMode::Skew | TransformMode::Distort | TransformMode::Perspective);
        match (part, kind?) {
            (_, BoxDrag::Rotate) => Some(TransformHint::Rotate),
            (BoxPart::Corner(_) | BoxPart::Edge(_), _) if skews => Some(TransformHint::Skew),
            (BoxPart::Corner(_), BoxDrag::Scale) => Some(TransformHint::ScaleCorner),
            _ => None,
        }
    }

    pub(crate) fn capture_warp_opening(&mut self) {
        if self.warp_opening.is_some() {
            return;
        }
        let Some(warp) = self.session.warp().cloned() else { return };
        self.warp_opening =
            Some(WarpOpening { warp, quad: self.quad_array(), rect: self.rect_array(), interpolation: self.session.interpolation().id().to_owned() });
    }

    /// Whether the active Warp draft differs from the clean first Warp opening state.
    pub(crate) fn warp_differs_from_opening(&self) -> bool {
        let Some(opening) = &self.warp_opening else { return true };
        self.session.warp().is_none_or(|warp| {
            warp.warp != opening.warp.warp
                || warp.mesh != opening.warp.mesh
                || warp.on_type != opening.warp.on_type
                || (opening.warp.flat_over_stored.is_some() && warp.replaces_stored)
                || self.session.quad().map(|p| [p.x, p.y]) != opening.quad
                || {
                    let r = self.session.rect();
                    [r.x0, r.y0, r.x1, r.y1] != opening.rect
                }
                || self.session.interpolation().id() != opening.interpolation
        })
    }

    /// The box has not been changed: closing it leaves the document as it was. A placed box starts
    /// away from its frame's corners, on the object, so it is compared with where it opened.
    pub fn untouched(&self) -> bool {
        match (&self.placed, self.session.warp()) {
            (Some(p), None) => self.session.quad() == p.quad,
            _ => self.session.is_untouched(),
        }
    }

    /// Whether the box has been changed by what is applied so far: a running drag on the box counts once it ends.
    /// In Warp mode the warp alone decides, against the one the box opened with; the session stores a warp drag as it
    /// runs, so that one counts from its first move.
    pub(crate) fn change_applied(&self) -> bool {
        if self.session.warp().is_some() {
            return if self.warp_opening.is_some() { self.warp_differs_from_opening() } else { !self.untouched() };
        }
        let opened = self.placed.as_ref().map_or_else(|| BoxState::from_rect(self.session.rect()).quad, |p| p.quad);
        self.session.applied_state().quad != opened
    }

    /// The corners of a changed box, also through a running drag; in Warp mode those of the box it was entered
    /// from. `None` while the box is as it opened.
    pub fn changed_quad(&self) -> Option<[Point; 4]> {
        match self.session.warp() {
            Some(warp) => warp.entered_from,
            None => (!self.untouched()).then(|| self.session.quad()),
        }
    }

    /// For a placed box, the document-space map of what the box did since it opened: the object's
    /// source goes through the new placement, having come from the old one. `None` for any other box,
    /// for a degenerate one, and in Warp mode, where the session's frame is in document space and the
    /// warp maps it.
    pub fn doc_map(&self) -> Option<DocMap> {
        if self.session.warp().is_some() {
            return None;
        }
        let p = self.placed.as_ref()?;
        let s = self.session.homography()?;
        let [a, b, c] = [s.row(0), s.row(1), s.row(2)];
        let now = Homography([a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2]]);
        let h = now.mul(&p.inverse);
        h.0.iter().all(|v| v.is_finite()).then_some(DocMap { h, frame: [p.frame.x0, p.frame.y0, p.frame.x1, p.frame.y1] })
    }

    /// The flat grid over the document rect `bounds` where the box, not in Warp mode, holds it: over the rect itself
    /// while the box is as it opened, or for a degenerate one.
    pub fn carried_grid(&self, bounds: [f64; 4]) -> BezierMesh {
        let grid = BezierMesh::identity(bounds, 1, 1);
        let xy = |p: Point| [p.x, p.y];
        let moved = if self.untouched() {
            None
        } else if self.placed.is_some() {
            self.doc_map().map(|map| grid.map_points(|[x, y]| xy(map.apply(Point::new(x, y)))))
        } else {
            self.session.homography().map(|map| grid.map_points(|[x, y]| xy(map.apply(Point::new(x, y)))))
        };
        moved.unwrap_or(grid)
    }

    /// The source frame as `[x0, y0, x1, y1]`.
    pub fn rect_array(&self) -> [f64; 4] {
        rect_array(self.session.rect())
    }

    /// The box's corners, clockwise from the top left.
    pub fn quad_array(&self) -> [[f64; 2]; 4] {
        quad_array(self.session.quad())
    }

    /// The session as the control channel and the `ui` dump show it.
    pub fn record(&self) -> Value {
        let s = &self.session;
        let pivot = s.pivot();
        json!({
            "session": self.id,
            "layer": self.layer,
            "rect": rect_array(s.rect()),
            "quad": quad_array(s.quad()),
            "pivot": [pivot.x, pivot.y],
            "interpolation": s.interpolation().id(),
            "warp": s.warp().map(|w| &w.warp),
            "warpMoved": s.warp().map(|w| [w.moved.x, w.moved.y]),
            "selection": self.selection,
            "target": self.target,
            "path": self.path,
            "made": self.made,
            "mode": mode_name(s.current_mode()),
            "contentAware": self.content_aware,
            "skewV": s.skew_v(),
            "layers": self.layers,
        })
    }

    /// Sets the box through the session as a typed field would: one undo step.
    #[cfg(test)]
    pub(crate) fn edit_box(&mut self, f: impl FnOnce(&mut craft::behavior::geometry::BoxState)) {
        use craft::behavior::{EditEvent, Mixed};
        use craft::draw::ui::transform::TransformEdit;
        let before = *self.session.state();
        let mut after = before;
        f(&mut after);
        let label: std::sync::Arc<str> = std::sync::Arc::from("Edit box");
        self.session.apply(TransformEdit::Box(EditEvent::set(Mixed::Same(before), after, label, None)), 0.0);
    }
}

impl Serialize for FreeTransform {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.record().serialize(serializer)
    }
}

impl PartialEq for FreeTransform {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.record() == other.record()
    }
}

/// Content-Aware Scale's options bar: Amount, Protect and Protect Skin Tones.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentAwareOptions {
    /// How much is content-aware, 0..100 % (the rest is a plain resample).
    pub amount: f32,
    /// The alpha channel whose white areas keep their shape (`None`: no protection).
    #[serde(default)]
    pub protect: Option<String>,
    #[serde(default)]
    pub protect_skin_tones: bool,
    /// The W/H link of this session: on at every start, whatever Free Transform's own link is (#30922). It lives
    /// with the session, so turning it off here leaves Free Transform's remembered link alone.
    #[serde(default = "linked")]
    pub aspect_linked: bool,
}

fn linked() -> bool {
    true
}

impl ContentAwareOptions {
    /// What a new session opens with: the options the last session left, the link on. The Protect channel is matched by
    /// name in this document's `channels`; without such a channel the session shows None and runs without protection,
    /// while the remembered name stays for a document that has it.
    pub fn remembered(stored: &super::ToolOptions, channels: &[String]) -> Self {
        let amount = stored.content_aware_amount;
        let amount = if amount.is_finite() { amount.clamp(0.0, 100.0).round() } else { 100.0 };
        let protect = stored.content_aware_protect.clone().filter(|name| channels.contains(name));
        Self { amount, protect, protect_skin_tones: stored.content_aware_skin_tones, ..Self::default() }
    }
}

impl Default for ContentAwareOptions {
    fn default() -> Self {
        Self { amount: 100.0, protect: None, protect_skin_tones: false, aspect_linked: true }
    }
}

/// Why a Free Transform session's layer was made for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MadeLayer {
    /// Free Transform on a copy (⌥⌘T): OK makes the copy and the transform one Free Transform step.
    Copy,
    /// A file dropped on the canvas: OK makes the place and the transform one Place Embedded step.
    Place,
}

/// Content-Aware Move with Transform On Drop: the box on the dropped patch. The document is
/// unchanged until it is committed; this is view state.
#[derive(Clone, Debug)]
pub struct CamTransform {
    pub document: u64,
    pub revision: u64,
    /// The box's own id: the contextual task bar tells one drop's box from the next by it.
    pub id: u64,
    /// How far the selection was dragged; the session's frame is the selection's bounds there.
    pub offset: [i32; 2],
    /// The box over the dropped patch.
    pub session: TransformSession<()>,
}

impl CamTransform {
    /// The box as the control channel and the `ui` dump show it.
    pub fn record(&self) -> Value {
        let pivot = self.session.pivot();
        json!({
            "document": self.document,
            "revision": self.revision,
            "offset": self.offset,
            "rect": rect_array(self.session.rect()),
            "quad": quad_array(self.session.quad()),
            "pivot": [pivot.x, pivot.y],
        })
    }
}

impl Serialize for CamTransform {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.record().serialize(serializer)
    }
}

impl PartialEq for CamTransform {
    fn eq(&self, other: &Self) -> bool {
        self.record() == other.record()
    }
}

/// View-menu overlays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, craft::ui::contract::MemoProps)]
#[serde(default)]
pub struct Extras {
    pub rulers: bool,
    pub grid: bool,
    pub guides: bool,
    pub snap: bool,
    pub lock_guides: bool,
}

impl Default for Extras {
    fn default() -> Self {
        Self { rulers: false, grid: false, guides: true, snap: true, lock_guides: false }
    }
}

/// Lock Guides belongs to each open document (#30845), kept like the Snap master: `Extras::lock_guides` is the
/// active document's, `values` the others'. A document that opens beside another starts unlocked; one that opens
/// while none is open takes the lock shown then, the last toggle. An entry belongs to one opening of its ID: `serials`
/// holds the admission serial each entry was made for, so a document reopened under the ID of a closed one starts
/// fresh instead of taking the closed one's lock.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DocumentGuideLock {
    pub(crate) active: Option<photocraft_doc::DocId>,
    pub(crate) generation: u64,
    pub(crate) values: std::collections::HashMap<photocraft_doc::DocId, bool>,
    pub(crate) serials: std::collections::HashMap<photocraft_doc::DocId, u64>,
    pub(crate) last_toggle: bool,
    /// `Session::documents_emptied` at the last sync.
    pub(crate) emptied: u64,
}

impl DocumentGuideLock {
    /// Whether the entry of `id` was made for the opening with this admission `serial` (`None`: no open document has
    /// the ID).
    pub(crate) fn tracks(&self, id: photocraft_doc::DocId, serial: Option<u64>) -> bool {
        serial.is_some() && self.serials.get(&id).copied() == serial
    }
}
