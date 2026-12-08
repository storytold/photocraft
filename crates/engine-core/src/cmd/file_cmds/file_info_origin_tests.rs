//! The Origin fields of File Info (#13829): written and read back through `file.fileInfo`, in one history state, with
//! the Date Created rules.
use serde_json::{Value, json};

use super::{encode, normalize_date_created, open_bytes_as};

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
fn date_created_without_time_is_written_at_the_supplied_precision() {
    for (input, stored) in [("2024/05/06", "2024-05-06"), ("2024-05-06", "2024-05-06"), ("2024/02/29", "2024-02-29"), ("2024/05", "2024-05")] {
        let mut s = session();
        let written = info(&mut s, json!({"dateCreated": input})).unwrap();
        assert_eq!(written["dateCreated"], stored, "{input}");
        assert_eq!(info(&mut s, json!({})).unwrap()["dateCreated"], stored);
        let xmp = s.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
        assert!(xmp.contains(&format!("<photoshop:DateCreated>{stored}</photoshop:DateCreated>")), "{xmp}");
    }
}

#[test]
fn date_created_from_a_psd_can_be_written_back_unchanged() {
    for stored in ["2024", "2024-05", "2024-05-06", "2024-05-06T07:08Z", "2024-05-06T07:08:09.1200-04:30"] {
        let mut source = session();
        // Generate a PSD with an XMP attribute, independently of the Date Created writer.
        let packet = format!(
            r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"><rdf:Description rdf:about="" photoshop:DateCreated="{stored}"/></rdf:RDF>"#
        );
        source
            .edit("Date Created fixture", |doc, _| {
                doc.metadata.xmp = Some(packet.into());
                Ok(())
            })
            .unwrap();

        let (bytes, _) = encode(&source.active().unwrap().doc, "date.psd", None).unwrap();
        let mut opened = crate::session();
        open_bytes_as(&mut opened, "date.psd", &bytes, None, None).unwrap();
        let date = info(&mut opened, json!({})).unwrap()["dateCreated"].clone();
        assert_eq!(date, stored);
        let edited = info(&mut opened, json!({"dateCreated": date, "city": "Lisbon"})).unwrap();
        assert_eq!(edited["dateCreated"], stored);
        assert_eq!(edited["city"], "Lisbon");
        assert!(opened.active().unwrap().doc.metadata.xmp.as_deref().unwrap().contains(&format!(r#"photoshop:DateCreated="{stored}""#)));
    }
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
        json!({"dateCreated": "2025/02/30", "city": "Porto"}),
        json!({"dateCreated": "2025-02-29", "city": "Porto"}),
        json!({"dateCreated": "2024-13", "city": "Porto"}),
        json!({"dateCreated": "2024-05-06T07:08+24:00", "city": "Porto"}),
        json!({"dateCreated": "2024-05-06T07:08:09.Z", "city": "Porto"}),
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
