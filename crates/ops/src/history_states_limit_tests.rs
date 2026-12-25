use std::sync::Arc;

use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};

use crate::{History, LayerTarget};

fn base() -> Document {
    Document::with_background("h", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::WHITE)
}

fn edit(h: &mut History, cur: &mut Arc<Document>, label: &str, name: &str) {
    let before = cur.clone();
    let mut doc = (**cur).clone();
    doc.name = name.into();
    *cur = Arc::new(doc);
    h.record(label, before, LayerTarget::default());
}

/// With History States set to N, recording more than N steps keeps exactly N states (including the
/// current one), and stepping back reaches the oldest listed state and no further.
#[test]
fn state_limit_keeps_n_total_states_including_current_and_oldest_is_earliest_undo() {
    let mut h = History::new(5);
    let mut cur = Arc::new(base());
    for round in 1..=6 {
        edit(&mut h, &mut cur, &format!("Select {round}"), &format!("s{round}"));
        edit(&mut h, &mut cur, &format!("Fill {round}"), &format!("f{round}"));
        edit(&mut h, &mut cur, &format!("Deselect {round}"), &format!("d{round}"));
    }

    assert_eq!(h.entries(), ["Fill 5", "Deselect 5", "Select 6", "Fill 6", "Deselect 6"]);
    assert_eq!(h.past_len(), 4);

    let mut steps = 0;
    while let Some((doc, _)) = h.undo(cur.clone()) {
        cur = doc;
        steps += 1;
    }
    assert_eq!(steps, 4);
    assert_eq!(cur.name, "f5");
    assert!(!h.can_undo());
}

/// Limit 1 keeps only the current listed state, while that one step is still undoable (#31119)
/// and a state pinned as the History Brush source still does not fall off.
#[test]
fn limit_of_one_keeps_only_the_current_state_while_preserving_pinned_brush_source() {
    let mut h = History::new(1);
    let mut cur = Arc::new(base());
    edit(&mut h, &mut cur, "Step 1", "1");
    edit(&mut h, &mut cur, "Step 2", "2");
    assert_eq!(h.entries(), ["Step 2"]);
    assert_eq!(h.past_len(), 0);

    // #31119: Undo takes that one step back (Step 2 -> 1), and Redo puts it back; the listed row
    // stays the one current state and no second Undo goes further.
    assert!(h.can_undo());
    let (doc, _) = h.undo(cur.clone()).expect("the step before the current one is undoable at limit 1");
    assert_eq!(doc.name, "1");
    assert_eq!(h.entries(), ["Step 1"]);
    assert_eq!(h.past_len(), 0);
    assert!(!h.can_undo(), "only the one step is undoable");
    assert!(h.can_redo());
    assert_eq!(h.redo_label(), Some("Step 2"));
    let (doc, _) = h.redo(doc).expect("Redo puts that step back");
    assert_eq!(doc.name, "2");
    assert_eq!(h.entries(), ["Step 2"]);
    assert!(!h.can_redo());

    // Pin the current state as the History Brush source, then record more steps: the source stays
    // at row 0 while intermediate states are evicted.
    assert!(h.set_brush_source(0));
    edit(&mut h, &mut cur, "Step 3", "3");
    edit(&mut h, &mut cur, "Step 4", "4");
    assert_eq!(h.entries(), ["Step 2", "Step 4"]);
    assert_eq!(h.brush_source(), Some(0));
    assert_eq!(h.row_doc(0, &cur).as_deref().map(|doc| doc.name.as_str()), Some("2"));
}

/// Lowering the limit trims nothing immediately; the next recorded step trims the list to the new
/// limit.
#[test]
fn lowering_the_state_limit_trims_on_the_next_recorded_step_not_immediately() {
    let mut h = History::new(50);
    let mut cur = Arc::new(base());
    for i in 1..=18 {
        edit(&mut h, &mut cur, &format!("Step {i}"), &format!("{i}"));
    }
    assert_eq!(h.entries().len(), 19);

    h.max_states = 3;
    assert_eq!(h.trim(&cur), 0);
    assert_eq!(h.entries().len(), 19, "lowering the limit does not trim immediately");

    edit(&mut h, &mut cur, "Step 19", "19");
    assert_eq!(h.entries(), ["Step 17", "Step 18", "Step 19"]);
    assert_eq!(h.past_len(), 2);

    let mut steps = 0;
    while let Some((doc, _)) = h.undo(cur.clone()) {
        cur = doc;
        steps += 1;
    }
    assert_eq!(steps, 2);
    assert_eq!(cur.name, "17");
}

/// Evicting an intermediate state after a pinned History Brush source carries its visibility
/// metadata forward into its successor (or `current_visibility`), and `rollback()` restores
/// every touched state's exact pre-merge visibility.
#[test]
fn evicting_after_pinned_source_preserves_visibility_and_rollback_restores_it() {
    use photocraft_doc::LayerId;

    let layer = LayerId(42);
    // 1. At limit 1 with a pinned source, evicting the intermediate state merges its visibility
    // into `current_visibility`.
    let mut h = History::new(1);
    let mut cur = Arc::new(base());
    assert!(h.set_brush_source(0));
    edit(&mut h, &mut cur, "Hide+Opacity", "1");
    h.add_current_visibility(&[layer]);
    edit(&mut h, &mut cur, "Rename", "2");
    assert_eq!(h.entries(), ["Open", "Rename"]);
    assert_eq!(h.current_visibility(), &[layer], "evicted intermediate state's visibility carries into current_visibility");

    // Rolling back "Rename" puts "Hide+Opacity" back as current with its visibility intact.
    let (restored, _) = h.rollback().expect("rollback succeeds");
    cur = restored;
    assert_eq!(cur.name, "1");
    assert_eq!(h.entries(), ["Open", "Hide+Opacity"]);
    assert_eq!(h.current_visibility(), &[layer]);

    // 2. Lowering the limit so two intermediate states after a pinned source are evicted in one
    // record: rolling back restores exact pre-merge visibility on the surviving/later state.
    let mut h = History::new(10);
    let mut cur = Arc::new(base());
    assert!(h.set_brush_source(0));
    edit(&mut h, &mut cur, "Mixed", "1");
    h.add_current_visibility(&[layer]);
    edit(&mut h, &mut cur, "Clean", "2");
    assert!(h.current_visibility().is_empty());

    h.max_states = 2;
    edit(&mut h, &mut cur, "Third", "3");
    assert_eq!(h.entries(), ["Open", "Third"]);
    assert_eq!(h.current_visibility(), &[layer]);

    let (restored, _) = h.rollback().expect("rollback succeeds after multi-state eviction");
    assert_eq!(restored.name, "2");
    assert_eq!(h.entries(), ["Open", "Mixed", "Clean"]);
    assert!(h.current_visibility().is_empty(), "pre-merge visibility of Clean is restored on rollback");
    let (prev, _) = h.undo(restored).expect("undo to Mixed");
    assert_eq!(prev.name, "1");
    assert_eq!(h.current_visibility(), &[layer], "Mixed still holds its own visibility");
}
