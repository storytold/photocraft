//! Move-tool modifier keys, as in Photoshop (#90):
//!
//! - ⇧ while dragging locks the move to the nearest of the eight directions (the axes and the 45°
//!   diagonals), as the reference application does when a layer is dragged (#11382): +100,+30
//!   moves +100,0 and +80,+80 moves +80,+80. The Move tool's `MoveGesture` does the locking.
//! - ⌥ held when the drag starts duplicates the selected layer(s) (groups included) once the
//!   pointer actually moves, and the drag then moves the copies. Duplicate and move land as one
//!   history step ("Move", as in Photoshop; an ⌥-arrow nudge keeps "Duplicate + Move"). ⇧⌥
//!   combines both. When another edit comes between an ⌥-drag's copy and its release, the two stay
//!   separate steps, and a drag that ends without moving then leaves the copy.
//! - Arrow keys nudge the selected layers one screen pixel (⇧: 10 px); ⌥ duplicates first. A run
//!   of nudges is one History state (`nudge_bundle`, #2259).
//! - With a selection a drag from inside it and the arrow keys move the selected pixels (`move_ui`): ⇧ locks
//!   the drag to multiples of 45° and ⌥ copies the pixels instead of duplicating the layer.
//!
//! The Move tool calls [`begin`] at a layer or pixel move press, [`moved`] on each drag and
//! [`finish`] after the drag, which folds the history ([`abandon`] when it ends without moving). The tool host's dispatcher calls
//! [`arrow_key`] for a nudge no tool family took.

use craft::keymap::Mods;
use photocraft_doc::DocId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// ⌥-drag duplicates only once the pointer has moved this far (screen points), so an ⌥-click
/// without a drag doesn't make a copy (Photoshop).
const DUPLICATE_THRESHOLD: f64 = 2.0;
/// History label of an ⌥-nudge. An ⌥-drag of a layer is a plain "Move", as in Photoshop (#11383).
pub const DUPLICATE_MOVE_LABEL: &str = "Duplicate + Move";

/// What a Move drag moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DragOf {
    #[default]
    Layers,
    /// The layers and the selection, which the press was outside of (#27053).
    LayersAndSelection,
    /// The selected pixels (`move_ui`), which ⌥ copies itself.
    Pixels,
}

/// Per-drag state (one Move-tool gesture at a time).
#[derive(Clone, Debug, Default)]
pub struct MoveDrag {
    /// A Move drag of layers or pixels is under way.
    active: bool,
    /// ⌥ was held when the drag started and the layers are not copied yet.
    alt: bool,
    of: DragOf,
    /// The copy the ⌥-drag made (set once it has).
    copy: Option<DragCopy>,
}

/// The history step an ⌥-drag's duplication added: the only one the drag may merge or take back.
#[derive(Clone, Copy, Debug)]
struct DragCopy {
    doc: DocId,
    /// The id of the history state the copy made, and the history length with it on top.
    state: u64,
    past: usize,
}

impl DragCopy {
    /// The step just made in the active document.
    fn made(app: &PhotocraftApp) -> Option<Self> {
        let st = app.session.active()?;
        let past = st.history.past_len();
        Some(Self { doc: st.doc.id, state: st.history.row_id(past)?, past })
    }

    /// The active document is the copy's and its history still ends with the copy's step: no other edit, undo or
    /// purge has come after it.
    fn is_on_top(self, app: &PhotocraftApp) -> bool {
        app.session.active().is_some_and(|st| {
            st.doc.id == self.doc
                && st.history.past_len() == self.past
                && st.history.row_id(self.past) == Some(self.state)
                && st.history.redo_labels().next().is_none()
        })
    }
}

impl MoveDrag {
    /// The drag under way moves layers and the selection with them, whatever the layers are.
    pub fn takes_selection(&self) -> bool {
        self.active && self.of == DragOf::LayersAndSelection
    }
}

fn past_len(app: &PhotocraftApp) -> Option<usize> {
    app.session.active().map(|st| st.history.past_len())
}

/// A Move drag of `of` starts; `alt` is ⌥ at the press.
pub fn begin(app: &mut PhotocraftApp, alt: bool, of: DragOf) {
    app.move_mods = MoveDrag { active: true, alt, of, copy: None };
}

/// The drag has moved `screen_len` screen points from the press: the first time past
/// [`DUPLICATE_THRESHOLD`] of an ⌥-drag of layers duplicates them. Once per drag, even if
/// duplicating failed.
pub fn moved(app: &mut PhotocraftApp, screen_len: f64) -> bool {
    if copy_pending(app) && screen_len >= DUPLICATE_THRESHOLD {
        app.move_mods.copy = duplicate(app).and_then(|_| DragCopy::made(app));
        app.move_mods.alt = false;
        if app.move_mods.copy.is_none() {
            app.ui.status_error = true;
            return false;
        }
    }
    true
}

/// The Move drag in progress is an ⌥-drag of layers whose copy is still to be made (the pointer has
/// not moved [`DUPLICATE_THRESHOLD`] yet). The copy makes a new revision, so a preview of the
/// original layers built now would be thrown away at once.
pub(crate) fn copy_pending(app: &PhotocraftApp) -> bool {
    let m = &app.move_mods;
    m.active && m.alt && m.of != DragOf::Pixels && m.copy.is_none()
}

/// The pointer reflects the pending copy, then the latched duplication for the whole drag.
pub fn copying(app: &PhotocraftApp, alt: bool) -> bool {
    if app.move_mods.active { app.move_mods.alt || app.move_mods.copy.is_some() } else { alt }
}

/// Duplicates the selected layers (the copies become the selection). Returns the history length
/// before, with which [`fold_history`] can merge a nudge's copy and move into one step.
fn duplicate(app: &mut PhotocraftApp) -> Option<usize> {
    let before = past_len(app)?;
    // In place: the copy follows the pointer from the original, artboards too (#1531). Linked
    // partners are copied too and the copies are not linked with the originals, so the move takes
    // only the copies along (#18137). Isolated edits need only the host copies.
    match crate::move_ui::duplicate_for_geometry(app, true) {
        // The state just before the copy's: in non-linear history the copy's step also moved
        // the later states in front of it (`History::record`), and those must stay.
        Ok(_) => Some(past_len(app).and_then(|n| n.checked_sub(1)).unwrap_or(before).max(before)),
        Err(e) => {
            app.ui.status = e;
            None
        }
    }
}

/// Merges every history step after `from` into one step called `label`.
fn fold_history(app: &mut PhotocraftApp, from: usize, label: &str) {
    let Some(st) = app.session.active_mut() else { return };
    while st.history.past_len() > from + 1 {
        if !st.history.purge_last() {
            break;
        }
    }
    if st.history.past_len() == from + 1 {
        st.history.set_current_label(label);
    }
}

/// The Move drag in progress is an ⌥-drag that has duplicated the layers (it now moves the copies).
pub(crate) fn duplicated(app: &PhotocraftApp) -> bool {
    app.move_mods.active && app.move_mods.copy.is_some()
}

/// The ⌥-drag's copy is the latest step of the active document. Ask before the release records the move, for
/// [`finish`].
pub(crate) fn copy_on_top(app: &PhotocraftApp) -> bool {
    app.move_mods.copy.is_some_and(|copy| copy.is_on_top(app))
}

/// The ⌥-drag has a copy that [`abandon`] can't take back now: another edit came after it, or a background job holds
/// the history.
pub(crate) fn copy_is_stuck(app: &PhotocraftApp) -> bool {
    app.move_mods.copy.is_some_and(|copy| !copy.is_on_top(app) || app.session.active_job().is_some())
}

/// Call after the Move tool finished its drag, with [`copy_on_top`] as it was before the move was recorded: an
/// ⌥-drag's copy and move become one step. An edit that came between them stays a step of its own.
pub fn finish(app: &mut PhotocraftApp, copy_was_on_top: bool) {
    let Some(copy) = std::mem::take(&mut app.move_mods).copy.filter(|_| copy_was_on_top) else { return };
    let Some(st) = app.session.active_mut().filter(|st| st.doc.id == copy.doc) else { return };
    // The move's step, if it recorded one, sits on the copy's: purging the state between them merges the two. Not
    // when it is the only past state (a history of one state), which Undo of the move needs.
    let moved = st.history.row_id(st.history.past_len()) != Some(copy.state);
    if moved && (st.history.past_len() < 2 || !st.history.purge_last()) {
        return;
    }
    st.history.set_current_label(tl!("Move"));
}

/// Call when a Move drag ends without moving (it was cancelled, or its layers were dragged to another document): an
/// ⌥-drag's copy is taken back, in the document it was made in. Once another edit has come after it, it stays.
pub fn abandon(app: &mut PhotocraftApp) {
    let Some(copy) = std::mem::take(&mut app.move_mods).copy else { return };
    let Some(index) = app.session.documents().iter().position(|st| st.doc.id == copy.doc) else { return };
    // A cancel can come after another document became the active one.
    let shown = app.session.active_index();
    app.session.set_active(index);
    if copy.is_on_top(app) {
        // Exactly, also in non-linear history (where an undo would land on a later state).
        app.session.rollback();
    }
    if let Some(shown) = shown {
        app.session.set_active(shown);
    }
}

/// The document pixels one plain arrow press moves layers by with the Move tool: one screen
/// pixel, as in Photoshop (#9511). Zoomed out that is several document pixels (2 at 50 %, 4 at
/// 25 %; 1 at 66.7 %: whole pixels only), zoomed in still one. No cap: the zoom bottoms out
/// with the document's shorter side 2 px on screen (`ZoomScheme::min`), so a step is at most
/// half that side. ⇧'s 10 px don't scale.
fn screen_pixel_step(app: &PhotocraftApp) -> f64 {
    let zoom = f64::from(app.current_zoom());
    if !zoom.is_finite() || zoom <= 0.0 {
        return 1.0;
    }
    // A ladder rung is a hair off in f32 (0.1 % is 1 / 999.99995): snap a reciprocal within f32
    // precision of a whole number to it, and floor any other zoom (0.3333334 is 2, not 3).
    let (r, whole) = (1.0 / zoom, (1.0 / zoom).round());
    let steps = if (r - whole).abs() <= r * f64::from(f32::EPSILON) { whole } else { r.floor() };
    steps.max(1.0)
}

/// An arrow key no tool family took, with no gesture running. `direction` is the unit screen
/// vector of the arrow. With the Move tool: nudge one screen pixel ([`screen_pixel_step`]), ⇧ 10
/// px; ⌥ duplicates the layers first. ⌘-arrows (Ctrl off the Mac) do the same from most other
/// tools, where ⌘ is the temporary Move tool (`hold_keys::cmd_nudges`, #2474). `outline_open` is
/// the selection tools' open outline, which the app's canvas tools hold out of reach during the
/// pass. Never while text is edited. Returns true when the key was used.
pub(crate) fn arrow_key(app: &mut PhotocraftApp, direction: egui::Vec2, mods: Mods, time: f64, outline_open: bool) -> bool {
    if app.ui.text_edit.is_some() {
        return false;
    }
    // An open outline keeps ⌘-arrows as it keeps the plain ones: `cmd_nudges` cannot see it.
    let cmd = mods.cmd && !outline_open && crate::hold_keys::cmd_nudges(app);
    if app.ui.tool != Tool::Move && !cmd {
        return selection_arrow_keys(app, direction, mods, time, outline_open) || brush_arrow_keys(app, direction, mods);
    }
    let k = if mods.shift { 10.0 } else { screen_pixel_step(app) };
    app.nudge_bundle.now = time;
    nudge(app, f64::from(direction.x) * k, f64::from(direction.y) * k, mods.alt);
    true
}

/// ← / → with a painting tool: turn the brush tip 1° (⇧ 15°), as Photoshop does; → turns it
/// clockwise. Only plain or ⇧ arrows (⌥ kerns type, ⌘ moves). Returns true when a key was used.
fn brush_arrow_keys(app: &mut PhotocraftApp, direction: egui::Vec2, mods: Mods) -> bool {
    if !app.ui.tool.is_brushlike() || app.ui.text_edit.is_some() || mods.alt || mods.cmd || mods.ctrl || !app.session.prefs().tools.arrow_keys_rotate_brush_tip
    {
        return false;
    }
    let sign = if direction.x < 0.0 {
        1.0
    } else if direction.x > 0.0 {
        -1.0
    } else {
        return false;
    };
    let step = if mods.shift { 15.0 } else { 1.0 };
    if let Err(e) = app.run("tools.rotateBrush", json!({"degrees": sign * step})) {
        app.ui.status = e;
    }
    true
}

fn nudge_channel(app: &mut PhotocraftApp, target: photocraft_engine::channel_transform::channel_move::MoveTarget, dx: f64, dy: f64, copy: bool) {
    let params = crate::move_ui::channel_params(app, target, dx, dy, copy);
    if copy {
        app.nudge_bundle.reset();
        if let Err(error) = app.run("layer.translate", params) {
            app.ui.status = error;
            app.ui.status_error = true;
        }
    } else {
        let revision = app.session.active().map(|st| st.revision);
        if crate::nudge_bundle::run(app, "layers", "layer.translate", params).is_ok()
            && let Some(st) = app.session.active_mut().filter(|st| Some(st.revision) != revision)
        {
            st.history.set_current_label(tl!("Nudge"));
        }
    }
}

/// Moves the selected layers (or the selected pixels) by `(dx, dy)` pixels, as the Move tool
/// (also when ⌘ makes it the temporary Move tool). Nudges that follow each other are one History
/// state (`nudge_bundle`); the selected pixels float until dropped, which is one state already.
pub fn nudge(app: &mut PhotocraftApp, dx: f64, dy: f64, duplicate_first: bool) {
    if crate::move_ui::floats_selected_pixels_with(app, Tool::Move) {
        crate::move_ui::float_selected(app, duplicate_first, dx, dy);
        return;
    }
    if duplicate_first && crate::move_ui::native_copy_unsupported(app) {
        app.ui.status = "Copy-nudging selected colour channels is not supported; use Copy and Paste into the selected channels".into();
        app.ui.status_error = true;
        return;
    }
    if let Some(target) = crate::move_ui::channel_target(app)
        && (app.session.active().is_some_and(|st| st.doc.selection.is_some()) || target.layer().is_none())
    {
        nudge_channel(app, target, dx, dy, duplicate_first);
        return;
    }
    if !crate::move_ui::moves_isolated_samples(app) {
        // A group holding a locked layer: nothing moves, the alert says why (#18138).
        if crate::move_lock::refused_for_group_child(app) {
            crate::move_lock::prompt(app);
            return;
        }
        // One locked layer and no selection: nothing moves, the nudge's own alert says why (#18130).
        if !duplicate_first && crate::move_lock::nudge_locked(app) {
            crate::move_lock::prompt_nudge(app);
            return;
        }
    }
    let from = if duplicate_first { duplicate(app) } else { None };
    // The copy failed (its alert is in the status line): the originals stay where they are.
    if duplicate_first && from.is_none() {
        return;
    }
    let revision = app.session.active().map(|st| st.revision);
    // `nest`: after every press a layer moved onto or off an artboard changes board, as after a
    // drag (#18153).
    let params = crate::move_ui::pattern_wrap(app, json!({"dx": dx, "dy": dy, "nest": app.ui.artboard_tool.auto_nest}));
    let moved = if duplicate_first {
        // A copy is a state of its own, folded with its move below.
        app.nudge_bundle.reset();
        app.run("layer.translate", params)
    } else {
        crate::nudge_bundle::run(app, "layers", "layer.translate", params)
    };
    match moved {
        // The reference names an arrow-key move "Nudge"; a bundled run is one step with that name.
        // Only a move that changed the document: a zero offset records nothing, and the state
        // on top is then another edit's.
        Ok(_) if from.is_none() => {
            if let Some(st) = app.session.active_mut().filter(|st| Some(st.revision) != revision) {
                st.history.set_current_label(tl!("Nudge"));
            }
        }
        Ok(_) => {}
        Err(e) => app.ui.status = e,
    }
    if let Some(from) = from {
        fold_history(app, from, DUPLICATE_MOVE_LABEL);
    }
}

/// Arrow keys with a selection tool (#1428), as in Photoshop: nudge the selection outline 1 px
/// (⇧ 10 px) through `select.transformSelection`, a run of presses being one history step
/// (`nudge_bundle`); the pixels stay put. A floating piece (⌘-dragged pixels) moves instead, like
/// a plain drag on it. Not while a polygon or a Magnetic Lasso border is open (`outline_open`).
/// Content-Aware Move's arrows do the same (#33336), except while its Transform On Drop box is up:
/// they are the box's then, and a nudge of the selection behind it would discard the box.
/// Returns true when a key was used.
fn selection_arrow_keys(app: &mut PhotocraftApp, direction: egui::Vec2, mods: Mods, time: f64, outline_open: bool) -> bool {
    let tool = app.ui.tool;
    let nudges = crate::canvas::tool_feedback::is_selection_tool(tool) || (tool == Tool::ContentAwareMove && !crate::cam_transform::active(app));
    if !nudges || outline_open || mods.cmd || mods.ctrl {
        return false;
    }
    let floating = app.session.active().is_some_and(|st| photocraft_engine::float_cmds::floating(st).is_some());
    if !floating && !app.session.is_enabled("select.transformSelection") {
        return false;
    }
    let k = if mods.shift { 10.0 } else { 1.0 };
    let (dx, dy) = (f64::from(direction.x) * k, f64::from(direction.y) * k);
    app.nudge_bundle.now = time;
    // A floating piece is no state until dropped; the outline's nudges bundle.
    let result = if floating {
        app.run("select.float", json!({"dx": dx, "dy": dy}))
    } else {
        crate::nudge_bundle::run(app, "selection", "select.transformSelection", json!({"dx": dx, "dy": dy}))
    };
    if let Err(e) = result {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}

#[cfg(test)]
#[path = "arrow_rotate_pref_tests.rs"]
mod arrow_rotate_pref_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "move_alt_drag_linked_tests.rs"]
mod move_alt_drag_linked_tests;

#[cfg(test)]
#[path = "move_nudge_artboard_nest_tests.rs"]
mod move_nudge_artboard_nest_tests;
