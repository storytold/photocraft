//! The session's journal of executed commands, and what the History Log needs to know about
//! each entry (#25931).

use crate::DocInstance;
use photocraft_doc::DocId;
use serde_json::Value;

/// Where an entry came from and whether the History Log has written it to the metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryInfo {
    /// The document the step ran in; `None` when the pusher did not say (the active document
    /// when the log reads it).
    pub doc: Option<DocId>,
    /// The opening of `doc` the step ran in ([`crate::Session::instance_of`]): an id that closed
    /// and opened again is another opening, and the step does not belong to it. `None` when the
    /// pusher did not say.
    pub opening: Option<DocInstance>,
    /// `false` for a step an automation request, a script, a played action or a batch ran: only
    /// steps the user made reach the documents' XMP History.
    pub interactive: bool,
    /// Whether the History Log has dealt with the entry already.
    pub logged: bool,
}

impl Default for EntryInfo {
    fn default() -> Self {
        Self { doc: None, opening: None, interactive: true, logged: false }
    }
}

/// The executed commands as `(id, params)`, each with its [`EntryInfo`]. Reads like a slice; the
/// changes that keep the two lists level are methods.
#[derive(Clone, Debug, Default)]
pub struct Journal {
    entries: Vec<(String, Value)>,
    info: Vec<EntryInfo>,
    /// Every entry before this one has been logged: [`Self::unlogged`] starts here.
    from: usize,
}

impl std::ops::Deref for Journal {
    type Target = [(String, Value)];
    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

/// Journals are equal when their entries are: the marks say what the log did with them.
impl PartialEq for Journal {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl Extend<(String, Value)> for Journal {
    fn extend<T: IntoIterator<Item = (String, Value)>>(&mut self, entries: T) {
        for entry in entries {
            self.push(entry);
        }
    }
}

impl IntoIterator for Journal {
    type Item = (String, Value);
    type IntoIter = std::vec::IntoIter<(String, Value)>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl<'a> IntoIterator for &'a Journal {
    type Item = &'a (String, Value);
    type IntoIter = std::slice::Iter<'a, (String, Value)>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}

impl Journal {
    /// Adds an entry no one attributed: the document active when it is read has it.
    pub fn push(&mut self, entry: (String, Value)) {
        self.push_as(entry, None, None, true);
    }

    /// Adds an entry that ran in `doc`, in its opening `opening`; `interactive` is `false` for a
    /// step automation, a script, a played action or a batch ran.
    pub fn push_as(&mut self, entry: (String, Value), doc: Option<DocId>, opening: Option<DocInstance>, interactive: bool) {
        self.entries.push(entry);
        self.info.push(EntryInfo { doc, opening, interactive, logged: false });
    }

    /// Puts an entry back at `at` (or at the end, when that is past it).
    pub fn insert(&mut self, at: usize, entry: (String, Value), doc: Option<DocId>, opening: Option<DocInstance>) {
        let at = at.min(self.entries.len());
        self.entries.insert(at, entry);
        self.info.insert(at, EntryInfo { doc, opening, ..EntryInfo::default() });
        self.from = self.from.min(at);
    }

    pub fn remove(&mut self, at: usize) -> (String, Value) {
        self.info.remove(at);
        if at < self.from {
            self.from -= 1;
        }
        self.entries.remove(at)
    }

    pub fn pop(&mut self) -> Option<(String, Value)> {
        self.info.pop();
        self.from = self.from.min(self.info.len());
        self.entries.pop()
    }

    pub fn truncate(&mut self, len: usize) {
        self.entries.truncate(len);
        self.info.truncate(len);
        self.from = self.from.min(len);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.info.clear();
        self.from = 0;
    }

    pub fn last_mut(&mut self) -> Option<&mut (String, Value)> {
        self.entries.last_mut()
    }

    pub fn get_mut(&mut self, at: usize) -> Option<&mut (String, Value)> {
        self.entries.get_mut(at)
    }

    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, (String, Value)> {
        self.entries.iter_mut()
    }

    /// What is known of each entry, level with the entries.
    pub fn info(&self) -> &[EntryInfo] {
        &self.info
    }

    /// Marks the entry at `at` as dealt with by the History Log.
    pub fn mark_logged(&mut self, at: usize) {
        if let Some(info) = self.info.get_mut(at) {
            info.logged = true;
        }
        while self.info.get(self.from).is_some_and(|info| info.logged) {
            self.from += 1;
        }
    }

    /// The places of the entries the History Log has not dealt with, in order. Entries taken out
    /// or put back anywhere, and pushed ones, are accounted for: each entry is asked once.
    pub fn unlogged(&self) -> Vec<usize> {
        (self.from..self.info.len()).filter(|&at| !self.info[at].logged).collect()
    }
}
