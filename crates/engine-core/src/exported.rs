//! The latest export of a document. The question about unsaved changes names it, so work that is kept as exported
//! files is not asked about as if nothing had been written.

use std::path::{Path, PathBuf};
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
    /// The document as it was exported, and as it was after each step since that is no edit ([`DocState::follow_export`],
    /// [`DocState::without_edit`]), the latest state last: Undo can come back to any of them. Weak, so that an export
    /// keeps no pixels in memory: the history holds a state for as long as Undo can reach it.
    docs: Vec<Weak<Document>>,
}

// Only `DocState::last_export` reads it, when a question opens or is listed. No view caches the answer.
impl craft_tracked::PlainData for Exported {}

impl DocState {
    /// The file the latest export of the whole picture since the document's last save wrote, and whether the document is
    /// still as exported. A selection is no change, Undo back to the exported state takes a change back, and selected
    /// pixels that were moved and not dropped yet are one. An edit open in the shell is the shell's to add.
    pub fn last_export(&self) -> Option<(&str, bool)> {
        let exported = self.exported.as_ref()?;
        let unmoved = crate::float_cmds::floating(self).is_none_or(|piece| piece.offset == (0, 0));
        Some((&exported.path, unmoved && self.as_exported()))
    }

    /// Whether the document is in a state that counts as exported, or differs from the latest one at most in its
    /// selection.
    fn as_exported(&self) -> bool {
        let Some(exported) = &self.exported else { return false };
        exported.docs.iter().any(|doc| std::ptr::eq(doc.as_ptr(), Arc::as_ptr(self.doc())))
            || exported.docs.last().and_then(Weak::upgrade).is_some_and(|doc| crate::damage::selection_only_change(&doc, self.doc()))
    }

    /// After a step or a move in the history: an export the document is still the same as follows it, so that it
    /// stays current when the history drops the state that was exported.
    pub(crate) fn follow_export(&mut self) {
        if self.as_exported() {
            self.anchor_export();
        }
    }

    fn anchor_export(&mut self) {
        let doc = Arc::downgrade(self.doc());
        if let Some(exported) = &mut self.exported {
            exported.docs.retain(|state| state.strong_count() > 0 && !state.ptr_eq(&doc));
            exported.docs.push(doc);
        }
    }

    /// Runs `change` on the document in place, for something that is no edit and takes no history step (a group closed
    /// in the Layers panel), so that an export stays current over it.
    pub(crate) fn without_edit<R>(&mut self, change: impl FnOnce(&mut Arc<Document>) -> R) -> R {
        let exported = self.as_exported();
        let result = change(self.doc_mut());
        if exported {
            self.anchor_export();
        }
        result
    }
}

impl Session {
    /// Completes an export of the whole picture of a document, as it was in `written`, to `path`. The document stays as
    /// unsaved as it was. Callers finish the write first, and don't call this for a part of the picture (layers, an
    /// artboard, slices, a crop) or for a file the user didn't ask to keep.
    pub fn exported_to(&mut self, written: &Arc<Document>, path: &str) {
        let file = resolved(path);
        self.drop_exports_to(path, file.as_deref());
        if let Some(st) = self.document_mut(written.id) {
            st.exported = Some(Exported { path: path.to_owned(), file, docs: vec![Arc::downgrade(written)] });
        }
    }

    /// Something else was written to `path`: the file no longer holds what any open document was exported to it as.
    /// Callers don't wait for the write to succeed: one that fails can have replaced the file (its folder was not flushed).
    pub fn file_replaced(&mut self, path: &str) {
        if self.docs.iter().any(|st| st.exported.is_some()) {
            self.drop_exports_to(path, resolved(path).as_deref());
        }
    }

    /// [`Self::file_replaced`] for a file resolved earlier, such as a save's when it started: the disk is not asked.
    pub fn drop_exports_to(&mut self, path: &str, file: Option<&Path>) {
        for st in &mut self.docs {
            let to_it = |exported: &Exported| exported.path == path || exported.file.as_deref().zip(file).is_some_and(|(a, b)| may_be_one_file(a, b));
            if st.exported.as_ref().is_some_and(to_it) {
                st.exported = None;
            }
        }
    }
}

/// Whether two resolved paths can name one file. Names that differ only in case do where volumes commonly ignore it;
/// on one that doesn't, the question loses a file it could have named.
fn may_be_one_file(a: &Path, b: &Path) -> bool {
    a == b || (cfg!(any(target_os = "macos", windows)) && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase())
}

#[cfg(not(target_arch = "wasm32"))]
fn resolved(path: &str) -> Option<PathBuf> {
    crate::file_cmds::destination_identity(Path::new(path))
}

#[cfg(target_arch = "wasm32")]
fn resolved(_: &str) -> Option<PathBuf> {
    None
}

#[cfg(test)]
#[path = "exported_tests.rs"]
mod tests;
