//! #31119: With History States set to 1 the last step is still undoable: Ctrl+Z takes back that
//! one step, Undo is then greyed and Redo enabled, and the listed states stay the one current
//! state before and after the undo. Redo brings the step back.

use std::sync::Arc;

use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};

use crate::{History, LayerTarget};

fn base() -> Document {
    Document::with_background("h", Size::new(32, 32), ColorMode::Rgb, SampleType::U8, Color::WHITE)
}

/// Records a name change as `label` and leaves `cur` at the new state.
fn edit(h: &mut History, cur: &mut Arc<Document>, label: &str, name: &str) {
    let before = cur.clone();
    let mut doc = (**cur).clone();
    doc.name = name.into();
    *cur = Arc::new(doc);
    h.record(label, before, LayerTarget::default());
}

#[test]
fn at_limit_one_undo_takes_back_the_last_step_and_only_that_one() {
    let mut h = History::new(1);
    let mut cur = Arc::new(base());
    edit(&mut h, &mut cur, "Step 1", "F");
    edit(&mut h, &mut cur, "Step 2", "G");
    assert_eq!(h.entries(), ["Step 2"], "the panel lists the one current state");
    assert_eq!(h.past_len(), 0);
    assert!(h.can_undo(), "the last step can be undone at limit 1");
    assert!(!h.can_redo());
    assert_eq!(h.undo_label(), None, "no listed past row at limit 1");

    let (doc, _) = h.undo(cur.clone()).expect("Undo takes the last step back");
    assert_eq!(doc.name, "F", "only the last step came back");
    assert_eq!(h.entries(), ["Step 1"], "the panel still lists one state after Undo");
    assert_eq!(h.past_len(), 0, "the undone step is not listed");
    assert!(!h.can_undo(), "Undo is greyed: no second step goes further back");
    assert!(h.can_redo(), "Redo is enabled");
    assert_eq!(h.redo_label(), Some("Step 2"));
    assert!(h.undo(doc.clone()).is_none(), "a second Undo changes nothing");
    assert_eq!(doc.name, "F");

    // Redo brings the step back, and Undo takes it back again.
    let (redone, _) = h.redo(doc).expect("Redo brings the step back");
    assert_eq!(redone.name, "G");
    assert_eq!(h.entries(), ["Step 2"]);
    assert_eq!(h.past_len(), 0);
    assert!(!h.can_redo());
    assert!(h.can_undo());
    let (back, _) = h.undo(redone).expect("the step is undoable again");
    assert_eq!(back.name, "F");
    assert_eq!(h.entries(), ["Step 1"]);

    // Undoing at limit 1 reaches the state the document opened with, no further.
    let mut h = History::new(1);
    let mut cur2 = Arc::new(base());
    let opened = cur2.clone();
    edit(&mut h, &mut cur2, "Step 1", "F");
    let (doc2, _) = h.undo(cur2).expect("the first step is undoable");
    assert_eq!(doc2.as_ref(), opened.as_ref());
    assert!(!h.can_undo());
    assert!(h.can_redo());
    assert_eq!(h.entries(), ["Open"]);
}

#[test]
fn limit_one_drops_the_undone_step_when_a_new_step_is_recorded() {
    let mut h = History::new(1);
    let mut cur = Arc::new(base());
    edit(&mut h, &mut cur, "Step 1", "F");
    edit(&mut h, &mut cur, "Step 2", "G");
    let (doc, _) = h.undo(cur).expect("Undo takes Step 2 back");
    assert_eq!(doc.name, "F");
    assert!(h.can_redo());

    // A new step replaces the undone one, as "only that one" means: Redo is gone, the new step
    // is the one Undo takes back.
    let mut cur2 = doc;
    edit(&mut h, &mut cur2, "Step 3", "H");
    assert_eq!(h.entries(), ["Step 3"]);
    assert_eq!(h.past_len(), 0);
    assert!(!h.can_redo(), "the undone step was discarded");
    assert!(h.can_undo());
    let (doc, _) = h.undo(cur2).expect("the new step is undoable");
    assert_eq!(doc.name, "F");
    assert_eq!(h.entries(), ["Step 1"]);
    assert!(!h.can_undo(), "the earlier state is not undoable at limit 1");
}

#[test]
fn limits_of_two_and_more_keep_their_listed_states() {
    let mut h = History::new(2);
    let mut cur = Arc::new(base());
    edit(&mut h, &mut cur, "Step 1", "1");
    edit(&mut h, &mut cur, "Step 2", "2");
    assert_eq!(h.entries(), ["Step 1", "Step 2"]);
    assert_eq!(h.past_len(), 1);
    // Two steps recorded at limit 2 keep one listed past state (Step 1); Undo takes only Step 2
    // back and lists Step 1 as today, with no hidden state (the old limit behaviour is unchanged).
    let (doc, _) = h.undo(cur).expect("Step 2 undoes");
    assert_eq!(doc.name, "1");
    assert_eq!(h.entries(), ["Step 1"], "today's list: past states then the current one");
    assert_eq!(h.past_len(), 0);
    assert_eq!(h.redo_labels().collect::<Vec<_>>(), ["Step 2"]);
    assert!(!h.can_undo(), "the older state was evicted as before");
    let (doc, _) = h.redo(doc).expect("Step 2 redoes");
    assert_eq!(doc.name, "2");
    assert_eq!(h.entries(), ["Step 1", "Step 2"]);
    assert_eq!(h.past_len(), 1);
}
