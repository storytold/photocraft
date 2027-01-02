//! Edit › Undo and Redo while a type edit is open (#16374): they take back the session's last
//! change and put it back, and the text stays open for editing. With nothing left to take back,
//! Undo does nothing for a new text whose typing was all undone (#31118): the text stays open and
//! the layer is kept. Ctrl+Backspace pressed several times in a row is one change (#28597).

use std::collections::VecDeque;
use std::ops::Range;

use craft::text::ui::editor::{EditKind, TextEditorHost as _, TextSelection};
use serde_json::Value;

use super::host::LayerHost;
use super::{LayerId, PhotocraftApp, current_text, json};

/// The engine's `type.editStep` direction for `id`, when it is Undo or Redo.
fn direction(id: &str) -> Option<&'static str> {
    match id {
        "edit.undo" => Some("back"),
        "edit.redo" => Some("forward"),
        _ => None,
    }
}

/// The open type edit's steps for Undo and Redo.
struct OpenSteps {
    /// The edit made its layer (a new text), so the layer belongs to the session.
    created: bool,
    /// The edit is a Type Mask: it has no layer of its own, and Undo at its start ends the session.
    mask: bool,
    /// Changes the open session can step back through, and forward through.
    back: usize,
    forward: usize,
    /// A change the session stepped back from set the text: typing was undone. A style, antialiasing or
    /// path change made when the text was created is not typing.
    typed: bool,
    /// A background job is computing from the current state; Undo waits for it too.
    busy: bool,
}

fn open_steps(app: &PhotocraftApp) -> Option<OpenSteps> {
    let ed = app.ui.text_edit.as_ref()?;
    let st = app.session.active()?;
    let busy = app.session.active_job().is_some();
    let (back, forward) = if busy { (0, 0) } else { st.type_steps.available(&ed.session, st.coalesce.as_deref()) };
    let typed = !busy && forward > 0 && st.type_steps.forward_sets_text(&st.doc, LayerId(ed.layer));
    Some(OpenSteps { created: ed.created, mask: ed.mask, back, forward, typed, busy })
}

/// Whether the open session has a change for `id` (Undo or Redo) to step through.
fn has_step(app: &PhotocraftApp, id: &str) -> bool {
    let Some(steps) = open_steps(app) else { return false };
    match direction(id) {
        Some("back") => steps.back > 0,
        Some(_) => steps.forward > 0,
        None => false,
    }
}

/// Runs `type.editStep` as the session's own command: its key keeps a Type Mask whose text is empty open.
fn step(app: &mut PhotocraftApp, session: &str, direction: &str) -> Result<Value, String> {
    app.run("type.editStep", json!({"session": session, "direction": direction, "coalesce": session}))
}

/// A press of Ctrl+Backspace this long after the last one is a change of its own. Longer than the slowest delay before
/// a held key repeats (1 s).
const RUN_PAUSE_S: f64 = 1.5;

/// The last Ctrl+Backspace of the open edit and what it left: the next press joins it while nothing else happened.
#[derive(Clone, PartialEq)]
struct DeleteRun {
    document: u64,
    session: String,
    revision: u64,
    selection: TextSelection,
    /// The pass time of the press.
    time: f64,
}

impl DeleteRun {
    /// The run a press now would leave, with `selection` after it.
    fn now(app: &PhotocraftApp, selection: TextSelection) -> Option<Self> {
        let (ed, st) = (app.ui.text_edit.as_ref()?, app.session.active()?);
        Some(Self { document: st.doc.id.0, session: ed.session.clone(), revision: st.revision, selection, time: app.ctx().input(|i| i.time) })
    }

    /// Whether the text, the edit and the caret are still as this press left them.
    fn untouched(&self, now: &Self) -> bool {
        *self == Self { time: self.time, ..now.clone() }
    }
}

fn run_key() -> egui::Id {
    egui::Id::unique("photocraft.type-delete-run")
}

/// What one pass of the editor's input holds around its Ctrl+Backspace presses. The editor applies the pass's events in
/// order, so a caret move that comes back to where it was leaves no trace in the selection by the time a later press
/// asks; the events themselves tell.
#[derive(Clone, Default)]
struct PassPresses {
    /// For each press of the pass, in order: whether another key, text or click came before it since the previous
    /// press (the start of the pass for the first).
    broken: VecDeque<bool>,
    /// Whether such an event came after the pass's last press (any event, when the pass has no press).
    trailing: bool,
}

fn pass_key() -> egui::Id {
    egui::Id::unique("photocraft.type-delete-pass")
}

/// Reads the frame's events for the editor pass that follows: where between the Ctrl+Backspace presses something else
/// could have moved the caret. Called before the editor handles them.
pub(super) fn note_pass(ctx: &egui::Context) {
    let mac = ctx.os() == egui::os::OperatingSystem::Mac;
    let pass = ctx.input(|i| {
        let mut pass = PassPresses::default();
        let mut other = false;
        for event in &i.events {
            match event {
                egui::Event::Key { key: egui::Key::Backspace, pressed: true, modifiers, .. } if if mac { modifiers.alt } else { modifiers.ctrl } => {
                    pass.broken.push_back(other);
                    other = false;
                }
                egui::Event::Key { pressed: true, .. }
                | egui::Event::Text(_)
                | egui::Event::Ime(_)
                | egui::Event::Paste(_)
                | egui::Event::Cut
                | egui::Event::PointerButton { pressed: true, .. } => other = true,
                _ => {}
            }
        }
        pass.trailing = other;
        pass
    });
    ctx.data_mut(|d| d.insert_temp(pass_key(), pass));
}

/// Takes the next press of the pass off its list (every press of Ctrl+Backspace the editor handles, whether or not it
/// deletes) and ends the run when something came between it and the press before it (see [`PassPresses`]). Nothing
/// is ended when the pass was not read.
pub(super) fn take_press(ctx: &egui::Context) {
    let broken = ctx.data_mut(|d| d.get_temp_mut_or_default::<PassPresses>(pass_key()).broken.pop_front()).unwrap_or(false);
    if broken {
        ctx.data_mut(|d| d.remove::<DeleteRun>(run_key()));
    }
}

/// Deletes `range` for a press of Ctrl+Backspace at `selection`: presses in a row are one step for Undo. Returns the
/// selection after it; a refused edit keeps `selection`.
pub(super) fn delete_in_run(host: &mut LayerHost<'_>, selection: TextSelection, range: Range<usize>) -> TextSelection {
    let app = host.app();
    let last = app.ctx().data(|d| d.get_temp::<DeleteRun>(run_key()));
    let joins = last.zip(DeleteRun::now(app, selection)).is_some_and(|(last, now)| last.untouched(&now) && now.time - last.time < RUN_PAUSE_S);
    let Some(done) = host.replace(range, "", EditKind::Deleted) else { return selection };
    let app = host.app();
    if joins && let Some(session) = app.ui.text_edit.as_ref().map(|ed| ed.session.clone()) {
        // Two steps instead of one are all a refusal leaves.
        let _ = step(app, &session, "join");
    }
    if let Some(run) = DeleteRun::now(app, done.selection) {
        app.ctx().data_mut(|d| d.insert_temp(run_key(), run));
    }
    done.selection
}

/// Ends the run of Ctrl+Backspace presses once the caret, the text or the edit is no longer as the last one left it,
/// also when the caret comes back later. A key, text or click after the pass's last press ends it too: the selection
/// cannot show a move there and back. Called after the editor's pass, with its selection.
pub(super) fn end_moved_run(app: &PhotocraftApp, selection: TextSelection) {
    let pass = app.ctx().data_mut(|d| d.remove_temp::<PassPresses>(pass_key()));
    let Some(last) = app.ctx().data(|d| d.get_temp::<DeleteRun>(run_key())) else { return };
    if pass.is_some_and(|pass| pass.trailing) || !DeleteRun::now(app, selection).is_some_and(|now| last.untouched(&now)) {
        app.ctx().data_mut(|d| d.remove::<DeleteRun>(run_key()));
    }
}

/// Undo or Redo inside the open type edit; `None` leaves `id` to the history.
pub fn intercept(app: &mut PhotocraftApp, id: &str) -> Option<Result<Value, String>> {
    let direction = direction(id)?;
    let steps = open_steps(app)?;
    if !has_step(app, id) {
        // #31118: a new text whose typing was all undone has nothing left to take back. Undo
        // does nothing there instead of leaving the edit and removing the text layer; the
        // document history is not reached until the text is committed. (A new text in which
        // nothing was typed yet, even when a style or path change of the session was undone, a reopened existing
        // text and a Type Mask, which ends its session on Undo (#13097, #33252), keep today's
        // fall-through.)
        if steps.created && !steps.mask && !steps.busy && direction == "back" && steps.typed {
            return Some(Ok(json!({"stepped": false})));
        }
        return None;
    }
    let ed = app.ui.text_edit.as_ref()?;
    let (layer, session) = (LayerId(ed.layer), ed.session.clone());
    let before = current_text(app, layer).unwrap_or_default();
    let r = step(app, &session, direction);
    let after = current_text(app, layer).unwrap_or_default();
    // The caret goes to the end of what the step changed, as after typing it. A style change
    // leaves the text as it was, and the selection it was made on stays.
    if before != after
        && let Some(ed) = app.ui.text_edit.as_mut()
    {
        let at = changed_end(&before, &after);
        (ed.anchor, ed.caret) = (at, at);
    }
    Some(r)
}

/// Undo and Redo are live while the open session has a change to step through; at the start of a
/// new text whose typing was all undone Undo is greyed and Redo stays live (#31118). Redo with no
/// session step returns `None` so the document history decides.
pub fn is_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    let direction = direction(id)?;
    let steps = open_steps(app)?;
    if steps.busy {
        return None;
    }
    match direction {
        "back" if steps.back > 0 => Some(true),
        "forward" if steps.forward > 0 => Some(true),
        "back" if steps.created && !steps.mask && steps.typed => Some(false),
        _ => None,
    }
}

/// The character index in `after` just past the span that differs from `before`.
fn changed_end(before: &str, after: &str) -> usize {
    let (b, a): (Vec<char>, Vec<char>) = (before.chars().collect(), after.chars().collect());
    let prefix = b.iter().zip(&a).take_while(|(x, y)| x == y).count();
    let suffix = b[prefix..].iter().rev().zip(a[prefix..].iter().rev()).take_while(|(x, y)| x == y).count();
    a.len() - suffix
}

#[cfg(test)]
#[path = "edit_steps_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "undo_at_edit_start_tests.rs"]
mod undo_at_edit_start_tests;

#[cfg(all(test, not(target_os = "macos")))]
#[path = "repeated_delete_undo_tests.rs"]
mod repeated_delete_undo_tests;
