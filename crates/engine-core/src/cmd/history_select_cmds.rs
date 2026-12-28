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

use crate::ClickReturn;
use crate::commands::{CommandSpec, int};
use crate::{EngineError, Result, Session};

const CMD: &str = "history.selectState";

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: CMD.into(), msg: msg.into() }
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
    let (leaving, generation) = (st.history.current_id(), st.history.generation());
    // A click that follows another click or a Toggle Last State swap keeps today's Toggle Last State (not measured).
    let first_click = st.click_return.is_none_or(|c| c.generation != generation);
    let out = move_to_state(s, target)?;
    if let Some(st) = s.active_mut() {
        if st.history.current_id() != leaving {
            st.click_return = Some(ClickReturn { generation: st.history.generation(), before: leaving, clicked: st.history.current_id(), armed: first_click });
        } else if let Some(c) = st.click_return.as_mut().filter(|c| c.generation == generation) {
            // A click on the current state moves nothing. Without an earlier click or swap it leaves the next click to arm
            // the swap; after one it is a click of the run, so the pair is disarmed and Toggle Last State acts as before.
            c.armed = false;
        }
    }
    Ok(out)
}

/// Return the document to History row `target` in one step (see the module docs). The caller checked the bounds.
fn move_to_state(s: &mut Session, target: usize) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let past = st.history.past_len();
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
    let target_before = st.channel_view.target;
    // Step the history itself (pointer moves, no pixels touched), then make the reached state
    // current once: one revision, one damage rect for the canvas.
    let start = st.doc.clone();
    let mut doc = start.clone();
    let mut layers = None;
    let mut at = past;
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
        crate::channel_cmds::pass_quick_mask_row(st, &doc, left, undoing, quick_mask_before != doc.quick_mask.is_some());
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
    st.finish_history_move(view_only, keep_clean, damage);
    // A target the jump changed moves the tools' mask flag and swatches with it, as in `history_move` (Quick Mask
    // leaves the flag alone there).
    let retargeted = st.channel_view.target != target_before && st.doc.quick_mask.is_none();
    if retargeted {
        s.sync_tools_mask_target();
    }
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    if at != target {
        // Not reached (the bounds were checked): the document is consistent at the state reached.
        return Err(EngineError::Other(format!("the history stopped at state {at}")));
    }
    Ok(json!({ "state": target, "changed": true, "current": st.history.entries().last() }))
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
        params: r##"{"state":index} (History entry as the panel lists them: 0 = oldest, then the current state, then the redo states) → {state,changed,current?}: returns the document to that state in one step; the states after it stay redoable"##,
        enabled: can_select,
        run: select_state,
        journal: true,
    }]
}
