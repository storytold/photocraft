//! Edit › Undo and Redo while a type edit is open (#16374): they take back the session's last
//! change and put it back, and the text stays open for editing. With nothing left to take back,
//! Undo goes to the history as before, which takes the whole session back.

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

/// Whether the open session has a change for `id` (Undo or Redo) to step through.
fn has_step(app: &PhotocraftApp, id: &str) -> bool {
    let (Some(ed), Some(st)) = (app.ui.text_edit.as_ref(), app.session.active()) else { return false };
    // A background job is computing from the current state; Undo waits for it too.
    if app.session.active_job().is_some() {
        return false;
    }
    let (back, forward) = st.type_steps.available(&ed.session, st.coalesce.as_deref());
    match direction(id) {
        Some("back") => back > 0,
        Some(_) => forward > 0,
        None => false,
    }
}

/// Undo or Redo inside the open type edit; `None` leaves `id` to the history.
pub fn intercept(app: &mut PhotocraftApp, id: &str) -> Option<Result<Value, String>> {
    let direction = direction(id)?;
    if !has_step(app, id) {
        return None;
    }
    let ed = app.ui.text_edit.as_ref()?;
    let (layer, session, created) = (LayerId(ed.layer), ed.session.clone(), ed.created);
    let before = current_text(app, layer).unwrap_or_default();
    // #31117: consecutive typing is one Undo step, and the placeholder a new text started with
    // comes back selected when the step brings the very start back.
    let r = app.run("type.editStep", json!({"session": session, "direction": direction, "typing": true}));
    let after = current_text(app, layer).unwrap_or_default();
    if before != after
        && let Some(ed) = app.ui.text_edit.as_mut()
    {
        // The caret goes to the end of what the step changed, as after typing it. A style change
        // leaves the text as it was, and the selection it was made on stays. At the very start of
        // a new text the placeholder the layer was created with is selected again, so typing
        // replaces it.
        if created && changed_start(&before, &after) == 0 && !after.is_empty() {
            (ed.anchor, ed.caret) = (0, after.chars().count());
        } else {
            let at = changed_end(&before, &after);
            (ed.anchor, ed.caret) = (at, at);
        }
    }
    Some(r)
}

/// Undo and Redo are live while the open session has a change to step through; `None` leaves the
/// answer to the history.
pub fn is_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    has_step(app, id).then_some(true)
}

/// The character index in `after` where the span that differs from `before` starts.
fn changed_start(before: &str, after: &str) -> usize {
    before.chars().zip(after.chars()).take_while(|(x, y)| x == y).count()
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
#[path = "typing_undo_unit_tests.rs"]
mod typing_undo_unit_tests;
