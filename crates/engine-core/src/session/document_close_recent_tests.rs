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
    s.return_from_visits(start, None);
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
    s.return_from_visits(start, None);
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

fn position_of(s: &Session, id: photocraft_doc::DocId) -> usize {
    s.documents().iter().position(|st| st.doc.id == id).unwrap()
}

#[test]
fn a_document_replaced_under_a_new_id_during_a_visit_keeps_its_place_in_the_order() {
    let mut s = opened();
    // B, C, D: the user is on D and used C before it.
    for index in [1, 2, 3] {
        assert!(s.set_active(index));
    }
    let used = s.use_order();
    // A job visits B, which is closed and opened again under another id.
    assert!(s.set_active(1));
    let old = s.documents()[1].doc.id;
    let instance = s.instance_of(old).unwrap();
    assert!(s.close(1).is_some());
    s.add_document(Document::new("B2", photocraft_geom::Size::new(2, 2), photocraft_doc::ColorMode::Rgb, photocraft_color::SampleType::U8), None);
    let new = s.active().unwrap().doc.id;
    s.note_replaced(instance, new);
    let d = s.documents().iter().position(|st| st.doc.name == "D").unwrap();
    assert!(s.set_active(d));
    s.restore_use_order(used);
    s.execute("file.close", json!({})).unwrap();
    assert_eq!(active_name(&s), "C");
    assert_eq!(position_of(&s, new), s.documents().len() - 1);
}

#[test]
fn a_document_reopened_under_a_closed_id_during_a_visit_counts_as_opened_then() {
    let mut s = opened();
    for index in [1, 2, 3] {
        assert!(s.set_active(index));
    }
    let used = s.use_order();
    let id = s.documents()[1].doc.id;
    assert!(s.close(1).is_some());
    let mut again = Document::new("B", photocraft_geom::Size::new(2, 2), photocraft_doc::ColorMode::Rgb, photocraft_color::SampleType::U8);
    again.id = id;
    s.add_document(again, None);
    let d = s.documents().iter().position(|st| st.doc.name == "D").unwrap();
    assert!(s.set_active(d));
    s.restore_use_order(used);
    s.execute("file.close", json!({})).unwrap();
    assert_eq!(s.active().map(|st| st.doc.id), Some(id));
}

#[test]
fn the_neighbour_a_floating_close_picks_first_does_not_count_when_the_window_activates_another() {
    let mut s = opened();
    // A, D, B in use order; B and E share a floating window, C and D stay docked.
    for index in [0, 3, 1] {
        assert!(s.set_active(index));
    }
    let apart = [s.documents()[1].doc.id, s.documents()[4].doc.id].to_vec();
    let (b, shown) = (apart[0], apart[1]);
    s.set_neighbour_close_documents(apart);
    assert!(s.close(1).is_some());
    // The stop-gap pick is the document after the closed tab; the window then shows E.
    assert_eq!(active_name(&s), "C");
    s.discard_provisional_use(b, shown);
    let e = s.documents().iter().position(|st| st.doc.name == "E").unwrap();
    assert!(s.set_active(e));
    let d = s.documents().iter().position(|st| st.doc.name == "D").unwrap();
    assert!(s.set_active(d));
    s.set_neighbour_close_documents(Vec::new());
    assert!(s.close(e).is_some());
    s.execute("file.close", json!({})).unwrap();
    assert_eq!(active_name(&s), "A");
}

#[test]
fn a_neighbour_pick_is_discarded_only_for_the_close_that_made_it_and_another_document() {
    // The arguments of the discard after B closed and C was picked, and whether C stays used.
    for (closed_b, next_is_pick, stays) in [(false, false, true), (true, true, true), (true, false, false)] {
        let mut s = opened();
        // A, D, B in use order.
        for index in [0, 3, 1] {
            assert!(s.set_active(index));
        }
        let ids: Vec<_> = s.documents().iter().map(|st| st.doc.id).collect();
        s.set_neighbour_close_documents(vec![ids[1]]);
        assert!(s.close(1).is_some());
        assert_eq!(active_name(&s), "C");
        let closed = if closed_b { ids[1] } else { ids[4] };
        let next = if next_is_pick { ids[2] } else { ids[4] };
        s.discard_provisional_use(closed, next);
        s.set_neighbour_close_documents(Vec::new());
        assert!(s.set_active(position_of(&s, ids[4])));
        s.execute("file.close", json!({})).unwrap();
        assert_eq!(active_name(&s), if stays { "C" } else { "D" }, "closed B: {closed_b}, next is the pick: {next_is_pick}");
    }
}

#[test]
fn a_run_that_started_on_a_visited_tab_leaves_it_uncounted() {
    let mut s = opened();
    // A, B, C: a first run visits A while the user used C last... then a second run starts there.
    for index in [1, 2] {
        assert!(s.set_active(index));
    }
    assert!(s.visit(0));
    let start = s.active().map(|st| st.doc.id);
    let visited = s.visited_active();
    assert_eq!(visited, start);
    assert!(s.visit(3));
    s.return_from_visits(start, visited);
    assert_eq!(active_name(&s), "A");
    // The run only visited A: closing it goes back to C, the document the user used last.
    s.execute("file.close", json!({})).unwrap();
    assert_eq!(active_name(&s), "C");
}

/// `active_after_closing` names the document each close then leaves active: another document's close, the active one's
/// back to the one used before, the neighbouring tab where closes keep it, and the last tab when it was the last.
#[test]
fn the_document_a_close_leaves_active_is_known_before_the_close() {
    let mut s = opened();
    // E, C, A, D, B
    for index in [4, 2, 0, 3, 1] {
        assert!(s.set_active(index));
    }
    let ids: Vec<_> = s.documents().iter().map(|st| st.doc.id).collect();
    let name = |s: &Session, id| s.documents().iter().find(|st| st.doc.id == id).map(|st| st.doc.name.clone());
    // E (not active), then B, A and D, each made active first; A and D in a window whose closes keep the neighbour.
    for (close, neighbour, expected) in [("E", false, "B"), ("B", false, "D"), ("A", true, "C"), ("D", true, "C")] {
        let index = s.documents().iter().position(|st| st.doc.name == close).unwrap();
        if neighbour {
            s.set_neighbour_close_documents(ids.clone());
        }
        if close != "E" {
            assert!(s.set_active(index));
        }
        let predicted = s.active_after_closing(index).and_then(|id| name(&s, id));
        assert!(s.close(index).is_some());
        assert_eq!(predicted.as_deref(), Some(active_name(&s)), "closing {close}");
        assert_eq!(active_name(&s), expected, "closing {close}");
        s.set_neighbour_close_documents(Vec::new());
    }
    assert_eq!(s.active_after_closing(0).and_then(|id| name(&s, id)), None, "closing the only document leaves none");
}
