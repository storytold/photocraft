//! #31119: With History States set to 1 the last step is still undoable: Ctrl+Z takes back that
//! one step, Undo is then greyed and Redo enabled, and the listed states stay the one current
//! state before and after the undo. Redo brings the step back.

use std::sync::Arc;

use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};

use crate::{History, LayerTarget, LegacyToggle};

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

#[test]
fn legacy_restore_keeps_the_pinned_past_row_listed_at_limit_one() {
    let mut h = History::new(1);
    let mut cur = Arc::new(base());
    let source = h.current_id();
    assert!(h.set_brush_source(0));
    edit(&mut h, &mut cur, "Edit", "edited");
    assert_eq!(h.legacy_toggle(), LegacyToggle::Hold);
    let (past, _) = h.hold_current(cur.clone()).expect("hold the listed edit");
    assert_eq!(h.current_id(), source);
    assert_eq!(h.legacy_toggle(), LegacyToggle::Restore);
    let (restored, _) = h.restore_held(past).expect("restore the listed edit");
    assert!(Arc::ptr_eq(&restored, &cur));
    assert_eq!(h.entries(), ["Open", "Edit"]);
    assert_eq!(h.row_id(0), Some(source));
    assert_eq!(h.brush_source(), Some(0));
}

#[test]
fn pinning_the_current_row_blocks_moves_that_would_hide_it() {
    let mut h = History::new(1);
    let mut cur = Arc::new(base());
    edit(&mut h, &mut cur, "Edit", "edited");
    let source = h.current_id();
    assert!(h.set_brush_source(0));
    assert!(!h.can_undo());
    assert_eq!(h.legacy_toggle(), LegacyToggle::Nothing);
    assert!(h.undo(cur.clone()).is_none());
    assert!(h.hold_current(cur.clone()).is_none());
    assert!(h.drop_current().is_none());
    assert_eq!(h.current_id(), source);
    assert_eq!(h.brush_source(), Some(0));

    h.reset_brush_source();
    let (past, _) = h.hold_current(cur.clone()).expect("hold the hidden edit after resetting the source");
    assert!(h.set_brush_source(0));
    assert_eq!(h.legacy_toggle(), LegacyToggle::Nothing);
    assert!(h.restore_held(past.clone()).is_none());
    assert_eq!(h.brush_source(), Some(0));
    h.reset_brush_source();
    let (cur, _) = h.restore_held(past).expect("restore the hidden edit after resetting the source");
    assert_eq!(h.entries(), ["Edit"]);

    let (past, _) = h.undo(cur).expect("undo the hidden edit");
    assert!(h.set_brush_source(0));
    assert!(!h.can_redo());
    assert_eq!(h.redo_label(), None);
    assert_eq!(h.legacy_toggle(), LegacyToggle::Nothing);
    assert!(h.redo(past.clone()).is_none());
    assert_eq!(h.brush_source(), Some(0));
    h.reset_brush_source();
    assert!(h.redo(past).is_some());
}

#[test]
fn rollback_restores_the_prior_hidden_undo_and_its_counted_tiles() {
    let mut h = History::new(1);
    h.max_bytes = usize::MAX;
    h.tiles = Some(Default::default());
    let opened = Arc::new(base());
    let opened_id = h.current_id();
    let first = Arc::new(base());
    let preview = Arc::new(base());
    h.record("Edit", opened.clone(), LayerTarget::default());
    let bytes = h.pixel_bytes(&first);
    assert!(h.unique_bytes(&first) > 0);

    for _ in 0..2 {
        h.record("Preview", first.clone(), LayerTarget::default());
        assert!(h.kept_ids().any(|id| id == opened_id));
        assert!(h.documents().any(|doc| Arc::ptr_eq(doc, &opened)));
        assert_eq!(h.pixel_bytes(&preview), bytes, "rollback-only tiles are outside the history budget");
        let (restored, _) = h.rollback().expect("cancel the preview");
        assert!(Arc::ptr_eq(&restored, &first));
        assert!(h.can_undo());
        assert_eq!(h.entries(), ["Edit"]);
        assert_eq!(h.pixel_bytes(&restored), bytes);
        assert!(h.rollback().is_none(), "the preview can only be cancelled once");
    }

    let (past, _) = h.undo(first).expect("Undo still takes the first edit back");
    assert!(Arc::ptr_eq(&opened, &past));
    assert!(!h.can_undo());
    assert_eq!(h.pixel_bytes(&past), bytes);
}

#[test]
fn failed_drop_current_preserves_hidden_redo_and_its_tiles() {
    let mut h = History::new(1);
    h.max_bytes = usize::MAX;
    h.tiles = Some(Default::default());
    let opened = Arc::new(base());
    let cur = Arc::new(base());
    h.record("Edit", opened, LayerTarget::default());
    let (past, _) = h.undo(cur.clone()).expect("Undo creates hidden Redo");
    let bytes = h.pixel_bytes(&past);

    assert!(h.drop_current().is_none());
    assert_eq!(h.redo_label(), Some("Edit"));
    assert_eq!(h.pixel_bytes(&past), bytes);
    let (restored, _) = h.redo(past).expect("still redoable after the failed deletion");
    assert!(Arc::ptr_eq(&restored, &cur));
    assert_eq!(h.pixel_bytes(&restored), bytes);
    h.clear();
    assert!(h.pixel_bytes(&restored) < bytes);
}

#[test]
fn hidden_states_count_toward_memory_while_clear_history_is_undoable() {
    for undone in [false, true] {
        let mut h = History::new(1);
        let mut hidden = Arc::new(base());
        let mut cur = Arc::new(base());
        h.record("Edit", hidden.clone(), LayerTarget::default());
        if undone {
            hidden = cur.clone();
            (cur, _) = h.undo(cur).expect("create hidden Redo");
        }
        let pixels = h.pixel_bytes(&cur);
        let unique = h.unique_bytes(&cur);
        assert!(unique > 0);
        assert!(h.clear_states());
        assert_eq!(h.pixel_bytes(&cur), pixels);
        assert_eq!(h.unique_bytes(&cur), unique);
        assert_eq!(h.unique_bytes_besides(&cur, &[]), unique);
        assert_eq!(h.extra_bytes(&cur, &[&hidden]), 0, "an extra document sharing the hidden tiles costs nothing");
        let (restored, _) = h.undo(cur.clone()).expect("undo Clear History");
        assert!(Arc::ptr_eq(&cur, &restored));
        assert_eq!(h.can_undo(), !undone);
        assert_eq!(h.can_redo(), undone);
        assert_eq!(h.pixel_bytes(&restored), pixels);
    }
}

#[test]
fn rebuilding_the_tile_counter_includes_hidden_states() {
    let mut h = History::new(3);
    let mut cur = Arc::new(base());
    edit(&mut h, &mut cur, "First", "first");
    edit(&mut h, &mut cur, "Second", "second");
    // Exercise the rebuild with listed and hidden states sharing tiles.
    let mut hidden = h.undo[0].clone();
    hidden.id = h.next_id;
    h.hidden_redo = Some(hidden);
    h.max_states = 1;
    h.max_bytes = usize::MAX;

    for cleared in [false, true] {
        let mut h = h.clone();
        if cleared {
            assert!(h.clear_states());
        }
        let bytes = h.pixel_bytes(&cur);
        assert_eq!(h.trim(&cur), 0);
        assert!(h.tiles.is_some());
        let removed = if cleared {
            let cleared = h.cleared.as_mut().expect("clear is undoable");
            History::take_counted_state(&mut cleared.hidden_redo, &mut h.tiles);
            cleared.undo.pop_front()
        } else {
            h.clear_redo();
            h.undo.pop_front()
        }
        .expect("remove one of the two listed states");
        h.tiles.as_mut().expect("the counter is still initialized").remove(&removed.doc);
        // The remaining listed state still owns the tile shared with the two removed states.
        assert_eq!(h.pixel_bytes(&cur), bytes);
        let other = base();
        let current_only = History::new(1).pixel_bytes(&other);
        assert_eq!(h.pixel_bytes(&other), current_only + bytes);
    }
}

#[test]
fn raising_the_limit_retires_hidden_history_in_every_slot() {
    let mut h = History::new(1);
    let mut cur = Arc::new(base());
    edit(&mut h, &mut cur, "First", "first");
    edit(&mut h, &mut cur, "Second", "second");

    let mut redo = h.clone();
    let (past, _) = redo.undo(cur.clone()).expect("create hidden Redo");
    let mut held = h.clone();
    held.hold_current(cur.clone()).expect("hold a hidden edit");
    let mut cleared_undo = h.clone();
    assert!(cleared_undo.clear_states());
    let mut cleared_redo = redo.clone();
    assert!(cleared_redo.clear_states());

    for (mut history, doc) in [(h.clone(), &cur), (redo, &past), (held, &past), (cleared_undo, &cur), (cleared_redo, &past)] {
        history.max_states = 2;
        assert_eq!(history.can_undo(), history.is_cleared());
        assert!(!history.can_redo());
        assert_eq!(history.redo_label(), None);
        assert_eq!(history.held_label(), None);
        history.trim(doc);
        history.max_states = 1;
        if history.is_cleared() {
            assert!(history.undo(doc.clone()).is_some());
        }
        assert_eq!(history.legacy_toggle(), LegacyToggle::Nothing);
        assert!(history.undo(doc.clone()).is_none());
        assert!(history.redo(doc.clone()).is_none());
        assert!(history.restore_held(doc.clone()).is_none());
    }

    h.max_states = 2;
    h.trim(&cur);
    h.max_states = 1;
    assert!(h.rollback().is_some(), "the latest record can still be cancelled");
    assert!(!h.can_undo(), "rollback cannot bring back a retired hidden state");
}

#[test]
fn at_limit_one_the_hidden_state_is_found_by_its_id_though_it_has_no_row() {
    let mut h = History::new(1);
    let mut cur = Arc::new(base());
    assert_eq!(h.previous_id(), None, "no step recorded yet");
    let first = h.row_id(0).expect("the current state");
    edit(&mut h, &mut cur, "Step 1", "F");
    assert_eq!(h.previous_id(), Some(first), "the state before the step is held hidden");
    assert!(h.row_of(first).is_none(), "and has no row");
    assert_eq!(h.state_doc(first, &cur).map(|d| d.name.clone()), Some(base().name));
    let now = h.row_id(0).expect("the current state");
    assert_eq!(h.state_doc(now, &cur).map(|d| d.name.clone()), Some("F".to_string()));

    let (doc, _) = h.undo(cur.clone()).expect("Undo");
    assert_eq!(h.previous_id(), None, "nothing is held before the state Undo came back to");
    assert!(h.state_doc(now, &doc).is_none(), "the redo state is not a past state");

    // A pinned History Brush source keeps the old eviction: it stays a listed row, not a hidden state.
    let mut h = History::new(1);
    let mut cur = Arc::new(base());
    assert!(h.set_brush_source(0));
    edit(&mut h, &mut cur, "Step 1", "F");
    assert_eq!(h.previous_id(), h.row_id(0));
    assert!(h.previous_id().is_some_and(|id| h.row_of(id).is_some()));
}
