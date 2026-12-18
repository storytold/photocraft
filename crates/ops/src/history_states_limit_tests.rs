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

/// Limit 1 keeps only the current state, while a state pinned as the History Brush source still
/// does not fall off.
#[test]
fn limit_of_one_keeps_only_the_current_state_while_preserving_pinned_brush_source() {
    let mut h = History::new(1);
    let mut cur = Arc::new(base());
    edit(&mut h, &mut cur, "Step 1", "1");
    edit(&mut h, &mut cur, "Step 2", "2");
    assert_eq!(h.entries(), ["Step 2"]);
    assert_eq!(h.past_len(), 0);
    assert!(!h.can_undo());
    assert!(h.undo(cur.clone()).is_none());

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
