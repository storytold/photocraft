use serde_json::json;

use super::{read_file_info, write_file_info};

#[test]
fn file_info_iptc_round_trips_in_one_history_edit() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let before = session.active().unwrap().history.entries().len();
    let fields = json!({
        "author": ["River Studio", "Archive Team"],
        "authorTitle": "Photographer",
        "contactAddress": "123 Test Road\nSuite 4",
        "contactCity": "Contact city",
        "contactState": "Contact region",
        "contactPostalCode": "0000",
        "contactCountry": "Contact country",
        "contactPhones": "+1 555 0100; +1 555 0101",
        "contactEmails": ["example@example.invalid", "studio@example.invalid"],
        "contactWebsites": "https://example.invalid",
        "dateCreated": "2024/05/06 07:08:09",
        "intellectualGenre": "Documentary",
        "sceneCodes": "010100; 010200, 010300",
        "sublocation": "River",
        "city": "Image city",
        "state": "Image region",
        "country": "Image country",
        "countryCode": "NZ",
        "headline": "Morning",
        "description": "Photo caption",
        "keywords": "landscape; wetland",
        "altText": "A path beside a river.",
        "extendedDescription": "A path follows the river through a low field.",
        "subjectCodes": ["01000000", "02000000"],
        "descriptionWriter": "Archive Team",
        "title": "A path",
        "transmissionReference": "Archive-21",
        "instructions": "Send to archive",
        "creditLine": "River Studio",
        "source": "Community archive",
        "copyright": "River Studio",
        "rightsUsageTerms": "Use by permission"
    });
    let actual = session.execute("file.fileInfo", fields.clone()).unwrap();
    for (key, value) in fields.as_object().unwrap() {
        let expected = match key.as_str() {
            "author" => json!("River Studio; Archive Team"),
            "contactPhones" => json!(["+1 555 0100", "+1 555 0101"]),
            "contactWebsites" => json!(["https://example.invalid"]),
            "dateCreated" => json!("2024-05-06T07:08:09"),
            "sceneCodes" => json!(["010100", "010200", "010300"]),
            "keywords" => json!(["landscape", "wetland"]),
            _ => value.clone(),
        };
        assert_eq!(actual[key], expected, "{key}");
    }
    let active = session.active().unwrap();
    assert_eq!(active.history.entries().len(), before + 1);
    assert_eq!(active.history.undo_label(), Some("File Info"));
    let xmp = active.doc.metadata.xmp.as_deref().unwrap();
    let doc = roxmltree::Document::parse(xmp).unwrap();
    let ns = "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/";
    let contact = doc.descendants().find(|n| n.has_tag_name((ns, "CreatorContactInfo"))).unwrap();
    assert!(contact.children().any(|n| n.has_tag_name((ns, "CiAdrCity")) && n.text() == Some("Contact city")));
    assert!(contact.children().any(|n| n.has_tag_name((ns, "CiTelWork")) && n.children().all(|c| !c.is_element())));
    assert!(xmp.contains("photoshop:DateCreated"));
    assert!(session.undo());
    assert_eq!(session.execute("file.fileInfo", json!({})).unwrap()["city"], "");
}

#[test]
fn file_info_iptc_edits_aliased_metadata_without_dropping_other_members_or_languages() {
    let packet = r#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:i="http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/" xmlns:p="http://ns.adobe.com/photoshop/1.0/" xmlns:d="http://purl.org/dc/elements/1.1/" xmlns:f="https://example.invalid/xmp/">
  <r:Description r:about="" p:City="Image city" f:City="Leave alone">
    <i:CreatorContactInfo i:CiAdrCity="Contact city" f:Opaque="Retain this" />
    <i:AltTextAccessibility><r:Alt><r:li xml:lang="fr">Ancienne description</r:li><r:li xml:lang="x-default">Original</r:li></r:Alt></i:AltTextAccessibility>
    <d:description><r:Alt><r:li xml:lang="x-default">Caption</r:li><r:li xml:lang="fr">Legende</r:li></r:Alt></d:description>
  </r:Description>
</r:RDF>"#;
    let before = read_file_info(Some(packet));
    assert_eq!(before["city"], "Image city");
    assert_eq!(before["contactCity"], "Contact city");
    assert_eq!(before["altText"], "Original");
    assert_eq!(before["description"], "Caption");
    let output = write_file_info(
        Some(packet),
        &json!({"city":"New city","contactCity":"","contactAddress":"First floor\nSecond door","altText":"River at dawn","description":"Shared caption"}),
    );
    let after = read_file_info(Some(&output));
    assert_eq!(after["city"], "New city");
    assert_eq!(after["contactCity"], "");
    assert_eq!(after["contactAddress"], "First floor\nSecond door");
    assert_eq!(after["altText"], "River at dawn");
    assert_eq!(after["description"], "Shared caption");
    assert!(output.contains(r#"f:City="Leave alone""#) && output.contains(r#"f:Opaque="Retain this""#));
    assert!(output.contains(r#"<r:li xml:lang="fr">Ancienne description</r:li>"#));
    assert!(output.contains(r#"<r:li xml:lang="fr">Legende</r:li>"#));
    assert!(roxmltree::Document::parse(&output).is_ok());
}

#[test]
fn file_info_iptc_rejects_wrong_types_and_invalid_dates_before_any_edit() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    session.execute("file.fileInfo", json!({"title": "Original", "dateCreated": "2024"})).unwrap();
    let old_doc = session.active().unwrap().doc.clone();
    let old_history = session.active().unwrap().history.entries();
    for change in [
        json!({"title":"Changed", "city":5}),
        json!({"title":"Changed", "contactPhones":{"number":"123"}}),
        json!({"title":"Changed", "subjectCodes":["101",false]}),
        json!({"title":"Changed", "dateCreated":"2025/02/30 25:61:00"}),
    ] {
        assert!(matches!(session.execute("file.fileInfo", change), Err(crate::EngineError::BadParams { .. })));
        let actual = session.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&old_doc, &actual.doc));
        assert_eq!(&actual.history.entries(), &old_history);
    }
    assert_eq!(session.execute("file.fileInfo", json!({})).unwrap()["dateCreated"], "2024");
}

#[test]
fn file_info_iptc_expands_empty_rdf_without_losing_the_surrounding_packet() {
    let packet = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" xmlns:f="https://example.invalid/xmp/" f:note="Keep me"><r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#"/></x:xmpmeta>"#;
    let updated = write_file_info(Some(packet), &json!({"contactCity":"Harbor"}));
    assert!(updated.contains(r#"f:note="Keep me""#));
    assert_eq!(read_file_info(Some(&updated))["contactCity"], "Harbor");
    assert!(roxmltree::Document::parse(&updated).is_ok());
}
