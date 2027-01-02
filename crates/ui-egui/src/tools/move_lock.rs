//! Photoshop's "Could not use the move tool because the layer is locked." A Move-tool press (the
//! Move tool itself, or the Move tool standing in for ⌘ with another tool) on a layer it can't
//! move opens that message as an alert instead of silently doing nothing: the Background and any
//! position-locked layer when there is no selection, and a layer whose selected pixels can't
//! float (`photocraft_engine::float_cmds::locked_for_float`, or `photocraft_engine::transform_cmds::mask_part_locked` for a
//! selected part of the targeted mask) when there is one. The message comes when the pointer
//! starts to drag, except for the drag of one locked layer measured in #19855 ([`released_drag`]), which waits for the
//! release; a plain click says nothing.

use crate::PhotocraftApp;
use crate::state::Tool;
use photocraft_doc::{ColorMode, DocId, LayerId, SampleType};
use photocraft_engine::channel_cmds::ChannelTarget;

pub const MESSAGE: &str = "Could not use the move tool because the layer is locked.";
/// The alert of a move refused only because a layer linked to the selection is locked (#18139), in our own words.
pub const LINKED_MESSAGE: &str = "Could not use the move tool because linked layers are locked.";
/// The alert of a move refused only because a moving group holds a locked layer (#18138), in our own words.
pub const GROUP_MESSAGE: &str = "Could not use the move tool because the group contains a locked layer.";
/// The alert of an arrow-key nudge refused because the layer is locked (#18130), in our own words.
pub const NUDGE_MESSAGE: &str = "Could not nudge the layer because it is locked.";

/// The exact single Background a Move drag can offer to convert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BackgroundTarget {
    document: DocId,
    layer: LayerId,
    revision: u64,
}

pub(crate) fn background_target(app: &PhotocraftApp) -> Option<BackgroundTarget> {
    let state = app.session.active()?;
    let layer = state.active_layer?;
    let doc = &state.doc;
    (doc.layers.len() == 1
        && doc.is_background(layer)
        && doc.mode == ColorMode::Rgb
        && matches!(doc.depth, SampleType::U8 | SampleType::F32)
        && doc.selection.is_none()
        && doc.quick_mask.is_none()
        && state.channel_view.target == ChannelTarget::Composite)
        .then_some(BackgroundTarget { document: doc.id, layer, revision: state.revision })
}

/// The selected pixels, or the selected part of the targeted mask, can't float: only a fresh cut can be refused, so a
/// floating piece is never locked. The selection family's ⌘-drag of pixels asks this.
pub fn pixels_locked(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    photocraft_engine::float_cmds::floating(st).is_none()
        && st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| {
            if mask_targeted(app) {
                photocraft_engine::transform_cmds::mask_part_locked(&st.doc, l.id)
            } else {
                photocraft_engine::float_cmds::locked_for_float(&st.doc, l)
            }
        })
}

/// Does a drag of the selected part float the layer's mask, which Lock position doesn't hold (#27482)? Asks what the
/// float itself takes: an adjustment layer whose own icon is targeted has no selected part to give.
pub fn mask_targeted(app: &PhotocraftApp) -> bool {
    app.with_mask_target("select.float", serde_json::Value::Null)["target"] == "mask"
}

/// In Indexed Color, Bitmap (#19857) and Multichannel (#25413) documents the Move tool moves the Background, unsnapped,
/// as the reference application does; RGB, CMYK, Grayscale, Lab and Duotone keep refusing it. The engine's commit
/// allows the same move.
pub(crate) fn background_moves_freely(st: &photocraft_engine::DocState, id: LayerId) -> bool {
    photocraft_engine::layer_multi_cmds::background_moves(st, id)
}

/// The layer can't move: its own lock or one around it, except a Background that [`background_moves_freely`].
fn locked_in_place(st: &photocraft_engine::DocState, id: LayerId) -> bool {
    let locks = photocraft_engine::layer_multi_cmds::move_locks(&st.doc, id);
    locks.all || locks.position && !background_moves_freely(st, id)
}

/// The Move tool's drag would cut the selected pixels of a layer whose locks refuse it, Lock image pixels included
/// (`photocraft_engine::float_cmds::locked_for_pixel_drag`, #18131). A piece already floating (an arrow-key nudge
/// floats it whatever Lock image pixels says) is refused the drag by that lock alone, with the same alert: Lock
/// position and Lock all never stop a floating piece. The arrow-key nudge doesn't ask this.
fn pixel_drag_locked(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    if !crate::move_ui::moves_selected_pixels_with(app, Tool::Move) {
        return false;
    }
    match photocraft_engine::float_cmds::floating(st) {
        Some(f) => st.doc.effective_locks(f.layer).pixels,
        None if mask_targeted(app) => pixels_locked(app) || st.active_layer.is_some_and(|id| st.doc.effective_locks(id).pixels),
        None => st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| photocraft_engine::float_cmds::locked_for_pixel_drag(&st.doc, l)),
    }
}

/// The layers: any of them locked in place refuses the whole move, and so does a moving group with a locked layer
/// inside it ([`group_child_locked`]).
fn layers_locked(app: &PhotocraftApp) -> bool {
    targets_locked(app) || group_child_locked(app)
}

/// A layer the move takes is locked in place itself or through its groups.
fn targets_locked(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    photocraft_engine::layer_multi_cmds::move_targets(&st.doc, st.selected_layers()).iter().any(|id| locked_in_place(st, *id))
}

/// A group the move takes holds a layer with Lock position or Lock all (#18138). Artboards are not counted. Only the
/// group's own children count: a locked layer two groups deep and a child with only a pixel lock are not measured and keep moving along.
fn group_child_locked(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    photocraft_engine::layer_multi_cmds::move_targets(&st.doc, st.selected_layers()).iter().any(|id| {
        let Some(photocraft_doc::LayerContent::Group(group)) = st.doc.layer(*id).map(|l| &l.content) else { return false };
        // An artboard is a group too, but it moves with all its contents, a locked layer inside included.
        group.artboard.is_none() && group.children.iter().any(|child| child.locks.position || child.locks.all)
    })
}

/// The move of the layers is refused only because a moving group holds a locked layer: no layer of the selection is
/// locked in place itself, so the alert says [`GROUP_MESSAGE`]. The arrow-key nudge asks this before it moves.
pub fn refused_for_group_child(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    let own_locked = st.selected_layers().iter().any(|id| locked_in_place(st, *id));
    !own_locked && !targets_locked(app) && group_child_locked(app)
}

/// An arrow-key nudge of one layer with no selection that its lock refuses: Lock all or Lock position, its own or a
/// group's, which the Background has too (#18130). Several layers and a selection are not measured and keep the
/// status-bar message.
pub fn nudge_locked(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    let [id] = st.selected_layers() else { return false };
    st.doc.selection.is_none() && locked_in_place(st, *id)
}

/// Opens [`NUDGE_MESSAGE`] as an alert; a press while it is open adds no second one (`alerts::show`).
pub fn prompt_nudge(app: &mut PhotocraftApp) {
    crate::dialogs::alerts::alert(app, tl!(NUDGE_MESSAGE));
}

/// Would a press with the Move tool in effect be a move that fails because of a lock?
/// `standing_in` is true when the Move tool stands in for another tool's ⌘ press.
pub fn blocked(app: &PhotocraftApp, standing_in: bool) -> bool {
    let Some(st) = app.session.active() else { return false };
    if standing_in {
        return layers_locked(app);
    }
    // `moves_selected_pixels_with` is false for a layer whose pixels can't float: then the Move tool
    // moves the layer, which its position lock refuses too.
    if crate::move_ui::moves_selected_pixels_with(app, Tool::Move) {
        return pixel_drag_locked(app);
    }
    let floating = photocraft_engine::float_cmds::floating(st).is_some();
    !floating && st.doc.selection.is_some() && pixels_locked(app) || layers_locked(app)
}

/// A refused Move-tool drag that runs to its release before the message (#19855): the Move tool itself, no
/// selection, one selected layer with Lock position or Lock all of its own (`Some(true)`: the drag shows the snapped box's
/// smart guides and offset readout while nothing moves), or the Background of a document with other layers
/// (`Some(false)`: no guides). `None` keeps the message at the first move: a ⌘ stand-in, a selection, several layers,
/// a lock only through a group or a linked layer, a layer with a mask or effects, the Background on its own and zooms
/// other than 100 % were not measured.
pub fn released_drag(app: &PhotocraftApp, standing_in: bool) -> Option<bool> {
    let st = app.session.active()?;
    let [id] = st.selected_layers() else { return None };
    if standing_in || st.doc.selection.is_some() || app.current_zoom() != 1.0 {
        return None;
    }
    let layer = st.doc.layer(*id)?;
    if layer.mask.is_some() || layer.vector_mask.is_some() || !layer.effects.items.is_empty() {
        return None;
    }
    let locks = layer.locks;
    if st.doc.is_background(*id) {
        return (st.doc.walk().len() > 1).then_some(false);
    }
    (locks.position || locks.all).then_some(true)
}

/// The move is refused only because of a layer linked to the selection: no layer of the selection is locked in
/// place, its selected pixels could float (unless `whole_layers`: the drag takes no pixels), and a linked layer that moves along has Lock all (#18139). A linked layer
/// with only Lock position is not measured and is not counted.
fn linked_layers_locked(app: &PhotocraftApp, whole_layers: bool) -> bool {
    let Some(st) = app.session.active() else { return false };
    let selected = st.selected_layers();
    // Every selected layer counts, also one the move leaves to its selected group.
    let own_locked = selected.iter().any(|id| locked_in_place(st, *id));
    let pixels_refused = pixels_refused(app, whole_layers);
    let targets = photocraft_engine::layer_multi_cmds::move_targets(&st.doc, selected);
    let mut linked = targets.into_iter().filter(|id| !selected.contains(id));
    !own_locked && !pixels_refused && linked.any(|id| st.doc.effective_locks(id).all)
}

/// Opens the message as an alert: [`GROUP_MESSAGE`] when only a locked layer inside a moving group refuses the move,
/// [`LINKED_MESSAGE`] when only a linked layer's lock does, [`MESSAGE`] otherwise. Returns the alert's id.
pub fn prompt(app: &mut PhotocraftApp) -> craft::ui::dialog::DialogId {
    alert(app, false)
}

/// [`prompt`] for a drag of whole layers (one that starts outside the selection, or a ⌘ stand-in): the selected pixels
/// don't move, so a Lock image pixels on the active layer is no reason for the message, as in [`blocked`].
pub fn prompt_whole_layers(app: &mut PhotocraftApp) -> craft::ui::dialog::DialogId {
    alert(app, true)
}

/// The selected pixels' locks refuse the drag. A drag of whole layers never cuts pixels, so it is never refused by them.
fn pixels_refused(app: &PhotocraftApp, whole_layers: bool) -> bool {
    !whole_layers && ((app.session.active().is_some_and(|st| st.doc.selection.is_some()) && pixels_locked(app)) || pixel_drag_locked(app))
}

fn alert(app: &mut PhotocraftApp, whole_layers: bool) -> craft::ui::dialog::DialogId {
    let pixels_refused = pixels_refused(app, whole_layers);
    let message = if !pixels_refused && refused_for_group_child(app) {
        tl!(GROUP_MESSAGE)
    } else if linked_layers_locked(app, whole_layers) {
        tl!(LINKED_MESSAGE)
    } else {
        tl!(MESSAGE)
    };
    crate::dialogs::alerts::alert(app, message)
}

/// The alert `id` is still open.
pub fn open(app: &PhotocraftApp, id: craft::ui::dialog::DialogId) -> bool {
    app.framework.dialogs.stack().ids().any(|open| open == id)
}

#[cfg(test)]
#[path = "move_lock_test_util.rs"]
mod move_lock_test_util;

#[cfg(test)]
#[path = "move_locked_nudge_alert_tests.rs"]
mod move_locked_nudge_alert_tests;

#[cfg(test)]
#[path = "move_background_convert_dialog_tests.rs"]
mod move_background_convert_dialog_tests;
#[cfg(test)]
#[path = "move_lock_linked_text_tests.rs"]
mod move_lock_linked_text_tests;

#[cfg(test)]
#[path = "move_lock_group_child_tests.rs"]
mod move_lock_group_child_tests;

#[cfg(test)]
#[path = "move_lock_pixels_selection_tests.rs"]
mod move_lock_pixels_selection_tests;

#[cfg(test)]
#[path = "move_indexed_background_tests.rs"]
mod move_indexed_background_tests;

#[cfg(test)]
#[path = "move_multichannel_background_tests.rs"]
mod move_multichannel_background_tests;
