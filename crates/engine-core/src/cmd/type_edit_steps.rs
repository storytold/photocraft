//! Undo and Redo inside an open type editing session (#16374).
//!
//! The session's typing, deletions and character keys coalesce into one history state (#17904),
//! so a plain Undo took the whole session back, and a new text with it. While the session is open,
//! the reference application's Undo takes back its last change and leaves the text being edited;
//! Redo puts it back. [`TypeSteps`] keeps the document before each change that joined the
//! session's state, and `type.editStep` steps through them. The session still ends as one state.

use std::sync::Arc;

use photocraft_doc::Document;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// The prefix of a type editing session's coalesce key: only those sessions keep their changes.
const SESSION_PREFIX: &str = "type-";

/// A journal entry: a command id and its params.
type Entry = (String, Value);

/// The changes of the type session whose state is the latest one, oldest first.
#[derive(Clone, Debug, Default, craft_ui_macros::PlainData)]
pub struct TypeSteps {
    /// The session's coalesce key; `None` when no type session owns the latest state.
    key: Option<String>,
    /// The document before each change, the last one before the latest change.
    back: Vec<Arc<Document>>,
    /// The documents `type.editStep` stepped back from, the next one last, each with the journal
    /// entry its change wrote, taken out of the journal while the change is taken back.
    #[plain_data(assume = "documents and JSON values: plain data")]
    forward: Vec<(Arc<Document>, Option<Entry>)>,
}

impl TypeSteps {
    /// A recorded edit with coalesce key `key`: `coalesced` when it joined the latest state, whose
    /// document before it was `before`. A type session's change is kept, at most `limit` of them;
    /// any other edit forgets the session's changes.
    pub(crate) fn note(&mut self, key: Option<&str>, coalesced: bool, before: &Arc<Document>, limit: usize) {
        let Some(key) = key.filter(|k| k.starts_with(SESSION_PREFIX)) else {
            *self = Self::default();
            return;
        };
        if !coalesced || self.key.as_deref() != Some(key) {
            *self = Self { key: Some(key.to_string()), ..Self::default() };
            if !coalesced {
                return;
            }
        }
        self.back.push(before.clone());
        self.forward.clear();
        let extra = self.back.len().saturating_sub(limit.max(1));
        self.back.drain(..extra);
    }

    /// How many steps back and forward session `key` can take while its state is the latest one
    /// (`latest` is the document's coalesce key).
    pub fn available(&self, key: &str, latest: Option<&str>) -> (usize, usize) {
        if self.key.as_deref() == Some(key) && latest == Some(key) { (self.back.len(), self.forward.len()) } else { (0, 0) }
    }

    /// The documents the steps hold, which count against the history's memory budget.
    pub(crate) fn documents(&self) -> impl Iterator<Item = &Document> {
        self.back.iter().chain(self.forward.iter().map(|(d, _)| d)).map(|d| &**d)
    }
}

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: "type.editStep".into(), msg: msg.into() }
}

/// The pixels a step from `current` to `target` changes, as [`Session::edit`] reports them.
fn target_damage(current: &Document, target: Option<&Arc<Document>>) -> Option<photocraft_geom::Rect> {
    crate::damage::step_damage(current, target?)
}

/// Whether journal params `p` belong to session `key`.
fn of_session(p: &Value, key: &str) -> bool {
    p.get("coalesce").and_then(Value::as_str) == Some(key)
}

/// Take session `key`'s last journal entry out, unless it is the new text's own entry (its
/// keystrokes fold into it) or it was journaled before the recording started.
fn take_entry(s: &mut Session, key: &str) -> Option<Entry> {
    if s.recording.target.is_some_and(|(start, _)| s.journal.len() <= start) {
        return None;
    }
    let (id, p) = s.journal.last()?;
    if id == "type.create" || !of_session(p, key) {
        return None;
    }
    s.journal.pop()
}

/// Set the text of the layer's `type.create` entry, when the session's keystrokes fold into it (it
/// is the last entry, for the layer typed into), to the text after a step, as each keystroke does.
fn refold_text(s: &mut Session) {
    let Some((doc, layer)) = s.typed_layer else { return };
    let Some(text) = s.active().filter(|st| st.doc.id == doc).and_then(|st| st.doc.layer(layer)).and_then(|l| match &l.content {
        photocraft_doc::LayerContent::Text(t) => Some(t.text.clone()),
        _ => None,
    }) else {
        return;
    };
    if s.recording.target.is_some_and(|(start, _)| s.journal.len() <= start) {
        return;
    }
    if let Some((id, p)) = s.journal.last_mut()
        && id == "type.create"
        && let Some(fields) = p.as_object_mut()
    {
        fields.insert("text".into(), Value::String(text));
    }
}

fn edit_step(s: &mut Session, p: &Value) -> Result<Value> {
    let key = p.get("session").and_then(Value::as_str).ok_or_else(|| bad("session must be the editing session's coalesce key"))?;
    let redo = match p.get("direction").and_then(Value::as_str) {
        Some("back") | None => false,
        Some("forward") => true,
        Some(other) => return Err(bad(format!("direction must be back or forward, not {other}"))),
    };
    // A background job is computing from the current state: it must not move under it.
    if s.active_job().is_some() {
        return Err(EngineError::Other("the document is busy with a background job".into()));
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let (back, forward) = st.type_steps.available(key, st.coalesce.as_deref());
    if (if redo { forward } else { back }) == 0 {
        return Ok(json!({"stepped": false, "back": back, "forward": forward}));
    }
    // The journal, and with it a recording, follows the step: the change's entry goes out with it
    // and comes back with it (a keystroke folded into the new text's entry: the text is set again).
    let entry = if redo { None } else { take_entry(s, key) };
    let popped = entry.is_some();
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let current = st.doc.clone();
    let damage = target_damage(&current, if redo { st.type_steps.forward.last().map(|(d, _)| d) } else { st.type_steps.back.last() });
    let steps = &mut st.type_steps;
    let (target, redone) = if redo {
        steps.back.push(current.clone());
        steps.forward.pop().map_or((None, None), |(d, e)| (Some(d), e))
    } else {
        steps.forward.push((current.clone(), entry));
        (steps.back.pop(), None)
    };
    let Some(mut target) = target else { return Err(EngineError::Other("the editing session has no step to take".into())) };
    let (back, forward) = (steps.back.len(), steps.forward.len());
    // Save As changes the file's name outside history; a step keeps it, as Undo does.
    if target.name != current.name {
        Arc::make_mut(&mut target).name.clone_from(&current.name);
    }
    *st.doc_mut() = target;
    st.bump_revision(false);
    st.last_damage = damage;
    st.record_damage();
    match redone {
        Some(entry) => s.journal.push(entry),
        None if !popped => refold_text(s),
        None => {}
    }
    for edited in &crate::registry::hooks().pixels_edited {
        edited(s);
    }
    Ok(json!({"stepped": true, "back": back, "forward": forward}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "type.editStep",
        label: "Undo Typing",
        menu: &[],
        shortcut: None,
        params: r#"{"session":str (the open type editing session's coalesce key, "type-…"),"direction":"back|forward"="back"} → {"stepped":bool,"back":n,"forward":n} (Undo or Redo inside the session: its changes stay one history state; nothing to take: "stepped" false)"#,
        enabled: crate::commands::has_doc,
        journal: false,
        run: edit_step,
    }]
}

#[cfg(test)]
#[path = "type_edit_steps_tests.rs"]
mod tests;
