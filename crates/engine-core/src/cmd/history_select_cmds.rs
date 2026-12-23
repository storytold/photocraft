//! History panel › click a state: `history.selectState` returns the document to that state in one
//! step (#2966), as Photoshop does. The panel used to run Edit › Undo / Redo once per state: each
//! bumped the document revision, so the canvas could no longer tell what the jump changed and
//! recomposited (and re-uploaded) the whole document, plus N rounds of per-command bookkeeping.
//!
//! States are numbered as the History panel lists them, like `history.deleteState`: 0 is the
//! oldest state still held, `past` (the number of undo states) is the current one, and the redo
//! states (dimmed in the panel) follow it. Jumping back leaves the skipped states redoable;
//! jumping forward redoes them. Nothing is discarded until the next edit.

use serde_json::{Value, json};

use crate::commands::{CommandSpec, int};
use crate::mask_view_cmds::LayerMaskView;
use crate::{DocState, EngineError, Result, Session, channel_cmds};

const CMD: &str = "history.selectState";

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: CMD.into(), msg: msg.into() }
}

/// What of the channel view the picture shows: the eyes of the colour, alpha and spot channels and of the Quick Mask,
/// and a layer mask shown.
fn eyes_of(st: &DocState) -> (Vec<bool>, Vec<bool>, bool, Option<LayerMaskView>) {
    let v = &st.channel_view;
    let colors = (0..channel_cmds::color_count(&st.doc)).map(|k| v.color_visible(k)).collect();
    let others = (0..st.doc.channels.len()).map(|i| v.alpha_shown(i)).collect();
    (colors, others, v.quick_mask_hidden, v.layer_mask)
}

/// What this state makes of the thumbnails of the layer mask and of the vector mask: the target (`true`), not the target any
/// more (`false`), or what they were (`None`). The app decides this where Undo and Redo stop, so the reply tells it for the
/// states a jump passes. `had_quick_mask`: Quick Mask was on before, so it doesn't take over from the layer mask here.
fn mask_targets(st: &DocState, had_quick_mask: bool) -> [Option<bool>; 2] {
    use channel_cmds::ChannelTarget;
    let Some(layer) = st.active_layer.and_then(|id| st.doc.layer(id)) else { return [Some(false); 2] };
    let takes_over = st.doc.quick_mask.is_some() && !had_quick_mask && matches!(layer.content, photocraft_doc::LayerContent::Raster(_));
    let [mask, vector] = match (crate::mask_view_cmds::current(st), st.channel_view.target) {
        (Some(view), _) => [Some(!view.filter), Some(false)],
        (None, ChannelTarget::LayerMask) => [Some(true), Some(false)],
        (None, ChannelTarget::VectorMask) => [Some(false), Some(true)],
        (None, ChannelTarget::Composite) if takes_over => [Some(false), None],
        _ => [None; 2],
    };
    [if layer.mask.is_some() { mask } else { Some(false) }, if layer.vector_mask.is_some() { vector } else { Some(false) }]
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
    let keep_visibility = !s.visibility_undoable();
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    if target == past {
        return Ok(json!({ "state": target, "changed": false }));
    }
    st.coalesce = None;
    // Step the history itself (pointer moves, no pixels touched), then make the reached state
    // current once: one revision, one damage rect for the canvas.
    let start = st.doc.clone();
    let mut doc = start.clone();
    let (mut stepped, mut masks) = (false, [None; 2]);
    let (eyes, channel) = (eyes_of(st), st.channel_view.target);
    let mut at = past;
    while at != target {
        // History Options: visibility changes that are not history states stay as they are,
        // step by step as Undo / Redo keep them, except on the layers whose visibility the step
        // passed over changed.
        let undoing = target < at;
        let mut changed = if undoing { st.history.current_visibility().to_vec() } else { Vec::new() };
        let left_samplers = if undoing { st.history.current_color_sampler_change().cloned() } else { None };
        let (left, had_quick_mask) = (st.history.row_id(st.history.past_len()), doc.quick_mask.is_some());
        let step = if undoing { st.history.undo(doc.clone()) } else { st.history.redo(doc.clone()) };
        let Some((mut d, l)) = step else { break };
        // Save As changes file identity outside history, as Edit › Undo keeps it. Before the state passed is made
        // current, which would take the identity to keep from the document it replaces.
        st.keep_file_identity(&mut d);
        if keep_visibility {
            if !undoing {
                changed = st.history.current_visibility().to_vec();
            }
            crate::carry_visibility(&doc, &mut d, &changed);
        }
        doc = d;
        stepped = true;
        // Each step passed takes its Color Sampler edit back or makes it again, as Undo / Redo do.
        if let Some(change) = left_samplers {
            st.color_samplers = change.before().to_vec();
        } else if !undoing && let Some(change) = st.history.current_color_sampler_change() {
            st.color_samplers = change.after().to_vec();
        }
        // Each state passed brings back the painting symmetry it keeps, as Undo / Redo do.
        crate::symmetry_cmds::restore_state_symmetry(st);
        // The layers and the channel view of each state passed, as Undo / Redo do: the document passed is current while
        // they are set, so the view is checked against it, and a target a passed state can't hold (a layer mask the
        // layer lacks there) is dropped on the way, as repeated Undo / Redo would.
        *st.doc_mut() = doc.clone();
        if undoing {
            crate::restore_target(st, l);
            channel_cmds::restore_view_after_undo(st, left);
        } else {
            channel_cmds::restore_view_after_redo(st, left);
            crate::restore_target(st, l);
        }
        let [mask, vector] = mask_targets(st, had_quick_mask);
        masks = [mask.or(masks[0]), vector.or(masks[1])];
        at = if target < at { at - 1 } else { at + 1 };
    }
    if !stepped {
        return Err(EngineError::Other("the history can't step right now".into()));
    }
    let damage = crate::layer_multi_cmds::step_damage(&start, &doc);
    let view_only = std::sync::Arc::ptr_eq(&start, &doc);
    *st.doc_mut() = doc;
    // Stepping only over selection changes keeps a clean document clean (#6865).
    let keep_clean = st.keeps_clean(&start);
    // Other eyes change the picture anywhere, also between two states with the same pixels.
    let other_eyes = eyes_of(st) != eyes;
    st.finish_history_move(view_only, keep_clean, if other_eyes { None } else { damage });
    if view_only && other_eyes {
        // Two states that share a document were recorded as nothing to draw.
        st.last_damage = None;
        st.record_damage();
    }
    let (label, other_channel) = (st.history.entries().pop(), st.channel_view.target != channel);
    if other_channel {
        // The jump can target or leave the layer mask: the tools paint where the panel shows.
        s.sync_tools_mask_target();
    }
    if at != target {
        // Not reached (the bounds were checked): the document is consistent at the state reached.
        return Err(EngineError::Other(format!("the history stopped at state {at}")));
    }
    Ok(json!({ "state": target, "changed": true, "current": label, "maskTargets": { "layer": masks[0], "vector": masks[1] } }))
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
        params: r##"{"state":index} (History entry as the panel lists them: 0 = oldest, then the current state, then the redo states) → {state,changed,current?,maskTargets?:{layer,vector}}: returns the document to that state in one step; the states after it stay redoable; maskTargets: whether the states passed made the layer mask, or the vector mask, the target (true), ended that (false) or did neither (null)"##,
        enabled: can_select,
        run: select_state,
        journal: true,
    }]
}
