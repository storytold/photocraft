//! Last Filter on a type layer rasterizes and filters it as one history step (#30213).

use std::sync::Arc;

use photocraft_doc::{DocId, Document, LayerId};

use crate::Session;
use crate::actions_cmds::ActionsExt;
use crate::doc_state::DocState;

/// How the keys of such steps start.
pub(crate) const KEY: &str = "rasterize-and-filter:";

/// The key the rasterizing and the filter share, `state` being the document before both: a run of its own each time.
pub(super) fn key(state: &DocState) -> String {
    format!("{KEY}{:?}:{}", state.doc.id, state.revision)
}

/// What a filter running as a job brings back when it is not applied.
pub(crate) struct Unrasterize {
    /// The document before the type layer was rasterized.
    pub before: DocState,
    /// The document the job runs on.
    pub rasterized: Arc<Document>,
    /// The history's current state id right after the rasterizing: a step recorded since (a Color Sampler edit
    /// shares the document) moved it.
    pub history_state: u64,
    /// Where the journal has the rasterizing.
    pub journal: usize,
    pub typed_layer: Option<(DocId, LayerId)>,
    /// The action being recorded and whether it was automation's.
    pub provenance: Option<(usize, bool)>,
    /// The revision of the actions list once the rasterizing was recorded: a later one means the list was edited since.
    pub list_revision: u64,
}

impl Unrasterize {
    /// Takes the rasterizing back, unless the document was closed or changed meanwhile (a step was recorded, even one
    /// that leaves the document as it is), or the recorded action took the
    /// rasterizing in (an edit of its steps or Stop did, and the action can't give a step back). The view and the layer
    /// selection stay as they are now: the user could change them while the job ran.
    pub fn restore(&self, s: &mut Session) {
        if self.provenance.is_some() && !s.recording.target.is_some_and(|(start, _)| start <= self.journal) {
            return;
        }
        let Some(st) = s.docs.iter_mut().find(|st| Arc::ptr_eq(&st.doc, &self.rasterized)) else { return };
        // A history step recorded meanwhile can't be told from the document: it would go with the history taken back, or,
        // when the history was purged (from another document), keep the rasterized layer in its snapshot. A purge leaves
        // the current state's id as it is, so a moved id is a step recorded since.
        let purged = st.history.was_purged_since(&self.before.history);
        if st.history.current_id() != self.history_state {
            return;
        }
        let damage = crate::damage::step_damage(&self.before.doc, &st.doc);
        // States purged while the job ran stay purged.
        if !purged {
            let mut history = self.before.history.clone();
            // The window saw the state taken back: its id names no other one.
            history.reserve_ids_from(&st.history);
            history.keep_watch_from(&st.history);
            history.max_states = st.history.max_states;
            history.max_bytes = st.history.max_bytes;
            history.non_linear = st.history.non_linear;
            st.history = history;
            st.state_symmetry = self.before.state_symmetry.clone();
            st.resample_scale = self.before.resample_scale;
            st.state_resample_scale = self.before.state_resample_scale.clone();
            st.coalesce = self.before.coalesce.clone();
            st.type_steps = self.before.type_steps.clone();
        }
        st.history.set_current_label(self.before.history.current_label());
        *st.doc_mut() = self.before.doc.clone();
        if (st.history.max_states, st.history.max_bytes) != (self.before.history.max_states, self.before.history.max_bytes) {
            st.trim_history();
        }
        // A save made meanwhile wrote the rasterized layer.
        let clean = !self.before.is_dirty() && st.saved_revision == self.before.saved_revision;
        st.finish_history_move(false, clean, damage);
        st.pixel_revision += 1;
        if s.journal.get(self.journal).is_none_or(|(id, _)| id != "layer.rasterize.type") {
            return;
        }
        s.journal.remove(self.journal);
        s.journal_entry_removed(self.journal);
        // Nothing else was journaled since: the typing and the recording go on where they were.
        if s.journal.len() == self.journal {
            s.typed_layer = self.typed_layer;
            // Only while the action is as the rasterizing left it: an edit of it meanwhile may have marked it for its own sake.
            let unedited = s.actions().list.revision() == self.list_revision;
            if let Some((index, automation)) = self.provenance.filter(|(index, _)| unedited && s.recording.target.is_some_and(|(_, at)| at == *index)) {
                let _ = s.actions_mut().list.set_automation(index, automation);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn restore_preserves_resample_scale_and_state_scales() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        s.execute("image.imageSize", json!({"percent": 200})).unwrap();
        let before = s.active().unwrap().clone();
        assert_eq!(before.resample_scale, [2.0, 0.0, 0.0, 2.0]);
        assert!(!before.state_resample_scale.is_empty());

        // Simulate a rasterize step recorded for a Last Filter job, followed by losing scale state.
        s.execute("layer.new.layer", json!({})).unwrap();
        let st = s.active_mut().unwrap();
        let rasterized = st.doc.clone();
        let history_state = st.history.current_id();
        st.resample_scale = crate::doc_state::IDENTITY_SCALE_MATRIX;
        st.state_resample_scale.clear();

        let unrasterize =
            Unrasterize { before: before.clone(), rasterized, history_state, journal: s.journal.len(), typed_layer: None, provenance: None, list_revision: 0 };
        unrasterize.restore(&mut s);

        let after = s.active().unwrap();
        assert_eq!(after.resample_scale, before.resample_scale);
        assert_eq!(after.state_resample_scale, before.state_resample_scale);
    }
}
