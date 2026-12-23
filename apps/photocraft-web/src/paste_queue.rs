//! Match browser paste provenance to the events delivered in one input frame.
use std::collections::VecDeque;

#[derive(Default)]
pub(crate) struct PasteQueue {
    marker: Option<String>,
    pending: VecDeque<bool>,
    current: VecDeque<bool>,
}

impl PasteQueue {
    pub(crate) fn copied(&mut self, marker: Option<String>) {
        self.marker = marker;
        self.pending.clear();
        self.current.clear();
    }

    pub(crate) fn captured(&mut self, marker: Option<&str>) {
        self.pending.push_back(marker.is_some() && marker == self.marker.as_deref());
    }

    pub(crate) fn begin_frame(&mut self, pastes: usize) {
        // Other controls can consume pastes. Never carry their evidence into another
        // frame or guess which event was dropped if the two counts disagree.
        self.current.clear();
        if self.pending.len() == pastes {
            std::mem::swap(&mut self.pending, &mut self.current);
        } else {
            self.pending.clear();
        }
    }

    pub(crate) fn owns_paste(&mut self) -> bool {
        self.current.pop_front().unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::PasteQueue;

    #[test]
    fn ownership_follows_each_paste_in_delivery_order() {
        let mut q = PasteQueue::default();
        q.copied(Some("ours".into()));
        for marker in [Some("ours"), Some("ours"), None, Some("other")] {
            q.captured(marker);
        }
        q.begin_frame(4);
        assert!(q.owns_paste());
        assert!(q.owns_paste());
        assert!(!q.owns_paste());
        assert!(!q.owns_paste());
    }

    #[test]
    fn unmatched_or_unconsumed_evidence_cannot_authorize_a_later_paste() {
        let mut q = PasteQueue::default();
        q.copied(Some("ours".into()));
        q.captured(Some("ours"));
        q.begin_frame(1);
        q.captured(None);
        q.begin_frame(1);
        assert!(!q.owns_paste());
        q.captured(Some("ours"));
        q.begin_frame(2);
        assert!(!q.owns_paste());
        q.captured(Some("ours"));
        q.begin_frame(1);
        q.copied(None);
        assert!(!q.owns_paste());
    }
}
