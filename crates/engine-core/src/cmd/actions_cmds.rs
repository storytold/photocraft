//! Window › Actions, as engine commands (`actions.record` / `stop` / `play` / `list` / `get` /
//! `delete` / `move` / `rename` / `toggle`).
//!
//! The list lives on [`Session`] so the panel, the CLI, the control channel and MCP share one
//! copy. Recording copies replayable journal entries (commands whose [`CommandSpec::journal`] is
//! set, except action-editing commands and the already-expanded `edit.transform.again` and
//! `edit.transform.againCopy`) into an action. A replayable command's journal entry replaces the
//! entries of the commands it ran on its own behalf, so they are recorded once (#3067). Playback
//! runs those steps with [`Session::execute`] and stops at the first error, leaving one history
//! entry for the whole play by default (`actions.setHistory` opts into per-step history).
//! Steps switched off with `actions.toggle` (the Actions panel check marks) are skipped by
//! playback, Batch and droplets.
//!
//! An untrusted session installs [`Session::authorize`]. `actions.play` calls it for every nested
//! step, because the outer `actions.play` id would otherwise hide a recorded `file.*` command from
//! the top-level check.

use std::collections::{BTreeSet, VecDeque};

use craft::automation::actions::ActionListError;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::error::AutomationErrorCode;
use crate::{EngineError, Result, Session};

/// The action model is craft-automation's: one list type for the engine, the CLI and the panel.
pub use craft::automation::actions::{Action, ActionColor, ActionList, ActionStep, ActionsFile, moved_index};

pub use crate::action_history::{ActionHistoryContinuation, finish_pending_history, suspend_history};
pub(crate) use crate::action_history::{
    before_edit as before_action_edit, begin_document_history, finish_document_history, history_policy_in_use, history_rows, reconcile_history_removal,
};
pub(crate) use crate::actions_record::tool_stroke;
pub use crate::actions_record::{replayable, shell_save_command, shell_view_command};
pub use crate::prefs::{PLAY_SHORTCUT_PREFIX, is_action_key};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// The refusal of a rejected [`ActionList`] edit, worded as the list words it.
pub(crate) fn list_error(cmd: &str, error: ActionListError) -> EngineError {
    bad(cmd, error.to_string())
}

/// Mark action `idx` as written by automation when an automation gate is installed.
pub(crate) fn note_automation_edit(s: &mut Session, idx: usize) {
    if s.authorize.is_some() {
        // An index past the end is a stale mark: there is no action to flag.
        let _ = s.actions_mut().list.set_automation(idx, true);
    }
}

/// Mark the action being recorded as automation's when `id` (with `params`) becomes one of its
/// steps while an automation gate is installed: a step a control client, MCP or synthetic input
/// runs during the user's recording keeps automation's gate when the action plays.
pub fn note_automation_step(s: &mut Session, id: &str, params: &Value) {
    note_step_origin(s, s.authorize.is_some(), id, params);
}

/// Mark the action being recorded as automation's when `id` (with `params`) becomes one of its
/// steps on behalf of a request that ran under an automation gate (`automation`). A background
/// job's step is journaled when the job is applied, after its request returned and its gate was
/// removed, so the job passes the origin it captured when it was admitted rather than whatever
/// gate the caller polling it has.
pub(crate) fn note_step_origin(s: &mut Session, automation: bool, id: &str, params: &Value) {
    if automation
        && recorded(id, params)
        && let Some((_, idx)) = s.recording.target
    {
        let _ = s.actions_mut().list.set_automation(idx, true);
    }
}

/// The gate to install while `action` plays: automation's, for an action automation wrote that
/// plays with none installed. `None` when the session's own gate (or none) applies.
pub fn kept_gate(s: &Session, action: &Action) -> Option<fn(&str, &Value) -> Result<()>> {
    if action.automation && s.authorize.is_none() { s.automation_gate } else { None }
}

pub const MAX_PLAYBACK_STEPS: u64 = 100_000;

/// How deep batches and droplets may run inside one another (a droplet whose steps run a droplet).
pub const MAX_BATCH_DEPTH: u8 = 4;

/// The actions list and what Clear All, Reset or Replace keep for their undo. The list holds its own
/// sets and revision (the preset store skips unchanged writes by [`ActionList::revision`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActionState {
    /// The recorded actions, their sets and their revision: the user's list, the only one stored.
    pub list: ActionList,
    /// The actions a running Batch brought along (a droplet's `calledActions`). Playback finds the
    /// actions it calls here first ([`playable`](Self::playable)); the user's list stays in place.
    pub called: Option<ActionList>,
    /// What Load Actions renamed to keep names unique, as `(set, name in the file)` to the loaded
    /// name. A later load binds a call qualified with a set and a child of that set to the loaded
    /// name through it; it is session state, so only a recorded rename is ever followed (#11523).
    pub load_renames: std::collections::HashMap<(String, String), String>,
    /// What the undo of the last Clear All, Reset or Replace restores beside the list (which keeps
    /// its own, [`ActionList::library_undo`]): the action shortcuts and the document history marks.
    pub library_undo: Option<Box<crate::actions_edit_cmds::LibraryUndo>>,
    /// Clear All, Reset or Replace ran before the preset store attached: the list is the whole
    /// library, so attaching writes it instead of merging the stored one in.
    pub(crate) replaced_before_attachment: bool,
}

impl ActionState {
    /// The list playback finds actions in: a running Batch's [`called`](Self::called) actions,
    /// else the user's list.
    pub fn playable(&self) -> &ActionList {
        self.called.as_ref().unwrap_or(&self.list)
    }
}

/// Window › Actions on a session: its [`ActionState`] (a session slot of this module).
pub trait ActionsExt {
    /// The Actions list and the Batch's called actions. The list persists with the preset store
    /// when one is attached.
    fn actions(&self) -> &ActionState;
    /// The Actions state, to change it.
    fn actions_mut(&mut self) -> &mut ActionState;
}

impl ActionsExt for Session {
    fn actions(&self) -> &ActionState {
        self.slot_or_default::<ActionState>()
    }
    fn actions_mut(&mut self) -> &mut ActionState {
        self.slot_or_default_mut::<ActionState>()
    }
}

/// Resolve the recorded visibility target identically in engine and shell playback, and drop
/// the `.atn` event or Custom descriptor remembered for Save Actions: the command, its journal
/// entry (Last Filter), a smart filter and the step's dialog never see it. A stored Smart Filter Blending Options
/// step that names no layer and sets no `activeLayer` is played as one for the active layer, as steps stored before
/// that param existed always were.
///
/// `p` may be newly supplied (Record Again, an inline Batch), so values are not read as older ones here: what reads a stored
/// step does that ([`round_legacy_oil_paint_angle`]).
pub fn playback_params(s: &Session, id: &str, p: &Value) -> Result<Value> {
    let mut p = p.clone();
    if id == "actions.play" {
        // Deletion markers belong to saved calls. Honor the refusal here, then keep the internal
        // marker out of actions.play's strict public parameter schema.
        refuse_deleted(&p, "action", id)?;
        if let Some(params) = p.as_object_mut() {
            params.remove(&deleted_key("action"));
            // Legacy Batch and droplet steps can store a note alongside the action selector.
            params.remove("note");
        }
    }
    forget_attached_indices(id, &mut p);
    // Steps stored before Gray and Index took slot 3 still reach the alpha channel they were recorded for (#27556).
    crate::channel_cmds::supply_slot_numbering(id, &mut p);
    if id == "image.adjustments.gradientMap" {
        // Older saved steps could omit the gradient. They meant the plain black-to-white ramp;
        // new steps already store the source used at dispatch.
        crate::adjust_params::supply_gradient_map_source(&mut p, || Value::Null);
    }
    if id == "path.toSelection" {
        // `null` params mean none, as `{}` does.
        if p.is_null() {
            p = json!({});
        }
        // Older saved steps could omit the feather. They meant 0, not the remembered one, also when a hand-written step
        // asks to remember (#29272). A `remember` that isn't a boolean stays, for the command to refuse.
        if let Some(object) = p.as_object_mut()
            && !object.contains_key("feather")
            && object.get("remember").is_none_or(Value::is_boolean)
        {
            object.insert("remember".into(), Value::Bool(false));
        }
    }
    if id == crate::filters::COLOR_HALFTONE {
        // A step that leaves values out plays with the defaults, not with the session's last run; make them explicit so
        // Record Again runs the step as its playback will (#27341).
        crate::filters::supply_halftone_defaults(&mut p);
    }
    if id == "layer.smartFilter.blendingOptions" {
        // `null` params mean none, as `{}` does.
        if p.is_null() {
            p = json!({});
        }
        // Steps stored before `activeLayer` existed (an imported Photoshop action's Blending Options step among them)
        // targeted the active layer, whatever else was selected, and still do (#30609).
        if let Some(object) = p.as_object_mut()
            && object.get("layer").is_none_or(Value::is_null)
            && !object.contains_key("activeLayer")
        {
            object.insert("activeLayer".into(), json!(true));
        }
    }
    if id == "layer.newFillLayer.gradient" {
        crate::gradient_fill_cmds::played_new_layer(&mut p);
    }
    if id == "type.create" && (p.get("xPercent").is_some() || p.get("yPercent").is_some()) {
        if p.get("box").is_some() || p.get("x").is_some() || p.get("y").is_some() {
            return Err(bad(id, "recorded type position cannot mix percentages with pixel coordinates or a box"));
        }
        let size = s.active().ok_or(EngineError::NoDocument)?.doc.size;
        for (percent_key, pixel_key, dimension) in [("xPercent", "x", size.width), ("yPercent", "y", size.height)] {
            let percent = p.get(percent_key).and_then(Value::as_f64).ok_or_else(|| bad(id, format!("invalid `{percent_key}`")))?;
            let pixel = percent / 100.0 * f64::from(dimension);
            if !pixel.is_finite() || pixel.abs() > f64::from(f32::MAX) {
                return Err(bad(id, format!("`{percent_key}` is outside the canvas coordinate range")));
            }
            if let Some(object) = p.as_object_mut() {
                object.remove(percent_key);
                object.insert(pixel_key.into(), json!(pixel));
            }
        }
    }
    if (id.starts_with("filter.gallery.") || id == crate::atn_cmds::MENU_ITEM)
        && let Some(object) = p.as_object_mut()
    {
        object.remove(crate::atn_cmds::RECORDED_EVENT);
    }
    if id == "filter.other.custom"
        && let Some(object) = p.as_object_mut()
    {
        object.remove("__atnCustom");
    }
    if id == "edit.contentAwareFill" {
        crate::atn_cmds::caf_remembered(&mut p, s.prefs())?;
    }
    if id == "layer.setProps"
        && let Some(target) = p.get("_actionLayer")
    {
        let name = target.get("name").and_then(Value::as_str).ok_or_else(|| bad(id, "missing recorded layer name"))?;
        let ordinal =
            target.get("ordinal").and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad(id, "invalid recorded layer ordinal"))?;
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        let layer = doc
            .walk()
            .into_iter()
            .filter(|(_, _, l)| l.name == name)
            .nth(ordinal)
            .map(|(_, _, l)| l.id)
            .ok_or_else(|| bad(id, format!("recorded layer `{name}` does not exist")))?;
        if let Some(object) = p.as_object_mut() {
            object.remove("_actionLayer");
            object.insert("layer".into(), json!(layer.0));
        }
    }
    crate::atn_cmds::omit_recorded_artboard_name(id, &mut p);
    Ok(p)
}

/// The failure for a played Save step whose document `target` (the one active when the step
/// started) is no longer open: a Save Document script event closed it. Playback stops there, so
/// the next step without a document, such as the Close half of an imported Close with Save: Yes,
/// doesn't act on whichever document is active now (#7367).
pub fn save_target_closed(s: &Session, id: &str, target: Option<photocraft_doc::DocId>) -> Option<String> {
    let target = target.filter(|_| shell_save_command(id))?;
    (!s.documents().iter().any(|d| d.doc.id == target)).then(|| {
        "the document was closed during the save (by a Save Document script event); playback stopped so later steps don't act on another document".into()
    })
}

/// Charge one step against the complete nested playback tree.
pub fn consume_playback_step(s: &mut Session) -> bool {
    // Inside a script the step also counts against the script's total: each top-level playback
    // resets its own counter, so a script playing actions in a row would never reach the limit.
    if s.recording.script_depth > 0 {
        if s.recording.script_steps >= crate::automate_cmds::MAX_SCRIPT_STEPS {
            return false;
        }
        s.recording.script_steps += 1;
    }
    if s.recording.playback_steps >= MAX_PLAYBACK_STEPS {
        false
    } else {
        s.recording.playback_steps += 1;
        true
    }
}

/// Steps of the playback tree the next `actions.play` starts in has charged so far: a top-level
/// call starts a new tree ([`begin_playback`] resets the counter).
fn playback_steps_used(s: &Session) -> u64 {
    if s.recording.playing > 0 || s.recording.budget_shared { s.recording.playback_steps } else { 0 }
}

/// Steps of `action` playback walks past without running them: the ones before `from` and the
/// disabled ones after it. [`begin_playback`] charges them, so every stored step costs one unit
/// of the playback budget once per call, run or not.
fn skipped_steps(action: &Action, from: usize) -> u64 {
    let len = action.steps.len();
    let from = from.min(len);
    let disabled = action.disabled.range(from..len).count();
    u64::try_from(from.saturating_add(disabled)).unwrap_or(u64::MAX)
}
/// Check the command schema for shell playback, which bypasses engine command dispatch.
pub fn check_playback_params(params: &Value) -> Result<()> {
    crate::param_check::check(crate::registry::spec("actions.play")?, params)
}

/// Shared validation for headless and shell playback. Does not start playback. Returns the
/// action's index in [`ActionState::playable`], the action and the step playback starts at.
pub fn playback_plan(s: &Session, p: &Value) -> Result<(usize, Action, usize)> {
    if s.recording.playing > 0 && s.recording.playback_stack.is_empty() {
        return Err(bad("actions.play", "an action is already playing"));
    }
    let list = s.actions().playable();
    // A call resolves in the set it names, so the budget below is charged to the action that call
    // actually means and not to a same-named child of another set (#11523).
    let idx = resolve_call(list.actions(), p, "actions.play")?;
    // Every stored step of the call is charged to the playback tree (run, disabled or skipped),
    // so refuse a call whose steps no longer fit before copying it: repeated calls to a large
    // action would otherwise copy and walk it each time for free.
    let len = list.step_count(idx);
    if playback_steps_used(s).saturating_add(u64::try_from(len).unwrap_or(u64::MAX)) > MAX_PLAYBACK_STEPS {
        // A limit, not a bad parameter: an enclosing batch must fail the input instead of saving it.
        return Err(EngineError::BatchLimit(format!("invalid parameters for `actions.play`: action playback exceeded the {MAX_PLAYBACK_STEPS}-step limit")));
    }
    let mut action = list.action(idx).cloned().ok_or_else(|| bad("actions.play", "no such action"))?;
    // The recording's index is into the user's list, which a Batch's called actions stand in for.
    let records_it = s.actions().called.is_none() && s.recording.target.is_some_and(|(_, i)| i == idx);
    let frame = crate::actions_record::PlaybackFrame::of(idx, &action);
    if s.recording.playback_stack.iter().any(|running| running.same(&frame)) || records_it {
        return Err(bad("actions.play", format!("recursive action call to `{}`", action.name)));
    }
    if s.recording.playback_stack.len() >= 16 {
        return Err(bad("actions.play", "action nesting exceeds 16 levels"));
    }
    let from = from_step(p, action.steps.len())?;
    // Batch and Image Processor also use this plan and can execute its steps directly.
    for (id, params) in step_calls(&mut action.steps) {
        round_legacy_oil_paint_angle(id, params);
    }
    Ok((idx, action, from))
}

/// The parameter that marks a stored Browse step whose script file is read as saved data: the
/// steps Browse reads from the file are rounded as [`round_legacy_oil_paint_angle`] does. Set by
/// that function only, next to the step's `path`, which stays as it was.
pub(crate) const LEGACY_ANGLES: &str = "legacyAngles";

/// Native Oil Paint steps saved before the whole-degree contract can have fractional angles
/// within the former half-turn range. Read them at the nearest whole degree, also those an inline
/// Batch or Create Droplet step carries, and what a Browse step runs, from whichever of its inputs
/// it takes: `path` (the file is read when the step plays, so the step is marked with
/// [`LEGACY_ANGLES`]), `script` text or inline `steps`. Only for stored steps: a value supplied now
/// stays subject to the command's whole-degree check.
pub fn round_legacy_oil_paint_angle(id: &str, p: &mut Value) {
    visit_calls_with_droplets(std::iter::once((id, p)), true, true, &mut |id, p, _| {
        if id == "file.scripts.browse" {
            round_stored_browse(p);
        }
        if id == crate::filters_ext::OIL_PAINT
            && let Some(angle) = p.get_mut("angle")
            && let Some(n) = angle.as_f64().filter(|n| (-180.0..=180.0).contains(n) && n.fract() != 0.0)
        {
            *angle = json!(n.round());
        }
    });
}

/// Read one stored Browse step at whole degrees, from the input Browse itself takes first: `path`,
/// then `script`, then `steps`. Script text that does not parse stays as written, so Browse
/// still reports its error.
fn round_stored_browse(p: &mut Value) {
    let Some(object) = p.as_object_mut() else { return };
    if object.get("path").is_some_and(Value::is_string) {
        object.insert(LEGACY_ANGLES.into(), Value::Bool(true));
    } else if let Some(text) = object.get("script").and_then(Value::as_str) {
        let Ok(mut steps) = crate::automate_cmds::parse_script(text) else { return };
        let read = steps.clone();
        for (id, params) in pair_calls(&mut steps) {
            round_legacy_oil_paint_angle(id, params);
        }
        // Text that holds nothing to round stays as written.
        if steps != read {
            let rounded: Vec<Value> = steps.into_iter().map(|(id, params)| json!([id, params])).collect();
            object.insert("script".into(), Value::String(Value::Array(rounded).to_string()));
        }
    } else if let Some(steps) = object.get_mut("steps").and_then(Value::as_array_mut) {
        for step in steps {
            let call = match step {
                Value::Array(a) => {
                    let Some(id) = a.first().and_then(Value::as_str).map(str::to_owned) else { continue };
                    a.get_mut(1).map(|params| (id, params))
                }
                Value::Object(o) => {
                    let Some(id) = o.get("command").or_else(|| o.get("id")).and_then(Value::as_str).map(str::to_owned) else { continue };
                    o.get_mut("params").map(|params| (id, params))
                }
                _ => None,
            };
            if let Some((id, params)) = call {
                round_legacy_oil_paint_angle(&id, params);
            }
        }
    }
}

/// The (command, params) of each step of an action, as [`visit_calls`] takes them.
fn step_calls(steps: &mut [ActionStep]) -> impl Iterator<Item = (&str, &mut Value)> {
    steps.iter_mut().map(|step| (step.command.as_str(), &mut step.params))
}

/// The (command, params) of each journal or batch step pair, as [`visit_calls`] takes them.
pub(crate) fn pair_calls(steps: &mut [(String, Value)]) -> impl Iterator<Item = (&str, &mut Value)> {
    steps.iter_mut().map(|(id, params)| (id.as_str(), params))
}

/// Visit calls in the current namespace, leaving embedded inline Batch scopes untouched.
fn visit_calls<'a>(steps: impl IntoIterator<Item = (&'a str, &'a mut Value)>, f: &mut impl FnMut(&str, &mut Value, bool)) {
    visit_calls_with_droplets(steps, false, false, f);
}

/// [`visit_calls`], also into the inline steps of Create Droplet calls (`inline_droplets`) and of a Batch that brings its own
/// actions (`inline_scoped`).
fn visit_calls_with_droplets<'a>(
    steps: impl IntoIterator<Item = (&'a str, &'a mut Value)>,
    inline_droplets: bool,
    inline_scoped: bool,
    f: &mut impl FnMut(&str, &mut Value, bool),
) {
    let mut pending: Vec<_> = steps.into_iter().map(|(id, params)| (id.to_owned(), params)).collect();
    pending.reverse();
    while let Some((id, params)) = pending.pop() {
        let scoped = id == "file.automate.batch" && params.get("calledActions").is_some_and(|v| !v.is_null());
        if id == "file.automate.batch" || (inline_droplets && id == "file.automate.createDroplet") {
            let inline = if params.get("steps").is_some() { Some("steps") } else { params.get("action").is_some_and(Value::is_array).then_some("action") };
            if let Some(key) = inline {
                if scoped && !inline_scoped {
                    continue;
                }
                // A present invalid `steps` still wins over `action`, just as at runtime.
                let Some(steps) = params.get_mut(key).and_then(Value::as_array_mut) else { continue };
                for step in steps.iter_mut().rev() {
                    let call = match step {
                        Value::Array(a) => {
                            let Some(id) = a.first().and_then(Value::as_str).map(str::to_owned) else { continue };
                            a.get_mut(1).map(|params| (id, params))
                        }
                        Value::Object(o) => {
                            let Some(id) = o.get("command").or_else(|| o.get("id")).and_then(Value::as_str).map(str::to_owned) else { continue };
                            o.get_mut("params").map(|params| (id, params))
                        }
                        // String steps and omitted params use `{}`, with no action target.
                        _ => None,
                    };
                    if let Some(call) = call {
                        pending.push(call);
                    }
                }
                continue;
            }
        }
        f(&id, params, scoped);
    }
}

/// Shift the numeric selectors of one step of the session list after `count` actions were
/// inserted at `at`, including inline Batch and Create Droplet calls in the caller's list. It is the `shift` hook of
/// [`ActionList::duplicate_action`] and [`ActionList::duplicate_set`].
pub(crate) fn shift_action_calls(step: &mut ActionStep, at: usize, count: usize) {
    visit_calls_with_droplets(step_calls(std::slice::from_mut(step)), true, false, &mut |id, params, _| {
        if !matches!(id, "actions.play" | "file.automate.batch" | "file.automate.createDroplet") {
            return;
        }
        let Some(value) = params.get("action") else { return };
        let Some(index) = num(value).and_then(|i| usize::try_from(i).ok()) else { return };
        if index >= at {
            let shifted = if let Some(fractional) = value.as_f64().filter(|_| value.is_f64()) {
                json!(fractional + count as f64)
            } else {
                json!(index.saturating_add(count))
            };
            // Automatic row shifts move the live selector and its comparison index together.
            // The authored index still belongs to the unchanged embedded Batch list.
            if embedded_index(params).is_some() {
                params[EMBEDDED_INDEX][0] = shifted.clone();
            }
            params["action"] = shifted;
        }
    });
}

/// Relocate numeric selectors from one startup list into the attached list. A missing or
/// discarded source row must still fail instead of taking a slot in the other list.
pub(crate) fn relocate_action_indices(list: &mut ActionList, rows: &[Option<usize>]) {
    for &row in rows.iter().flatten() {
        for step in 0..list.step_count(row) {
            let mut edited = list.actions()[row].steps[step].clone();
            let mut changed = false;
            visit_calls(step_calls(std::slice::from_mut(&mut edited)), &mut |id, params, _| {
                match id {
                    "actions.play" => {}
                    "file.automate.batch" | "file.automate.createDroplet" if params.get("set").is_none_or(Value::is_null) => {
                        if params.get("steps").is_some() {
                            return;
                        }
                    }
                    _ => return,
                }
                let Some(index) = params.get("action").and_then(num).and_then(|index| usize::try_from(index).ok()) else { return };
                let target = rows.get(index).copied().flatten();
                if target != Some(index) {
                    let replacement = target.map_or_else(|| json!(-1), |row| json!(row));
                    if matches!(id, "actions.play" | "file.automate.batch") {
                        // A named Batch can run these same steps against its own action list.
                        // Retain the authored index through later attachments and store reloads.
                        let original = embedded_index(params).unwrap_or(&params["action"]).clone();
                        params[EMBEDDED_INDEX] = json!([replacement, original]);
                    }
                    params["action"] = replacement;
                    changed = true;
                }
            });
            if changed {
                let _ = list.replace_step(row, step, edited);
            }
        }
    }
}

const EMBEDDED_INDEX: &str = "__actionIndexBeforeAttachment";

fn embedded_index(params: &Value) -> Option<&Value> {
    let [relocated, original] = params.get(EMBEDDED_INDEX)?.as_array()?.as_slice() else { return None };
    (params.get("action") == Some(relocated) && num(original).is_some()).then_some(original)
}

fn use_embedded_index(id: &str, params: &mut Value, embedded: bool) {
    if !matches!(id, "actions.play" | "file.automate.batch") {
        return;
    }
    if embedded && let Some(original) = embedded_index(params).cloned() {
        params["action"] = original;
        // A deletion in the caller's library does not touch the embedded list.
        if let Some(object) = params.as_object_mut() {
            object.remove(&deleted_key("action"));
        }
    }
    if let Some(object) = params.as_object_mut() {
        object.remove(EMBEDDED_INDEX);
    }
}

/// Explicit step settings name their own targets. Attachment metadata belongs only to the
/// unchanged stored step, so callers receive no marker they could save into an edited step.
pub(crate) fn forget_attached_indices(id: &str, params: &mut Value) {
    if id == "actions.play" {
        use_embedded_index(id, params, false);
    } else if id == "file.automate.batch" {
        visit_calls(std::iter::once((id, params)), &mut |id, params, _| use_embedded_index(id, params, false));
    }
}

/// A named Batch selects its source in the caller. Its enabled steps run in the supplied list.
pub(crate) fn restore_embedded_indices(steps: &mut [(String, Value)]) {
    visit_calls(pair_calls(steps), &mut |id, params, _| use_embedded_index(id, params, true));
}

/// Capture transitive Play Action, Conditional and Batch dependencies for a standalone droplet
/// (#2794, #6804). Ordinary references become names; normalized copies keep source-list order.
/// A named Batch with its own action list selects an untouched source copy at an exported index,
/// after the ordinary copies. Inline embedded bodies retain their own references. Missing
/// targets remain deferred failures, as before.
pub fn called_actions(list: &[Action], steps: &mut [(String, Value)]) -> Vec<Action> {
    /// Resolve in the current namespace before capture rewrites the reference.
    fn target(list: &[Action], params: &Value, id: &str) -> Result<usize> {
        // A Play call qualified with a set is captured from that set (#11523).
        if id == "file.automate.batch" { crate::file_cmds::batch_action(list, params) } else { resolve_call(list, params, id) }
    }
    /// Capture ordinary calls transitively, but retain an untouched source for scoped named Batch.
    fn targets<'a>(
        list: &[Action],
        steps: impl IntoIterator<Item = (&'a str, &'a mut Value)>,
        depth: usize,
        queue: &mut VecDeque<(usize, usize)>,
        scoped: &mut BTreeSet<usize>,
    ) {
        if depth > 16 {
            return;
        }
        visit_calls(steps, &mut |id, params, own_actions| match id {
            "actions.play" | "file.automate.batch" => {
                let Ok(i) = target(list, params, id) else { return };
                // The reference is rewritten by `remap` once the exported list is known.
                if own_actions {
                    scoped.insert(i);
                } else {
                    queue.push_back((i, depth));
                }
            }
            "actions.conditional" => {
                for key in ["then", "else"] {
                    if let Some(i) = crate::actions_edit_cmds::conditional_branch_index(list, params, key) {
                        queue.push_back((i, depth));
                    }
                }
            }
            _ => {}
        });
    }
    let mut queue = VecDeque::new();
    let mut scoped = BTreeSet::new();
    targets(list, pair_calls(steps), 1, &mut queue, &mut scoped);
    let mut found = std::collections::BTreeMap::new();
    // Visit shallow calls first, so a deeper path cannot hide a reachable dependency.
    while let Some((i, depth)) = queue.pop_front() {
        if depth > 16 || found.contains_key(&i) {
            continue;
        }
        let Some(mut action) = list.get(i).cloned() else { continue };
        // Disabled steps never play, so the actions they call are not dependencies.
        for (step, call) in action.steps.iter_mut().enumerate() {
            if !action.disabled.contains(&step) {
                targets(list, step_calls(std::slice::from_mut(call)), depth + 1, &mut queue, &mut scoped);
            }
        }
        found.insert(i, action);
    }
    // Where each captured source action lands in the exported list (source order).
    let exported: std::collections::BTreeMap<usize, usize> = found.keys().enumerate().map(|(at, &i)| (i, at)).collect();
    let mut found: Vec<_> = found.into_values().collect();
    let names: Vec<String> = found.iter().map(|a| a.name.clone()).collect();
    let mut originals = Vec::new();
    let mut slots = std::collections::BTreeMap::new();
    for i in scoped {
        if let Some(action) = list.get(i) {
            slots.insert(i, found.len() + originals.len());
            let mut original = action.clone();
            visit_calls(step_calls(&mut original.steps), &mut |id, params, _| use_embedded_index(id, params, true));
            originals.push(original);
        }
    }
    // A named Batch selects from the caller before switching to its embedded list. Its source
    // must keep raw references, even when normal Play needs a normalized copy of the same action.
    let final_len = found.len() + originals.len();
    let mut remap = |id: &str, params: &mut Value, scoped: bool| {
        if !matches!(id, "actions.play" | "file.automate.batch") {
            return;
        }
        use_embedded_index(id, params, false);
        if scoped
            && let Ok(i) = target(list, params, id)
            && let Some(slot) = slots.get(&i)
        {
            params["action"] = json!(slot);
            // The pinned source slot identifies its set; a numeric Batch choice cannot carry a named set.
            if let Some(object) = params.as_object_mut() {
                object.remove("set");
            }
            return;
        }
        // An ordinary call becomes the captured action's name, which reads well and resolves to
        // it while the name is unique in the exported list. Two captured actions of one name (in
        // different sets) would both resolve to the first, so such a call keeps its exported index.
        if !scoped && let Ok(i) = target(list, params, id) {
            let Some(name) = list.get(i).map(|a| a.name.clone()) else { return };
            match exported.get(&i) {
                Some(&at) if names.iter().filter(|n| **n == name).count() > 1 => {
                    params["action"] = json!(at);
                    if let Some(object) = params.as_object_mut() {
                        object.remove("set");
                    }
                }
                _ => params["action"] = json!(name),
            }
            return;
        }
        // Appended source copies must not make an originally missing numeric target valid.
        if let Some(i) = params.get("action").and_then(num).and_then(|i| usize::try_from(i).ok())
            && i >= list.len()
            && i < final_len
        {
            params["action"] = json!(final_len);
        }
        // The same for a call qualified with an action set that could not be resolved here (its
        // set holds no such child): dropping the set would let the name reach another set's action
        // and play steps nobody chose. It stays a failure naming a target past the end, as a
        // missing numeric target does.
        if !scoped && params.get("set").is_some_and(|set| !set.is_null()) && params.get("action").is_some_and(Value::is_string) {
            params["action"] = json!(final_len);
            if let Some(object) = params.as_object_mut() {
                object.remove("set");
            }
        }
    };
    visit_calls(pair_calls(steps), &mut remap);
    for action in &mut found {
        visit_calls(step_calls(&mut action.steps), &mut remap);
    }
    found.extend(originals);
    found
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

fn num(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f.round() as i64))
}

/// The parameter that marks the call `key` (`action`, `then` or `else`) as one to an action that was deleted.
fn deleted_key(key: &str) -> String {
    format!("{key}Deleted")
}

/// Whether the call `key` of `p` names an action that was deleted, so a later action given that name is not called.
fn deleted_flag(p: &Value, key: &str) -> bool {
    p.get(deleted_key(key)).and_then(Value::as_bool).unwrap_or(false)
}

/// Refuse a call to an action that was deleted, naming it.
pub(crate) fn refuse_deleted(p: &Value, key: &str, cmd: &str) -> Result<()> {
    if deleted_flag(p, key) {
        let name = p.get(key).and_then(Value::as_str).unwrap_or_default();
        return Err(bad(cmd, format!("action `{name}` was deleted")));
    }
    Ok(())
}

pub(crate) fn resolve(list: &[Action], p: &Value, cmd: &str) -> Result<usize> {
    let Some(v) = p.get("action") else {
        return Err(bad(cmd, "needs \"action\" (a name or an index)"));
    };
    refuse_deleted(p, "action", cmd)?;
    if let Some(i) = num(v) {
        if i < 0 {
            return Err(bad(cmd, "action index is negative"));
        }
        let Some(i) = usize::try_from(i).ok() else {
            return Err(bad(cmd, "action index is out of range"));
        };
        if i >= list.len() {
            return Err(bad(cmd, format!("no action at index {i}")));
        }
        return Ok(i);
    }
    match v.as_str() {
        Some(name) if !name.is_empty() => list.iter().position(|a| a.name == name).ok_or_else(|| bad(cmd, format!("no action named `{name}`"))),
        Some(_) => Err(bad(cmd, "action name is empty")),
        None => Err(bad(cmd, "\"action\" must be a name or an index")),
    }
}

/// Resolve the target of a recorded call (`actions.play`, a droplet's captured Play step).
///
/// A call qualified with an action set resolves inside that set and nowhere else: another set may
/// have an action of the same name, and reaching that one plays the wrong steps (#11523, #26172).
/// Inside the set, the first action of the name is the one meant, as by name alone.
/// The name is matched exactly inside that set; a set holding no such action is an error, as
/// Photoshop reports it, not a fallback to the action of that name elsewhere or to one whose name
/// merely looks like a rename. A malformed qualifier is refused the same way: falling back to the
/// name alone is exactly how a call ends up in the wrong set. Only an absent (or null) `set` keeps
/// the unqualified lookup the Actions panel and a recorded call use, and a call by list index
/// resolves as before.
pub(crate) fn resolve_call(list: &[Action], p: &Value, cmd: &str) -> Result<usize> {
    let set = match p.get("set") {
        None | Some(Value::Null) => None,
        Some(Value::String(set)) if !set.is_empty() => Some(set.clone()),
        Some(Value::String(_)) => return Err(bad(cmd, "\"set\" is empty; leave it out to call the action by name alone")),
        Some(_) => return Err(bad(cmd, "\"set\" must be an action set name or null")),
    };
    let Some(set) = set else { return resolve(list, p, cmd) };
    // An index names one row of the list outright: no set can move it.
    if p.get("action").is_some_and(|v| num(v).is_some()) {
        return resolve(list, p, cmd);
    }
    let Some(name) = p.get("action").and_then(Value::as_str) else {
        return Err(bad(cmd, format!("\"set\" `{set}` needs a named \"action\"")));
    };
    if name.is_empty() {
        return Err(bad(cmd, "action name is empty"));
    }
    qualified_target(list, name, &set).ok_or_else(|| bad(cmd, format!("no action named `{name}` in set `{set}`")))
}

/// The action a call qualified with an action set means: that set's action of exactly this name,
/// and nothing else (#11523). A name is never taken for another because of its spelling: a set
/// holding only an action genuinely named `Child 2` has no `Child`. When Load Actions renamed a
/// colliding child, the loader recorded it ([`ActionState::load_renames`]) and rewrote the calls it
/// could bind to the loaded name, so a call still naming the original finds nothing here and is
/// reported.
pub(crate) fn qualified_target(list: &[Action], name: &str, set: &str) -> Option<usize> {
    list.iter().position(|a| a.set.as_deref() == Some(set) && a.name == name)
}

fn from_step(p: &Value, len: usize) -> Result<usize> {
    let Some(v) = p.get("from") else { return Ok(0) };
    if v.is_null() {
        return Ok(0);
    }
    let Some(i) = num(v) else {
        return Err(bad("actions.play", "\"from\" must be a step index"));
    };
    if i < 0 {
        return Err(bad("actions.play", "\"from\" is negative"));
    }
    let Some(i) = usize::try_from(i).ok() else {
        return Err(bad("actions.play", "\"from\" is out of range"));
    };
    if i > len {
        return Err(bad("actions.play", format!("\"from\" {i} is past the last step ({len})")));
    }
    Ok(i)
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let actions: Vec<Value> = s.actions().list.actions().iter().map(|a| json!({"name": a.name, "steps": a.steps.len(), "set": a.set})).collect();
    let recording = s.recording.target.and_then(|(_, i)| s.actions().list.action(i).map(|a| a.name.clone()));
    Ok(json!({"actions": actions, "sets": crate::actions_edit_cmds::set_names(s), "recording": recording, "toolRecording": s.recording.record_tools}))
}

fn get(s: &mut Session, p: &Value) -> Result<Value> {
    let idx = resolve_call(s.actions().list.actions(), p, "actions.get")?;
    let action = &s.actions().list.actions()[idx];
    let steps: Vec<Value> = action
        .steps
        .iter()
        .map(|step| {
            let mut params = step.params.clone();
            forget_attached_indices(&step.command, &mut params);
            json!([step.command, params])
        })
        .collect();
    Ok(json!({"name": action.name, "steps": steps, "disabled": action.disabled, "dialogs": action.dialogs, "set": action.set, "color": action.color.name()}))
}

/// `actions.record`: start recording into an existing `action` or a new one named `name`, and mark
/// it as automation's when an automation gate is installed.
fn record(s: &mut Session, p: &Value) -> Result<Value> {
    not_playing(s, "actions.record")?;
    if s.recording.target.is_some() {
        return Err(bad("actions.record", "already recording; stop first"));
    }
    let idx = if p.get("action").is_some() {
        if ["name", "set"].iter().any(|key| p.get(*key).is_some_and(|value| !value.is_null())) {
            return Err(bad("actions.record", "non-null `name` and `set` are only allowed when creating a new action"));
        }
        resolve(s.actions().list.actions(), p, "actions.record")?
    } else {
        let name = match p.get("name") {
            None | Some(Value::Null) => None,
            Some(Value::String(n)) if !n.is_empty() => Some(n.clone()),
            Some(Value::String(_)) => return Err(bad("actions.record", "\"name\" is empty")),
            Some(_) => return Err(bad("actions.record", "\"name\" must be a string")),
        };
        let set = match p.get("set") {
            None | Some(Value::Null) => None,
            // An existing set, empty ones included, keeps its exact name (an older actions.json or
            // a `.atn` may pad it); a new one is trimmed.
            Some(Value::String(n)) if crate::actions_edit_cmds::set_names(s).contains(n) => Some(n.clone()),
            Some(Value::String(n)) if !n.trim().is_empty() => Some(n.trim().to_string()),
            Some(_) => return Err(bad("actions.record", "\"set\" must be a set name or null")),
        };
        let name = name.unwrap_or_else(|| s.actions().list.unique_name(""));
        // `push`, not `new_action`: an existing set keeps its exact name, which `new_action` would trim.
        s.actions_mut().list.push(Action { set, ..Action::new(name, Vec::new()) }).map_err(|e| list_error("actions.record", e))?
    };
    s.recording.target = Some((s.journal.len(), idx));
    s.recording.began = s.journal.len();
    s.recording.script_files.clear();
    crate::type_edit_steps::forget(s);
    note_automation_edit(s, idx);
    s.recording.take = s.recording.take.wrapping_add(1);
    let name = s.actions().list.action(idx).map(|a| a.name.clone()).unwrap_or_default();
    Ok(json!({"action": name, "index": idx}))
}

/// Whether a journal entry is recorded as an action step: a replayable command, except Edit › Purge
/// (#29705) and Check Spelling's corrections and lookups, and a script file run through Browse…
/// (#13849). The journal keeps purges for its other readers, such as the History Log, and they stay
/// [`replayable`], so a purge step an action already has still plays.
fn recorded(id: &str, p: &Value) -> bool {
    (replayable(id) && !id.starts_with("edit.purge.") && (id != "edit.checkSpelling" || crate::type_spell_cmds::records(p)))
        || browse_file_step(id, p).is_some()
}

/// The script file a recorded File › Scripts › Browse… step runs (#13849): one step stands for
/// the whole run, which [`replayable`] leaves out for scripts given as text or steps (#3057).
pub fn browse_file_step<'a>(id: &str, p: &'a Value) -> Option<&'a str> {
    (id == "file.scripts.browse").then(|| p.get("path").and_then(Value::as_str)).flatten()
}

/// Commands recorded with their step's dialog on: Check Spelling.
const RECORDED_WITH_DIALOG: &[&str] = &["edit.checkSpelling"];

/// Replayable journal entries not yet committed to this action while recording.
pub fn pending_steps(s: &Session, action: usize) -> impl Iterator<Item = &(String, Value)> {
    let from = s.recording.target.filter(|(_, i)| *i == action).map_or(s.journal.len(), |(from, _)| from);
    let files = &s.recording.script_files;
    let in_file = move |at: usize| files.iter().any(|&(start, end)| at >= start && end.is_none_or(|end| at < end));
    s.journal
        .iter()
        .enumerate()
        .skip(from)
        .filter(move |(at, _)| !in_file(*at))
        .map(|(_, entry)| entry)
        .filter(|(id, p)| recorded(id, p) && (s.recording.record_tools || !tool_stroke(id)))
}

pub(crate) fn flush_recording(s: &mut Session) -> Result<()> {
    let Some((_, idx)) = s.recording.target else { return Ok(()) };
    if s.actions().list.action(idx).is_none() {
        return Err(bad("actions.stop", "the action being recorded no longer exists"));
    }
    let steps = fold_recorded_nudges(pending_steps(s, idx).cloned());
    s.recording.target = Some((s.journal.len(), idx));
    crate::type_edit_steps::forget(s);
    if !steps.is_empty() {
        let first = s.actions().list.step_count(idx);
        let with_dialog: Vec<usize> =
            steps.iter().enumerate().filter(|(_, (id, _))| RECORDED_WITH_DIALOG.contains(&id.as_str())).map(|(i, _)| first + i).collect();
        let stop = |e: ActionListError| list_error("actions.stop", e);
        s.actions_mut().list.append_recorded(idx, steps.into_iter().map(ActionStep::from)).map_err(stop)?;
        for step in with_dialog {
            s.actions_mut().list.set_dialog(idx, step, true).map_err(stop)?;
        }
    }
    Ok(())
}

/// Consecutive Move-tool keystrokes in one UI nudge run are one relative action step.
/// The UI's `coalesce` run id distinguishes a held key from a later, separate gesture.
fn fold_recorded_nudges(steps: impl IntoIterator<Item = (String, Value)>) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = Vec::new();
    let mut last_run: Option<String> = None;
    for (id, mut params) in steps {
        let wrap_of = |p: &Value| p.get("wrap").and_then(Value::as_bool).unwrap_or(false);
        // `nest: false` moves as no `nest` does but keeps a smart object's pixels, so a step stays one or the other.
        let keeps_pixels = |p: &Value| p.get("nest").is_some();
        let run = (id == "layer.translate")
            .then(|| params.as_object())
            .flatten()
            .filter(|p| p.keys().all(|key| matches!(key.as_str(), "dx" | "dy" | "coalesce" | "wrap" | "nest")) && p.get("wrap").is_none_or(|v| v.is_boolean()))
            .filter(|p| p.get("nest").is_none_or(|v| v.as_bool() == Some(false)))
            .and_then(|p| p.get("coalesce").and_then(Value::as_str).filter(|run| run.starts_with("nudge:")))
            .map(str::to_string);
        if let Some(run) = &run {
            // `layer.translate` moves each step by whole pixels, so the fold adds rounded steps.
            let dx = params.get("dx").and_then(Value::as_f64).map(f64::round);
            let dy = params.get("dy").and_then(Value::as_f64).map(f64::round);
            if let (Some(dx), Some(dy)) = (dx, dy)
                && dx.is_finite()
                && dy.is_finite()
            {
                if last_run.as_ref() == Some(run)
                    && let Some((last_id, previous)) = out.last_mut()
                    && last_id == &id
                    && wrap_of(previous) == wrap_of(&params)
                    && keeps_pixels(previous) == keeps_pixels(&params)
                {
                    let sum_x = previous.get("dx").and_then(Value::as_f64).unwrap_or(0.0) + dx;
                    let sum_y = previous.get("dy").and_then(Value::as_f64).unwrap_or(0.0) + dy;
                    if sum_x.is_finite() && sum_y.is_finite() {
                        previous["dx"] = json!(sum_x);
                        previous["dy"] = json!(sum_y);
                        continue;
                    }
                }
                if let Some(object) = params.as_object_mut() {
                    object.remove("coalesce");
                    object.insert("dx".into(), json!(dx));
                    object.insert("dy".into(), json!(dy));
                }
                last_run = Some(run.clone());
                out.push((id, params));
                continue;
            }
        }
        last_run = None;
        out.push((id, params));
    }
    out
}

fn stop(s: &mut Session, _p: &Value) -> Result<Value> {
    not_playing(s, "actions.stop")?;
    let Some((_, idx)) = s.recording.target else {
        return Err(bad("actions.stop", "not recording"));
    };
    flush_recording(s)?;
    s.recording.target = None;
    s.recording.script_files.clear();
    let action = &s.actions().list.actions()[idx];
    Ok(json!({"action": action.name, "steps": action.steps.len()}))
}

/// A step Photoshop plays as a silent no-op although its menu item is greyed: Deselect with an
/// open document and nothing selected (actions often start with it to clear any selection, #6744),
/// and an Arrange that can't move the layer, such as Bring to Front on a new adjustment layer that
/// is already on top (#8453). The CLI's `run` and `batch` scripts skip these too (#8802).
pub fn noop_step(s: &Session, id: &str, params: &Value) -> bool {
    let Some(d) = s.active() else { return false };
    let delta = match id {
        "select.deselect" => return d.doc.selection.is_none(),
        "layer.arrange.bringForward" => 1,
        "layer.arrange.bringToFront" => i32::MAX,
        "layer.arrange.sendBackward" => -1,
        "layer.arrange.sendToBack" => i32::MIN,
        _ => return false,
    };
    super::ops::arrange_moves_nothing(s, params, delta)
}

pub const SAVE_CONTENTS: &str = "layer.smartObjects.saveContents";
pub fn saves_smart_contents(s: &Session, id: &str) -> bool {
    id == "file.save" && s.is_enabled(SAVE_CONTENTS)
}

fn recorded_step_error(step: usize, id: &str, error: &EngineError) -> Value {
    let mut failure = json!({"step": step, "id": id, "error": error.to_string()});
    error.insert_automation_fields(&mut failure);
    failure
}

/// The child's specific failure code, or the cancellation recorded by a Batch result.
pub fn nested_failure_code(result: &Value) -> Option<Value> {
    result
        .pointer("/failed/errorCode")
        .filter(|code| code.is_string())
        .cloned()
        .or_else(|| (result.get("cancelled") == Some(&Value::Bool(true))).then(|| json!(AutomationErrorCode::Cancelled)))
}

fn nested_step_failure(step: usize, id: &str, error: String, result: Value) -> Value {
    let code = nested_failure_code(&result).unwrap_or_else(|| json!(AutomationErrorCode::InternalError));
    json!({"step": step, "id": id, "error": error, "errorCode": code, "result": result})
}

/// Run enabled steps from `from`, retaining child results when nested work fails.
fn run_recorded(s: &mut Session, action: &Action, from: usize) -> (u64, Option<Value>) {
    let mut ran = 0u64;
    let mut failed = None;
    for (i, ActionStep { command: id, params }) in action.enabled_steps().skip_while(|(i, _)| *i < from) {
        if !consume_playback_step(s) {
            failed = Some(json!({
                "step": i, "id": id, "error": format!("action playback exceeded the {}-step limit", MAX_PLAYBACK_STEPS),
                "errorCode": AutomationErrorCode::BudgetExceeded, "limit": true
            }));
            break;
        }
        // A Save in a smart object's contents document commits the contents (`saves_smart_contents`), so it
        // still runs; the file saves are the processor's to make.
        if s.recording.skip_saves && crate::file_cmds::batch_save_point(id) && !saves_smart_contents(s, id) {
            ran += 1;
            continue;
        }
        let effective = crate::file_cmds::batch_open_params(s, id, params);
        let params = effective.as_ref().unwrap_or(params);
        if let Some(auth) = s.authorize {
            // Recorded actions can name shell commands such as File Open. They still go through
            // the authorization hook, while an unknown id fails before the hook's file rules.
            let known = crate::registry::spec(id).map(|_| ()).or_else(|error| {
                if matches!(error, EngineError::UnknownCommand(_)) && crate::shell_commands::SHELL_COMMANDS.iter().any(|row| row.0 == id.as_str()) {
                    Ok(())
                } else {
                    Err(error)
                }
            });
            if let Err(e) = known.and_then(|()| auth(id, params)) {
                failed = Some(recorded_step_error(i, id, &e));
                break;
            }
        }
        if noop_step(s, id, params) {
            ran += 1;
            continue;
        }
        let run = |s: &mut Session, p: Value| if saves_smart_contents(s, id) { s.execute(SAVE_CONTENTS, json!({})) } else { s.execute(id, p) };
        match playback_params(s, id, params).and_then(|p| s.with_stored_values(true, |s| run(s, p))) {
            Ok(value) => {
                // A nested batch or action that stopped at a limit stops this action too.
                if let Some(error) = limit_stop(&value) {
                    // The child result stays, so the files a nested batch wrote before the stop are visible.
                    let mut failure = json!({"step": i, "id": id, "error": error, "errorCode": AutomationErrorCode::BudgetExceeded, "limit": true});
                    failure["result"] = value;
                    failed = Some(failure);
                    break;
                }
                if let Some(error) = nested_failure(id, &value) {
                    // Like Scripts, retain the child result so partial Batch outputs remain visible.
                    failed = Some(nested_step_failure(i, id, error, value));
                    break;
                }
                ran += 1;
            }
            Err(e) => {
                let mut failure = recorded_step_error(i, id, &e);
                if matches!(e, EngineError::BatchLimit(_)) {
                    failure["limit"] = json!(true);
                }
                failed = Some(failure);
                break;
            }
        }
    }
    (ran, failed)
}

/// A playback report carries a typed path refusal even though some earlier steps may have run.
pub fn action_path_refused(value: &Value) -> bool {
    value["failed"]["errorCode"] == "path_not_authorized"
}

/// Suspend recording while a called action executes. Keep its commands in the journal
/// for diagnostics, but record just the named call in the parent action.
pub fn begin_playback(s: &mut Session, action: &Action) -> Result<Option<(usize, usize)>> {
    begin_playback_from(s, action, 0)
}

/// [`begin_playback`] for a call that starts at step `from`: the steps before it are charged to the
/// playback budget too.
pub fn begin_playback_from(s: &mut Session, action: &Action, from: usize) -> Result<Option<(usize, usize)>> {
    begin_playback_frame(s, crate::actions_record::PlaybackFrame::from(action.name.as_str()), action, from)
}

/// [`begin_playback_from`] for the action at `index` of [`ActionState::playable`]: its row goes on the
/// playback stack, so a call to another action of its name is not taken for a loop.
pub fn begin_playback_at(s: &mut Session, index: usize, action: &Action, from: usize) -> Result<Option<(usize, usize)>> {
    begin_playback_frame(s, crate::actions_record::PlaybackFrame::of(index, action), action, from)
}

fn begin_playback_frame(s: &mut Session, frame: crate::actions_record::PlaybackFrame, action: &Action, from: usize) -> Result<Option<(usize, usize)>> {
    flush_recording(s)?;
    // The steps that run are charged one by one as they run; the ones walked past are charged
    // here ([`playback_plan`] checked that the whole action fits). Refused before the history
    // scope opens, so a rejected call leaves none behind.
    let skipped = skipped_steps(action, from);
    let max = crate::automate_cmds::MAX_SCRIPT_STEPS;
    if s.recording.script_depth > 0 && s.recording.script_steps.saturating_add(skipped) > max {
        return Err(bad("actions.play", format!("the script ran more than {max} steps in all")));
    }
    if s.recording.playing == 0 {
        crate::action_history::begin(s, &action.name);
        // A batch nested in a played action or another batch carries the shared count on.
        if !s.recording.budget_shared {
            s.recording.playback_steps = 0;
        }
    }
    s.recording.playback_steps = s.recording.playback_steps.saturating_add(skipped);
    if s.recording.script_depth > 0 {
        s.recording.script_steps = s.recording.script_steps.saturating_add(skipped);
    }
    let recording = s.recording.target.take();
    s.recording.playing = s.recording.playing.saturating_add(1);
    s.recording.playback_stack.push(frame);
    Ok(recording)
}

/// Unwind the playback stack and finish grouping only at the outer boundary, then restore suspended recording.
pub fn finish_playback(s: &mut Session, recording: Option<(usize, usize)>, action: &Action, from: usize) {
    s.recording.playback_stack.pop();
    s.recording.playing = s.recording.playing.saturating_sub(1);
    if s.recording.playing == 0 {
        crate::action_history::finish_playback(s);
    }
    if let Some((_, idx)) = recording {
        restore_recording(s, idx, action, from);
    }
}

/// Resume recording into action `idx` and journal the call that suspended it: the action's name,
/// and its set when it has one, as a recorded Play step names both, so the step keeps playing that
/// set's action where another set has one of the same name (#26172).
pub fn restore_recording(s: &mut Session, idx: usize, action: &Action, from: usize) {
    s.recording.target = Some((s.journal.len(), idx));
    let mut params = json!({"action": action.name});
    if let Some(set) = &action.set {
        params["set"] = json!(set);
    }
    if from > 0 {
        params["from"] = json!(from);
    }
    s.journal.push(("actions.play".into(), params));
}

/// The message of a nesting or playback-limit stop reported by `value`, the result of a step: an
/// input of a nested batch or droplet marked `"limit": true` in `errors`, or a played action whose
/// failed step carries it. Such a stop fails the enclosing input rather than being swallowed.
pub fn limit_stop(value: &Value) -> Option<String> {
    let flagged = |v: &Value| v.get("limit") == Some(&json!(true));
    let found =
        value.get("errors").and_then(Value::as_array).and_then(|a| a.iter().find(|e| flagged(e))).or_else(|| value.get("failed").filter(|f| flagged(f)))?;
    Some(found.get("error").and_then(Value::as_str).unwrap_or("batch limit reached").to_string())
}

/// What stops the caller of a Batch even where per-file errors don't (a direct Batch in a script
/// or a CLI command list): the script ran out of steps inside it, it was cancelled, or its
/// requested error log could not be written.
pub fn batch_stop(value: &Value) -> Option<String> {
    if let Some(error) = value.get("scriptLimitError").and_then(Value::as_str) {
        return Some(error.to_string());
    }
    if value.get("cancelled") == Some(&Value::Bool(true)) {
        return Some("Batch was cancelled".into());
    }
    value.get("errorLogError").and_then(Value::as_str).map(|error| format!("Batch error log failed: {error}"))
}

/// Nested playback and Batch return structured failures even though the command succeeded.
/// Promote it to the caller's failed step so no later parent steps run after a child fails.
/// Batch text summarizes counts and the first failure; its full result retains every file outcome.
pub fn nested_failure(id: &str, value: &Value) -> Option<String> {
    // A native RAW request has not processed any files. Action players do not own its UI
    // continuation, so stop instead of accepting the handshake as a completed step.
    if id == "file.scripts.imageProcessor" && value.get("pending") == Some(&Value::Bool(true)) && value.get("rawSettingsRequired").is_some() {
        return Some("Image Processor requires explicit RAW settings during action playback".into());
    }
    if id == crate::automate_cmds::CONTACT_SHEET && value.get("cancelled") == Some(&Value::Bool(true)) {
        return Some("Contact Sheet II was cancelled".into());
    }
    if id == "file.scripts.browse" && value.get("ok") == Some(&Value::Bool(false)) {
        let error = value
            .get("results")
            .and_then(Value::as_array)
            .and_then(|results| results.iter().find_map(|result| result.get("error").and_then(Value::as_str)))
            .unwrap_or("unknown error");
        return Some(format!("script failed: {error}"));
    }
    if id == "file.automate.batch" {
        let errors = value.get("errors").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        let Some(first) = errors.first() else {
            // Every input succeeded, yet the run was stopped or its requested log is missing:
            // later parent steps must not run as if the Batch had finished.
            return batch_stop(value);
        };
        let error = first.get("error")?.as_str()?;
        let file = first.get("file").or_else(|| first.get("document")).and_then(Value::as_str).unwrap_or("unknown input");
        let saved = value.get("files").and_then(Value::as_array).map_or(0, Vec::len);
        return Some(format!("Batch: {} file(s) failed, {saved} saved; first failure `{file}`: {error}", errors.len()));
    }
    // A droplet's per-file errors stay its result, but a log it was saved to write and could not
    // stops the caller as a nested Batch's does (`batch_stop`) (#13713 review).
    if id == "file.automate.runDroplet" {
        return value.get("errorLogError").and_then(Value::as_str).map(|error| format!("Droplet error log failed: {error}"));
    }
    (id == "actions.play" || id == "actions.conditional").then(|| value.get("failed")).flatten().map(|failure| {
        format!(
            "action `{}` step {} failed: {}",
            value.get("action").and_then(Value::as_str).unwrap_or(""),
            failure.get("step").and_then(Value::as_u64).unwrap_or(0).saturating_add(1),
            failure.get("error").and_then(Value::as_str).unwrap_or("unknown error")
        )
    })
}

/// `actions.play`: run an action's enabled steps from `from`, under automation's kept gate
/// ([`kept_gate`]) when automation wrote it and no gate is installed. A call journaled into a
/// recording while a gate is installed marks the recorded action ([`note_automation_step`]).
fn play(s: &mut Session, p: &Value) -> Result<Value> {
    let (idx, action, from) = playback_plan(s, p)?;
    let recording = begin_playback_at(s, idx, &action, from)?;
    // Nested calls and commands the steps run on their own behalf see the kept gate too.
    let kept = kept_gate(s, &action);
    if kept.is_some() {
        s.authorize = kept;
    }
    let (ran, failed) = run_recorded(s, &action, from);
    if kept.is_some() {
        s.authorize = None;
    }
    finish_playback(s, recording, &action, from);
    // The call journaled into a recording is automation's step when its caller runs under a gate
    // (the kept gate is already removed, so the user's own play of a marked action is not).
    note_automation_step(s, "actions.play", p);
    Ok(match failed {
        Some(f) => json!({"action": action.name, "ran": ran, "failed": f}),
        None => json!({"action": action.name, "ran": ran}),
    })
}

pub(crate) fn not_playing(s: &Session, cmd: &str) -> Result<()> {
    if s.recording.playing > 0 { Err(bad(cmd, "cannot edit actions during playback")) } else { Ok(()) }
}

/// Move to a final zero-based index, either in an action's steps or in the action list.
fn move_item(s: &mut Session, p: &Value) -> Result<Value> {
    not_playing(s, "actions.move")?;
    let idx = resolve_call(s.actions().list.actions(), p, "actions.move")?;
    let index = |key: &str| -> Result<usize> {
        p.get(key)
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| bad("actions.move", format!("{key} must be a non-negative integer")))
    };
    let to = index("to")?;
    if p.get("step").is_some() {
        let step = index("step")?;
        let len = s.actions().list.step_count(idx).saturating_add(pending_steps(s, idx).count());
        if step >= len || to >= len {
            return Err(bad("actions.move", "step or destination is out of range"));
        }
        if s.recording.target.is_some_and(|(_, i)| i == idx) {
            flush_recording(s)?;
        }
        s.actions_mut().list.move_step(idx, step, idx, to).map_err(|e| list_error("actions.move", e))?;
        let result = json!({"action": s.actions().list.actions()[idx].name, "step": to});
        note_automation_edit(s, idx);
        Ok(result)
    } else {
        let name = s.actions().list.actions()[idx].name.clone();
        let before = s.actions().list.actions().to_vec();
        s.actions_mut().list.move_action(idx, to).map_err(|e| list_error("actions.move", e))?;
        if let Some((_, recording)) = s.recording.target.as_mut() {
            *recording = moved_index(*recording, idx, to);
        }
        // A move past another action of the same name changes which of them comes first.
        rekey_play_shortcuts(s, &before, |row| Some(moved_index(row, idx, to)));
        Ok(json!({"action": name, "index": to}))
    }
}

/// `actions.delete`: delete an action, or with `step` one of its steps (which marks the action
/// as automation's when an automation gate is installed).
fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    not_playing(s, "actions.delete")?;
    let idx = resolve_call(s.actions().list.actions(), p, "actions.delete")?;
    if let Some(step) = p.get("step") {
        let step = step.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad("actions.delete", "step must be a non-negative integer"))?;
        let len = s.actions().list.step_count(idx).saturating_add(pending_steps(s, idx).count());
        if step >= len {
            return Err(bad("actions.delete", "step is out of range"));
        }
        // Commit pending entries before editing the action; never erase the command
        // journal or undo the edit that produced the deleted recording step.
        if s.recording.target.is_some_and(|(_, i)| i == idx) {
            flush_recording(s)?;
        }
        s.actions_mut().list.delete_step(idx, step).map_err(|e| list_error("actions.delete", e))?;
        let action = &s.actions().list.actions()[idx];
        let result = json!({"action": action.name, "deletedStep": step, "steps": action.steps.len()});
        note_automation_edit(s, idx);
        return Ok(result);
    }
    if s.recording.target.is_some() {
        return Err(bad("actions.delete", "stop recording before deleting an action"));
    }
    let before = s.actions().list.actions().to_vec();
    let list = &mut s.actions_mut().list;
    let deleted = list.delete_action(idx).map_err(|e| list_error("actions.delete", e))?;
    let name_survives = list.actions().iter().any(|action| action.name == deleted.name);
    let scoped_name_survives = list.actions().iter().any(|action| action.name == deleted.name && action.set == deleted.set);
    update_calls_after_delete(list, idx, &deleted, name_survives, scoped_name_survives);
    // A function key belongs to its action: the deleted one's goes, and a later action of its name
    // keeps its own key under the id its new place gives it.
    rekey_play_shortcuts(s, &before, |row| match row.cmp(&idx) {
        std::cmp::Ordering::Less => Some(row),
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Greater => Some(row - 1),
    });
    Ok(json!({"deleted": deleted.name}))
}

/// Update remaining selectors after a Classic Actions deletion. The shared call walker skips
/// steps inside Batch's embedded action scope, but the named Batch's own selector uses the caller.
fn update_calls_after_delete(list: &mut ActionList, deleted_index: usize, deleted: &Action, name_survives: bool, scoped_name_survives: bool) {
    let surviving = list.actions().len();
    let old_len = surviving + 1;
    for row in 0..surviving {
        for step in 0..list.step_count(row) {
            let original = &list.actions()[row].steps[step];
            if !matches!(original.command.as_str(), "actions.play" | "actions.conditional" | "file.automate.batch" | "file.automate.createDroplet") {
                continue;
            }
            let mut edited = original.clone();
            // A named Batch with its own action list runs these same steps against that unchanged
            // list: keep the authored index beside the repaired one, as startup attachment does.
            visit_calls(step_calls(std::slice::from_mut(&mut edited)), &mut |id, params, _| {
                let unqualified = id == "actions.play" || (id == "file.automate.batch" && params.get("set").is_none_or(Value::is_null));
                if !unqualified || deleted_flag(params, "action") {
                    return;
                }
                let Some(value) = params.get("action").cloned() else { return };
                let Some(index) = num(&value).and_then(|index| usize::try_from(index).ok()).filter(|index| (deleted_index..old_len).contains(index)) else {
                    return;
                };
                let repaired = if index == deleted_index { json!(deleted.name) } else { json!(index - 1) };
                let authored = embedded_index(params).cloned().unwrap_or(value);
                params[EMBEDDED_INDEX] = json!([repaired, authored]);
            });
            let mut changed = false;
            visit_calls_with_droplets(step_calls(std::slice::from_mut(&mut edited)), true, false, &mut |id, params, _| {
                let keys: &[&str] = match id {
                    "actions.play" | "file.automate.batch" | "file.automate.createDroplet" => &["action"],
                    "actions.conditional" => &["then", "else"],
                    _ => return,
                };
                let unqualified = !matches!(id, "file.automate.batch" | "file.automate.createDroplet") || params.get("set").is_none_or(Value::is_null);
                for &key in keys {
                    // Each call names its own set: a Conditional branch its `thenSet`/`elseSet` (or the
                    // older shared `set`), every other call `set`. Only a call into the deleted
                    // action's set, or one by name alone, reached the deleted action.
                    let scope = match id {
                        "actions.conditional" => super::actions_edit_cmds::conditional_scope(params, key),
                        _ => params.get("set").filter(|set| !set.is_null()),
                    };
                    let deleted_name_in_scope = match scope {
                        None => !name_survives,
                        Some(set) => !scoped_name_survives && set.as_str().is_some_and(|set| Some(set) == deleted.set.as_deref()),
                    };
                    let Some(target) = params.get(key) else { continue };
                    if deleted_flag(params, key) {
                        continue;
                    }
                    // A deleted target keeps its name, so the step still says what it called and the
                    // exporter can write it, and is marked so a later action of that name is not called.
                    let now_deleted = if key == "action"
                        && unqualified
                        && let Some(index) = num(target).and_then(|index| usize::try_from(index).ok())
                        && (deleted_index..old_len).contains(&index)
                    {
                        if index != deleted_index {
                            params[key] = json!(index - 1);
                            changed = true;
                        }
                        index == deleted_index
                    } else {
                        deleted_name_in_scope && target.as_str() == Some(deleted.name.as_str())
                    };
                    if now_deleted {
                        params[key] = json!(deleted.name);
                        params[deleted_key(key)] = json!(true);
                        changed = true;
                    }
                }
            });
            if changed {
                let _ = list.replace_step(row, step, edited);
            }
        }
    }
}

/// The Actions panel check marks. With `step`, switch one step on or off; without it, switch
/// every step (all on unless all already are, like clicking the action's check mark).
fn toggle(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "actions.toggle";
    not_playing(s, cmd)?;
    let idx = resolve_call(s.actions().list.actions(), p, cmd)?;
    let enabled = match p.get("enabled") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(bad(cmd, "\"enabled\" must be true or false")),
    };
    let step = match p.get("step") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, "step must be a non-negative integer"))?),
    };
    let len = s.actions().list.step_count(idx).saturating_add(pending_steps(s, idx).count());
    if step.is_some_and(|step| step >= len) {
        return Err(bad(cmd, "step is out of range"));
    }
    if s.recording.target.is_some_and(|(_, i)| i == idx) {
        flush_recording(s)?;
    }
    let action = &s.actions().list.actions()[idx];
    let edit = match step {
        Some(step) => {
            let on = enabled.unwrap_or(!action.step_enabled(step));
            s.actions_mut().list.set_step(idx, step, on)
        }
        None => {
            let on = enabled.unwrap_or(!action.disabled.is_empty());
            s.actions_mut().list.set_all(idx, on)
        }
    };
    edit.map_err(|e| list_error(cmd, e))?;
    let action = &s.actions().list.actions()[idx];
    let result = json!({"action": action.name, "disabled": action.disabled});
    note_automation_edit(s, idx);
    Ok(result)
}

/// Prefix of the shortcut keys PhotoCraft files of the Actions library commands era stored per
/// action id (`actions.playById:<id>`); [`name_id_shortcuts`] moves them to names on load.
const PLAY_BY_ID_PREFIX: &str = "actions.playById:";

/// Separates the name from the count in the shortcut id of a later action of a name
/// ([`play_shortcut_id`]); the Actions panel keys its open rows the same way.
const REPEAT_MARK: char = '\u{1f}';

/// The function-key id of the action at `index` of `list`: `actions.play:<name>` for the first
/// action of its name in the list, `actions.play:<name>` U+001F `<n>` for the n-th (n from 2), so
/// every action has its own key where names repeat (#26172) and the first keeps the id it always
/// had. `None` past the list.
pub fn play_shortcut_id(list: &[Action], index: usize) -> Option<String> {
    let name = &list.get(index)?.name;
    let earlier = list[..index].iter().filter(|action| &action.name == name).count();
    Some(if earlier == 0 { format!("{PLAY_SHORTCUT_PREFIX}{name}") } else { format!("{PLAY_SHORTCUT_PREFIX}{name}{REPEAT_MARK}{}", earlier + 1) })
}

/// The row of `list` a function-key id ([`play_shortcut_id`]) names; `None` when it names no
/// action of the list or is not one.
pub fn play_shortcut_row(list: &[Action], id: &str) -> Option<usize> {
    let rest = id.strip_prefix(PLAY_SHORTCUT_PREFIX)?;
    let (name, nth) = match rest.rsplit_once(REPEAT_MARK) {
        Some((name, n)) => (name, n.parse::<usize>().ok().filter(|&n| n >= 2)?),
        None => (rest, 1),
    };
    list.iter().enumerate().filter(|(_, action)| action.name == name).nth(nth - 1).map(|(row, _)| row)
}

/// Moves the function keys (primary and alternate) after an edit of the list: each key of a row of
/// `before` goes to the id of the row `row` maps it to in the list now, and is dropped when `row`
/// gives none (the action was deleted). Keys of no row of `before` stay as they are.
pub(crate) fn rekey_play_shortcuts(s: &mut Session, before: &[Action], row: impl Fn(usize) -> Option<usize>) {
    let after = s.actions().list.actions().to_vec();
    let moved = |id: &str| -> Option<Option<String>> {
        let old = play_shortcut_row(before, id)?;
        Some(row(old).and_then(|new| play_shortcut_id(&after, new)))
    };
    let prefs = s.prefs();
    let stale = prefs.shortcuts.keys().chain(prefs.alternate_shortcuts.keys()).any(|id| moved(id).is_some_and(|to| to.as_deref() != Some(id.as_str())));
    if !stale {
        return;
    }
    s.edit_prefs(|prefs| {
        prefs.shortcuts = rekey(std::mem::take(&mut prefs.shortcuts), &moved);
        prefs.alternate_shortcuts = rekey(std::mem::take(&mut prefs.alternate_shortcuts), &moved);
    });
}

/// `map` with each action key moved as `moved` says ([`rekey_play_shortcuts`]); a moved key wins
/// over one that stayed under the same id.
fn rekey<V>(map: std::collections::BTreeMap<String, V>, moved: &impl Fn(&str) -> Option<Option<String>>) -> std::collections::BTreeMap<String, V> {
    let mut kept = std::collections::BTreeMap::new();
    let mut placed = Vec::new();
    for (id, value) in map {
        match moved(&id) {
            None => {
                kept.insert(id, value);
            }
            Some(Some(to)) => placed.push((to, value)),
            Some(None) => {}
        }
    }
    kept.extend(placed);
    kept
}

/// The stored id → function-key id map ([`name_id_shortcuts`]).
fn id_names(ids: &[(String, String)]) -> std::collections::HashMap<&str, &str> {
    ids.iter().map(|(id, name)| (id.as_str(), name.as_str())).collect()
}

/// The calls a loaded PhotoCraft file made by stored action id (`actionId`, a Conditional's
/// `thenActionId` / `elseActionId`) name the action [`ActionList::load`] gave that id (`rows`:
/// stored id, row) instead: by its name, with its set when it has one, or by its row where an
/// earlier action of that name in the same set would take the call (names may repeat, #26172). A
/// call whose id no action has keeps the name it carried.
pub(crate) fn name_id_calls(list: &mut ActionList, rows: &[(String, usize)]) {
    let actions = list.actions();
    // (name, set, row where the name and set reach an earlier action) of each stored id.
    let targets: std::collections::HashMap<&str, (String, Option<String>, Option<usize>)> = rows
        .iter()
        .filter_map(|(id, row)| {
            let action = actions.get(*row)?;
            let first = actions.iter().position(|each| each.name == action.name && each.set == action.set);
            Some((id.as_str(), (action.name.clone(), action.set.clone(), (first != Some(*row)).then_some(*row))))
        })
        .collect();
    for index in 0..list.actions().len() {
        for step in 0..list.step_count(index) {
            let mut edited = list.actions()[index].steps[step].clone();
            let mut changed = false;
            visit_calls(step_calls(std::slice::from_mut(&mut edited)), &mut |id, params, scoped| {
                let fields: &[(&str, &str, &str)] = match id {
                    "actions.play" | "file.automate.batch" | "file.automate.createDroplet" => &[("actionId", "action", "set")],
                    "actions.conditional" => &[("thenActionId", "then", "thenSet"), ("elseActionId", "else", "elseSet")],
                    _ => &[],
                };
                let Some(object) = params.as_object_mut() else { return };
                for (field, key, scope) in fields {
                    let Some(stored) = object.remove(*field) else { continue };
                    changed = true;
                    // A Batch with its own action list selects in that list, which the ids don't name.
                    if let Some((name, set, row)) = stored.as_str().and_then(|stored| targets.get(stored)).filter(|_| !scoped) {
                        // An action call takes the row outright; a Conditional branch takes a name.
                        match row.filter(|_| *key == "action") {
                            Some(row) => {
                                object.insert((*key).into(), json!(row));
                                object.remove(*scope);
                            }
                            None => {
                                object.insert((*key).into(), json!(name));
                                match set {
                                    Some(set) => object.insert((*scope).into(), json!(set)),
                                    None => object.remove(*scope),
                                };
                            }
                        }
                    }
                }
            });
            if changed {
                let _ = list.replace_step(index, step, edited);
            }
        }
    }
}

/// The `actions.playById:<id>` shortcut keys (primary and alternate) of a loaded PhotoCraft file's
/// actions move to the function-key ids ([`play_shortcut_id`]) of the actions [`ActionList::load`]
/// gave the ids (`ids`: stored id, function-key id); a key whose id no action has goes.
pub(crate) fn name_id_shortcuts(s: &mut Session, ids: &[(String, String)]) {
    let names = id_names(ids);
    let prefs = s.prefs();
    if !prefs.shortcuts.keys().chain(prefs.alternate_shortcuts.keys()).any(|key| key.starts_with(PLAY_BY_ID_PREFIX)) {
        return;
    }
    let named = |key: &str| key.strip_prefix(PLAY_BY_ID_PREFIX).map(|id| names.get(id).map(|&to| to.to_owned()));
    s.edit_prefs(|prefs| {
        for (key, value) in std::mem::take(&mut prefs.shortcuts) {
            match named(&key) {
                None => {
                    prefs.shortcuts.entry(key).or_insert(value);
                }
                Some(Some(name)) => {
                    prefs.shortcuts.insert(name, value);
                }
                Some(None) => {}
            }
        }
        for (key, value) in std::mem::take(&mut prefs.alternate_shortcuts) {
            match named(&key) {
                None => {
                    prefs.alternate_shortcuts.entry(key).or_insert(value);
                }
                Some(Some(name)) => {
                    prefs.alternate_shortcuts.insert(name, value);
                }
                Some(None) => {}
            }
        }
    });
}

/// Rename an action in place. Nested `actions.play` steps, named Batch steps and `actions.conditional` branches
/// that call it by name, and its function-key binding, follow the new name so nothing silently
/// stops working.
fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    not_playing(s, "actions.rename")?;
    let idx = resolve_call(s.actions().list.actions(), p, "actions.rename")?;
    let name = match p.get("name") {
        Some(Value::String(n)) if !n.trim().is_empty() => n.clone(),
        Some(Value::String(_)) => return Err(bad("actions.rename", "\"name\" is empty")),
        Some(_) => return Err(bad("actions.rename", "\"name\" must be a string")),
        None => return Err(bad("actions.rename", "needs \"name\"")),
    };
    let old = s.actions().list.action(idx).map(|a| a.name.clone()).ok_or_else(|| bad("actions.rename", "no such action"))?;
    let pending = s.recording.target.map_or(s.journal.len(), |(start, _)| start);
    // A call reaches this action when it resolves to it in the list before the rename (by name, the
    // first action of the name in its set or the list); a named Batch is checked against that list
    // too because its set can still refuse it.
    let before = s.actions().list.actions().to_vec();
    let follow = |id: &str, params: &mut Value, old: &str, new: &str| rename_call(&before, idx, id, params, old, new);
    s.actions_mut().list.rename(idx, &name, |step, old, new| follow(&step.command, &mut step.params, old, new)).map_err(|e| list_error("actions.rename", e))?;
    // The list renames its own steps; the journal entries not yet recorded are the engine's.
    let name = s.actions().list.actions()[idx].name.clone();
    if old == name {
        return Ok(json!({"action": name, "index": idx}));
    }
    for (id, params) in s.journal.iter_mut().skip(pending) {
        follow(id, params, &old, &name);
    }
    // Every action keeps its own function key: the renamed one's follows it to the new name, and
    // the others of the old or new name move to the ids their places now give them.
    rekey_play_shortcuts(s, &before, Some);
    Ok(json!({"action": name, "index": idx}))
}

/// Rewrite one call's action name `old` to `new` in `params`, for the command `id` that made it.
/// `before` is the list before the rename and `idx` the renamed action.
fn rename_call(before: &[Action], idx: usize, id: &str, params: &mut Value, old: &str, new: &str) {
    if id == "actions.conditional" {
        for key in ["then", "else"] {
            if crate::actions_edit_cmds::conditional_branch_index(before, params, key) == Some(idx) {
                params[key] = json!(new);
            }
        }
        return;
    }
    let keys: &[&str] = match id {
        // A call qualified with another set does not reach this action even though it names it,
        // so it keeps its name and stays a reported missing target (#11523).
        "actions.play" if resolve_call(before, params, id).ok() == Some(idx) => &["action"],
        // A named Batch selects from the caller's list, by name alone or within its set;
        // explicit `steps` run instead of any named action, so those are left alone.
        "file.automate.batch" if params.get("steps").is_none() && crate::file_cmds::batch_action(before, params).ok() == Some(idx) => &["action"],
        _ => &[],
    };
    for key in keys {
        if params.get(*key).and_then(Value::as_str) == Some(old) && !deleted_flag(params, key) {
            params[*key] = json!(new);
        }
    }
}

fn set_color(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "actions.setColor";
    not_playing(s, cmd)?;
    let idx = resolve_call(s.actions().list.actions(), p, cmd)?;
    let Some(color) = p.get("color").and_then(Value::as_str) else {
        return Err(bad(cmd, "needs \"color\""));
    };
    // `ActionColor::from_name` reads an unknown name as no colour, which a command must refuse.
    let Some(chosen) = ActionColor::ALL.into_iter().find(|each| each.name() == color) else {
        return Err(bad(cmd, "color must be empty, red, orange, yellow, green, blue, violet, or gray"));
    };
    s.actions_mut().list.set_color(idx, chosen).map_err(|e| list_error(cmd, e))?;
    let name = s.actions().list.actions()[idx].name.clone();
    Ok(json!({"action": name, "color": color}))
}

/// Create a single history state alone; `actions.setPlayback` sets it with the performance mode.
fn set_history(s: &mut Session, p: &Value) -> Result<Value> {
    not_playing(s, "actions.setHistory")?;
    if history_policy_in_use(s) {
        return Err(bad("actions.setHistory", "cannot change action history settings during playback"));
    }
    let enabled = p.get("singleState").and_then(Value::as_bool).ok_or_else(|| bad("actions.setHistory", "singleState must be a boolean"))?;
    s.edit_prefs(|prefs| prefs.actions.create_single_history_state = enabled);
    Ok(json!({"singleState":enabled}))
}

/// Playback Options: `performance`, Pause For's whole `seconds` (1 to 60) and `singleState`, each
/// optional, all validated before any is stored, and saved in preferences. `{}` reads them.
fn set_playback(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "actions.setPlayback";
    not_playing(s, CMD)?;
    if !p.is_object() {
        return Err(bad(CMD, "params must be an object"));
    }
    let performance = match p.get("performance") {
        None => None,
        Some(v) => {
            Some(v.as_str().and_then(crate::prefs::PlaybackPerformance::parse).ok_or_else(|| bad(CMD, "performance must be accelerated, step or pause"))?)
        }
    };
    let range = crate::prefs::Actions::PAUSE_SECONDS;
    let seconds = match p.get("seconds") {
        None => None,
        Some(v) => Some(
            v.as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| range.contains(n))
                .ok_or_else(|| bad(CMD, format!("seconds must be a whole number from {} to {}", range.start(), range.end())))?,
        ),
    };
    let single = match p.get("singleState") {
        None => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(CMD, "singleState must be a boolean"))?),
    };
    if single.is_some_and(|single| single != s.prefs().actions.create_single_history_state) && history_policy_in_use(s) {
        return Err(bad(CMD, "cannot change action history settings during playback"));
    }
    if performance.is_some() || seconds.is_some() || single.is_some() {
        s.edit_prefs(|prefs| {
            let a = &mut prefs.actions;
            a.performance = performance.unwrap_or(a.performance);
            a.pause_seconds = seconds.unwrap_or(a.pause_seconds);
            a.create_single_history_state = single.unwrap_or(a.create_single_history_state);
        });
    }
    let a = &s.prefs().actions;
    Ok(json!({"performance": a.performance.name(), "seconds": a.pause_seconds(), "singleState": a.create_single_history_state}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "actions.setHistory",
            label: "Set Actions History",
            menu: &[],
            shortcut: None,
            params: r##"{"singleState":bool} → {singleState}. Persist Create a single history state (default true). Playback Options can use this setting without changing its performance mode."##,
            enabled: always,
            run: set_history,
            journal: false,
        },
        CommandSpec {
            id: "actions.setPlayback",
            label: "Playback Options",
            menu: &[],
            shortcut: None,
            params: r##"{"performance":"accelerated"|"step"|"pause"?, "seconds":1..60?, "singleState":bool?} → {performance, seconds, singleState}. The Actions panel menu's Playback Options, saved in preferences (`actions.performance`, `actions.pauseSeconds`, `actions.createSingleHistoryState`). Step by Step and Pause For pace a person's Play in the app, about one second between steps plus Pause For's whole seconds; actions.play from agents, the CLI and Batch always runs at once. Omitted keys keep their value; {} reads them. Every value is checked before any is stored."##,
            enabled: always,
            run: set_playback,
            journal: false,
        },
        CommandSpec {
            id: "actions.move",
            label: "Move Action or Step",
            menu: &[],
            shortcut: None,
            params: r##"{"action":name|index, "set":name?, "step":index?, "to":index}. Move a step within its action, or the action itself. to is the final zero-based index. Pending recorded steps can be moved."##,
            enabled: always,
            run: move_item,
            journal: false,
        },
        CommandSpec {
            id: "actions.list",
            label: "List Actions",
            menu: &[],
            shortcut: None,
            params: "{} → {actions:[{name, steps:count, set:name|null}], sets:[name…] (every set in panel order, empty ones too), recording:name|null, toolRecording:bool}",
            enabled: always,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "actions.get",
            label: "Get Action",
            menu: &[],
            shortcut: None,
            params: r##"{"action":name|index, "set":name?} → {name, steps:[[id, params]…], disabled:[step…], dialogs:[step…], set:name|null, color:str} (steps is the shape file.automate.batch and droplets take; disabled lists the 0-based steps playback skips; dialogs the steps whose dialog Photoshop would show; set the action set from Load Actions; color is the Button Mode swatch, or empty)"##,
            enabled: always,
            run: get,
            journal: false,
        },
        CommandSpec {
            id: "actions.record",
            label: "Record Action",
            menu: &[],
            shortcut: None,
            params: r##"{"name":str|null? (new action, default "Action N"),"set":name|null? (set for a new action),"action":name|index? (append by name or zero-based index with no non-null creation options)} → {action, index}"##,
            enabled: always,
            run: record,
            journal: false,
        },
        CommandSpec {
            id: "actions.stop",
            label: "Stop Recording",
            menu: &[],
            shortcut: None,
            params: "{} → {action, steps:count} (steps recorded since actions.record, queries and action-editing commands omitted)",
            enabled: always,
            run: stop,
            journal: false,
        },
        CommandSpec {
            id: "actions.play",
            label: "Play Action",
            menu: &[],
            shortcut: None,
            params: r##"{"action":name|index, "set":name?, "from":step?, "actionDeleted":bool?} → {action, ran, failed?:{step, id, error}}. step and from are 0-based; steps switched off with actions.toggle are skipped. A "set" qualifies the name: the call plays that action set's child and fails when the set holds no action of that name, rather than reaching the action of that name in another set; a "set" that is not a name, or an empty one, is refused instead of ignored; a numeric "action" names a row of the list outright. Legacy saved steps may carry a note beside the action selector; playback discards it before dispatch. Stops at the first error (the command still returns ok, with failed set) and groups document edits in one Action: <name> history entry by default; actions.setHistory can retain per-step history. Nested calls are supported up to 16 levels; cycles are rejected. Recording stores a named call rather than its expanded commands. Each step is checked with Session::authorize when one is installed."##,
            enabled: always,
            run: play,
            journal: false,
        },
        CommandSpec {
            id: "actions.delete",
            label: "Delete Action",
            menu: &[],
            shortcut: None,
            params: r##"{"action":name|index, "set":name?, "step":index?} → {deleted:name} or {action, deletedStep, steps:count}. step is 0-based, including pending recorded steps. Whole-action deletion is refused while recording."##,
            enabled: always,
            run: delete,
            journal: false,
        },
        CommandSpec {
            id: "actions.toggle",
            label: "Toggle Action Steps",
            menu: &[],
            shortcut: None,
            params: r##"{"action":name|index, "set":name?, "step":index?, "enabled":bool?} → {action, disabled:[step…]}. Switch one 0-based step (including pending recorded steps) on or off for playback, Batch and droplets; omitted enabled flips it. Without step, switch every step: on unless all already are, or as enabled says."##,
            enabled: always,
            run: toggle,
            journal: false,
        },
        CommandSpec {
            id: "actions.rename",
            label: "Rename Action",
            menu: &[],
            shortcut: None,
            params: r##"{"action":name|index, "set":name?, "name":str} → {action, index}. The name must not be empty or whitespace-only; another action may have it, in any set. Nested Play Action steps and the action's function key follow the rename."##,
            enabled: always,
            run: rename,
            journal: false,
        },
        CommandSpec {
            id: "actions.setColor",
            label: "Set Action Color",
            menu: &[],
            shortcut: None,
            params: r##"{"action":name|index, "set":name?, "color":""|"red"|"orange"|"yellow"|"green"|"blue"|"violet"|"gray"} → {action, color}. The Button Mode colour. Empty clears it."##,
            enabled: always,
            run: set_color,
            journal: false,
        },
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod playback_tests;

#[cfg(test)]
mod delete_scoped_calls_tests;

#[cfg(test)]
mod same_name_tests;

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn playback_budget_is_shared_by_nested_calls() {
        let mut session = crate::session();
        session.recording.playback_steps = MAX_PLAYBACK_STEPS - 1;
        assert!(consume_playback_step(&mut session));
        assert!(!consume_playback_step(&mut session));
    }

    /// A played action inside a nested batch (no enclosing playback) continues the shared count the
    /// batch carries instead of restarting it for each input.
    #[test]
    fn a_nested_batch_input_does_not_reset_the_shared_playback_count() {
        let mut session = crate::session();
        session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        session.actions_mut().list.push(Action::new("A", vec![ActionStep::new("select.all", json!({}))])).unwrap();
        session.recording.budget_shared = true;
        session.recording.playback_steps = MAX_PLAYBACK_STEPS;
        let r = session.execute("actions.play", json!({"action": "A"}));
        assert!(matches!(r, Err(EngineError::BatchLimit(_))), "the carried count leaves no room for the action: {r:?}");
        session.recording.budget_shared = false;
        let r = session.execute("actions.play", json!({"action": "A"})).unwrap();
        assert_eq!(r["ran"], 1, "a top-level call starts its own count");
    }

    /// An action of mostly disabled steps, called over and over from a parent, is charged for
    /// every step it stores, so the calls stop at the shared limit instead of each copying and
    /// walking the whole action for free.
    #[test]
    fn disabled_steps_are_charged_to_the_playback_budget() {
        let mut session = crate::session();
        let mut child = Action::new("Child", (0..1000).map(|_| ActionStep::new("select.all", json!({}))).collect());
        child.disabled = (0..1000).collect();
        let calls = MAX_PLAYBACK_STEPS as usize / 1000 * 2;
        let parent = Action::new("Parent", (0..calls).map(|_| ActionStep::new("actions.play", json!({"action": "Child"}))).collect());
        session.actions_mut().list.push(child).unwrap();
        session.actions_mut().list.push(parent).unwrap();
        let r = session.execute("actions.play", json!({"action": "Parent"})).unwrap();
        let failed = r["failed"]["error"].as_str().unwrap();
        assert!(failed.contains("step limit"), "{failed}");
        // Each call charges its 1000 stored steps plus the Play step itself.
        let ran = r["ran"].as_u64().unwrap();
        assert!(ran < MAX_PLAYBACK_STEPS / 1000, "{ran}");
    }

    /// Limit stops are recognised from a nested batch's `errors` and from a played action's `failed`;
    /// an ordinary failure is not one.
    #[test]
    fn limit_stops_are_found_in_nested_results() {
        let batch = json!({"files": [], "errors": [{"file": "a", "error": "x"}, {"file": "b", "error": "too deep", "limit": true}]});
        assert_eq!(limit_stop(&batch).as_deref(), Some("too deep"));
        let played = json!({"action": "A", "failed": {"step": 2, "id": "x", "error": "over", "limit": true}});
        assert_eq!(limit_stop(&played).as_deref(), Some("over"));
        assert_eq!(limit_stop(&json!({"errors": [{"file": "a", "error": "x"}], "failed": {"step": 0, "error": "y"}})), None);
    }

    #[test]
    fn steps_before_from_are_charged() {
        let action = Action::new("A", (0..10).map(|_| ActionStep::new("select.all", json!({}))).collect());
        assert_eq!(skipped_steps(&action, 7), 7);
        assert_eq!(skipped_steps(&action, 50), 10);
        let mut disabled = action.clone();
        disabled.disabled = [1, 8, 9, 40].into_iter().collect();
        assert_eq!(skipped_steps(&disabled, 7), 9);
        assert_eq!(skipped_steps(&disabled, 0), 3);
    }
}
