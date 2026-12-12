//! The Origin fields of File Info (#13829): written and read back through `file.fileInfo`, in one history state, with
//! the Date Created rules.
use serde_json::{Value, json};

use super::normalize_date_created;

const ORIGIN: [(&str, &str); 9] = [
    ("city", "Lisbon"),
    ("state", "Lisboa"),
    ("country", "Portugal"),
    ("creditLine", "Studio A"),
    ("source", "Archive"),
    ("headline", "A headline\nover two lines"),
    ("instructions", "Hold until noon"),
    ("transmissionReference", "TR-17"),
    ("urgency", "5"),
];

fn session() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s
}

fn info(s: &mut crate::Session, params: Value) -> crate::Result<Value> {
    s.execute("file.fileInfo", params)
}

#[test]
fn every_origin_field_is_written_and_read_back_in_one_history_state() {
    let mut s = session();
    let before = s.active().unwrap().history.past_len();
    let mut params = serde_json::Map::new();
    params.insert("dateCreated".into(), json!("2024/05/06 07:08:09"));
    for (key, value) in ORIGIN {
        params.insert(key.into(), json!(value));
    }
    let written = info(&mut s, Value::Object(params)).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), before + 1, "one File Info state");
    assert_eq!(written["dateCreated"], "2024-05-06T07:08:09");
    for (key, value) in ORIGIN {
        assert_eq!(written[key], value, "{key}");
    }
    let again = info(&mut s, json!({})).unwrap();
    for (key, value) in ORIGIN {
        assert_eq!(again[key], value, "{key} reads back");
    }
    assert_eq!(s.active().unwrap().history.past_len(), before + 1, "reading writes nothing");
}

#[test]
fn origin_fields_leave_the_basic_fields_alone_and_clear_when_emptied() {
    let mut s = session();
    info(&mut s, json!({"title": "Kept", "city": "Lisbon", "urgency": 2})).unwrap();
    let cleared = info(&mut s, json!({"city": "", "urgency": ""})).unwrap();
    assert_eq!(cleared["title"], "Kept");
    assert_eq!(cleared["city"], "");
    assert_eq!(cleared["urgency"], "");
}

#[test]
fn date_created_is_stored_without_a_time_zone_and_a_year_as_typed() {
    assert_eq!(normalize_date_created("2024/05/06 07:08:09").as_deref(), Some("2024-05-06T07:08:09"));
    assert_eq!(normalize_date_created("2024-05-06 07:08:09"), normalize_date_created("2024-05-06T07:08:09"), "what reads back can be written back");
    assert_eq!(normalize_date_created("2024").as_deref(), Some("2024"));
    assert_eq!(normalize_date_created("").as_deref(), Some(""));
    let mut s = session();
    assert_eq!(info(&mut s, json!({"dateCreated": "2024"})).unwrap()["dateCreated"], "2024");
}

#[test]
fn an_invalid_date_or_urgency_is_an_error_that_writes_nothing() {
    let mut s = session();
    info(&mut s, json!({"city": "Lisbon"})).unwrap();
    let before = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    for params in [
        json!({"dateCreated": "2025/02/30 25:61:00", "city": "Porto"}),
        json!({"dateCreated": "abc", "city": "Porto"}),
        json!({"dateCreated": "2025/02/30 10:00:00", "city": "Porto"}),
        json!({"dateCreated": 2024, "city": "Porto"}),
        json!({"urgency": "9", "city": "Porto"}),
        json!({"urgency": "high", "city": "Porto"}),
    ] {
        let error = info(&mut s, params.clone()).expect_err("invalid");
        assert!(matches!(error, crate::EngineError::BadParams { .. }), "{params}: {error}");
    }
    let after = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&after.doc, &before.0), "the document is untouched");
    assert_eq!(after.history.past_len(), before.1);
    assert_eq!(info(&mut s, json!({})).unwrap()["city"], "Lisbon");
}

#[test]
fn a_date_with_mixed_separators_is_not_a_date() {
    for text in ["2024/05-06 07:08:09", "2024-05/06 07:08:09", "2024/05-06T07:08:09"] {
        assert_eq!(normalize_date_created(text), None, "{text}");
    }
    assert!(normalize_date_created("2024/05/06T07:08:09").is_some());
    assert!(normalize_date_created("2024-05-06 07:08:09").is_some());
}

#[test]
fn second_sixty_is_not_a_time() {
    let mut s = session();
    for text in ["2024/05/06 07:08:60", "2016-12-31T23:59:60"] {
        assert_eq!(normalize_date_created(text), None, "{text}");
        let error = info(&mut s, json!({"dateCreated": text})).expect_err(text);
        assert!(matches!(error, crate::EngineError::BadParams { .. }), "{text}: {error}");
    }
    assert!(normalize_date_created("2024/05/06 07:08:59").is_some());
}

#[test]
fn a_whole_number_urgency_is_accepted_however_the_number_is_written() {
    let mut s = session();
    for (value, stored) in [(json!(5), "5"), (json!(5.0), "5"), (json!(1.0), "1"), (json!(8.0), "8"), (json!("5"), "5")] {
        assert_eq!(info(&mut s, json!({"urgency": value})).unwrap()["urgency"], stored, "{value}");
    }
    for value in [json!(5.5), json!(0.0), json!(9.0), json!(-1), json!(f64::MAX)] {
        let error = info(&mut s, json!({"urgency": value, "city": "Porto"})).expect_err("invalid");
        assert!(matches!(error, crate::EngineError::BadParams { .. }), "{value}: {error}");
    }
}
