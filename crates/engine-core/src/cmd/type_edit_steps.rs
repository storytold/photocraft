//! Undo and Redo inside an open type editing session (#16374).
//!
//! The session's typing, deletions and character keys coalesce into one history state (#17904),
//! so a plain Undo took the whole session back, and a new text with it. While the session is open,
//! the reference application's Undo takes back its last change and leaves the text being edited;
//! Redo puts it back. [`TypeSteps`] keeps the document before each change that joined the
//! session's state, and `type.editStep` steps through them. The session still ends as one state.

use std::sync::Arc;

use photocraft_doc::{DocId, Document, LayerId};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// The prefix of a type editing session's coalesce key: only those sessions keep their changes.
const SESSION_PREFIX: &str = "type-";

/// A journal entry: a command id and its params.
type Entry = (String, Value);

/// The text layer whose `type.create` entry the session's keystrokes fold into, as
/// `Session::typed_layer` holds it.
type Fold = Option<(DocId, LayerId)>;

/// A change [`TypeSteps`] stepped back from.
#[derive(Clone, Debug)]
struct Undone {
    /// The document with the change.
    doc: Arc<Document>,
    /// The journal entry the change wrote and where it was, taken out while the change is taken back.
    entry: Option<(usize, Entry)>,
    /// The folding layer with the change.
    fold: Fold,
}

/// The changes of the type session whose state is the latest one, oldest first.
#[derive(Clone, Debug, Default, craft_ui_macros::PlainData)]
pub struct TypeSteps {
    /// The session's coalesce key; `None` when no type session owns the latest state.
    key: Option<String>,
    /// The document and the folding layer before each change, the last one before the latest change.
    #[plain_data(assume = "documents and layer ids: plain data")]
    back: Vec<(Arc<Document>, Fold)>,
    /// The changes `type.editStep` stepped back from, the next one last.
    #[plain_data(assume = "documents and JSON values: plain data")]
    forward: Vec<Undone>,
    /// Where the new text's `type.create` entry the session's keystrokes fold into is in the
    /// journal: it carries the session's key only when the new text was made with it.
    folded: Option<usize>,
}

impl TypeSteps {
    /// A recorded edit with coalesce key `key`: `coalesced` when it joined the latest state, whose
    /// document before it was `before` and the folding layer before it `fold`. A type session's
    /// change is kept, at most `limit` of them; any other edit forgets the session's changes.
    pub(crate) fn note(&mut self, key: Option<&str>, coalesced: bool, before: &Arc<Document>, fold: Fold, limit: usize) {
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
        self.back.push((before.clone(), fold));
        self.forward.clear();
        let extra = self.back.len().saturating_sub(limit.max(1));
        self.back.drain(..extra);
    }

    /// How many steps back and forward session `key` can take while its state is the latest one
    /// (`latest` is the document's coalesce key).
    pub fn available(&self, key: &str, latest: Option<&str>) -> (usize, usize) {
        if self.key.as_deref() == Some(key) && latest == Some(key) { (self.back.len(), self.forward.len()) } else { (0, 0) }
    }

    /// The session's keystrokes folded into the journal entry at `at`.
    pub(crate) fn folded_into(&mut self, at: usize) {
        self.folded = Some(at);
    }

    /// The documents the steps hold, which count against the history's memory budget.
    pub(crate) fn documents(&self) -> impl Iterator<Item = &Arc<Document>> {
        self.back.iter().map(|(d, _)| d).chain(self.forward.iter().map(|u| &u.doc))
    }

    /// Swaps each document `replacement` gives another for, as [`photocraft_ops::History::replace_documents`] does.
    pub(crate) fn replace_documents(&mut self, replacement: impl Fn(&Arc<Document>) -> Option<Arc<Document>>) {
        for doc in self.back.iter_mut().map(|(d, _)| d).chain(self.forward.iter_mut().map(|u| &mut u.doc)) {
            if let Some(new) = replacement(doc) {
                *doc = new;
            }
        }
    }

    /// Whether no change is kept.
    pub(crate) fn is_empty(&self) -> bool {
        self.back.is_empty() && self.forward.is_empty()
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

/// Where session `key`'s last journal entry is, or the new text's own entry its keystrokes fold
/// into, past the recording's start: entries journaled after it outside history (a new swatch,
/// another document's new text) are passed over.
fn session_entry(s: &Session, key: &str) -> Option<usize> {
    let start = s.recording.target.map_or(0, |(start, _)| start);
    let folded = s.active().and_then(|st| st.type_steps.folded);
    (start..s.journal.len()).rev().find(|&i| of_session(&s.journal[i].1, key) || folded == Some(i))
}

/// Keep every document's folded entry and the entries jobs watch pointing at it after the journal entry at `at` went
/// out (`inserted` false) or came in.
fn shift_folded(s: &mut Session, at: usize, inserted: bool) {
    let folded = s.docs.iter_mut().filter_map(|st| st.type_steps.folded.as_mut());
    for index in folded.chain(s.recording.watched.iter_mut().map(|(_, index)| index)) {
        if inserted && *index >= at {
            *index += 1;
        } else if !inserted && *index > at {
            *index -= 1;
        }
    }
}

impl Session {
    /// Follow the journal entry at `at` while `job` runs: entries before it can come and go meanwhile (Undo and Redo in
    /// another document's type session). [`Self::unwatch_journal_entry`] says where it is.
    pub fn watch_journal_entry(&mut self, job: crate::jobs::JobId, at: usize) {
        self.recording.watched.push((job, at));
    }

    /// Stop following `job`'s journal entry; returns where it is now.
    pub fn unwatch_journal_entry(&mut self, job: crate::jobs::JobId) -> Option<usize> {
        let i = self.recording.watched.iter().position(|(watching, _)| *watching == job)?;
        Some(self.recording.watched.remove(i).1)
    }

    /// Take the journal entry at `at` out for good: the recording's start, the script files run in it, every document's
    /// folded entry and the entries jobs watch keep pointing at the entries they did.
    pub fn remove_journal_entry(&mut self, at: usize) {
        if at >= self.journal.len() {
            return;
        }
        self.journal.remove(at);
        shift_folded(self, at, false);
        let start = self.recording.target.as_mut().map(|(start, _)| start);
        let files = self.recording.script_files.iter_mut().flat_map(|(from, to)| std::iter::once(from).chain(to.as_mut()));
        for index in start.into_iter().chain(files).filter(|index| **index > at) {
            *index -= 1;
        }
    }
}

/// Take session `key`'s last journal entry out, with where it was: entries journaled after it
/// outside history (a new swatch) stay, in order. Nothing when the new text's own entry comes
/// first (its keystrokes fold into it) or the entry was journaled before the recording started.
fn take_entry(s: &mut Session, key: &str) -> Option<(usize, Entry)> {
    let at = session_entry(s, key)?;
    if s.journal[at].0 == "type.create" {
        return None;
    }
    let entry = s.journal.remove(at);
    shift_folded(s, at, false);
    Some((at, entry))
}

/// Forget every document's type editing steps: a recording starts, or takes what it has so far,
/// after them, so taking one back would change the text with nothing in the recording to say so.
pub(crate) fn forget(s: &mut Session) {
    for st in &mut s.docs {
        st.type_steps = TypeSteps::default();
    }
}

/// Set the text of `layer`'s `type.create` entry, when the session's keystrokes fold into it, to
/// the text after a step, as each keystroke does; entries journaled after it outside history (a
/// new swatch) stay where they are.
fn refold_text(s: &mut Session, key: &str, layer: Fold) {
    let Some((doc, layer)) = layer else { return };
    let Some(text) = s.active().filter(|st| st.doc.id == doc).and_then(|st| st.doc.layer(layer)).and_then(|l| match &l.content {
        photocraft_doc::LayerContent::Text(t) => Some(t.text.clone()),
        _ => None,
    }) else {
        return;
    };
    let Some(at) = session_entry(s, key) else { return };
    if let Some((id, p)) = s.journal.get_mut(at)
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
    let fold_before = s.typed_layer;
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let current = st.doc.clone();
    let damage = target_damage(&current, if redo { st.type_steps.forward.last().map(|u| &u.doc) } else { st.type_steps.back.last().map(|(d, _)| d) });
    let steps = &mut st.type_steps;
    let (target, redone, fold) = if redo {
        steps.back.push((current.clone(), fold_before));
        steps.forward.pop().map_or((None, None, None), |u| (Some(u.doc), u.entry, u.fold))
    } else {
        let back = steps.back.pop();
        steps.forward.push(Undone { doc: current.clone(), entry, fold: fold_before });
        back.map_or((None, None, None), |(d, f)| (Some(d), None, f))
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
    // The keystrokes fold into the entry they folded into with the text as it is now (a style
    // change in between stops the folding; taking it back starts it again). The change folded into
    // the entry of the layer before it, even when a later entry (a new swatch) stopped the folding.
    let folded = if redo { fold_before } else { fold };
    s.typed_layer = fold;
    match redone {
        Some((at, entry)) => {
            let at = at.min(s.journal.len());
            s.journal.insert(at, entry);
            shift_folded(s, at, true);
        }
        None if !popped => refold_text(s, key, folded),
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
