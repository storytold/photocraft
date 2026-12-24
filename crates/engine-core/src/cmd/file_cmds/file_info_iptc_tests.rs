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
        json!({"title":"Changed", "dateCreated":"2025-02-30T10:30Z"}),
        json!({"title":"Changed", "dateCreated":"2026-01-02T10:60Z"}),
        json!({"title":"Changed", "dateCreated":"2026-01-02T10:30+24:00"}),
        json!({"title":"Changed", "dateCreated":"5/6/24"}),
        json!({"title":"Changed", "dateCreated":"24/05/06 10:11:12"}),
        json!({"title":"Changed", "dateCreated":"2026-01-02T10:60"}),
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

#[test]
fn file_info_iptc_creator_reply_is_a_noop_but_arrays_keep_item_boundaries() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    session.execute("file.fileInfo", json!({"author": ["Smith, John"]})).unwrap();
    let active = session.active().unwrap();
    let before = active.doc.metadata.xmp.clone();
    let history = active.history.entries().len();
    let reply = session.execute("file.fileInfo", json!({})).unwrap();
    assert_eq!(reply["author"], "Smith, John");
    session.execute("file.fileInfo", json!({"author": reply["author"]})).unwrap();
    let active = session.active().unwrap();
    assert_eq!(active.doc.metadata.xmp, before);
    assert_eq!(active.history.entries().len(), history);

    for names in [vec!["Studio A; Studio B"], vec!["Studio A", "Studio B"], vec!["Studio A; Studio B"]] {
        let reply = session.execute("file.fileInfo", json!({"author": names})).unwrap();
        assert_eq!(reply["author"], "Studio A; Studio B");
        let packet = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
        let xml = roxmltree::Document::parse(packet).unwrap();
        let creator = xml.descendants().find(|n| n.has_tag_name(("http://purl.org/dc/elements/1.1/", "creator"))).unwrap();
        let rdf = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
        let seq = creator.children().find(|n| n.has_tag_name((rdf, "Seq"))).unwrap();
        let actual: Vec<_> = seq.children().filter(|n| n.has_tag_name((rdf, "li"))).filter_map(|n| n.text()).collect();
        assert_eq!(actual, names);
    }
}

#[test]
fn file_info_iptc_namespace_read_ignores_basic_properties_in_comments() {
    let valid = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:d="http://purl.org/dc/elements/1.1/">
      <rdf:Description>
        <!-- <dc:title>Ghost</dc:title><dc:creator>Ghost creator</dc:creator><dc:subject>Ghost keyword</dc:subject> -->
      </rdf:Description>
    </rdf:RDF>"#;
    let fields = read_file_info(Some(valid));
    assert_eq!(fields["title"], "");
    assert_eq!(fields["author"], "");
    assert_eq!(fields["keywords"], json!([]));
    let present = valid.replace("</rdf:Description>", "<d:title>Real alias</d:title></rdf:Description>");
    assert_eq!(read_file_info(Some(&present))["title"], "Real alias");
    let unbound = "<rdf:RDF><rdf:Description><dc:title>Legacy title</dc:title></rdf:Description></rdf:RDF>";
    assert_eq!(read_file_info(Some(unbound))["title"], "Legacy title");
}

#[test]
fn file_info_iptc_text_and_alt_round_trip_carriage_returns_and_ampersands() {
    let packet = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:i="http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/"><rdf:Description><i:AltTextAccessibility><rdf:Alt><rdf:li xml:lang="fr">Gardé &amp; intact</rdf:li><rdf:li xml:lang="x-default">Old</rdf:li></rdf:Alt></i:AltTextAccessibility></rdf:Description></rdf:RDF>"#;
    let value = "A\rB & C";
    let edits =
        json!({"headline": value, "sceneCodes": [value], "contactAddress": value, "contactEmails": [value], "extendedDescription": value, "altText": value});
    let written = write_file_info(Some(packet), &edits);
    assert_eq!(written.matches("A&#13;B &amp; C").count(), 6);
    assert!(written.contains(r#"<rdf:li xml:lang="fr">Gardé &amp; intact</rdf:li>"#));
    let fields = read_file_info(Some(&written));
    for (key, expected) in edits.as_object().unwrap() {
        assert_eq!(&fields[key], expected, "{key}");
    }
}

#[test]
fn file_info_iptc_keeps_distinct_subjects_when_editing_the_document() {
    let first = r##"<r:Description r:about="#related" p:Headline="Resource headline"><d:description>Resource description</d:description></r:Description>"##;
    let blank = r#"<r:Description r:nodeID="catalog" p:Headline="Catalog headline" />"#;
    let id = r#"<r:Description r:ID="index" p:Headline="Index headline" />"#;
    let packet = format!(
        r#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:p="http://ns.adobe.com/photoshop/1.0/" xmlns:d="http://purl.org/dc/elements/1.1/">
    {first}{blank}{id}
    <r:Description r:about="" p:Headline="Document headline" />
    <r:Description r:about=""><d:description>Document description</d:description><d:title>Keep split title</d:title></r:Description>
</r:RDF>"#
    );
    let before = read_file_info(Some(&packet));
    let output = write_file_info(Some(&packet), &json!({"headline": "New headline","description": "New caption"}));
    assert!(roxmltree::Document::parse(&output).is_ok());
    assert!(
        [first, blank, id].into_iter().all(|resource| output.contains(resource))
            && before["headline"] == "Document headline"
            && before["description"] == "Document description",
        "before={before}; edited={output}"
    );
    let reopened = read_file_info(Some(&output));
    assert_eq!(reopened["headline"], "New headline");
    assert_eq!(reopened["description"], "New caption");
    assert_eq!(reopened["title"], "Keep split title");
}

#[test]
fn file_info_iptc_keeps_the_single_named_subject_and_its_split_fields() {
    let packet = r#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:p="http://ns.adobe.com/photoshop/1.0/">
  <r:Description r:about="urn:example:photo" p:Headline="Before" />
  <r:Description r:about="urn:example:photo" p:City="Harbor" />
</r:RDF>"#;
    assert_eq!(read_file_info(Some(packet))["headline"], "Before");
    let output = write_file_info(Some(packet), &json!({"headline": "After", "description": "New caption"}));
    let parsed = roxmltree::Document::parse(&output).unwrap();
    let rdf = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    assert!(
        parsed.root_element().children().filter(|n| n.has_tag_name((rdf, "Description"))).all(|n| { n.attribute((rdf, "about")) == Some("urn:example:photo") })
    );
    let read = read_file_info(Some(&output));
    assert_eq!(read["headline"], "After");
    assert_eq!(read["description"], "New caption");
    assert_eq!(read["city"], "Harbor");
}

#[test]
fn file_info_iptc_refuses_ambiguous_document_edits_without_a_history_step() {
    let packet = r#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:p="http://ns.adobe.com/photoshop/1.0/">
  <r:Description r:about="urn:example:photo" p:Headline="One" />
  <r:Description r:about="urn:example:related" p:Headline="Two" />
</r:RDF>"#;
    let mut s = crate::session();
    s.execute("file.new", json!({"width":8,"height":8})).unwrap();
    s.edit("Set test XMP", |doc, _| {
        doc.metadata.xmp = Some(packet.into());
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().history.entries().len();
    let edit = json!({"headline": "New"});
    assert_eq!(read_file_info(Some(packet))["headline"], "");
    assert_eq!(s.execute("file.fileInfo", json!({"headline": ""})).unwrap()["headline"], "");
    assert_eq!(s.execute("file.fileInfo", json!({"sceneCodes":[]})).unwrap()["sceneCodes"], json!([]));
    assert_eq!(s.execute("file.fileInfo", json!({"sceneCodes":""})).unwrap()["sceneCodes"], json!([]));
    s.execute("file.fileInfo", json!({"subjectCodes":"","contactEmails":"","contactWebsites":[],"keywords":"","author":[]})).unwrap();
    assert!(matches!(s.execute("file.fileInfo", json!({"sceneCodes":"010000"})), Err(crate::EngineError::BadParams { .. })));
    assert!(matches!(s.execute("file.fileInfo", edit.clone()), Err(crate::EngineError::BadParams { .. })));
    let after = s.active().unwrap();
    assert_eq!(after.history.entries().len(), before);
    assert_eq!(after.doc.metadata.xmp.as_deref(), Some(packet));
    assert_eq!(write_file_info(Some(packet), &edit), packet);
}

#[test]
fn file_info_iptc_replays_local_minute_precision_without_adding_seconds_or_zone() {
    let stamp = "2024-05-06T10:11";
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let imported = write_file_info(None, &json!({"dateCreated": stamp, "title": "Original"}));
    session
        .edit("Open synthetic metadata", |doc, _| {
            doc.metadata.xmp = Some(imported.into());
            Ok(())
        })
        .unwrap();

    let mut reply = session.execute("file.fileInfo", json!({})).unwrap();
    assert_eq!(reply["dateCreated"], stamp);
    let history = session.active().unwrap().history.entries().len();
    reply["title"] = json!("Updated");
    let replay = session.execute("file.fileInfo", reply).unwrap();
    assert_eq!(replay["title"], "Updated");
    assert_eq!(replay["dateCreated"], stamp);
    let active = session.active().unwrap();
    assert_eq!(active.history.entries().len(), history + 1);
    assert_eq!(read_file_info(active.doc.metadata.xmp.as_deref())["dateCreated"], stamp);
}

#[test]
fn file_info_iptc_replaying_a_stored_date_preserves_its_exact_text() {
    for stamp in ["2019:11:25 10:00:00", "2024-05-06T07:08:09.12", "2024-05-06T10:11:12+0100"] {
        let mut session = crate::session();
        session.execute("file.new", json!({"width":8,"height":8})).unwrap();
        let packet = write_file_info(None, &json!({"dateCreated":stamp,"title":"Original"}));
        session
            .edit("Imported metadata", |doc, _| {
                doc.metadata.xmp = Some(packet.clone().into());
                Ok(())
            })
            .unwrap();
        let before = session.active().unwrap().history.entries().len();
        let mut reply = session.execute("file.fileInfo", json!({})).unwrap();
        assert_eq!(reply["dateCreated"], stamp);
        session.execute("file.fileInfo", reply.clone()).unwrap();
        assert_eq!(session.active().unwrap().history.entries().len(), before);
        assert_eq!(session.active().unwrap().doc.metadata.xmp.as_deref(), Some(packet.as_str()));
        reply["title"] = json!("Edited");
        let result = session.execute("file.fileInfo", reply).unwrap();
        assert_eq!(result["title"], "Edited");
        assert_eq!(result["dateCreated"], stamp);
        assert_eq!(session.active().unwrap().history.entries().len(), before + 1);
    }
}

#[test]
fn file_info_iptc_ambiguous_subjects_keep_legacy_basic_reads_but_refuse_writes() {
    let packet = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:dc="http://purl.org/dc/elements/1.1/">
      <rdf:Description rdf:about="urn:example:first"><dc:title>Harbor</dc:title></rdf:Description>
      <rdf:Description rdf:about="urn:example:other"><dc:rights>Notice</dc:rights></rdf:Description>
    </rdf:RDF>"#;
    let read = read_file_info(Some(packet));
    assert_eq!(read["title"], "Harbor");
    assert_eq!(read["copyright"], "Notice");
    assert_eq!(write_file_info(Some(packet), &json!({"title":"Edited"})), packet);
}
