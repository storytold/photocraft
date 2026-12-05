//! Commit-time pixel notifications for observers such as the timelapse recorder.
//!
//! The observer is opt-in. While enabled, every command that advances the active document's
//! `pixel_revision` leaves the committed document snapshot on the session, in commit order, so an
//! observer sees accelerated multi-step actions that finish between two UI passes. State is kept
//! on the session, so a scratch session (`Session::new()` inside an export) never observes itself.

use std::sync::Arc;

use photocraft_doc::{DocId, Document};

use crate::Session;

/// One committed pixel state.
#[derive(Clone)]
pub struct PixelCommit {
    pub doc: DocId,
    pub revision: u64,
    pub pixel_revision: u64,
    pub document: Arc<Document>,
}

impl Session {
    /// Start or stop watching committed pixel states. Enabling seeds the current state so the next
    /// selection, rename, or guide edit is not mistaken for a pixel commit.
    pub fn set_pixel_commits_enabled(&mut self, enabled: bool) {
        if self.pixel_commits_enabled == enabled {
            return;
        }
        self.pixel_commits_enabled = enabled;
        self.pixel_commits.clear();
        if enabled {
            self.pixel_commits_last.clear();
            for st in &self.docs {
                let st = &**st;
                self.pixel_commits_last.insert(st.doc.id, st.pixel_revision);
            }
        }
    }

    /// Take the committed states observed since the last call, in commit order.
    pub fn take_pixel_commits(&mut self) -> Vec<PixelCommit> {
        self.pixel_commits.drain(..).collect()
    }
}

/// Record the active document after a command when its pixels moved.
pub(crate) fn record(session: &mut Session) {
    if !session.pixel_commits_enabled {
        return;
    }
    let Some((doc, revision, pixel_revision, document)) = session.active().map(|st| (st.doc.id, st.revision, st.pixel_revision, st.doc.clone())) else {
        return;
    };
    if session.pixel_commits_last.get(&doc).copied() == Some(pixel_revision) {
        return;
    }
    session.pixel_commits_last.insert(doc, pixel_revision);
    session.pixel_commits.push_back(PixelCommit { doc, revision, pixel_revision, document });
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::{ColorMode, SampleType};
    use photocraft_geom::Size;
    use serde_json::json;

    fn session() -> Session {
        let mut session = crate::session();
        session.add_document(Document::new("t", Size::new(8, 8), ColorMode::Rgb, SampleType::U8), None);
        session
    }

    #[test]
    fn accelerated_pixel_steps_are_recorded_in_order_and_non_pixel_edits_are_ignored() {
        let mut session = session();
        session.set_pixel_commits_enabled(true);
        session.execute("image.imageSize", json!({"width": 7, "height": 7})).unwrap();
        session.execute("image.imageSize", json!({"width": 6, "height": 6})).unwrap();
        session.execute("select.all", json!({})).unwrap();
        session.execute("image.imageSize", json!({"width": 5, "height": 5})).unwrap();
        let revisions: Vec<u64> = session.take_pixel_commits().iter().map(|commit| commit.pixel_revision).collect();
        assert_eq!(revisions.len(), 3, "three pixel changes, not the selection");
        assert!(revisions.windows(2).all(|pair| pair[0] < pair[1]), "commit order is preserved");
    }

    #[test]
    fn a_document_opened_while_observing_does_not_emit_on_a_selection() {
        let mut session = session();
        session.set_pixel_commits_enabled(true);
        session.add_document(Document::new("second", Size::new(8, 8), ColorMode::Rgb, SampleType::U8), None);
        session.execute("select.all", json!({})).unwrap();
        assert!(session.take_pixel_commits().is_empty(), "the opened document's baseline is seeded");
    }

    #[test]
    fn undo_and_redo_append_new_pixel_states() {
        let mut session = session();
        session.set_pixel_commits_enabled(true);
        session.execute("image.imageSize", json!({"width": 7, "height": 7})).unwrap();
        session.execute("edit.undo", json!({})).unwrap();
        session.execute("edit.redo", json!({})).unwrap();
        let revisions: Vec<u64> = session.take_pixel_commits().iter().map(|commit| commit.pixel_revision).collect();
        assert_eq!(revisions.len(), 3, "edit, undo and redo each append a state");
        assert!(revisions.windows(2).all(|pair| pair[0] < pair[1]), "append-only order is preserved");
    }

    #[test]
    fn a_scratch_session_never_emits_into_the_recording_session() {
        let mut recording = session();
        recording.set_pixel_commits_enabled(true);
        recording.execute("image.imageSize", json!({"width": 7, "height": 7})).unwrap();
        let mut scratch = session();
        scratch.execute("image.imageSize", json!({"width": 4, "height": 4})).unwrap();
        scratch.execute("layer.flattenImage", json!({})).unwrap();
        assert!(scratch.take_pixel_commits().is_empty(), "a fresh session is not observing");
        assert_eq!(recording.take_pixel_commits().len(), 1, "the recording session only sees its own edit");
    }
}
