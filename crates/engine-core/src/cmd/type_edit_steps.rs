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

/// The changes of the type session whose state is the latest one, oldest first.
#[derive(Clone, Debug, Default, craft_ui_macros::PlainData)]
pub struct TypeSteps {
    /// The session's coalesce key; `None` when no type session owns the latest state.
    key: Option<String>,
    /// The document before each change, the last one before the latest change.
    back: Vec<Arc<Document>>,
    /// The documents `type.editStep` stepped back from, the next one last.
    forward: Vec<Arc<Document>>,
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
}

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: "type.editStep".into(), msg: msg.into() }
}

/// The pixels a step from `current` to `target` changes, as [`Session::edit`] reports them.
fn target_damage(current: &Document, target: Option<&Arc<Document>>) -> Option<photocraft_geom::Rect> {
    crate::damage::step_damage(current, target?)
}

fn edit_step(s: &mut Session, p: &Value) -> Result<Value> {
    let key = p.get("session").and_then(Value::as_str).ok_or_else(|| bad("session must be the editing session's coalesce key"))?;
    let redo = match p.get("direction").and_then(Value::as_str) {
        Some("back") | None => false,
        Some("forward") => true,
        Some(other) => return Err(bad(format!("direction must be back or forward, not {other}"))),
    };
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let (back, forward) = st.type_steps.available(key, st.coalesce.as_deref());
    if (if redo { forward } else { back }) == 0 {
        return Ok(json!({"stepped": false, "back": back, "forward": forward}));
    }
    let current = st.doc.clone();
    let damage = target_damage(&current, if redo { st.type_steps.forward.last() } else { st.type_steps.back.last() });
    let steps = &mut st.type_steps;
    let target = if redo {
        steps.back.push(current);
        steps.forward.pop()
    } else {
        steps.forward.push(current);
        steps.back.pop()
    };
    let Some(target) = target else { return Err(EngineError::Other("the editing session has no step to take".into())) };
    let (back, forward) = (steps.back.len(), steps.forward.len());
    *st.doc_mut() = target;
    st.bump_revision(false);
    st.last_damage = damage;
    st.record_damage();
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
