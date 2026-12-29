//! The latest export of a document. The question about unsaved changes names it, so work that is kept as exported
//! files is not asked about as if nothing had been written.

use std::sync::{Arc, Weak};

use photocraft_doc::{DocId, Document};

use crate::file_cmds::same_file;
use crate::{DocState, Session};

/// The file the latest export of the whole document wrote.
#[derive(Clone, Debug)]
pub(crate) struct Exported {
    path: String,
    /// The document as it was exported. Weak, so that an export keeps no pixels in memory: the history holds this
    /// state for as long as Undo can reach it, and after that the document can't come back to it.
    doc: Weak<Document>,
}

// Only `DocState::last_export` reads it, when a question opens or is listed. No view caches the answer.
impl craft_tracked::PlainData for Exported {}

impl DocState {
    /// The file the latest export of the whole document since its last save wrote, and whether the document is still as
    /// exported. A selection is no change, and Undo back to the exported state takes a change back.
    pub fn last_export(&self) -> Option<(&str, bool)> {
        let exported = self.exported.as_ref()?;
        let unchanged = exported.doc.upgrade().is_some_and(|doc| Arc::ptr_eq(&doc, self.doc()) || crate::damage::selection_only_change(&doc, self.doc()));
        Some((&exported.path, unchanged))
    }
}

impl Session {
    /// Completes an export of a whole document, as it was in `written`, to `path`. The document stays as unsaved as it
    /// was. Callers finish the write first, and don't call this for a part of the document (layers, an artboard,
    /// slices) or for a file the user didn't ask to keep.
    pub fn exported_to(&mut self, written: &Arc<Document>, path: &str) {
        // The file no longer holds what another document exported there.
        let replaced: Vec<DocId> = self
            .documents()
            .iter()
            .filter(|st| st.doc.id != written.id && st.exported.as_ref().is_some_and(|other| same_file(&other.path, path)))
            .map(|st| st.doc.id)
            .collect();
        for id in replaced {
            if let Some(st) = self.document_mut(id) {
                st.exported = None;
            }
        }
        if let Some(st) = self.document_mut(written.id) {
            st.exported = Some(Exported { path: path.to_owned(), doc: Arc::downgrade(written) });
        }
    }
}

#[cfg(test)]
#[path = "exported_tests.rs"]
mod tests;
