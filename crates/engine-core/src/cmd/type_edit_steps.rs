//! Undo and Redo inside an open type editing session (#16374).
//!
//! The session's typing, deletions and character keys coalesce into one history state (#17904),
//! so a plain Undo took the whole session back, and a new text with it. While the session is open,
//! the reference application's Undo takes back its last change and leaves the text being edited;
//! Redo puts it back. [`TypeSteps`] keeps the document before each change that joined the
//! session's state, and `type.editStep` steps through them. The session still ends as one state.
//! With `"typing": true`, consecutive typing changes (letters and spaces typed one after another,
//! with nothing else in between) are one step for Undo (#31117): the interface asks for that,
//! while raw `type.editStep` calls keep one step per change.

use std::sync::Arc;

use photocraft_doc::{DocId, Document, LayerContent, LayerId};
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

/// One change the session recorded: the document and folding layer before it.
#[derive(Clone, Debug)]
struct Change {
    /// The document before this change.
    doc: Arc<Document>,
    /// The folding layer before this change.
    fold: Fold,
}

/// A step [`TypeSteps`] stepped back from: the changes it took back, oldest first, and where the
/// journal put them.
#[derive(Clone, Debug)]
struct Undone {
    /// The document with the step's changes, put back by Redo.
    doc: Arc<Document>,
    /// The folding layer with the step's changes.
    fold: Fold,
    /// The changes the step took back, oldest first.
    changes: Vec<Change>,
    /// The journal entries the changes wrote and where each was when it was taken out, the last
    /// one first.
    entries: Vec<(usize, Entry)>,
}

/// The changes of the type session whose state is the latest one, oldest first.
#[derive(Clone, Debug, Default, craft_ui_macros::PlainData)]
pub struct TypeSteps {
    /// The session's coalesce key; `None` when no type session owns the latest state.
    key: Option<String>,
    /// The changes to take back, the latest one last.
    #[plain_data(assume = "documents and layer ids: plain data")]
    back: Vec<Change>,
    /// The steps `type.editStep` stepped back from, the next one last.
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
        self.back.push(Change { doc: before.clone(), fold });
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
        self.back.iter().map(|change| &change.doc).chain(self.forward.iter().map(|u| &u.doc))
    }

    /// Swaps each document `replacement` gives another for, as [`photocraft_ops::History::replace_documents`] does.
    pub(crate) fn replace_documents(&mut self, replacement: impl Fn(&Arc<Document>) -> Option<Arc<Document>>) {
        for doc in self.back.iter_mut().map(|change| &mut change.doc).chain(self.forward.iter_mut().map(|u| &mut u.doc)) {
            if let Some(new) = replacement(doc) {
                *doc = new;
            }
        }
    }

    /// Whether no change is kept.
    pub(crate) fn is_empty(&self) -> bool {
        self.back.is_empty() && self.forward.is_empty()
    }

    /// How many of the latest recorded changes (`current` is the document after the latest one)
    /// one Undo takes when typing joins: consecutive text insertions that continue each other (one
    /// starts where the previous one ended, or replaces the selection the previous one left). A
    /// deletion, a formatting change or a caret move elsewhere breaks the chain.
    fn typing_chain(&self, current: &Arc<Document>, limit: usize) -> usize {
        let back = self.back.len();
        let mut count = 0usize;
        let mut after = current.clone();
        let mut required_end: Option<usize> = None;
        for i in (0..back).rev() {
            if count >= limit {
                break;
            }
            let before = &self.back[i].doc;
            let Some((start, end)) = typing_span(before, &after) else { break };
            if let Some(wanted) = required_end
                && end != wanted
            {
                break;
            }
            required_end = Some(start);
            after = before.clone();
            count += 1;
        }
        count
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

/// The character span of a text insertion or replacement from `before` to `after`, as
/// `(start, end_in_after)`, or `None` when the change is not typing plain characters into the
/// layer (a deletion, a formatting change, a move, a change touching more than one layer).
fn typing_span(before: &Document, after: &Document) -> Option<(usize, usize)> {
    if before.layers.len() != after.layers.len() {
        return None;
    }
    let mut changed: Option<(&str, &str)> = None;
    for (_id, _, layer) in before.walk() {
        let layer_id = layer.id;
        let after_layer = after.layer(layer_id)?;
        if let (LayerContent::Text(b), LayerContent::Text(a)) = (&layer.content, &after_layer.content)
            && b.text != a.text
            && changed.replace((&b.text, &a.text)).is_some()
        {
            return None;
        }
    }
    let (b, a) = changed?;
    let (bc, ac): (Vec<char>, Vec<char>) = (b.chars().collect(), a.chars().collect());
    let prefix = bc.iter().zip(&ac).take_while(|(x, y)| x == y).count();
    let suffix = bc[prefix..].iter().rev().zip(ac[prefix..].iter().rev()).take_while(|(x, y)| x == y).count();
    if ac.len() <= prefix + suffix {
        return None; // a deletion, not typing
    }
    Some((prefix, ac.len() - suffix))
}

/// Where session `key`'s last journal entry is, or the new text's own entry its keystrokes fold
/// into, past the recording's start: entries journaled after it outside history (a new swatch,
/// another document's new text) are passed over.
fn session_entry(s: &Session, key: &str) -> Option<usize> {
    session_entry_before(s, key, s.journal.len())
}

/// [`session_entry`] among the entries before the one at `end`.
fn session_entry_before(s: &Session, key: &str, end: usize) -> Option<usize> {
    let start = s.recording.target.map_or(0, |(start, _)| start);
    let folded = s.active().and_then(|st| st.type_steps.folded);
    (start..end).rev().find(|&i| of_session(&s.journal[i].1, key) || folded == Some(i))
}

/// Keep every document's folded entry pointing at it after the journal entry at `at` went out
/// (`inserted` false) or came in.
fn shift_folded(s: &mut Session, at: usize, inserted: bool) {
    for st in &mut s.docs {
        if let Some(folded) = &mut st.type_steps.folded {
            if inserted && *folded >= at {
                *folded += 1;
            } else if !inserted && *folded > at {
                *folded -= 1;
            }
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
        LayerContent::Text(t) => Some(t.text.clone()),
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

/// Whether the journal can follow taking back `changes` changes of session `key`: each changed a
/// new text's folded entry (one entry, refilled), or each has a journal entry of its own.
fn journal_alike(s: &Session, key: &str, changes: usize) -> bool {
    if changes <= 1 {
        return true;
    }
    let Some(last) = session_entry(s, key) else { return false };
    if s.journal[last].0 == "type.create" {
        return true;
    }
    let mut end = last;
    for _ in 1..changes {
        let Some(prev) = session_entry_before(s, key, end) else { return false };
        if s.journal[prev].0 == "type.create" {
            return false;
        }
        end = prev;
    }
    true
}

fn edit_step(s: &mut Session, p: &Value) -> Result<Value> {
    let key = p.get("session").and_then(Value::as_str).ok_or_else(|| bad("session must be the editing session's coalesce key"))?;
    let redo = match p.get("direction").and_then(Value::as_str) {
        Some("back") | None => false,
        Some("forward") => true,
        Some(other) => return Err(bad(format!("direction must be back or forward, not {other}"))),
    };
    let typing = p.get("typing").and_then(Value::as_bool).unwrap_or(false);
    // A background job is computing from the current state: it must not move under it.
    if s.active_job().is_some() {
        return Err(EngineError::Other("the document is busy with a background job".into()));
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let (back, forward) = st.type_steps.available(key, st.coalesce.as_deref());
    if (if redo { forward } else { back }) == 0 {
        return Ok(json!({"stepped": false, "back": back, "forward": forward}));
    }
    let current = st.doc.clone();
    // One Undo takes one change, or with `typing` the consecutive typed changes at the latest end
    // of the session; Redo puts the last step back as it was taken.
    let mut count = 1usize;
    if !redo && typing {
        count = st.type_steps.typing_chain(&current, back).max(1);
        if count > 1 && !journal_alike(s, key, count) {
            count = 1;
        }
    }
    // The journal, and with it a recording, follows the step: the changes' entries go out with it
    // and come back with it (keystrokes folded into the new text's entry: the text is set again).
    let entries: Vec<_> = if redo { Vec::new() } else { (0..count).map_while(|_| take_entry(s, key)).collect() };
    let popped = !entries.is_empty();
    let fold_before = s.typed_layer;
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let damage = target_damage(
        &current,
        if redo { st.type_steps.forward.last().map(|u| &u.doc) } else { st.type_steps.back.get(back - count).map(|change| &change.doc) },
    );
    let steps = &mut st.type_steps;
    let (target, target_fold, redone) = if redo {
        match steps.forward.pop() {
            Some(u) => {
                let fold = u.fold;
                let entries = u.entries;
                steps.back.extend(u.changes);
                (Some(u.doc), fold, entries)
            }
            None => (None, None, Vec::new()),
        }
    } else {
        let taken: Vec<Change> = steps.back.drain(back - count..).collect();
        let first = taken.first().map(|change| (change.doc.clone(), change.fold));
        let fold = first.as_ref().and_then(|(_, fold)| *fold);
        steps.forward.push(Undone { doc: current.clone(), fold: fold_before, changes: taken, entries: entries.clone() });
        (first.map(|(doc, _)| doc), fold, Vec::new())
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
    let folded = if redo { fold_before } else { target_fold };
    s.typed_layer = folded;
    if redone.is_empty() && !popped {
        refold_text(s, key, folded);
    }
    // The last change's entry was taken out first: it goes back last, to where it was.
    for (at, entry) in redone.into_iter().rev() {
        let at = at.min(s.journal.len());
        s.journal.insert(at, entry);
        shift_folded(s, at, true);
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
        params: r#"{"session":str (the open type editing session's coalesce key, "type-…"),"direction":"back|forward"="back","typing":bool=false (join consecutive typing changes into one step)} → {"stepped":bool,"back":n,"forward":n} (Undo or Redo inside the session: its changes stay one history state; nothing to take: "stepped" false)"#,
        enabled: crate::commands::has_doc,
        journal: false,
        run: edit_step,
    }]
}

#[cfg(test)]
#[path = "type_edit_steps_tests.rs"]
mod tests;
