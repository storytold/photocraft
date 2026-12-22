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
