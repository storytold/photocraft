//! Undo and Redo inside an open type editing session (#16374).
//!
//! The session's typing, deletions and character keys coalesce into one history state (#17904),
//! so a plain Undo took the whole session back, and a new text with it. While the session is open,
//! the reference application's Undo takes back its last change and leaves the text being edited;
//! Redo puts it back. [`TypeSteps`] keeps the document before each change that joined the
//! session's state, and `type.editStep` steps through them. The session still ends as one state.
//! Changes that belong together (Ctrl+Backspace pressed several times, #28597) join into one step.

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

/// A step [`TypeSteps`] can take back: one change, or several joined ones.
#[derive(Clone, Debug)]
struct Step {
    /// The document before the step.
    doc: Arc<Document>,
    /// The folding layer before the step.
    fold: Fold,
    /// How many changes the step holds.
    changes: usize,
}

/// A step [`TypeSteps`] stepped back from.
#[derive(Clone, Debug)]
struct Undone {
    /// The document with the step's changes.
    doc: Arc<Document>,
    /// The journal entries the changes wrote and where each was when it was taken out, the last one first.
    entries: Vec<(usize, Entry)>,
    /// The folding layer with the step's changes.
    fold: Fold,
    /// How many changes the step holds.
    changes: usize,
}

/// The changes of the type session whose state is the latest one, oldest first.
#[derive(Clone, Debug, Default, craft_ui_macros::PlainData)]
pub struct TypeSteps {
    /// The session's coalesce key; `None` when no type session owns the latest state.
    key: Option<String>,
    /// Whether `back` starts right after the session's first change, which made its state.
    from_first: bool,
    /// The steps to take back, the latest one last.
    #[plain_data(assume = "documents and layer ids: plain data")]
    back: Vec<Step>,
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
    /// change is kept as a step, at most `limit` of them and the latest one, which may still join
    /// the step before it; any other edit forgets the session's changes.
    pub(crate) fn note(&mut self, key: Option<&str>, coalesced: bool, before: &Arc<Document>, fold: Fold, limit: usize) {
        let Some(key) = key.filter(|k| k.starts_with(SESSION_PREFIX)) else {
            *self = Self::default();
            return;
        };
        if !coalesced || self.key.as_deref() != Some(key) {
            *self = Self { key: Some(key.to_string()), from_first: !coalesced, ..Self::default() };
            if !coalesced {
                return;
            }
        }
        self.back.push(Step { doc: before.clone(), fold, changes: 1 });
        self.forward.clear();
        let extra = self.back.len().saturating_sub(limit.max(1).saturating_add(1));
        if extra > 0 {
            self.back.drain(..extra);
            self.from_first = false;
        }
    }

    /// Whether the last step has a change before it to join: another step's, or the session's first.
    fn can_join(&self) -> bool {
        self.back.len() > 1 || (self.back.len() == 1 && self.from_first)
    }

    /// The last step's changes join the step before it, or the session's first change, which the
    /// history takes back.
    fn join(&mut self) {
        if let Some(last) = self.back.pop()
            && let Some(step) = self.back.last_mut()
        {
            step.changes += last.changes;
        }
    }

    /// How many steps back and forward session `key` can take while its state is the latest one
    /// (`latest` is the document's coalesce key).
    pub fn available(&self, key: &str, latest: Option<&str>) -> (usize, usize) {
        if self.key.as_deref() == Some(key) && latest == Some(key) { (self.back.len(), self.forward.len()) } else { (0, 0) }
    }

    /// Whether a change the session stepped back from gives text layer `layer` another text than
    /// it has in `current`: typing was taken back, and not only a style or an antialiasing change.
    pub fn forward_sets_text(&self, current: &Document, layer: LayerId) -> bool {
        let now = text_of(current, layer);
        now.is_some() && self.forward.iter().any(|u| text_of(&u.doc, layer).is_some_and(|t| Some(t) != now))
    }

    /// The session's keystrokes folded into the journal entry at `at`.
    pub(crate) fn folded_into(&mut self, at: usize) {
        self.folded = Some(at);
    }

    /// The documents the steps hold, which count against the history's memory budget.
    pub(crate) fn documents(&self) -> impl Iterator<Item = &Arc<Document>> {
        self.back.iter().map(|step| &step.doc).chain(self.forward.iter().map(|u| &u.doc))
    }

    /// Swaps each document `replacement` gives another for, as [`photocraft_ops::History::replace_documents`] does.
    pub(crate) fn replace_documents(&mut self, replacement: impl Fn(&Arc<Document>) -> Option<Arc<Document>>) {
        for doc in self.back.iter_mut().map(|step| &mut step.doc).chain(self.forward.iter_mut().map(|u| &mut u.doc)) {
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

/// The text of text layer `layer` in `doc`.
fn text_of(doc: &Document, layer: LayerId) -> Option<&str> {
    match &doc.layer(layer)?.content {
        photocraft_doc::LayerContent::Text(t) => Some(t.text.as_str()),
        _ => None,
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
    session_entry_before(s, key, s.journal.len())
}

/// [`session_entry`] among the entries before the one at `end`.
fn session_entry_before(s: &Session, key: &str, end: usize) -> Option<usize> {
    let start = s.recording.target.map_or(0, |(start, _)| start);
    let folded = s.active().and_then(|st| st.type_steps.folded);
    (start..end).rev().find(|&i| of_session(&s.journal[i].1, key) || folded == Some(i))
}

/// Keep every document's folded entry, and the journal ranges of the recorded script files, pointing at what they did
/// after the journal entry at `at` went out (`inserted` false) or came in.
fn shift_marks(s: &mut Session, at: usize, inserted: bool) {
    for (start, end) in &mut s.recording.script_files {
        if inserted {
            if *start >= at {
                *start += 1;
            }
            if let Some(end) = end.as_mut().filter(|end| **end > at) {
                *end += 1;
            }
        } else {
            if *start > at {
                *start -= 1;
            }
            if let Some(end) = end.as_mut().filter(|end| **end > at) {
                *end -= 1;
            }
        }
    }
    shift_folded(s, at, inserted);
}

/// Keep every document's folded entry pointing at it after the journal entry at `at` went out
/// (`inserted` false) or came in, and what a running job would bring back (`filters::one_step`) right too.
pub(crate) fn shift_folded(s: &mut Session, at: usize, inserted: bool) {
    let shift = |position: &mut usize| {
        if inserted && *position >= at {
            *position += 1;
        } else if !inserted && *position > at {
            *position -= 1;
        }
    };
    for st in &mut s.docs {
        if let Some(folded) = &mut st.type_steps.folded {
            shift(folded);
        }
    }
    for kept in s.kept_type_layers() {
        shift(&mut kept.journal);
        if let Some(folded) = &mut kept.before.type_steps.folded {
            shift(folded);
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
    shift_marks(s, at, false);
    Some((at, entry))
}

/// Forget every document's type editing steps: a recording starts, or takes what it has so far,
/// after them, so taking one back would change the text with nothing in the recording to say so.
pub(crate) fn forget(s: &mut Session) {
    for st in &mut s.docs {
        st.type_steps = TypeSteps::default();
    }
}

/// The coalesce key of journal params `p`.
fn coalesce_key(p: &Value) -> Option<&str> {
    p.get("coalesce").and_then(Value::as_str)
}

/// The Type tool took session `key`'s edit of the existing text layer `layer` back whole, with the discard's own History
/// steps journaled from `mark` on (#33088). A recording keeps no trace of the edit, also one started in the middle of
/// it, which would otherwise play a step back without the change it takes back: the edit's entries leave the journal,
/// and so do the History steps from its first entry on, the user's own and the discard's. The new text's entry that the
/// edit's keystrokes folded into (made by an earlier session) gets back the text the layer has again. Entries from before
/// the recording started stay where they are. When the recording already took part of the edit into its action (a step
/// was changed in the Actions panel during the edit), everything stays, so the action takes that part back too; of the
/// discard's steps back only those for states the action holds stay, not those for states from before the recording.
pub fn drop_discarded(s: &mut Session, key: &str, layer: LayerId, mark: usize) {
    let pressed = format!("{key}-");
    let of_edit = |p: &Value| of_session(p, key) || coalesce_key(p).is_some_and(|k| k.starts_with(&pressed));
    let (start, began) = s.recording.target.map_or((0, 0), |(start, _)| (start, s.recording.began));
    let taken = s.journal.get(began..start).and_then(|taken| taken.iter().find(|(_, p)| of_edit(p)));
    if let Some((_, first)) = taken {
        // The states the edit made before the recording began are not in the action: their steps back would take back
        // states it never made. A state that goes on across the beginning (the same key) is partly in it.
        let before = &s.journal[..began.min(s.journal.len())];
        let keys = before.iter().filter(|(_, p)| of_edit(p)).filter_map(|(_, p)| coalesce_key(p));
        let mut last = None;
        let mut unrecorded = 0;
        for k in keys {
            unrecorded += usize::from(last != Some(k));
            last = Some(k);
        }
        unrecorded -= usize::from(last.is_some() && last == coalesce_key(first));
        for at in (mark..s.journal.len()).rev() {
            if unrecorded == 0 {
                break;
            }
            if s.journal[at].0 == "history.stepBackward" {
                s.journal.remove(at);
                shift_marks(s, at, false);
                unrecorded -= 1;
            }
        }
        return;
    }
    let first = s.journal.iter().position(|(_, p)| of_edit(p));
    let from = first.map_or(mark, |first| first.max(start));
    if let Some(at) = s.active().and_then(|st| st.type_steps.folded).filter(|&at| at >= start && s.journal.get(at).is_some_and(|(_, p)| !of_edit(p))) {
        let text = s.active().and_then(|st| st.doc.layer(layer)).and_then(|l| match &l.content {
            photocraft_doc::LayerContent::Text(t) => Some(t.text.clone()),
            _ => None,
        });
        if let (Some(text), Some(fields)) = (text, s.journal[at].1.as_object_mut()) {
            fields.insert("text".into(), Value::String(text));
        }
    }
    for at in (from..s.journal.len()).rev() {
        let (id, p) = &s.journal[at];
        if of_edit(p) || matches!(id.as_str(), "history.stepBackward" | "history.stepForward") {
            s.journal.remove(at);
            shift_marks(s, at, false);
        }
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

/// Join session `key`'s last change to the step before it, so one step takes both back. Nothing
/// when no change is kept before it, or when one of the two folded into the new text's entry and the
/// other has its own: the journal could not follow such a step.
fn join_step(s: &mut Session, key: &str) -> Result<Value> {
    let folded = |at: usize| s.journal[at].0 == "type.create";
    let alike = session_entry(s, key).is_some_and(|last| folded(last) || session_entry_before(s, key, last).is_some_and(|before| !folded(before)));
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let (back, forward) = st.type_steps.available(key, st.coalesce.as_deref());
    let joined = alike && back > 0 && forward == 0 && st.type_steps.can_join();
    if joined {
        st.type_steps.join();
    }
    // As a refused step answers: what session `key` can take, so another session's steps do not show. A join removes
    // exactly one step, and `joined` needs `back > 0`.
    let back = if joined { back - 1 } else { back };
    Ok(json!({"stepped": false, "joined": joined, "back": back, "forward": forward}))
}

fn edit_step(s: &mut Session, p: &Value) -> Result<Value> {
    let key = p.get("session").and_then(Value::as_str).ok_or_else(|| bad("session must be the editing session's coalesce key"))?;
    let redo = match p.get("direction").and_then(Value::as_str) {
        Some("back") | None => false,
        Some("forward") => true,
        Some("join") => return join_step(s, key),
        Some(other) => return Err(bad(format!("direction must be back, forward or join, not {other}"))),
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
    // The journal, and with it a recording, follows the step: its changes' entries go out with it
    // and come back with it (a keystroke folded into the new text's entry: the text is set again).
    let changes = if redo { 0 } else { st.type_steps.back.last().map_or(0, |step| step.changes) };
    let entries: Vec<_> = (0..changes).map_while(|_| take_entry(s, key)).collect();
    let popped = !entries.is_empty();
    let fold_before = s.typed_layer;
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let current = st.doc.clone();
    let damage = target_damage(&current, if redo { st.type_steps.forward.last().map(|u| &u.doc) } else { st.type_steps.back.last().map(|step| &step.doc) });
    let steps = &mut st.type_steps;
    let (target, redone, fold) = if redo {
        steps.forward.pop().map_or((None, Vec::new(), None), |u| {
            steps.back.push(Step { doc: current.clone(), fold: fold_before, changes: u.changes });
            (Some(u.doc), u.entries, u.fold)
        })
    } else {
        steps.back.pop().map_or((None, Vec::new(), None), |step| {
            steps.forward.push(Undone { doc: current.clone(), entries, fold: fold_before, changes: step.changes });
            (Some(step.doc), Vec::new(), step.fold)
        })
    };
    let Some(mut target) = target else { return Err(EngineError::Other("the editing session has no step to take".into())) };
    let (back, forward) = (steps.back.len(), steps.forward.len());
    // Save As changes the file's name outside history; a step keeps it, as Undo does.
    // The non-history artboard canvas options are preserved the same way (#30865).
    if target.name != current.name {
        Arc::make_mut(&mut target).name.clone_from(&current.name);
    }
    if target.artboard_auto_size_canvas != current.artboard_auto_size_canvas {
        Arc::make_mut(&mut target).artboard_auto_size_canvas = current.artboard_auto_size_canvas;
    }
    if target.artboard_shrinkwrap_on_save != current.artboard_shrinkwrap_on_save {
        Arc::make_mut(&mut target).artboard_shrinkwrap_on_save = current.artboard_shrinkwrap_on_save;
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
    if redone.is_empty() && !popped {
        refold_text(s, key, folded);
    }
    // The first change's entry was taken out last: it goes back first, to where it was.
    for (at, entry) in redone.into_iter().rev() {
        let at = at.min(s.journal.len());
        s.journal.insert(at, entry);
        shift_marks(s, at, true);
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
        params: r#"{"session":str (the open type editing session's coalesce key, "type-…"),"direction":"back|forward|join"="back"} → {"stepped":bool,"joined":bool?,"back":n,"forward":n} (Undo or Redo inside the session: its changes stay one history state; nothing to take: "stepped" false. join: the last change and the step before it become one step; none before it: "joined" false)"#,
        enabled: crate::commands::has_doc,
        journal: false,
        run: edit_step,
    }]
}

#[cfg(test)]
#[path = "type_edit_steps_tests.rs"]
mod tests;
