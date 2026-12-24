use serde_json::json;

use crate::{Document, Session};

/// A session with the documents A to E opened in that order.
fn opened() -> Session {
    let mut s = crate::session();
    for name in ["A", "B", "C", "D", "E"] {
        s.add_document(Document::new(name, photocraft_geom::Size::new(2, 2), photocraft_doc::ColorMode::Rgb, photocraft_color::SampleType::U8), None);
    }
    s
}

fn active_name(s: &Session) -> &str {
    s.active().map_or("", |st| st.doc.name.as_str())
}

#[test]
fn closing_the_active_document_goes_back_to_the_one_used_before() {
    let mut s = opened();
    // E, C, A, D, B
    for index in [4, 2, 0, 3, 1] {
        assert!(s.set_active(index));
    }
    for expected in ["D", "A", "C", "E"] {
        s.execute("file.close", json!({})).unwrap();
        assert_eq!(active_name(&s), expected);
    }
}

#[test]
fn closing_another_document_keeps_the_active_one() {
    let mut s = opened();
    assert!(s.set_active(1));
    assert!(s.close(4).is_some());
    assert_eq!(active_name(&s), "B");
}

#[test]
fn a_visit_that_is_put_back_does_not_count_as_use() {
    let mut s = opened();
    assert!(s.set_active(1));
    assert!(s.set_active(2));
    let used = s.use_order();
    assert!(s.set_active(0));
    assert!(s.set_active(2));
    s.restore_use_order(used);
    s.execute("file.close", json!({})).unwrap();
    assert_eq!(active_name(&s), "B");
}

#[test]
fn a_visit_does_not_count_once_the_starting_document_has_closed() {
    let mut s = opened();
    // D, A, B, C
    for index in [3, 0, 1, 2] {
        assert!(s.set_active(index));
    }
    let start = s.active().map(|st| st.doc.id);
    // Visit D, close the starting document and end the visits there.
    assert!(s.visit(3));
    assert!(s.close(2).is_some());
    s.return_from_visits(start);
    assert_eq!(active_name(&s), "B");
    assert!(s.set_active(0));
    s.execute("file.close", json!({})).unwrap();
    assert_eq!(active_name(&s), "B");
}

#[test]
fn a_switch_made_while_a_run_waits_is_kept() {
    let mut s = opened();
    assert!(s.set_active(1));
    let start = s.active().map(|st| st.doc.id);
    assert!(s.visit(0));
    assert!(s.set_active(2));
    assert!(s.visit(3));
    s.return_from_visits(start);
    assert_eq!(active_name(&s), "B");
    s.execute("file.close", json!({})).unwrap();
    assert_eq!(active_name(&s), "C");
}

#[test]
fn a_temporary_switch_during_a_run_does_not_count_the_visited_document() {
    let mut s = opened();
    assert!(s.set_active(1));
    assert!(s.visit(0));
    let used = s.use_order();
    assert!(s.set_active(2));
    assert!(s.set_active(0));
    s.restore_use_order(used);
    s.execute("file.close", json!({})).unwrap();
    assert_eq!(active_name(&s), "B");
}

#[test]
fn a_document_opened_during_a_visit_stays_in_the_order_of_use() {
    let mut s = opened();
    assert!(s.set_active(2));
    let used = s.use_order();
    s.add_document(Document::new("F", photocraft_geom::Size::new(2, 2), photocraft_doc::ColorMode::Rgb, photocraft_color::SampleType::U8), None);
    assert!(s.set_active(2));
    s.restore_use_order(used);
    s.execute("file.close", json!({})).unwrap();
    assert_eq!(active_name(&s), "F");
}

#[test]
fn a_document_listed_for_the_neighbour_choice_closes_to_the_next_tab() {
    let mut s = opened();
    for index in [4, 2, 0, 3, 1] {
        assert!(s.set_active(index));
    }
    let apart = s.active().map(|st| st.doc.id).into_iter().collect();
    s.set_neighbour_close_documents(apart);
    s.execute("file.close", json!({})).unwrap();
    assert_eq!(active_name(&s), "C");
}
