//! Direct Selection tool (A, #790), the Convert Point tool (#3204), the anchor point tools, the
//! Curvature Pen on finished paths, the Pens' ⌘/Ctrl (Direct Selection) and the Pen's ⌥/Alt
//! (Convert Point) modifiers, as in Photoshop. Their ⌘⌥ is Path Selection ([`lends_path_selection`]). They edit the paths the canvas shows: the targeted
//! vector mask, the active shape layer's path or the active type layer's Type Path, the saved path
//! selected in the Paths panel, and the work path.
//!
//! * Click an anchor to select it (⇧ adds or removes, ⌥ selects its whole subpath), drag on empty
//!   canvas to marquee-select anchors, click empty canvas to deselect.
//! * Drag selected anchors to move them, a direction handle to turn it (a smooth point keeps its
//!   handles collinear; ⌥ breaks them apart), or a segment to bend it (straight segments move).
//!   The arrow keys nudge the selected anchors.
//! * Convert Point (the tool, or Pen + ⌥): click an anchor to make it a corner, drag from it to
//!   pull out smooth handles, drag a handle to move it alone.
//! * While a Pen path is being drawn, ⌘/Ctrl edits it in place (its anchors, handles and
//!   segments) and the Pen carries on drawing from its last anchor once ⌘/Ctrl is let go.
//!
//! The one `BezierOverlay` of `vector_ui::show_paths` takes the pointer and the keys: it previews
//! a gesture, and [`edits::apply`] commits one engine command per gesture (`path.moveAnchors`,
//! `path.moveHandle`, `path.bendSegment`, `path.convertPoint`, `path.addAnchor`,
//! `path.deleteAnchor`). One history step per gesture, and the same commands drive it over MCP and
//! the control channel. The Pen path being drawn is not in the document: its edits go to the pen
//! draft through `vector_ui::replace_draft`.

use craft::draw::ui::pen::{BezierTool, EditPath, EditSubpath, KnotRef, PathSelection, PathTool};
use craft::keymap::Mods;
use photocraft_doc::vector::Path;
use photocraft_doc::{LayerContent, LayerId, Locks};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;

pub(crate) mod edits;

/// The bits of a [`PathRef::key`] that carry the id or index; the byte above them is the kind.
const KEY_MASK: u64 = (1 << 56) - 1;

/// A path Direct Selection edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PathRef {
    Work,
    /// A layer's shape path, or its vector mask.
    Layer(u64),
    /// A type layer's Type Path (#9114), apart from a vector mask the layer may have.
    TypePath(u64),
    /// A saved path, by its index in the document's `paths`: the one selected in the Paths panel.
    Saved(usize),
    /// The Pen path being drawn (`ui.pen`): edited in place, not through the engine.
    Pen,
}

impl PathRef {
    /// The engine's target params for this path. A saved path goes by its name; one that is gone
    /// gets an empty name, which the engine refuses.
    pub(crate) fn params(self, app: &PhotocraftApp) -> Value {
        match self {
            PathRef::Work => json!({"name": "work"}),
            PathRef::Layer(id) => json!({"name": "layer", "layer": id}),
            PathRef::TypePath(id) => json!({"name": "layer", "layer": id, "typePath": true}),
            PathRef::Saved(i) => {
                let name = app.session.active().and_then(|st| st.doc.paths.get(i)).map(|p| p.name.clone()).unwrap_or_default();
                // A bare "layer" is the active layer's path to the engine (#21546).
                if name == "layer" { json!({"name": name, "saved": true}) } else { json!({"name": name}) }
            }
            // Never sent: edits to the Pen path being drawn don't go through the engine.
            PathRef::Pen => json!({}),
        }
    }

    /// The key every overlay `EditPath` of this path carries: the kind in the top byte, the layer
    /// id or path index below.
    pub(crate) fn key(&self) -> u64 {
        let (kind, low) = match *self {
            PathRef::Work => (1u64, 0),
            PathRef::Layer(id) => (2, id),
            PathRef::TypePath(id) => (3, id),
            PathRef::Saved(i) => (4, i as u64),
            PathRef::Pen => (5, 0),
        };
        debug_assert!(low <= KEY_MASK, "id {low} does not fit a path key");
        kind << 56 | (low & KEY_MASK)
    }

    /// The path a [`key`](Self::key) names; `None` for a key no path has.
    pub(crate) fn from_key(key: u64) -> Option<PathRef> {
        let low = key & KEY_MASK;
        match (key >> 56, low) {
            (1, 0) => Some(PathRef::Work),
            (2, id) => Some(PathRef::Layer(id)),
            (3, id) => Some(PathRef::TypePath(id)),
            (4, i) => usize::try_from(i).ok().map(PathRef::Saved),
            (5, 0) => Some(PathRef::Pen),
            _ => None,
        }
    }
}

/// Direct Selection state: which anchors are selected and the gesture in progress.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectSelection {
    /// The path whose anchors are selected.
    pub target: Option<PathRef>,
    /// Selected anchors as `[subpath, knot]`.
    pub anchors: Vec<[usize; 2]>,
    /// A clicked segment (`[subpath, knot]` it leaves): its two handles show.
    pub segment: Option<[usize; 2]>,
    /// The subpaths of the target whose anchors show; `None` shows every subpath's (a Delete Anchor click on a
    /// saved path, #12769, or a shape layer, #33484, narrows it, and so does ⌫ / Delete on an anchor, #33084).
    /// Mirrors `PathSelection::shown`.
    pub shown: Option<Vec<usize>>,
    /// The document, revision and target the running overlay gesture began on: its commit runs
    /// only while they still hold.
    #[serde(skip)]
    pub(crate) editing: Option<Owner>,
    /// The modifiers held when the running gesture began: the tool a gesture resolves to, and so the
    /// name of its History step, is the one its press chose, not the one the release's modifiers pick.
    #[serde(skip)]
    pub(crate) editing_mods: Mods,
    /// The overlay whose press runs the `editing` gesture: `cancel_stale` ends that press with the gesture.
    #[serde(skip)]
    pub(crate) editing_overlay: Option<egui::Id>,
    /// Where the latest primary press on the canvas went down, in document pixels: the start of
    /// the pointer's own move, which the Convert Point ⇧ handle lock reads (#12739).
    #[serde(skip)]
    pub(crate) press_at: Option<craft::behavior::kurbo::Point>,
    /// The path the primary press still down landed on, until a drag begins: its release is a click on that path (#33489).
    #[serde(skip)]
    pub(crate) pressed: Option<PathRef>,
    /// The overlay that took the Curvature Pen's press on an anchor of a finished path, until it drags or is released:
    /// a click there is a History step of its own (#12752). Tiled panes each run one, and all see the release.
    #[serde(skip)]
    pub(crate) pressed_anchor: Option<egui::Id>,
    #[serde(skip)]
    pub(crate) owner: Option<Owner>,
    /// A delete with the Delete Anchor Point tool selected the anchor, not the user: the arrow keys leave it until
    /// the user picks or edits one (#33474).
    #[serde(skip)]
    pub(crate) after_delete: bool,
    /// The saved path whose anchors the first Escape hid (#13072): the next Escape deactivates it,
    /// and targeting another path starts at the first Escape again.
    #[serde(skip)]
    pub(crate) escape_hidden: Option<usize>,
    /// The tool whose first Escape set `escape_hidden`: another tool starts at the first Escape again.
    #[serde(skip)]
    pub(crate) escape_tool: Option<Tool>,
    /// The document and its revision when the Freeform Pen's first Escape hid the Work Path's anchors (#33955): see
    /// [`work_anchors_hidden`].
    #[serde(skip)]
    pub(crate) escape_work: Option<(photocraft_doc::DocId, u64)>,
    /// Path Selection only: the target path's [`crate::path_components::SelectionSignature`] when
    /// the selection was made — a structural identity that survives history revisions (a click
    /// activates the layer, colours change, components move), so the component selection lives
    /// until the path's structure changes (#10854).
    #[serde(skip)]
    pub(crate) signature: Option<crate::path_components::SelectionSignature>,
    /// The components were selected by the Path Selection a shape, pen or anchor tool lends while its keys are held
    /// ([`lends_path_selection`]): they last for that press only.
    #[serde(skip)]
    pub(crate) lent: bool,
}

/// The cached structural check for one document revision. Type Paths are generated only when
/// this cache misses, just like the other target paths are signed only then.
#[derive(Clone, Debug, Default)]
struct SelectionValidation {
    revision: Option<u64>,
    matches: bool,
    #[cfg(test)]
    computations: usize,
}

/// Runtime selection ownership is never restored from settings onto another document.
#[derive(Clone, Debug)]
pub(crate) struct Owner {
    document: photocraft_doc::DocId,
    source: std::sync::Weak<photocraft_doc::Document>,
    /// The admission serial of the open document ([`photocraft_engine::Session::document_serial`]): a reopened document
    /// with the same ID has another one.
    serial: Option<u64>,
    revision: u64,
    layer: Option<photocraft_doc::LayerId>,
    selected_path: Option<String>,
    /// The target is a saved path, which can share its name with the layer's own path.
    saved: bool,
    vector_mask: bool,
    tool: Tool,
    validation: std::cell::RefCell<SelectionValidation>,
}

impl PartialEq for Owner {
    fn eq(&self, other: &Self) -> bool {
        self.source.ptr_eq(&other.source)
            && (self.document, self.revision, self.layer, &self.selected_path, self.saved, self.vector_mask, self.tool)
                == (other.document, other.revision, other.layer, &other.selected_path, other.saved, other.vector_mask, other.tool)
    }
}

impl Owner {
    pub(crate) fn current(app: &PhotocraftApp) -> Option<Self> {
        let st = app.session.active()?;
        Some(Self {
            document: st.doc.id,
            source: std::sync::Arc::downgrade(&st.doc),
            serial: app.session.document_serial(st.doc.id),
            revision: st.revision,
            layer: st.active_layer,
            selected_path: app.ui.selected_path.clone(),
            saved: app.ui.selected_path_saved,
            vector_mask: app.ui.vector_mask_target || st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::VectorMask,
            tool: app.ui.tool,
            validation: Default::default(),
        })
    }

    #[cfg(test)]
    pub(crate) fn selection_computations(&self) -> usize {
        self.validation.borrow().computations
    }

    /// A save that is no edit can leave the open document another allocation at the same revision: the owner follows it
    /// while it is still the same open document (same ID and admission serial). A document reopened under its ID, or an
    /// edit, does not.
    fn follow(&mut self, session: &photocraft_engine::Session) {
        if let Some(st) = session.documents().iter().find(|st| st.doc.id == self.document)
            && st.revision == self.revision
            && self.serial.is_some()
            && session.document_serial(self.document) == self.serial
        {
            self.source = std::sync::Arc::downgrade(&st.doc);
        }
    }

    fn same_target(&self, app: &PhotocraftApp) -> bool {
        self.same_path_target(app) && app.ui.tool == self.tool
    }

    fn same_path_target(&self, app: &PhotocraftApp) -> bool {
        app.session.active().is_some_and(|st| {
            st.doc.id == self.document
                && st.active_layer == self.layer
                && (app.ui.vector_mask_target || st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::VectorMask) == self.vector_mask
        }) && app.ui.selected_path == self.selected_path
            && app.ui.selected_path_saved == self.saved
    }

    pub(crate) fn valid(&self, app: &PhotocraftApp) -> bool {
        self.valid_path(app) && app.ui.tool == self.tool
    }

    fn valid_path(&self, app: &PhotocraftApp) -> bool {
        self.same_path_target(app)
            && app.session.active().is_some_and(|st| st.revision == self.revision && self.source.ptr_eq(&std::sync::Arc::downgrade(&st.doc)))
    }
}

/// Is `ds` still about the document, revision and target it was made on? Convert Point works on
/// the handles selected with Direct Selection, so an idle selection crosses those two tools; a
/// gesture keeps its own tool. Anchors on a path the Select: choice leaves out do not hold (#33164).
pub(crate) fn still_valid(app: &PhotocraftApp, ds: &DirectSelection) -> bool {
    let offered = ds.target.is_none_or(|target| select_mode_edits(app, &target));
    offered
        && (ds.owner.as_ref().is_some_and(|owner| owner.valid(app) || (ds.editing.is_none() && owns(owner.tool) && owns(app.ui.tool) && owner.valid_path(app)))
            || component_selection_matches(app, ds))
}

/// The live path `target` addresses on the active document, if it still exists. Existing paths
/// are borrowed; only a Type Path is generated, and the revision cache limits how often.
pub(crate) fn path_of<'a>(app: &'a PhotocraftApp, target: &PathRef) -> Option<std::borrow::Cow<'a, Path>> {
    let st = app.session.active()?;
    match target {
        PathRef::Layer(id) => st.doc.layer(photocraft_doc::LayerId(*id)).and_then(|l| match &l.content {
            photocraft_doc::LayerContent::Shape(sh) => Some(std::borrow::Cow::Borrowed(&sh.path)),
            _ => l.vector_mask.as_ref().map(|m| std::borrow::Cow::Borrowed(&m.path)),
        }),
        PathRef::Work => st.doc.work_path.as_ref().map(std::borrow::Cow::Borrowed),
        PathRef::Saved(i) => st.doc.paths.get(*i).map(|p| std::borrow::Cow::Borrowed(&p.path)),
        // The stored id is the layer whose Type Path this is; resolving by it confirms the match.
        PathRef::TypePath(id) => st.doc.layer(photocraft_doc::LayerId(*id)).and_then(|l| match &l.content {
            photocraft_doc::LayerContent::Text(t) => photocraft_engine::type_extra_cmds::type_path(t).map(std::borrow::Cow::Owned),
            _ => None,
        }),
        PathRef::Pen => None,
    }
}

/// A Path Selection component selection outlives history revisions: ordered subpath geometry and
/// the component partition are what the stored indices address. Valid while the target path still
/// exists on the same document and carries the same signature.
fn component_selection_matches(app: &PhotocraftApp, ds: &DirectSelection) -> bool {
    let selects = |tool: Tool| tool == Tool::PathSelection || (ds.lent && lender(tool));
    if ds.editing.is_some() || !selects(app.ui.tool) {
        return false;
    }
    let (Some(owner), Some(target), Some(sig)) = (ds.owner.as_ref(), ds.target.as_ref(), ds.signature.as_ref()) else { return false };
    if owner.tool != app.ui.tool {
        return false;
    }
    let Some(st) = app.session.active() else { return false };
    if st.doc.id != owner.document {
        return false;
    }
    {
        let cached = owner.validation.borrow();
        if cached.revision == Some(st.revision) {
            return cached.matches;
        }
    }
    let matches = path_of(app, target).is_some_and(|p| crate::path_components::selection_signature(&p) == *sig);
    let mut cached = owner.validation.borrow_mut();
    cached.revision = Some(st.revision);
    cached.matches = matches;
    #[cfg(test)]
    {
        cached.computations += 1;
    }
    matches
}

/// Whether the Freeform Pen's first Escape hid the anchors of the selected Work Path (#33955): the next one deselects it.
/// Another tool, document or path, any change to the document and picking an anchor end it.
pub(crate) fn work_anchors_hidden(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::FreeformPen
        && app.ui.selected_path.as_deref() == Some("work")
        && app.session.active().is_some_and(|st| app.ui.direct_selection.escape_work == Some((st.doc.id, st.revision)))
}

/// The saved path whose handles the current tool's first Escape hid, while it stays targeted.
pub(crate) fn escape_hidden_path(app: &PhotocraftApp) -> Option<usize> {
    let index = app.ui.direct_selection.escape_hidden?;
    if app.ui.direct_selection.escape_tool != Some(app.ui.tool) {
        return None;
    }
    let path = app.session.active()?.doc.paths.get(index)?;
    (app.ui.selected_path.as_deref() == Some(path.name.as_str())).then_some(index)
}

/// Whether `path` is the active shape layer's and Convert Point has not drawn its anchors yet: a first drag from an
/// anchor moves it (#12743).
pub(crate) fn shape_anchors_undrawn(app: &PhotocraftApp, path: PathRef) -> bool {
    let (PathRef::Layer(id), Some(st)) = (path, app.session.active()) else { return false };
    is_active_shape(app, id) && app.canvas_tools.vector.convert_drawn_shape != Some((st.doc.id, id))
}

/// Whether layer `id` is the active one, a shape layer and the only layer selected. With several selected the drags
/// convert each shape (#33381): the overlay can hide the anchors of one path only.
fn is_active_shape(app: &PhotocraftApp, id: u64) -> bool {
    app.session.active().is_some_and(|st| {
        st.active_layer == Some(LayerId(id))
            && st.selected_layers().len() < 2
            && st.doc.layer(LayerId(id)).is_some_and(|l| matches!(l.content, LayerContent::Shape(_)))
    })
}

/// Forgets the shape whose anchors were drawn once another layer is active, or a tool other than Direct Selection and
/// Convert Point.
fn clear_stale_drawn_shape(app: &mut PhotocraftApp) {
    let active = app.session.active().and_then(|st| Some((st.doc.id, st.active_layer?.0)));
    if !owns(app.ui.tool) || app.canvas_tools.vector.convert_drawn_shape != active {
        app.canvas_tools.vector.convert_drawn_shape = None;
    }
}

/// The active shape layer while Delete Anchor Point edits its path and its anchors have not been drawn yet: only its
/// outline shows, and a first click on an anchor selects it (#33484).
fn undrawn_shape(app: &PhotocraftApp) -> Option<PathRef> {
    let shape = targeted_shape(app).filter(|shape| app.canvas_tools.vector.drawn_shape != Some(*shape))?;
    Some(PathRef::Layer(shape.1))
}

/// The active layer and its document, when it is a shape layer whose own path is the target (no path of the Paths panel
/// is) and can be edited.
fn targeted_shape(app: &PhotocraftApp) -> Option<(crate::view_cmds::DocInstance, u64)> {
    let st = app.session.active()?;
    let layer = st.doc.layer(st.active_layer?)?;
    let own = matches!(layer.content, LayerContent::Shape(_))
        && app.ui.selected_path.as_deref() != Some("work")
        && crate::vector_ui::selected_saved_path_index(app).is_none();
    (own && writable(app, &PathRef::Layer(layer.id.0))).then_some((crate::view_cmds::doc_instance(app, st.doc.id)?, layer.id.0))
}

/// The active shape layer's anchors show from now on, if `layer` is that one.
pub(crate) fn mark_shape_drawn(app: &mut PhotocraftApp, layer: u64) {
    if let Some(shape) = targeted_shape(app).filter(|(_, id)| *id == layer) {
        app.canvas_tools.vector.drawn_shape = Some(shape);
    }
}

/// Keeps `drawn_shape` until another layer of its document is active, a shape of another document is drawn, its
/// document closes (a document reopened under the same id is another instance and does not take the mark), or a Delete
/// Anchor click on empty canvas hides the anchors (`edits::hide_anchors`). The other path tools draw the anchors of the
/// targeted shape at once while the paths show (Path Selection, the Pen tools, Direct Selection and Convert Point also
/// draw it beside a selected saved path or the Work Path), so they are still drawn when Delete Anchor Point is picked
/// after them.
/// With the paths hidden (Extras off, or Target Path off) nothing is marked.
fn track_drawn_shape(app: &mut PhotocraftApp) {
    let active = app.session.active().map(|st| (st.doc.id, st.active_layer));
    if let Some((of, shape)) = app.canvas_tools.vector.drawn_shape
        && (crate::view_cmds::doc_instance(app, of.0) != Some(of) || active.is_some_and(|(doc, layer)| of.0 == doc && layer != Some(LayerId(shape))))
    {
        app.canvas_tools.vector.drawn_shape = None;
    }
    let Some((doc, layer)) = active else { return };
    let drawn = app.canvas_tools.vector.drawn_shape;
    let draws = matches!(
        app.ui.tool,
        Tool::Pen | Tool::FreeformPen | Tool::CurvaturePen | Tool::AddAnchorPoint | Tool::ConvertPoint | Tool::PathSelection | Tool::DirectSelection
    );
    // Already drawn: no need to look the layer up again on every sync. Paths hidden with Extras draw no anchors, so
    // nothing is drawn then.
    if draws
        && crate::vector_ui::overlay::paths_shown(app, Some(doc))
        && let Some(LayerId(layer)) = layer
        && drawn.is_none_or(|(of, shape)| of.0 != doc || shape != layer)
    {
        // Direct Selection and Convert Point edit the active shape layer's path with the selected saved path or Work
        // Path (`active_paths`), unless it is locked.
        let beside_selected = matches!(app.ui.tool, Tool::DirectSelection | Tool::ConvertPoint) && writable(app, &PathRef::Layer(layer));
        if crate::vector_ui::overlay::shows_anchors(app.ui.tool) || beside_selected {
            mark_shown_shape_drawn(app, layer);
        } else {
            mark_shape_drawn(app, layer);
        }
    }
}

/// The active shape layer's anchors show from now on, if `layer` is that one, whichever path is selected in the Paths
/// panel: Path Selection and the Pen tools draw the anchors of the active shape layer beside the selected path
/// (`overlay::shown_paths`), and so do Direct Selection and Convert Point while it can be edited (`active_paths`). Add
/// Anchor Point only draws them when the layer is its target.
fn mark_shown_shape_drawn(app: &mut PhotocraftApp, layer: u64) {
    let Some(st) = app.session.active() else { return };
    let is_shape = st.doc.layer(LayerId(layer)).is_some_and(|l| matches!(l.content, LayerContent::Shape(_)));
    if is_shape && let Some(instance) = crate::view_cmds::doc_instance(app, st.doc.id) {
        app.canvas_tools.vector.drawn_shape = Some((instance, layer));
    }
}

/// The active shape layer whose path Escape put away with this tool, Add Anchor Point (#33102) or Convert Point
/// (#12745): the tool neither shows nor edits it until another tool, layer, document or path is chosen, the path
/// changes, or something on it is picked, which ⌘/Ctrl (Direct Selection while held, so it shows the path) can do.
pub(crate) fn escape_put_away_shape(app: &PhotocraftApp) -> Option<u64> {
    let (_, _, tool, _) = app.ui.put_away_shape.as_ref()?;
    (app.ui.tool == *tool).then(|| put_away_target(app)).flatten()
}

/// The layer of `put_away_shape` while it is still the active shape layer with the path it had when put away, with
/// nothing picked on it and no path selected in the Paths panel.
fn put_away_target(app: &PhotocraftApp) -> Option<u64> {
    let (doc, layer, _, path) = app.ui.put_away_shape.as_ref().filter(|(_, layer, _, _)| app.ui.direct_selection.target != Some(PathRef::Layer(*layer)))?;
    let st = app.session.active().filter(|st| st.doc.id == *doc && app.ui.selected_path.is_none())?;
    let active = st.active_layer.filter(|id| id.0 == *layer).and_then(|id| st.doc.layer(id))?;
    matches!(&active.content, LayerContent::Shape(sh) if sh.path == *path).then_some(*layer)
}

/// Whether Convert Point's Escape put the Work Path away (#12745), until another tool or document is chosen, it or a
/// saved path is selected in the Paths panel, it changes, or something on it is picked with ⌘/Ctrl held.
pub(crate) fn work_path_put_away(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::ConvertPoint && put_away_work_holds(app)
}

/// Whether `put_away_work` is still the active document's Work Path, with nothing picked on it and neither it nor a
/// saved path selected in the Paths panel.
fn put_away_work_holds(app: &PhotocraftApp) -> bool {
    let Some((doc, path)) = &app.ui.put_away_work else { return false };
    app.session.active().is_some_and(|st| st.doc.id == *doc && st.doc.work_path.as_ref() == Some(path))
        && app.ui.direct_selection.target != Some(PathRef::Work)
        && app.ui.selected_path.as_deref() != Some("work")
        && crate::vector_ui::selected_saved_path_index(app).is_none()
}

/// What Escape puts away with the anchor tools: the active shape layer's path, the Work Path, or both.
#[derive(Clone, Copy)]
pub(crate) struct PutAway {
    shape: Option<u64>,
    work: bool,
}

/// The paths Escape puts away: the active shape layer's with Add Anchor Point (#33102), and with Convert Point (#12745)
/// the Work Path as well, which that tool edits behind the shape's. A saved path selected in the Paths panel has its own
/// Escape steps, and a targeted vector mask was not measured. The rules are those of [`edit_paths`].
pub(crate) fn escape_put_away_target(app: &PhotocraftApp) -> Option<PutAway> {
    let st = app.session.active()?;
    let convert = app.ui.tool == Tool::ConvertPoint;
    if !(convert || app.ui.tool == Tool::AddAnchorPoint) || !crate::vector_ui::overlay::paths_shown(app, Some(st.doc.id)) {
        return None;
    }
    let work_selected = app.ui.selected_path.as_deref() == Some("work");
    if (work_selected && !convert) || crate::vector_ui::selected_saved_path_index(app).is_some() {
        return None;
    }
    if convert && (drafted(app).is_some() || (!work_selected && crate::vector_ui::targeted_vector_mask_id(app).is_some())) {
        return None;
    }
    let shape = st.active_layer.and_then(|id| st.doc.layer(id)).filter(|l| matches!(l.content, LayerContent::Shape(_))).map(|l| l.id.0).filter(|id| {
        let target = PathRef::Layer(*id);
        escape_put_away_shape(app) != Some(*id) && writable(app, &target) && (convert || !ignores(app, &target))
    });
    let work = convert && st.doc.work_path.as_ref().is_some_and(|p| !p.subpaths.is_empty()) && !work_path_put_away(app);
    (shape.is_some() || work).then_some(PutAway { shape, work })
}

/// Escape on the paths of [`escape_put_away_target`]: the first deselects the picked anchors or segment, the next (the
/// first with nothing picked) puts the paths away (#33102, #12745).
pub(crate) fn escape_put_away(app: &mut PhotocraftApp, PutAway { shape, work }: PutAway) {
    let ds = &mut app.ui.direct_selection;
    if !ds.anchors.is_empty() || ds.segment.is_some() {
        ds.anchors.clear();
        ds.segment = None;
        return;
    }
    if work {
        app.ui.put_away_work = app.session.active().and_then(|st| st.doc.work_path.clone().map(|path| (st.doc.id, path)));
    }
    if let Some(id) = shape {
        app.ui.put_away_shape = app.session.active().and_then(|st| match &st.doc.layer(photocraft_doc::LayerId(id))?.content {
            LayerContent::Shape(sh) => Some((st.doc.id, id, app.ui.tool, sh.path.clone())),
            _ => None,
        });
    }
    app.ui.direct_selection = DirectSelection::default();
    // A path put away here is no longer the panel's target; another layer path selected there stays.
    if shape.is_some() || app.ui.selected_path.as_deref() == Some("work") {
        app.ui.selected_path = None;
    }
}

/// Drop the first Escape's hidden handles once its saved path is no longer targeted, and a put away shape path or
/// Work Path once it no longer applies.
pub(crate) fn clear_stale_escape(app: &mut PhotocraftApp) {
    // A tool held by its key gives the anchor tool back on release, so it ends nothing.
    let other_tool = app.ui.put_away_shape.as_ref().is_some_and(|(_, _, tool, _)| app.ui.tool != *tool);
    if put_away_target(app).is_none() || (other_tool && app.ui.spring.is_none()) {
        app.ui.put_away_shape = None;
    }
    if app.ui.put_away_work.is_some() && (!put_away_work_holds(app) || (app.ui.tool != Tool::ConvertPoint && app.ui.spring.is_none())) {
        app.ui.put_away_work = None;
    }
    app.ui.direct_selection.escape_hidden = escape_hidden_path(app);
    if app.ui.direct_selection.escape_hidden.is_none() {
        app.ui.direct_selection.escape_tool = None;
    }
    if !work_anchors_hidden(app) {
        app.ui.direct_selection.escape_work = None;
    }
}

/// Clear stale anchors and gestures. True when a gesture was running and is cancelled with them.
pub(crate) fn cancel_stale(app: &mut PhotocraftApp) -> bool {
    clear_stale_escape(app);
    clear_stale_drawn_shape(app);
    // A save over the document's own file can move it to a new allocation at the same revision.
    let ds = &mut app.ui.direct_selection;
    for owner in ds.owner.iter_mut().chain(ds.editing.iter_mut()) {
        owner.follow(&app.session);
    }
    track_drawn_shape(app);
    // Once anything ended it the shape layer's path stays selected (#27735).
    if app.ui.unselected_shape_path.is_some() && !crate::vector_ui::shape_path_unselected(app) {
        app.ui.unselected_shape_path = None;
    }
    let ds = &app.ui.direct_selection;
    // A running gesture is held to the owner it began on, a selection to its own: a marquee begun with nothing
    // selected has a gesture and no selection yet.
    let gesture_valid = ds.editing.as_ref().is_none_or(|began| began.valid(app));
    let empty = ds.target.is_none() && ds.anchors.is_empty() && ds.segment.is_none();
    if gesture_valid && ((ds.owner.is_none() && empty) || still_valid(app, ds)) {
        return false;
    }
    let was_editing = ds.editing.is_some();
    if let Some(overlay) = ds.editing_overlay.filter(|_| was_editing) {
        craft::ui::primitives::cancel_press_of(app.ctx(), overlay);
    }
    app.ui.direct_selection = DirectSelection::default();
    was_editing
}

/// Rebind a selection to the revision its own command made; another target or tool drops it.
pub(crate) fn keep_after_command(app: &mut PhotocraftApp, mut selection: DirectSelection) {
    if selection.owner.as_ref().is_some_and(|owner| owner.same_target(app)) {
        selection.owner = Owner::current(app);
        app.ui.direct_selection = selection;
    }
}

/// Runs `f`, a change to the active document that is no edit (the History Log's lines in its metadata, #25931). It
/// leaves the document another allocation at the same revision, which is how a document opened again looks: the
/// selected anchors and a running gesture that were about the document follow it there.
pub(crate) fn keeping_selection(app: &mut PhotocraftApp, f: impl FnOnce(&mut PhotocraftApp)) {
    let held = |owner: &Option<Owner>| owner.as_ref().is_some_and(|owner| owner.valid_path(app));
    let (selected, editing) = (held(&app.ui.direct_selection.owner), held(&app.ui.direct_selection.editing));
    f(app);
    let Some((revision, source)) = app.session.active().map(|st| (st.revision, std::sync::Arc::downgrade(&st.doc))) else { return };
    let ds = &mut app.ui.direct_selection;
    for owner in [ds.owner.as_mut().filter(|_| selected), ds.editing.as_mut().filter(|_| editing)].into_iter().flatten() {
        (owner.revision, owner.source) = (revision, source.clone());
    }
}

/// Is an overlay gesture of the path tools running? Esc and the modal gates read it.
pub(crate) fn editing(app: &PhotocraftApp) -> bool {
    app.ui.direct_selection.editing.is_some()
}

/// Whether a press of `tool` with `mods` held is Path Selection's: a shape tool with ⌘/Ctrl, alone or with ⌥ (#25464),
/// and a pen or anchor tool with both (#25463; ⌘/Ctrl alone is Direct Selection there). ⇧ or the Mac's Control as well
/// was not measured, so the press stays the tool's own.
pub(crate) fn lends_path_selection(tool: Tool, mods: Mods) -> bool {
    lender(tool) && mods.cmd && (mods.alt || crate::vector_ui::is_shape_tool(tool)) && !mods.shift && !mods.ctrl
}

/// Whether `tool` can lend Path Selection ([`lends_path_selection`]): the shape, pen and anchor tools.
pub(crate) fn lender(tool: Tool) -> bool {
    crate::vector_ui::is_shape_tool(tool)
        || matches!(tool, Tool::Pen | Tool::FreeformPen | Tool::CurvaturePen | Tool::AddAnchorPoint | Tool::DeleteAnchorPoint | Tool::ConvertPoint)
}

/// The overlay's path tool for `tool` with `mods` held. ⌘/Ctrl makes the Freeform Pen Direct
/// Selection (the Pen's table resolves it); the Freeform Pen has no other overlay. Path Selection
/// with ⌘/Ctrl alone is Direct Selection too (#13284; with ⌥ or ⇧ too the reference was not
/// measured, so it stays Path Selection).
pub(crate) fn path_tool(tool: Tool, mods: Mods) -> Option<PathTool> {
    match tool {
        Tool::Pen => Some(PathTool::Pen),
        Tool::CurvaturePen => Some(PathTool::Curvature),
        Tool::AddAnchorPoint => Some(PathTool::AddAnchor),
        Tool::DeleteAnchorPoint => Some(PathTool::DeleteAnchor),
        Tool::ConvertPoint => Some(PathTool::ConvertPoint),
        Tool::DirectSelection => Some(PathTool::DirectSelection),
        Tool::FreeformPen if mods.cmd => Some(PathTool::Pen),
        Tool::PathSelection if mods.cmd && !mods.alt && !mods.shift => Some(PathTool::DirectSelection),
        _ => None,
    }
}

/// The anchors the user picked on the live Pen draft, without the endpoint
/// fallback used to show direction handles. Only these may receive key edits.
pub(crate) fn pen_draft_selection(app: &PhotocraftApp) -> Option<(PathSelection, KnotRef)> {
    let pen = drafted(app)?;
    let ds = &app.ui.direct_selection;
    let picked = if ds.target == Some(PathRef::Pen) && still_valid(app, ds) {
        selection(app, BezierTool::Direct)
    } else {
        PathSelection::new(Some(PathRef::Pen.key()), Vec::new(), None)
    };
    Some((picked, KnotRef::new(0, pen.draft.knots.len() - 1)))
}

/// The selection the overlay shows for `bezier`: this selection while it still holds, else none.
/// Path Selection's ⌘/Ctrl (Direct Selection) moves the anchor pressed alone, not the selected
/// component it belongs to (#13284), so the component's anchors are not Direct Selection's.
pub(crate) fn selection(app: &PhotocraftApp, bezier: BezierTool) -> PathSelection {
    let ds = &app.ui.direct_selection;
    // Delete Anchor Point's first Esc hides the targeted path's handles while keeping its outline.
    if bezier == BezierTool::DeleteAnchor
        && let Some(index) = escape_hidden_path(app)
    {
        return PathSelection::new(Some(PathRef::Saved(index).key()), Vec::new(), None).shown(Some(Vec::new()));
    }
    // An anchor or segment selected on another path keeps the overlay's one selection.
    let holds = still_valid(app, ds) && (!ds.anchors.is_empty() || ds.segment.is_some());
    if bezier == BezierTool::DeleteAnchor
        && !holds
        && let Some(shape) = undrawn_shape(app)
    {
        return PathSelection::new(Some(shape.key()), Vec::new(), None).shown(Some(Vec::new()));
    }
    // ⌘ on a Pen path being drawn, or Direct Selection picked while it is open and with no selection of its own: its
    // last anchor is the one selected, as it is drawn, so the handles drawn on it take a drag (under ⌘ a press on them
    // was a press off the path, which ended it; under Direct Selection it did nothing). An anchor picked on the draft
    // stays selected, and so does Direct Selection's own selection of another path.
    let own = still_valid(app, ds) && ds.target.is_some();
    if bezier == BezierTool::Direct
        && (app.ui.tool != Tool::DirectSelection || !own)
        && let Some(pen) = drafted(app)
        && ds.target != Some(PathRef::Pen)
    {
        let last = pen.draft.knots.len() - 1;
        return PathSelection::new(Some(PathRef::Pen.key()), vec![KnotRef::new(0, last)], None);
    }
    if !still_valid(app, ds) {
        return PathSelection::new(None, Vec::new(), None);
    }
    let knot = |&[s, k]: &[usize; 2]| KnotRef::new(s, k);
    let target = ds.target.as_ref().map(PathRef::key);
    if app.ui.tool == Tool::PathSelection && bezier == BezierTool::Direct {
        return PathSelection::new(target, Vec::new(), None).shown(ds.shown.clone());
    }
    // The anchors a Convert Point click hid (#12743) are drawn for Direct Selection, the tool or its ⌘.
    let hidden_by_convert = bezier == BezierTool::Direct && owns(app.ui.tool);
    let shown = ds.shown.clone().filter(|shown| !(hidden_by_convert && shown.is_empty()));
    PathSelection::new(target, ds.anchors.iter().map(knot).collect(), ds.segment.as_ref().map(knot)).shown(shown)
}

/// The paths the overlay edits with `bezier`, back to front, and their refs in the same order. A
/// locked layer's path is left out. The open pen draft comes last where it shows without sensing
/// (`PathMode::draft_senses` is false: Direct Selection, Convert Point, the anchor tools).
pub(crate) fn edit_paths(app: &PhotocraftApp, bezier: BezierTool) -> (Vec<EditPath>, Vec<PathRef>) {
    let draft_shown = matches!(bezier, BezierTool::Direct | BezierTool::Convert | BezierTool::AddAnchor | BezierTool::DeleteAnchor);
    let mut front: Vec<(PathRef, Path)> = match bezier {
        // ⌘/Ctrl on a Pen path being drawn edits only that path in place; a press anywhere else is a press off it,
        // which ends it (`edits::apply`, #4022).
        BezierTool::Direct if app.ui.tool != Tool::DirectSelection && drafted(app).is_some() => {
            candidates(app).into_iter().filter(|(r, _)| *r == PathRef::Pen).collect()
        }
        BezierTool::Direct => candidates(app).into_iter().filter(|(r, _)| select_mode_edits(app, r)).collect(),
        BezierTool::Convert => {
            // The tool's targets, and the Work Path behind them.
            let mut paths = targeted(app);
            if !paths.iter().any(|(r, _)| *r == PathRef::Work) {
                paths.extend(app.session.active().and_then(|st| st.doc.work_path.clone()).map(|p| (PathRef::Work, p)));
            }
            paths
        }
        BezierTool::AddAnchor | BezierTool::DeleteAnchor => {
            let mut paths = if bezier == BezierTool::DeleteAnchor { drafted_and_active(app) } else { targeted(app) };
            paths.retain(|(r, _)| !ignores(app, r));
            // A path the Paths panel selects (a saved one or the work path) is the only target (#12762).
            if let Some((index, _)) = crate::vector_ui::selected_saved_path_index(app) {
                paths.retain(|(r, _)| *r == PathRef::Saved(index));
            } else if app.ui.selected_path.as_deref() == Some("work") {
                paths.retain(|(r, _)| *r == PathRef::Work);
            }
            paths
        }
        _ => active_paths(app).into_iter().take(1).collect(),
    };
    front.retain(|(r, _)| (draft_shown || *r != PathRef::Pen) && writable(app, r));
    // Direct Selection (⌘ held) still finds a path Escape put away.
    if bezier != BezierTool::Direct
        && let Some(id) = escape_put_away_shape(app)
    {
        front.retain(|(r, _)| *r != PathRef::Layer(id));
    }
    if bezier == BezierTool::Convert && work_path_put_away(app) {
        front.retain(|(r, _)| *r != PathRef::Work);
    }
    let stood_for = front.iter().any(|(r, _)| *r == PathRef::Pen).then(|| drafted_subpath(app)).flatten();
    let (mut paths, mut refs) = (Vec::new(), Vec::new());
    for (r, path) in front.into_iter().rev() {
        let mut edit = match (r, drafted(app)) {
            (PathRef::Pen, Some(pen)) => EditPath::new(r.key(), vec![pen.draft.clone()]).copies(false),
            _ => crate::vector_ui::edit_path(&path, r.key()),
        };
        // The draft stands for the subpath it carries on or writes as it is drawn: that subpath shows once, as the
        // draft, so a drag of the draft does not leave the subpath's old outline beside it. An empty subpath keeps
        // the indices of the others, which the path's edits name.
        if let Some((target, index)) = stood_for
            && target == r
            && let Some(sub) = edit.subpaths.get_mut(index)
        {
            *sub = EditSubpath::default();
        }
        paths.push(edit);
        refs.push(r);
    }
    (paths, refs)
}

/// The gestures of the Add, Delete and Convert Point tools leave a shape with only its own position lock set as it is
/// (#12730, #12825, #33383). Convert Point's ⌘ form and its ⌫ and Insert keys were not measured and still edit it.
pub(crate) fn ignores(app: &PhotocraftApp, r: &PathRef) -> bool {
    if let PathRef::Layer(id) = *r
        && let Some(st) = app.session.active()
        && let Some(layer) = st.doc.layer(LayerId(id))
        && matches!(layer.content, LayerContent::Shape(_))
        && layer.locks == (Locks { position: true, ..Locks::default() })
        && let Some(at) = st.doc.path_of(layer.id)
        && at.split_last().is_some_and(|(_, ancestors)| !st.doc.locks_at(ancestors).any())
    {
        return true;
    }
    false
}

/// The path and subpath of the active document that the Pen path being drawn stands for: the one it carries on
/// (#6593), or the live Work Path's or shape layer's subpath it writes as it is drawn (#12890, #12909).
pub(crate) fn drafted_subpath(app: &PhotocraftApp) -> Option<(PathRef, usize)> {
    let r = drafted(app)?.resumes.as_ref()?;
    let st = app.session.active().filter(|st| st.doc.id.0 == r.doc)?;
    let target = match (r.layer, r.path.as_str()) {
        (Some(id), _) => PathRef::Layer(id),
        (None, "work") => PathRef::Work,
        (None, name) => PathRef::Saved(st.doc.paths.iter().position(|p| p.name == name)?),
    };
    Some((target, r.index))
}

/// The Pen path being drawn, when it is on the active document and has an anchor.
fn drafted(app: &PhotocraftApp) -> Option<&crate::vector_ui::PenPath> {
    let active = app.session.active().map(|st| st.doc.id);
    app.ui.pen.as_ref().filter(|_| app.ui.pen_doc.is_none_or(|owner| Some(owner) == active)).filter(|p| !p.draft.knots.is_empty())
}

/// The selected anchor when it is the only one and an endpoint of an open subpath of the active
/// path: where the Curvature Pen carries the path on from (#10726), as Photoshop does after a
/// click, or ⌘/Ctrl-click, on the last point. The path, the subpath's index and the knot's.
pub(crate) fn selected_open_end(app: &PhotocraftApp) -> Option<(PathRef, usize, usize)> {
    let ds = &app.ui.direct_selection;
    let ([[s, k]], Some(target)) = (ds.anchors.as_slice(), ds.target) else { return None };
    let (_, path) = active_paths(app).into_iter().find(|(r, _)| *r == target)?;
    let sub = path.subpaths.get(*s).filter(|sub| !sub.closed)?;
    sub.knots.get(*k).filter(|_| *k == 0 || *k + 1 == sub.knots.len())?;
    Some((target, *s, *k))
}

/// The tools that keep a selection across each other: Direct Selection and Convert Point.
fn owns(tool: Tool) -> bool {
    matches!(tool, Tool::DirectSelection | Tool::ConvertPoint)
}

/// The active paths, front first: the targeted vector mask, the active shape layer's path or the
/// active type layer's Type Path (#9114), then the work path. The Pen's Auto Add/Delete edits these.
pub(crate) fn active_paths(app: &PhotocraftApp) -> Vec<(PathRef, Path)> {
    let layer = crate::vector_ui::targeted_vector_mask(app)
        .or_else(|| crate::vector_ui::active_shape_path(app))
        .map(|(id, p)| (PathRef::Layer(id), p))
        .or_else(|| crate::vector_ui::active_type_path(app).map(|(id, p)| (PathRef::TypePath(id), p)));
    let saved = crate::vector_ui::selected_saved_path_index(app).map(|(i, p)| (PathRef::Saved(i), p));
    let work = app.session.active().and_then(|st| st.doc.work_path.clone()).filter(|_| crate::vector_ui::work_path_shown(app)).map(|p| (PathRef::Work, p));
    let mut out: Vec<_> = saved.into_iter().chain(layer).chain(work).collect();
    if app.ui.selected_path.as_deref() == Some("work")
        && let Some(index) = out.iter().position(|(target, _)| *target == PathRef::Work)
    {
        out.swap(0, index);
    }
    out.retain(|(target, _)| writable(app, target));
    out
}

/// The paths Direct Selection can edit, front first: the Pen path being drawn, the active paths (with the work path
/// only while it is shown, #33499), then every other visible shape layer. [`edit_paths`] applies the Select: choice
/// to them.
pub(crate) fn candidates(app: &PhotocraftApp) -> Vec<(PathRef, Path)> {
    let pen = drafted(app).map(|p| (PathRef::Pen, crate::vector_ui::pen_path(p)));
    let mut out: Vec<_> = pen.into_iter().chain(active_paths(app)).collect();
    if let Some(st) = app.session.active() {
        for (path, _, l) in st.doc.walk().iter().rev() {
            if !l.visible || !(1..=path.len()).all(|n| st.doc.layer_at(&path[..n]).is_some_and(|a| a.visible)) {
                continue;
            }
            if let photocraft_doc::LayerContent::Shape(sh) = &l.content
                && !out.iter().any(|(r, _)| *r == PathRef::Layer(l.id.0))
            {
                out.push((PathRef::Layer(l.id.0), sh.path.clone()));
            }
        }
    }
    out
}

/// Whether the Select: choice lets Direct Selection edit `target`: with Active Layers a layer's path only while that
/// layer is selected (#33164); every other path in both modes. The choice belongs to the Direct Selection and Path
/// Selection bars, so the Direct Selection the pens lend under ⌘/Ctrl does not read it.
fn select_mode_edits(app: &PhotocraftApp, target: &PathRef) -> bool {
    let PathRef::Layer(id) = *target else { return true };
    app.ui.tool_options.path_select_all_layers
        || !matches!(app.ui.tool, Tool::DirectSelection | Tool::PathSelection)
        || app.session.active().is_some_and(|st| st.is_layer_selected(LayerId(id)))
}

/// Can `target` be edited: a layer's path only while the layer is not locked.
pub(crate) fn writable(app: &PhotocraftApp, target: &PathRef) -> bool {
    match target {
        PathRef::Layer(id) | PathRef::TypePath(id) => app.session.active().is_some_and(|st| {
            let id = photocraft_doc::LayerId(*id);
            let locks = st.doc.effective_locks(id);
            // A hidden layer's path (or one in a hidden group) shows nothing to edit.
            let shown = st
                .doc
                .walk()
                .iter()
                .find(|(_, _, l)| l.id == id)
                .is_some_and(|(path, _, l)| l.visible && (1..=path.len()).all(|n| st.doc.layer_at(&path[..n]).is_some_and(|a| a.visible)));
            shown && !locks.all && !locks.pixels
        }),
        _ => app.session.active().is_some(),
    }
}

/// The anchors ⌫ / Delete removes when the key reaches the app and not the path overlay, and their path: the
/// selected ones of the Add Anchor Point, Delete Anchor Point and Convert Point tools. An anchor the tool just added or
/// converted, or that a first Delete Anchor Point click selected while its anchors were still hidden, is selected but
/// does not always have the keyboard, and then the overlay does not see the key (#33039, #33113, #33484).
pub(crate) fn delete_key_added_anchors(app: &PhotocraftApp) -> Option<(PathRef, Vec<[usize; 2]>)> {
    let ds = &app.ui.direct_selection;
    let usable = matches!(app.ui.tool, Tool::AddAnchorPoint | Tool::DeleteAnchorPoint | Tool::ConvertPoint)
        && app.ui.transform.is_none()
        && ds.editing.is_none()
        && !ds.anchors.is_empty()
        && app.ui.view.shows(app.active_show().target_path)
        && still_valid(app, ds);
    let target = ds.target.filter(|target| usable && writable(app, target))?;
    Some((target, ds.anchors.clone()))
}

/// The Pen draft (as `candidates` builds it), then the active paths: what Delete Anchor Point edits. A
/// shape layer, in a group or not, is a target only as the active layer (#12762, #33480).
fn drafted_and_active(app: &PhotocraftApp) -> Vec<(PathRef, Path)> {
    // The draft's destination is private to `vector_ui`, so it is not filtered here.
    let pen = drafted(app).map(|p| (PathRef::Pen, crate::vector_ui::pen_path(p)));
    pen.into_iter().chain(active_paths(app)).collect()
}

/// The targets of Add Anchor Point and Convert Point: [`drafted_and_active`], then (not measured for
/// these two, so as before, #12705, #12735) every shown, unlocked shape layer inside a group, front
/// first. A top-level shape layer is a target only as the active layer, and with Convert Point as any
/// selected layer (#33381) unless a saved path or the Work Path is selected in the Paths panel (not
/// measured, so as today).
fn targeted(app: &PhotocraftApp) -> Vec<(PathRef, Path)> {
    let Some(st) = app.session.active() else {
        return Vec::new();
    };
    let mut out = drafted_and_active(app);
    let path_row = app.ui.selected_path.as_deref() == Some("work") || crate::vector_ui::selected_saved_path_index(app).is_some();
    let selected = if app.ui.tool == Tool::ConvertPoint && !path_row { st.selected_layers() } else { &[] };
    let layers = st.doc.walk();
    let more =
        layers.iter().rev().filter(|(at, depth, l)| (*depth > 0 || selected.contains(&l.id)) && st.doc.shown_at(at)).filter_map(|(_, _, l)| match &l.content {
            photocraft_doc::LayerContent::Shape(sh) => Some((PathRef::Layer(l.id.0), sh.path.clone())),
            _ => None,
        });
    for (r, path) in more {
        if writable(app, &r) && !out.iter().any(|(have, _)| *have == r) {
            out.push((r, path));
        }
    }
    out
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod nudge_history_tests;

#[cfg(test)]
mod enter_key_tests;

#[cfg(test)]
mod convert_point_history_tests;

#[cfg(test)]
mod convert_point_shift_tests;

#[cfg(test)]
mod convert_point_alt_drag_tests;

#[cfg(test)]
mod handle_shift_lock_tests;

#[cfg(test)]
mod convert_point_targeted_path_tests;

#[cfg(test)]
mod convert_point_escape_tests;

#[cfg(test)]
mod convert_point_drag_segment_tests;

#[cfg(test)]
mod convert_point_hidden_anchor_tests;

#[cfg(test)]
mod convert_point_alt_segment_tests;

#[cfg(test)]
mod delete_key_tests;

#[cfg(test)]
mod live_shape_warning_tests;

#[cfg(test)]
mod history_names_tests;

#[cfg(test)]
mod constrain_segment_tests;

#[cfg(test)]
mod options_bar_tests;

#[cfg(test)]
mod convert_point_delete_key_tests;

#[cfg(test)]
mod free_transform_points_tests;

#[cfg(test)]
mod free_transform_points_paths_tests;

#[cfg(test)]
mod anchor_snap_guides_only_tests;

#[cfg(test)]
mod freeform_command_tests {
    use super::*;
    use crate::canvas::testing::{move_to, press, release};
    use egui::Modifiers;

    fn app(tool: Tool) -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        for name in ["work", "Saved drawing"] {
            app.run("path.set", json!({"name": name, "path":{"subpaths":[{"knots":[[20,20],[120,20]]}]}})).unwrap();
        }
        app.sync_views();
        app.ui.tool = tool;
        app.ui.selected_path = Some("Saved drawing".into());
        app
    }

    #[test]
    fn command_with_freeform_and_curvature_edits_the_selected_saved_path_after_modifier_release() {
        let mut app = app(Tool::FreeformPen);
        for tool in [Tool::FreeformPen, Tool::CurvaturePen] {
            app.ui.tool = tool;
            let original = app.session.active().unwrap().doc.clone();
            let n = app.session.active().unwrap().history.past_len();
            let command = Modifiers { command: true, ctrl: true, ..Default::default() };

            press(&mut app, [20.0, 20.0], command);
            assert_eq!(app.ui.direct_selection.target, Some(PathRef::Saved(0)));
            assert!(!editing(&app), "{tool:?}: the gesture begins with the drag");
            move_to(&mut app, [30.0, 40.0], Modifiers::NONE);
            assert!(editing(&app), "{tool:?}: the press's drag goes on under its own tool after the modifier is released");
            release(&mut app, [30.0, 40.0], Modifiers::NONE);
            let st = app.session.active().unwrap();
            assert_eq!(st.doc.work_path, original.work_path, "{tool:?}: the Work Path stays");
            assert_eq!(st.doc.paths[0].path.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(30.0, 40.0));
            assert_eq!(st.history.past_len(), n + 1);
            assert!(!editing(&app), "{tool:?}: the release ends the gesture");
            assert!(app.session.undo());
            assert_eq!(app.session.active().unwrap().doc.paths, original.paths);
        }
    }
}
