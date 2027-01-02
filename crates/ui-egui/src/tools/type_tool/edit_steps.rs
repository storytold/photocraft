//! Edit › Undo and Redo while a type edit is open (#16374): they take back the session's last
//! change and put it back, and the text stays open for editing. With nothing left to take back,
//! Undo does nothing for a new text whose typing was all undone (#31118): the text stays open and
//! the layer is kept.

use serde_json::Value;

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
    let r = app.run("type.editStep", json!({"session": session, "direction": direction}));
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
