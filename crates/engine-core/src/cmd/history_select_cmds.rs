//! History panel › click a state: `history.selectState` returns the document to that state in one
//! step (#2966), as Photoshop does. The panel used to run Edit › Undo / Redo once per state: each
//! bumped the document revision, so the canvas could no longer tell what the jump changed and
//! recomposited (and re-uploaded) the whole document, plus N rounds of per-command bookkeeping.
//!
//! States are numbered as the History panel lists them, like `history.deleteState`: 0 is the
//! oldest state still held, `past` (the number of undo states) is the current one, and the redo
//! states (dimmed in the panel) follow it. Jumping back leaves the skipped states redoable;
//! jumping forward redoes them. Nothing is discarded until the next edit.

use photocraft_color::ColorMode;
use photocraft_doc::{Document, LayerId};
use serde_json::{Value, json};

use crate::channel_cmds::{self, ChannelTarget, ChannelView};
use crate::commands::{CommandSpec, int};
use crate::mask_view_cmds::LayerMaskView;
use crate::{DocState, EngineError, Result, Session};

const CMD: &str = "history.selectState";

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: CMD.into(), msg: msg.into() }
}

/// What of the channel view the picture shows: the eyes of the colour, alpha and spot channels and of the Quick Mask, and a
/// layer mask shown.
fn eyes_of(st: &DocState) -> (Vec<bool>, Vec<bool>, bool, Option<LayerMaskView>) {
    let v = &st.channel_view;
    let colors = (0..channel_cmds::color_count(&st.doc)).map(|k| v.color_visible(k)).collect();
    let others = (0..st.doc.channels.len()).map(|i| v.alpha_shown(i)).collect();
    (colors, others, v.quick_mask_hidden, v.layer_mask)
}

/// Whether channel `i` is an ink of a Multichannel document, which has them in place of colour channels (#19850).
fn is_ink(doc: &Document, i: usize) -> bool {
    doc.mode == ColorMode::Multichannel && doc.channels.get(i).is_some_and(|c| c.spot.is_some())
}

/// Whether `doc` has a single ink, which is a target like any other channel and not every ink of several (#28413).
fn has_one_ink(doc: &Document) -> bool {
    (0..doc.channels.len()).filter(|i| is_ink(doc, *i)).count() == 1
}

/// Puts `v`, the channel view a jump began with on `start` while `layer` was active, on the state it reached, which is
/// current in `st`: the target and the eyes stay with their own channels, and a channel that the jump brings back has its
/// eye off (#28048). If the target is not there, the composite is, with every colour channel shown. Returns whether the
/// target stayed.
///
/// Multichannel has no composite: there, every ink becomes the target instead (the first ink, with `all_inks` set), and an
/// ink that the jump brings back is shown if every ink or the composite was the target.
fn carry_view(st: &mut DocState, start: &Document, layer: Option<LayerId>, v: ChannelView) -> bool {
    use ChannelTarget::{Alpha, Color, Composite, LayerMask, VectorMask};
    let doc = st.doc.clone();
    // The colour channels of another mode are other channels (#29067), and so are the masks of another layer.
    let same_colors = start.mode == doc.mode;
    let same_layer = st.active_layer == layer;
    let masked = layer.filter(|_| same_layer).and_then(|id| doc.layer(id));
    // Multichannel has no composite: every ink is the target instead (#19850).
    let composite = (0..doc.channels.len()).find(|i| is_ink(&doc, *i)).map_or((Composite, false), |i| (Alpha(i), true));
    // Where the channel the view counts as `i` is in the state reached. The view can count more channels than `start` has:
    // an ink in `before_quick_mask` that a mode change took away comes last ([`ChannelView::channels`]).
    let place = |i: usize| v.channels.get(i).and_then(|was| doc.channels.iter().position(|now| now.id.is(was)));
    // The target, and whether it stands for every ink, in the state reached.
    let follow = |target: ChannelTarget, every_ink: bool| match target {
        Composite if same_colors && !channel_cmds::uses_multichannel_shortcuts(&doc) => Some((target, false)),
        Composite => Some(composite),
        Alpha(_) if every_ink && !has_one_ink(start) => Some(composite),
        Alpha(i) => place(i).map(|i| (Alpha(i), false)),
        Color(_) => same_colors.then_some((target, false)),
        LayerMask => masked.is_some_and(|l| l.mask.is_some()).then_some((target, false)),
        VectorMask => masked.is_some_and(|l| l.vector_mask.is_some()).then_some((target, false)),
    };
    // While Quick Mask is on and its row is the active one, the composite as the target is the Quick Mask.
    let quick_mask = v.quick_mask_targeted(start);
    let target = if quick_mask { doc.quick_mask.is_some().then_some((Composite, false)) } else { follow(v.target, v.all_inks) };
    let stays = target.is_some();
    let mut target = target.unwrap_or(composite);
    // What leaving Quick Mask targets again (#19853). A mode without inks still knows the saved one.
    let multichannel = doc.mode == ColorMode::Multichannel;
    let mut channels = doc.channel_ids();
    let mut saved = match v.before_quick_mask.map(|ink| (ink, v.all_inks_before_quick_mask)) {
        Some((ink, every_ink)) if multichannel && same_colors => Some(follow(ink, every_ink).unwrap_or(composite)),
        Some((Alpha(i), every_ink)) if multichannel => Some(place(i).map_or(composite, |i| (Alpha(i), every_ink))),
        Some((Alpha(i), every_ink)) => {
            let kept = place(i).or_else(|| {
                channels.push(v.channels.get(i)?.clone());
                Some(channels.len() - 1)
            });
            kept.map(|i| (Alpha(i), every_ink))
        }
        None if multichannel && !same_colors => Some(composite),
        saved => saved,
    };
    if target.1 && doc.quick_mask.is_some() {
        (target, saved) = ((Composite, false), Some(target));
    }

    let colors_shown = match start.mode {
        ColorMode::Multichannel => (0..start.channels.len()).any(|i| is_ink(start, i) && v.alpha_shown(i)),
        _ => v.visible_colors(channel_cmds::color_count(start)) > 0,
    };
    // With every eye off, the picture is the mask of the active layer.
    let mask_shown = !colors_shown && !v.alpha_visible.contains(&true) && (start.quick_mask.is_none() || v.quick_mask_hidden);
    let show_all = !stays || mask_shown && !same_layer;
    // Colour channels and inks that were not there are shown with every other one of them.
    let every_ink = target.1 || saved.map_or(target.0 == Composite, |ink| ink.1);
    let show_new = show_all || if same_colors { every_ink } else { colors_shown };
    let shown = |i: usize| {
        let was = doc.channel_in(i, start);
        was.is_some_and(|i| v.alpha_shown(i)) || is_ink(&doc, i) && show_new && (was.is_none() || show_all)
    };
    let (alpha_visible, active, one_ink) = ((0..doc.channels.len()).map(shown).collect(), st.active_layer, has_one_ink(&doc));
    let view = &mut st.channel_view;
    (view.target, view.all_inks) = (target.0, target.1 && !one_ink);
    view.color_hidden = if show_all || !same_colors { vec![!show_new; channel_cmds::color_count(&doc)] } else { v.color_hidden };
    view.alpha_visible = alpha_visible;
    view.channels = channels;
    view.before_quick_mask = saved.map(|ink| ink.0);
    view.all_inks_before_quick_mask = !one_ink && saved.is_some_and(|ink| ink.1);
    if !stays {
        (view.layer_mask, view.adjustment_icon) = (None, active);
    }
    channel_cmds::fix_view(st);
    stays
}

fn select_state(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let past = st.history.past_len();
    let last = past.saturating_add(st.history.redo_labels().count());
    let v = match p.get("state") {
        None | Some(Value::Null) => return Err(bad("missing `state` (the History entry to return to, 0 = oldest)")),
        Some(_) => int(p, "state").ok_or_else(|| bad("`state` must be a number"))?,
    };
    let target = usize::try_from(v).ok().filter(|i| *i <= last).ok_or_else(|| bad(format!("`state` = {v} is not a state (0..={last})")))?;
    // A background job is computing from the current state: it must not move under it.
    if s.active_job().is_some() {
        return Err(EngineError::Other("the history can't move while a command is still running on this document".into()));
    }
    if target == past {
        return Ok(json!({ "state": target, "changed": false }));
    }
    // Like Undo / Redo stepping to another state, a jump inside a playing action belongs to the
    // action: capture its boundary before the jump, so the action's one history state undoes to
    // where the play started, not to the state it jumped to.
    crate::actions_cmds::before_action_edit(s);
    let keep_visibility = !s.visibility_undoable();
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    st.coalesce = None;
    let target_before = st.channel_view.target;
    // Step the history itself (pointer moves, no pixels touched), then make the reached state
    // current once: one revision, one damage rect for the canvas.
    let start = st.doc.clone();
    let mut doc = start.clone();
    let mut layers = None;
    let (view, eyes, layer) = (st.channel_view.clone(), eyes_of(st), st.active_layer);
    let mut at = past;
    let mut first_plate = false;
    while at != target {
        // History Options: visibility changes that are not history states stay as they are,
        // step by step as Undo / Redo keep them, except on the layers whose visibility the step
        // passed over changed.
        let undoing = target < at;
        let mut changed = if undoing { st.history.current_visibility().to_vec() } else { Vec::new() };
        let left_samplers = if undoing { st.history.current_color_sampler_change().cloned() } else { None };
        let left = st.history.row_id(st.history.past_len());
        let quick_mask_before = doc.quick_mask.is_some();
        let step = if undoing { st.history.undo(doc.clone()) } else { st.history.redo(doc.clone()) };
        let Some((mut d, l)) = step else { break };
        if keep_visibility {
            if !undoing {
                changed = st.history.current_visibility().to_vec();
            }
            crate::carry_visibility(&doc, &mut d, &changed);
        }
        doc = d;
        let active = l.active;
        layers = Some(l);
        // Each step passed takes its Color Sampler edit back or makes it again, as Undo / Redo do.
        if let Some(change) = left_samplers {
            st.step_samplers(&change, false);
        } else if !undoing && let Some(change) = st.history.current_color_sampler_change().cloned() {
            st.step_samplers(&change, true);
        }
        // Each state passed brings back the painting symmetry it keeps, as Undo / Redo do.
        crate::symmetry_cmds::restore_state_symmetry(st);
        first_plate |= crate::channel_cmds::pass_quick_mask_row(st, &doc, left, undoing, quick_mask_before != doc.quick_mask.is_some());
        // A layer mask targeted by a change made above is dropped where the state passed has none on its active layer,
        // as `fix_view` does at each Redo: the jump installs only its last document.
        crate::channel_cmds::drop_missing_mask_target(st, &doc, active);
        at = if target < at { at - 1 } else { at + 1 };
    }
    let Some(layers) = layers else {
        return Err(EngineError::Other("the history can't step right now".into()));
    };
    // Save As changes file identity outside history, as Edit › Undo keeps it.
    st.keep_file_identity(&mut doc);
    let damage = crate::layer_multi_cmds::step_damage(&start, &doc);
    let view_only = std::sync::Arc::ptr_eq(&start, &doc);
    *st.doc_mut() = doc;
    // Stepping only over selection changes keeps a clean document clean (#6865).
    let keep_clean = st.keeps_clean(&start);
    crate::restore_target(st, layers);
    // Multichannel to Grayscale leaves the view that Undo and Redo give, which the loop made.
    let passed = first_plate.then(|| st.channel_view.clone());
    let kept = carry_view(st, &start, layer, view) && st.active_layer == layer;
    if let Some(passed) = passed {
        st.channel_view = passed;
        channel_cmds::fix_view(st);
    }
    // Other eyes change the picture anywhere, also between two states with the same pixels.
    let other_eyes = eyes_of(st) != eyes;
    st.finish_history_move(view_only, keep_clean, if other_eyes { None } else { damage });
    if view_only && other_eyes {
        // Two states that share a document were recorded as nothing to draw.
        st.last_damage = None;
        st.record_damage();
    }
    let label = st.history.entries().pop();
    // A target the jump changed moves the tools' mask flag and swatches with it, as in `history_move` (Quick Mask
    // leaves the flag alone there).
    let retargeted = st.channel_view.target != target_before && st.doc.quick_mask.is_none();
    if retargeted {
        s.sync_tools_mask_target();
    }
    if at != target {
        // Not reached (the bounds were checked): the document is consistent at the state reached.
        return Err(EngineError::Other(format!("the history stopped at state {at}")));
    }
    Ok(json!({ "state": target, "changed": true, "current": label, "targetKept": kept }))
}

fn can_select(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or_else(|| "no document open".to_string())?;
    if st.history.can_undo() || st.history.can_redo() { Ok(()) } else { Err("the history holds only one state".into()) }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: CMD,
        label: "Select History State",
        menu: &[],
        shortcut: None,
        params: r##"{"state":index} (History entry as the panel lists them: 0 = oldest, then the current state, then the redo states) → {state,changed,current?,targetKept?}: returns the document to that state in one step; the states after it stay redoable; targetKept: false if the channel that was the target is not in that state, so that the composite is (in Multichannel, which has no composite, every ink is, and an ink that comes back is shown along with every ink), or if another layer is active there"##,
        enabled: can_select,
        run: select_state,
        journal: true,
    }]
}

#[cfg(test)]
mod tests {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    use serde_json::json;

    /// With Create a Single History State, an action that first jumps back in the History list
    /// and then edits is one state from where the play started (as it is when the jump is made
    /// with Undo): undoing it returns to the document before the play, not to the state the
    /// action jumped to.
    #[test]
    fn a_jump_then_edit_in_one_action_undoes_to_before_the_play() {
        let mut s = crate::session();
        s.execute("file.new", json!({ "width": 4, "height": 4 })).unwrap();
        s.execute("actions.setHistory", json!({ "singleState": true })).unwrap();
        crate::tests::fill_active(&mut s, None, "#ff0000");
        crate::tests::fill_active(&mut s, None, "#00ff00");
        let before = s.active().unwrap().doc.clone();
        // Jump back to the red state (row 1), then edit by adding a layer.
        let steps = vec![ActionStep::new("history.selectState", json!({ "state": 1 })), ActionStep::new("layer.new.layer", json!({ "name": "Blue" }))];
        s.actions_mut().list.push(Action::new("Jump and edit", steps)).unwrap();
        let played = s.execute("actions.play", json!({ "action": "Jump and edit" })).unwrap();
        assert!(played.get("failed").is_none(), "{played}");
        assert!(s.active().unwrap().doc.layers.iter().any(|l| l.name == "Blue"), "the play added the Blue layer");
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Action: Jump and edit"));
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref(), "one Undo returns to before the play (green), not the jumped-to red state");
        assert!(s.redo());
        assert!(s.active().unwrap().doc.layers.iter().any(|l| l.name == "Blue"), "Redo replays the whole action");
    }
}
