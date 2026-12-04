//! Photoshop's "Could not use the move tool because the layer is locked." A Move-tool press (the
//! Move tool itself, or the Move tool standing in for ⌘ with another tool) on a layer it can't
//! move opens that message as an alert instead of silently doing nothing: the Background and any
//! position-locked layer when there is no selection, and a layer whose selected pixels can't
//! float (`photocraft_engine::float_cmds::locked_for_float`) when there is one. As in Photoshop
//! the message comes when the pointer starts to drag; a plain click says nothing.

use crate::PhotocraftApp;
use crate::state::Tool;
use photocraft_doc::{ColorMode, DocId, LayerId, SampleType};
use photocraft_engine::channel_cmds::ChannelTarget;

pub const MESSAGE: &str = "Could not use the move tool because the layer is locked.";
/// The alert of a move refused only because a layer linked to the selection is locked (#18139), in our own words.
pub const LINKED_MESSAGE: &str = "Could not use the move tool because linked layers are locked.";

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

/// The selected pixels can't float: only a fresh cut can be refused, so a floating piece is never
/// locked. The selection family's ⌘-drag of pixels asks this.
pub fn pixels_locked(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    photocraft_engine::float_cmds::floating(st).is_none()
        && st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| photocraft_engine::float_cmds::locked_for_float(&st.doc, l))
}

/// The layers: any of them locked in place refuses the whole move.
fn layers_locked(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    photocraft_engine::layer_multi_cmds::move_targets(&st.doc, st.selected_layers()).iter().any(|id| {
        let locks = st.doc.effective_locks(*id);
        locks.position || locks.all
    })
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
        return pixels_locked(app);
    }
    let floating = photocraft_engine::float_cmds::floating(st).is_some();
    !floating && st.doc.selection.is_some() && pixels_locked(app) || layers_locked(app)
}

/// The move is refused only because of a layer linked to the selection: no layer of the selection is locked in
/// place, its selected pixels could float, and a linked layer that moves along has Lock all (#18139). A linked layer
/// with only Lock position is not measured and is not counted.
fn linked_layers_locked(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    let selected = st.selected_layers();
    // Every selected layer counts, also one the move leaves to its selected group.
    let own_locked = selected.iter().any(|id| {
        let locks = st.doc.effective_locks(*id);
        locks.position || locks.all
    });
    let pixels_refused = st.doc.selection.is_some() && pixels_locked(app);
    let targets = photocraft_engine::layer_multi_cmds::move_targets(&st.doc, selected);
    let mut linked = targets.into_iter().filter(|id| !selected.contains(id));
    !own_locked && !pixels_refused && linked.any(|id| st.doc.effective_locks(id).all)
}

/// Opens the message as an alert: [`LINKED_MESSAGE`] when only a linked layer's lock refuses the move, [`MESSAGE`]
/// otherwise.
pub fn prompt(app: &mut PhotocraftApp) {
    let message = if linked_layers_locked(app) { tl!(LINKED_MESSAGE) } else { tl!(MESSAGE) };
    crate::dialogs::alerts::alert(app, message);
}

#[cfg(test)]
#[path = "move_background_convert_dialog_tests.rs"]
mod move_background_convert_dialog_tests;
#[cfg(test)]
#[path = "move_lock_linked_text_tests.rs"]
mod move_lock_linked_text_tests;
