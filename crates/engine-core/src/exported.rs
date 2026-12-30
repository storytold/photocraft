//! The latest export of a document. The question about unsaved changes names it, so work that is kept as exported
//! files is not asked about as if nothing had been written.

use std::path::PathBuf;
use std::sync::{Arc, Weak};

use photocraft_doc::Document;

use crate::{DocState, Session};

/// The file the latest export of the whole picture wrote.
#[derive(Clone, Debug)]
pub(crate) struct Exported {
    path: String,
    /// `path` with its links resolved, looked up when it was just written: a later write elsewhere must not wait for a
    /// share that went offline since (#32920).
    file: Option<PathBuf>,
    /// The document as it was exported. Weak, so that an export keeps no pixels in memory: it follows the document over
    /// steps that are no edit ([`DocState::keeps_clean`], [`DocState::without_edit`]), and the history holds it for as
    /// long as Undo can reach it.
    doc: Weak<Document>,
}

// Only `DocState::last_export` reads it, when a question opens or is listed. No view caches the answer.
impl craft_tracked::PlainData for Exported {}

impl Exported {
    pub(crate) fn is_of(&self, doc: &Document) -> bool {
        std::ptr::eq(self.doc.as_ptr(), doc)
    }
}

impl DocState {
    /// The file the latest export of the whole picture since the document's last save wrote, and whether the document is
    /// still as exported. A selection is no change, Undo back to the exported state takes a change back, and selected
    /// pixels that were moved and not dropped yet are one. An edit open in the shell is the shell's to add.
    pub fn last_export(&self) -> Option<(&str, bool)> {
        let exported = self.exported.as_ref()?;
        let unmoved = crate::float_cmds::floating(self).is_none_or(|piece| piece.offset == (0, 0));
        let same = |doc: Arc<Document>| Arc::ptr_eq(&doc, self.doc()) || crate::damage::selection_only_change(&doc, self.doc());
        Some((&exported.path, unmoved && exported.doc.upgrade().is_some_and(same)))
    }

    /// Whether the document is, to the allocation, the one that was exported.
    pub(crate) fn is_exported(&self, doc: &Document) -> bool {
        self.exported.as_ref().is_some_and(|exported| exported.is_of(doc))
    }

    /// The current document counts as the exported one: only a step that is no edit lies between them.
    pub(crate) fn follow_export(&mut self) {
        let doc = Arc::downgrade(self.doc());
        if let Some(exported) = &mut self.exported {
            exported.doc = doc;
        }
    }

    /// Runs `change` on the document in place, for something that is no edit and takes no history step (a group closed
    /// in the Layers panel), so that an export stays current over it.
    pub(crate) fn without_edit<R>(&mut self, change: impl FnOnce(&mut Arc<Document>) -> R) -> R {
        let exported = self.is_exported(self.doc());
        let result = change(self.doc_mut());
        if exported {
            self.follow_export();
        }
        result
    }
}

impl Session {
    /// Completes an export of the whole picture of a document, as it was in `written`, to `path`. The document stays as
    /// unsaved as it was. Callers finish the write first, and don't call this for a part of the picture (layers, an
    /// artboard, slices, a crop) or for a file the user didn't ask to keep.
    pub fn exported_to(&mut self, written: &Arc<Document>, path: &str) {
        self.file_replaced(path);
        if let Some(st) = self.document_mut(written.id) {
            st.exported = Some(Exported { path: path.to_owned(), file: resolved(path), doc: Arc::downgrade(written) });
        }
    }

    /// Something else was written to `path`: the file no longer holds what any open document was exported to it as.
    pub fn file_replaced(&mut self, path: &str) {
        if self.docs.iter().all(|st| st.exported.is_none()) {
            return;
        }
        let file = resolved(path);
        for st in &mut self.docs {
            if st.exported.as_ref().is_some_and(|exported| exported.path == path || (file.is_some() && exported.file == file)) {
                st.exported = None;
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn resolved(path: &str) -> Option<PathBuf> {
    crate::file_cmds::destination_identity(std::path::Path::new(path))
}

#[cfg(target_arch = "wasm32")]
fn resolved(_: &str) -> Option<PathBuf> {
    None
}

#[cfg(test)]
#[path = "exported_tests.rs"]
mod tests;
