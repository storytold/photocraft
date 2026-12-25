//! Synthetic XMP packets authored for #13842; no external metadata or assets.
use serde_json::{Value, json};

use super::{MAX_TEMPLATE_BYTES, merge_template, read_file_info, validate_template};

fn packet(properties: &str) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:fixture="https://example.invalid/template/">{properties}</rdf:Description></rdf:RDF></x:xmpmeta>"#
    )
}

fn session() -> crate::Session {
    let mut session = crate::session();
    session.execute("file.new", json!({"width":8,"height":8})).unwrap();
    session.edit("Synthetic metadata", |doc, _| {
        doc.metadata.xmp = Some(packet(r#"<dc:title><rdf:Alt><rdf:li xml:lang="x-default">Opening</rdf:li></rdf:Alt></dc:title><xmp:CreateDate>2025-01-02T03:04:05Z</xmp:CreateDate><fixture:opaque fixture:flag="yes"><fixture:child>Retain &amp; export</fixture:child></fixture:opaque>"#).into());
        Ok(())
    }).unwrap();
    session
}

fn value(packet: &str, local: &str) -> Option<String> {
    craft_xml::parse(packet.as_bytes()).unwrap().find(craft_xml::Local(local)).map(|node| node.deep_text())
}

#[test]
fn file_info_templates_export_unsaved_fields_and_the_whole_packet_without_an_edit() {
    let mut session = session();
    let before = session.active().unwrap().doc.clone();
    let revision = session.active().unwrap().revision;
    let steps = session.active().unwrap().history.past_len();
    let exported = session.execute("file.fileInfo", json!({"template":{"action":"export","fields":{"title":"Draft title"}}})).unwrap();
    let packet = exported["packet"].as_str().unwrap();
    assert_eq!(read_file_info(Some(packet))["title"], "Draft title");
    assert_eq!(value(packet, "CreateDate").as_deref(), Some("2025-01-02T03:04:05Z"));
    assert_eq!(value(packet, "opaque").as_deref(), Some("Retain & export"));
    let tree = craft_xml::parse(packet.as_bytes()).unwrap();
    assert_eq!(tree.find(craft_xml::Local("opaque")).unwrap().attr_local("flag"), Some("yes"));
    assert_eq!(session.active().unwrap().doc.metadata.xmp, before.metadata.xmp);
    assert_eq!(session.active().unwrap().revision, revision);
    assert_eq!(session.active().unwrap().history.past_len(), steps);
}

#[test]
fn file_info_templates_modes_match_namespaces_and_append_lists_without_appending_scalars() {
    let base = packet(
        r#"<dc:title><rdf:Alt><rdf:li xml:lang="x-default">Old</rdf:li></rdf:Alt></dc:title><dc:description><rdf:Alt><rdf:li xml:lang="x-default">Keep description</rdf:li></rdf:Alt></dc:description><dc:creator><rdf:Seq><rdf:li>First</rdf:li></rdf:Seq></dc:creator><dc:subject><rdf:Bag><rdf:li>old keyword</rdf:li></rdf:Bag></dc:subject><fixture:old>Keep unknown</fixture:old>"#,
    );
    let incoming = packet(r#"<dc:title><rdf:Alt><rdf:li xml:lang="x-default">New</rdf:li></rdf:Alt></dc:title><dc:creator><rdf:Seq><rdf:li>Second</rdf:li><rdf:li>Third</rdf:li></rdf:Seq></dc:creator><dc:subject><rdf:Bag><rdf:li>new keyword</rdf:li></rdf:Bag></dc:subject><fixture:new>New unknown</fixture:new>"#)
        .replace("rdf:", "r:").replace("xmlns:rdf", "xmlns:r").replace("dc:", "d:").replace("xmlns:dc", "xmlns:d");
    for mode in ["replaceAll", "replaceMatching", "append"] {
        let merged = merge_template(&base, &incoming, mode).unwrap();
        validate_template(&merged).unwrap();
        let fields = read_file_info(Some(&merged));
        assert_eq!(fields["title"], "New", "scalar alternatives replace, including in append mode");
        assert_eq!(value(&merged, "new").as_deref(), Some("New unknown"));
        if mode == "replaceAll" {
            assert_eq!(fields["description"], "");
            assert!(value(&merged, "old").is_none());
        } else {
            assert_eq!(fields["description"], "Keep description");
            assert_eq!(value(&merged, "old").as_deref(), Some("Keep unknown"));
        }
        if mode == "append" {
            assert_eq!(fields["author"], "First; Second; Third");
            assert_eq!(fields["keywords"], json!(["old keyword", "new keyword"]));
        } else {
            assert_eq!(fields["author"], "Second; Third");
            assert_eq!(fields["keywords"], json!(["new keyword"]));
        }
    }
}

#[test]
fn file_info_templates_do_not_confuse_the_same_prefix_bound_to_different_namespaces() {
    let base = packet("<fixture:keep>Original namespace</fixture:keep>");
    let incoming = packet("<fixture:keep>Different namespace</fixture:keep>").replace("https://example.invalid/template/", "https://example.invalid/other/");
    let merged = merge_template(&base, &incoming, "replaceMatching").unwrap();
    let parsed = craft_xml::parse(merged.as_bytes()).unwrap();
    let values: Vec<_> = parsed.find_all(craft_xml::Local("keep")).map(|node| node.text().into_owned()).collect();
    assert_eq!(values, ["Original namespace", "Different namespace"]);
}

#[test]
fn file_info_templates_preserve_extension_qname_value_bindings_and_nested_shadowing() {
    let mut session = session();
    let source = packet(
        r#"<dc:creator><rdf:Seq><rdf:li>First</rdf:li><rdf:li>Second</rdf:li></rdf:Seq></dc:creator><fixture:opaque xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:types="https://example.invalid/outer-type/" xsi:type="types:Custom"><fixture:child xmlns="" xmlns:types="https://example.invalid/inner-type/" xsi:type="types:Nested">Opaque payload</fixture:child></fixture:opaque>"#,
    );
    session
        .edit("QName fixture", |doc, _| {
            doc.metadata.xmp = Some(source.into());
            Ok(())
        })
        .unwrap();
    let exported = session.execute("file.fileInfo", json!({"template":{"action":"export","fields":{"title":"Draft"}}})).unwrap();
    let imported = session.execute("file.fileInfo", json!({"template":{"action":"apply","packet":exported["packet"],"mode":"replaceAll"}})).unwrap();
    for packet in [exported["packet"].as_str().unwrap(), imported["packet"].as_str().unwrap()] {
        let fields = read_file_info(Some(packet));
        assert_eq!(fields["title"], "Draft");
        assert_eq!(fields["author"], "First; Second", "editable fields keep their established canonical reading");
        let tree = craft_xml::parse(packet.as_bytes()).unwrap();
        let opaque = tree.find(craft_xml::Local("opaque")).unwrap();
        assert_eq!(opaque.attr("xsi:type"), Some("types:Custom"));
        assert_eq!(opaque.ns_decls().find(|(prefix, _)| *prefix == "types"), Some(("types", "https://example.invalid/outer-type/")));
        let child = opaque.child(craft_xml::Local("child")).unwrap();
        assert_eq!(child.attr("xsi:type"), Some("types:Nested"));
        assert_eq!(child.ns_decls().find(|(prefix, _)| *prefix == "types"), Some(("types", "https://example.invalid/inner-type/")));
        assert_eq!(child.text(), "Opaque payload");
        assert_eq!(child.ns_decls().find(|(prefix, _)| prefix.is_empty()), Some(("", "")), "a default namespace reset remains local");
        for element in std::iter::once(&tree).chain(tree.descendants()) {
            assert!(!element.ns_decls().any(|(prefix, uri)| !prefix.is_empty() && uri.is_empty()), "a namespace reset never becomes an empty prefixed binding");
        }
    }
}

#[test]
fn file_info_templates_only_apply_on_the_final_ok_as_one_undoable_file_info_step() {
    let mut session = session();
    let opening = session.active().unwrap().doc.metadata.xmp.clone();
    let steps = session.active().unwrap().history.past_len();
    let incoming = packet("<fixture:fromTemplate>Imported</fixture:fromTemplate>");
    let draft = session
        .execute("file.fileInfo", json!({"template":{"action":"apply","packet":incoming,"mode":"replaceMatching","fields":{"title":"Unsaved"}}}))
        .unwrap();
    assert_eq!(session.active().unwrap().doc.metadata.xmp, opening, "Cancel can discard this reply without rolling back any edit");
    assert_eq!(session.active().unwrap().history.past_len(), steps);
    session.execute("file.fileInfo", json!({"packet":draft["packet"]})).unwrap();
    assert_eq!(session.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(session.active().unwrap().history.undo_label(), Some("File Info"));
    let applied = session.active().unwrap().doc.metadata.xmp.clone();
    session.execute("edit.undo", json!({})).unwrap();
    assert_eq!(session.active().unwrap().doc.metadata.xmp, opening);
    session.execute("edit.redo", json!({})).unwrap();
    assert_eq!(session.active().unwrap().doc.metadata.xmp, applied);
}

#[test]
fn file_info_templates_refuse_bad_and_huge_packets_atomically() {
    let mut session = session();
    let before = session.active().unwrap().doc.clone();
    let revision = session.active().unwrap().revision;
    for input in [
        json!(""),
        json!("not XML"),
        json!("<unclosed>"),
        json!("<unrelated/>"),
        json!("<!DOCTYPE x><x/>"),
        json!(" ".repeat(MAX_TEMPLATE_BYTES + 1)),
        Value::Null,
    ] {
        for request in [json!({"packet":input}), json!({"template":{"action":"apply","packet":input}})] {
            assert!(session.execute("file.fileInfo", request).is_err());
            assert_eq!(session.active().unwrap().doc.metadata.xmp, before.metadata.xmp);
            assert_eq!(session.active().unwrap().revision, revision);
        }
    }
    assert!(merge_template(&packet(""), &packet(""), "guess").is_err());
}

#[test]
fn file_info_templates_supplied_aliases_are_read_and_updated_without_duplicate_properties() {
    let source = packet("<dc:title><rdf:Alt><rdf:li>Aliased title</rdf:li></rdf:Alt></dc:title>").replace("dc:", "d:").replace("xmlns:dc", "xmlns:d");
    let mut session = session();
    let reply = session.execute("file.fileInfo", json!({"packet":source})).unwrap();
    assert_eq!(reply["title"], "Aliased title");
    assert_eq!(session.execute("file.fileInfo", json!({})).unwrap()["title"], "Aliased title");
    let reply = session.execute("file.fileInfo", json!({"packet":source,"title":"Draft"})).unwrap();
    assert_eq!(reply["title"], "Draft");
    let tree = craft_xml::parse(session.active().unwrap().doc.metadata.xmp.as_deref().unwrap().as_bytes()).unwrap();
    assert_eq!(tree.find_all(craft_xml::Local("title")).count(), 1);
}

#[test]
fn file_info_templates_basic_edits_preserve_foreign_nested_and_other_subject_properties() {
    let source = packet(
        r#"<fixture:opaque><dc:title xmlns:dc="urn:foreign">Foreign nested</dc:title><dc:title>DC nested</dc:title></fixture:opaque><dc:title>Document title</dc:title>"#,
    ).replace("</rdf:RDF>", r#"<rdf:Description rdf:about="urn:other" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Other subject</dc:title></rdf:Description></rdf:RDF>"#);
    let mut session = session();
    for operation in [
        json!({"template":{"action":"export","base":source,"fields":{"title":"Draft"}}}),
        json!({"template":{"action":"apply","base":source,"packet":packet(""),"mode":"replaceMatching","fields":{"title":"Draft"}}}),
    ] {
        let reply = session.execute("file.fileInfo", operation).unwrap();
        let output = reply["packet"].as_str().unwrap();
        assert_eq!(read_file_info(Some(output))["title"], "Draft");
        let tree = craft_xml::parse(output.as_bytes()).unwrap();
        let opaque = tree.find(craft_xml::Local("opaque")).unwrap();
        assert_eq!(opaque.elements().map(|child| child.deep_text()).collect::<Vec<_>>(), ["Foreign nested", "DC nested"]);
        assert_eq!(opaque.elements().next().unwrap().attr("xmlns:dc"), Some("urn:foreign"));
        assert!(
            tree.find_all(craft_xml::Local("Description"))
                .any(|description| description.attr("rdf:about") == Some("urn:other") && description.deep_text() == "Other subject")
        );
        session.execute("file.fileInfo", json!({"packet":output,"title":"Accepted"})).unwrap();
        let accepted = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
        assert_eq!(read_file_info(Some(accepted))["title"], "Accepted");
        assert!(accepted.contains("Foreign nested") && accepted.contains("DC nested") && accepted.contains("Other subject"));
    }
}

#[test]
fn file_info_templates_reject_inherited_xml_context_without_changing_metadata() {
    let mut session = session();
    let before = session.active().unwrap().doc.metadata.xmp.clone();
    let steps = session.active().unwrap().history.past_len();
    for (ancestor, context) in
        [("rdf:RDF", "xml:base=\"https://example.invalid/base/\""), ("x:xmpmeta", "xml:lang=\"en\""), ("rdf:RDF", "xml:space=\"preserve\"")]
    {
        let source = packet(r#"<fixture:relative rdf:resource="item"/>"#).replacen(&format!("<{ancestor} "), &format!("<{ancestor} {context} "), 1);
        assert!(validate_template(&source).is_err());
        assert!(session.execute("file.fileInfo", json!({"packet":source})).is_err());
        assert!(session.execute("file.fileInfo", json!({"template":{"action":"apply","packet":source}})).is_err());
        assert_eq!(session.active().unwrap().doc.metadata.xmp, before);
        assert_eq!(session.active().unwrap().history.past_len(), steps);
    }
}

#[test]
fn file_info_templates_ordinary_command_updates_and_clears_namespace_aliases() {
    for source in [
        packet("<dc:title>Old</dc:title>").replace("dc:", "d:").replace("xmlns:dc", "xmlns:d"),
        packet("").replace("rdf:about=\"\"", "rdf:about=\"\" d:title=\"Old\"").replace("xmlns:dc=", "xmlns:d="),
    ] {
        let mut session = session();
        session
            .edit("Aliased metadata", |doc, _| {
                doc.metadata.xmp = Some(source.into());
                Ok(())
            })
            .unwrap();
        assert_eq!(session.execute("file.fileInfo", json!({"title":"New"})).unwrap()["title"], "New");
        assert_eq!(session.execute("file.fileInfo", json!({})).unwrap()["title"], "New");
        let xmp = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
        let tree = craft_xml::parse(xmp.as_bytes()).unwrap();
        assert_eq!(tree.find_all(craft_xml::Local("title")).count(), 1, "one replacement property");
        assert!(!xmp.contains("d:title"), "the equivalent alias is removed");
        assert_eq!(session.execute("file.fileInfo", json!({"title":""})).unwrap()["title"], "");
        let xmp = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
        assert_eq!(craft_xml::parse(xmp.as_bytes()).unwrap().find_all(craft_xml::Local("title")).count(), 0);
        assert!(!xmp.contains("d:title"));
    }
}

#[test]
fn file_info_templates_ordinary_command_preserves_lexical_envelope_and_untouched_properties() {
    let opaque = r#"<fixture:opaque note="é"><dc:title xmlns:dc="urn:foreign">Foreign</dc:title><dc:title>Nested</dc:title></fixture:opaque>"#;
    let subject = r#"<rdf:Description rdf:about="urn:other" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Other</dc:title></rdf:Description>"#;
    let mut source = packet(&format!("<!-- untouched comment --><?fixture keep?>{opaque}<dc:title>Old</dc:title>"))
        .replace("<x:xmpmeta ", "<x:xmpmeta x:xmptk=\"Authored wrapper\" ")
        .replace("rdf:about=\"\"", "rdf:about=\"\" xmp:CreatorTool=\"Unchanged tool\"")
        .replace("</rdf:RDF>", &format!("{subject}</rdf:RDF>"));
    source = format!("<?xpacket begin=\"\u{feff}\"?>\n{source}\n<?xpacket end=\"w\"?>");
    let mut session = session();
    session
        .edit("Lexical metadata", |doc, _| {
            doc.metadata.xmp = Some(source.clone().into());
            Ok(())
        })
        .unwrap();
    session.execute("file.fileInfo", json!({"title":"Old"})).unwrap();
    assert_eq!(session.active().unwrap().doc.metadata.xmp.as_deref(), Some(source.as_str()), "a no-op keeps every byte");
    session.execute("file.fileInfo", json!({"title":"Nouvelle étiquette"})).unwrap();
    let xmp = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
    for kept in [opaque, subject, "<!-- untouched comment -->", "<?fixture keep?>", "x:xmptk=\"Authored wrapper\"", "xmp:CreatorTool=\"Unchanged tool\""] {
        assert!(xmp.contains(kept), "untouched XML remains verbatim: {kept}");
    }
    assert!(xmp.starts_with("<?xpacket begin=\"\u{feff}\"?>\n"));
    assert!(xmp.ends_with("\n<?xpacket end=\"w\"?>"));
    assert_eq!(read_file_info(Some(xmp))["title"], "Nouvelle étiquette");
}

#[test]
fn file_info_templates_ordinary_unsupported_packets_keep_the_legacy_fallback() {
    for source in [packet("<dc:title>Old</dc:title>").replace("<rdf:RDF ", "<rdf:RDF xml:base=\"https://example.invalid/base/\" "), "<unclosed>".to_owned()] {
        assert!(validate_template(&source).is_err());
        let params = json!({"title":"New"});
        let expected = super::write_file_info(Some(&source), &params);
        let mut session = session();
        session
            .edit("Unsupported imported metadata", |doc, _| {
                doc.metadata.xmp = Some(source.into());
                Ok(())
            })
            .unwrap();
        session.execute("file.fileInfo", params).unwrap();
        assert_eq!(session.active().unwrap().doc.metadata.xmp.as_deref(), Some(expected.as_str()));
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn file_info_templates_native_export_list_and_capped_utf8_import() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("A.xmp");
    let second = dir.path().join("B.XMP");
    let mut session = session();
    for path in [&second, &first] {
        session.execute("file.fileInfo", json!({"template":{"action":"export","path":path,"fields":{"title":"Written draft"}}})).unwrap();
        let draft = session.execute("file.fileInfo", json!({"template":{"action":"apply","path":path}})).unwrap();
        assert_eq!(draft["fields"]["title"], "Written draft");
    }
    std::fs::write(dir.path().join("unrelated.txt"), "ignored").unwrap();
    std::fs::create_dir(dir.path().join("directory.xmp")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        std::fs::write(dir.path().join(std::ffi::OsStr::from_bytes(b"\xff.xmp")), "ignored").unwrap();
    }
    let listed = session.execute("file.fileInfo", json!({"template":{"action":"list","folder":dir.path()}})).unwrap();
    assert_eq!(listed["templates"].as_array().unwrap().iter().map(|entry| entry["name"].as_str().unwrap()).collect::<Vec<_>>(), ["A", "B"]);
    // A template linked in from another folder is listed; a link whose target is gone or is a folder is not.
    #[cfg(unix)]
    {
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::write(elsewhere.path().join("target.xmp"), "linked").unwrap();
        std::os::unix::fs::symlink(elsewhere.path().join("target.xmp"), dir.path().join("Linked.xmp")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path().join("missing.xmp"), dir.path().join("Dangling.xmp")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), dir.path().join("Folder.xmp")).unwrap();
        let listed = session.execute("file.fileInfo", json!({"template":{"action":"list","folder":dir.path()}})).unwrap();
        assert_eq!(listed["templates"].as_array().unwrap().iter().map(|entry| entry["name"].as_str().unwrap()).collect::<Vec<_>>(), ["A", "B", "Linked"]);
        for name in ["Linked.xmp", "Dangling.xmp", "Folder.xmp"] {
            std::fs::remove_file(dir.path().join(name)).unwrap();
        }
    }
    let bad = dir.path().join("bad.xmp");
    for bytes in [vec![0xff, 0xfe, 0x00], vec![b' '; MAX_TEMPLATE_BYTES + 1]] {
        std::fs::write(&bad, bytes).unwrap();
        assert!(session.execute("file.fileInfo", json!({"template":{"action":"apply","path":bad}})).is_err());
    }
    assert_eq!(session.execute("file.fileInfo", json!({})).unwrap()["title"], "Opening");
}

#[test]
fn file_info_templates_ordinary_edit_keeps_namespace_free_opaque_children_verbatim() {
    let opaque = r#"<fixture:opaque note="é"><child xmlns="">Payload &amp; bytes<!-- keep --><?fixture unchanged?><d:title xmlns:d="urn:foreign">Not the document title</d:title><item><leaf>Nested</leaf></item></child></fixture:opaque>"#;
    let source = packet(&format!("{opaque}<d:title>Old</d:title>")).replace("xmlns:dc=", "xmlns:d=");
    validate_template(&source).expect("namespace-free descendants of an opaque property are accepted");
    let mut session = session();
    session
        .edit("Opaque child metadata", |doc, _| {
            doc.metadata.xmp = Some(source.clone().into());
            Ok(())
        })
        .unwrap();
    let steps = session.active().unwrap().history.past_len();
    assert_eq!(session.execute("file.fileInfo", json!({"title":"New"})).unwrap()["title"], "New");
    let updated = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap().to_owned();
    assert!(updated.contains(opaque), "the opaque subtree keeps every original UTF-8 byte");
    assert!(!updated.contains("<d:title>Old</d:title>"), "the real document-subject alias is replaced");
    assert_eq!(session.active().unwrap().history.past_len(), steps + 1);
    session.execute("edit.undo", json!({})).unwrap();
    assert_eq!(session.active().unwrap().doc.metadata.xmp.as_deref(), Some(source.as_str()));
    session.execute("edit.redo", json!({})).unwrap();
    assert_eq!(session.active().unwrap().doc.metadata.xmp.as_deref(), Some(updated.as_str()));
    assert_eq!(session.execute("file.fileInfo", json!({"title":""})).unwrap()["title"], "");
    let cleared = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
    assert!(cleared.contains(opaque), "clearing a Basic field also leaves the opaque payload untouched");
    validate_template(cleared).unwrap();
}

#[test]
fn file_info_templates_still_require_namespaces_at_owned_property_boundaries() {
    for property in [r#"<title xmlns="">Unqualified</title>"#, r#"<d:title xmlns:d="">Unbound alias</d:title>"#] {
        let source = packet(property);
        assert!(validate_template(&source).is_err(), "an unqualified property is not an accepted template");
        let mut session = session();
        let before = session.active().unwrap().doc.metadata.xmp.clone();
        let steps = session.active().unwrap().history.past_len();
        assert!(session.execute("file.fileInfo", json!({"packet":source,"title":"New"})).is_err());
        assert_eq!(session.active().unwrap().doc.metadata.xmp, before);
        assert_eq!(session.active().unwrap().history.past_len(), steps);
    }
}

#[test]
fn sole_named_document_subject_reads_and_edits_without_moving_opaque_content() {
    let xmp = packet(r#"<dc:title><rdf:Alt><rdf:li xml:lang="x-default">Opening</rdf:li></rdf:Alt></dc:title><fixture:opaque>Keep me</fixture:opaque>"#)
        .replace("rdf:about=\"\"", "rdf:about=\"uuid:synthetic-document\"");
    let mut session = session();
    session
        .edit("Synthetic metadata", |doc, _| {
            doc.metadata.xmp = Some(xmp.clone().into());
            Ok(())
        })
        .unwrap();
    assert_eq!(session.execute("file.fileInfo", json!({})).unwrap()["title"], "Opening");
    let edit = json!({"title":"Changed"});
    let preview = super::file_info_preview(Some(&xmp), &edit);
    assert_eq!(session.execute("file.fileInfo", edit).unwrap()["title"], "Changed");
    let stored = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
    assert_eq!(stored, preview);
    assert!(stored.contains("<fixture:opaque>Keep me</fixture:opaque>"));
    assert!(stored.contains("rdf:about=\"uuid:synthetic-document\""));
    assert!(!stored.contains(">Opening<"));
}

#[test]
fn unchanged_keyword_draft_preserves_items_on_export_and_apply() {
    let xmp = packet("<dc:subject><rdf:Bag><rdf:li>Harbor, East</rdf:li></rdf:Bag></dc:subject>");
    let mut session = session();
    for (fields, expected) in [
        (json!({"keywords":"Harbor, East","title":"Draft"}), json!(["Harbor, East"])),
        (json!({"keywords":["Harbor","East"],"title":"Draft"}), json!(["Harbor", "East"])),
    ] {
        let exported = session.execute("file.fileInfo", json!({"template":{"action":"export","base":xmp,"fields":fields}})).unwrap();
        let applied =
            session.execute("file.fileInfo", json!({"template":{"action":"apply","mode":"append","base":xmp,"fields":fields,"packet":packet("")}})).unwrap();
        for reply in [exported, applied] {
            let read = read_file_info(reply["packet"].as_str());
            assert_eq!(read["title"], "Draft");
            assert_eq!(read["keywords"], expected);
        }
    }
}

#[test]
fn an_empty_secondary_subject_does_not_hide_the_named_document_title() {
    let xmp = packet("<dc:title>Sibling title</dc:title>")
        .replace("rdf:about=\"\"", "rdf:about=\"uuid:synthetic-sibling\"")
        .replace("</rdf:RDF>", "<rdf:Description rdf:about=\"uuid:another-subject\"/></rdf:RDF>");
    let mut session = session();
    session
        .edit("Synthetic metadata", |doc, _| {
            doc.metadata.xmp = Some(xmp.clone().into());
            Ok(())
        })
        .unwrap();
    assert_eq!(session.execute("file.fileInfo", json!({})).unwrap()["title"], "Sibling title");
    assert_eq!(session.execute("file.fileInfo", json!({"title":"Document title"})).unwrap()["title"], "Document title");
    let stored = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
    assert!(!stored.contains("Sibling title"));
    assert!(stored.contains("rdf:about=\"uuid:synthetic-sibling\""));
    assert!(stored.contains("<rdf:Description rdf:about=\"uuid:another-subject\"/>"));
}

#[test]
fn file_info_templates_named_source_targets_the_receiving_document() {
    let base = packet("<dc:title>Old</dc:title><dc:subject><rdf:Bag><rdf:li>First</rdf:li></rdf:Bag></dc:subject>");
    let incoming = packet("<dc:title>New</dc:title><dc:subject><rdf:Bag><rdf:li>Second</rdf:li></rdf:Bag></dc:subject>")
        .replace("rdf:about=\"\"", "rdf:about=\"uuid:source\"");
    for (mode, expected) in [("append", json!(["First", "Second"])), ("replaceMatching", json!(["Second"]))] {
        let merged = merge_template(&base, &incoming, mode).unwrap();
        let fields = read_file_info(Some(&merged));
        assert_eq!(fields["title"], "New");
        assert_eq!(fields["keywords"], expected);
        assert!(!merged.contains("uuid:source"));
    }
}

#[test]
fn file_info_templates_replace_all_ignores_unsupported_base_and_blank_export_starts_empty() {
    let mut session = session();
    let incoming = packet("<dc:title>Imported</dc:title>");
    for base in [" ", "<invalid>"] {
        let reply = session.execute("file.fileInfo", json!({"template":{"action":"apply","base":base,"packet":incoming}})).unwrap();
        assert_eq!(reply["fields"]["title"], "Imported");
    }
    let exported = session.execute("file.fileInfo", json!({"template":{"action":"export","base":" ","fields":{"title":"Draft"}}})).unwrap();
    assert_eq!(read_file_info(exported["packet"].as_str())["title"], "Draft");
    assert!(session.execute("file.fileInfo", json!({"template":{"action":"export","base":"<invalid>"}})).is_err());
}

#[test]
fn file_info_templates_edit_bom_prefixed_packet_without_damaging_its_neighbors() {
    let source = format!("\u{feff}{}", packet("<fixture:before>é</fixture:before><dc:title>Old</dc:title><fixture:after>Keep</fixture:after>"));
    let result = super::file_info_preview(Some(&source), &json!({"title":"Updated"}));
    assert!(result.starts_with('\u{feff}'));
    assert!(result.contains("<fixture:before>é</fixture:before><fixture:after>Keep</fixture:after>"));
    assert_eq!(read_file_info(Some(&result))["title"], "Updated");
}

#[test]
fn file_info_templates_edit_keeps_the_first_named_subject_ahead_of_a_sibling_title() {
    let sibling = r#"<rdf:Description rdf:about="uuid:B" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Other</dc:title></rdf:Description>"#;
    let source = packet("<dc:title>First</dc:title>").replace("rdf:about=\"\"", "rdf:about=\"uuid:A\"").replace("</rdf:RDF>", &format!("{sibling}</rdf:RDF>"));
    assert_eq!(read_file_info(Some(&source))["title"], "First");
    let edited = super::file_info_preview(Some(&source), &json!({"title":"Edited"}));
    assert!(edited.contains(sibling));
    assert_eq!(read_file_info(Some(&edited))["title"], "Edited");
    let mut session = session();
    let exported = session.execute("file.fileInfo", json!({"template":{"action":"export","base":source,"fields":{"title":"Edited"}}})).unwrap();
    assert_eq!(read_file_info(exported["packet"].as_str())["title"], "Edited");
}

#[test]
fn file_info_reads_and_clears_fields_spread_over_two_subjects() {
    // An edit on an older version left the other fields on the file's own subject.
    let named =
        packet("<dc:creator><rdf:Seq><rdf:li>Author</rdf:li></rdf:Seq></dc:creator><dc:title>Older title</dc:title><rights:Marked>True</rights:Marked>")
            .replace("rdf:about=\"\"", "rdf:about=\"uuid:x\" xmlns:rights=\"http://ns.adobe.com/xap/1.0/rights/\"");
    let edited = r#"<rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Title</dc:title></rdf:Description></rdf:RDF>"#;
    let source = named.replace("</rdf:RDF>", edited);
    let mut session = session();
    session
        .edit("Two subjects", |doc, _| {
            doc.metadata.xmp = Some(source.into());
            Ok(())
        })
        .unwrap();
    let shown = session.execute("file.fileInfo", json!({})).unwrap();
    assert_eq!((&shown["title"], &shown["author"], &shown["copyrightStatus"]), (&json!("Title"), &json!("Author"), &json!("copyrighted")));
    assert!(super::copyright_marked(session.active().unwrap().doc.metadata.xmp.as_deref()));
    let cleared = session.execute("file.fileInfo", json!({"title":"","copyrightStatus":"publicDomain"})).unwrap();
    assert_eq!((&cleared["title"], &cleared["author"], &cleared["copyrightStatus"]), (&json!(""), &json!("Author"), &json!("publicDomain")));
    assert!(!super::copyright_marked(session.active().unwrap().doc.metadata.xmp.as_deref()));
}

/// The older writer's packets: the file's own metadata under `uuid:x`, and the one title edit
/// under an empty subject, which is what this version's File Info shows as the selected one.
fn split_subjects() -> String {
    let named = packet(
        "<dc:creator><rdf:Seq><rdf:li>Author</rdf:li></rdf:Seq></dc:creator><dc:rights><rdf:Alt><rdf:li xml:lang=\"x-default\">Copyright 2026</rdf:li></rdf:Alt></dc:rights><dc:description>Described</dc:description><dc:title>Older title</dc:title><fixture:opaque>Keep me</fixture:opaque>",
    )
    .replace("rdf:about=\"\"", "rdf:about=\"uuid:x\"");
    let edited = r#"<rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Edited name</rdf:li></rdf:Alt></dc:title></rdf:Description></rdf:RDF>"#;
    named.replace("</rdf:RDF>", edited)
}

#[test]
fn every_reader_of_file_info_sees_fields_stored_under_a_second_subject() {
    let source = split_subjects();
    let shown = read_file_info(Some(&source));
    assert_eq!(
        (&shown["title"], &shown["author"], &shown["copyright"], &shown["description"]),
        (&json!("Edited name"), &json!("Author"), &json!("Copyright 2026"), &json!("Described"))
    );
    let mut session = session();
    session
        .edit("Two subjects", |doc, _| {
            doc.metadata.xmp = Some(source.clone().into());
            Ok(())
        })
        .unwrap();
    let doc = session.active().unwrap().doc.clone();
    let copyright = crate::web_cmds::web_xmp(&doc, crate::web_cmds::WebMetadata::CopyrightAndContact).unwrap();
    assert!(copyright.contains("Copyright 2026") && copyright.contains("Author") && !copyright.contains("Edited name"));
    // An unchanged field is not written again: the edit leaves the stored subjects as they were.
    let edited =
        session.execute("file.fileInfo", json!({"title":"Edited name","author":"Author","copyright":"Copyright 2026","description":"Described"})).unwrap();
    assert_eq!(edited["author"], "Author");
    assert_eq!(session.active().unwrap().doc.metadata.xmp.as_deref(), Some(source.as_str()));
    // A cleared field is gone from the subject that would show in its place, and others stay.
    let cleared = session.execute("file.fileInfo", json!({"title":"","description":""})).unwrap();
    assert_eq!((&cleared["title"], &cleared["description"], &cleared["author"]), (&json!(""), &json!(""), &json!("Author")));
    let stored = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
    assert!(!stored.contains("Older title") && !stored.contains("Described") && stored.contains("<fixture:opaque>Keep me</fixture:opaque>"));
    assert_eq!(read_file_info(Some(stored))["copyright"], "Copyright 2026");
}

#[test]
fn clearing_a_field_removes_it_from_every_subject_whatever_prefix_it_is_written_with() {
    let source = packet("<dc:title>Own title</dc:title>").replace(
        "</rdf:RDF>",
        r#"<rdf:Description rdf:about="uuid:aliased" xmlns:d="http://purl.org/dc/elements/1.1/" xmlns:rights="http://ns.adobe.com/xap/1.0/rights/"><d:title>Other title</d:title><d:description>Aliased description</d:description><rights:Marked>True</rights:Marked></rdf:Description></rdf:RDF>"#,
    );
    assert_eq!(read_file_info(Some(&source))["description"], "Aliased description");
    assert!(super::copyright_marked(Some(&source)), "the tab's © reads the same alias");
    let mut session = session();
    session
        .edit("Aliased subject", |doc, _| {
            doc.metadata.xmp = Some(source.clone().into());
            Ok(())
        })
        .unwrap();
    let after = session.execute("file.fileInfo", json!({"title":"","description":"","copyrightStatus":"unknown"})).unwrap();
    assert_eq!((&after["title"], &after["description"], &after["copyrightStatus"]), (&json!(""), &json!(""), &json!("unknown")));
    let stored = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
    assert!(!stored.contains("Other title") && !stored.contains("Own title") && !stored.contains("Aliased description") && !stored.contains("rights:Marked"));
    assert!(!super::copyright_marked(Some(stored)));
}

#[test]
fn clearing_a_field_also_removes_its_attribute_form_on_another_subject() {
    let source = packet("<dc:title>Own title</dc:title>").replace(
        "</rdf:RDF>",
        r#"<rdf:Description rdf:about="uuid:attributes" xmlns:d="http://purl.org/dc/elements/1.1/" d:description="Attribute form" d:format="kept"/></rdf:RDF>"#,
    );
    assert_eq!(read_file_info(Some(&source))["description"], "Attribute form");
    let mut session = session();
    session
        .edit("Attribute subject", |doc, _| {
            doc.metadata.xmp = Some(source.clone().into());
            Ok(())
        })
        .unwrap();
    assert_eq!(session.execute("file.fileInfo", json!({"description":""})).unwrap()["description"], "");
    let stored = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
    assert!(!stored.contains("Attribute form") && stored.contains(r#"d:format="kept""#));
}

/// An `rdf:RDF` inside an opaque property is content, not a subject: clearing the title leaves its title.
#[test]
fn clearing_a_field_leaves_a_title_inside_an_opaque_rdf_property() {
    let nested = r#"<fixture:opaque><rdf:RDF><rdf:Description xmlns:d="http://purl.org/dc/elements/1.1/" d:description="Nested description"><d:title>Nested title</d:title></rdf:Description></rdf:RDF></fixture:opaque>"#;
    let source = packet(&format!("<dc:title>Own title</dc:title><dc:description>Own description</dc:description>{nested}"));
    let mut session = session();
    session
        .edit("Nested RDF", |doc, _| {
            doc.metadata.xmp = Some(source.clone().into());
            Ok(())
        })
        .unwrap();
    session.execute("file.fileInfo", json!({"title":"","description":""})).unwrap();
    let stored = session.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
    assert!(!stored.contains("Own title") && !stored.contains("Own description"), "{stored}");
    assert!(stored.contains("<d:title>Nested title</d:title>") && stored.contains(r#"d:description="Nested description""#), "{stored}");
}

#[test]
fn public_domain_wins_over_a_copyrighted_mark_on_another_subject() {
    let source = packet("<dc:title>Own title</dc:title>").replace(
        "</rdf:RDF>",
        r#"<rdf:Description rdf:about="urn:other" xmlns:rights="http://ns.adobe.com/xap/1.0/rights/"><rights:Marked>True</rights:Marked></rdf:Description></rdf:RDF>"#,
    );
    assert!(super::copyright_marked(Some(&source)));
    let edited = super::file_info_preview(Some(&source), &json!({"copyrightStatus":"publicDomain"}));
    assert_eq!(read_file_info(Some(&edited))["copyrightStatus"], "publicDomain");
    assert!(!super::copyright_marked(Some(&edited)));
}

#[test]
fn a_recorded_import_merges_into_the_metadata_of_the_document_it_is_played_on() {
    let mut session = session();
    let template = packet("<dc:title>Imported</dc:title><fixture:imported>From the template</fixture:imported>");
    // What File Info's OK sends after an import: the Basic fields the merge shows, and what was imported.
    let applied = session.execute("file.fileInfo", json!({"template":{"action":"apply","packet":template,"mode":"replaceMatching"}})).unwrap();
    let mut step = applied["fields"].clone();
    step["imports"] = json!([{"packet":template,"mode":"replaceMatching"}]);
    session.execute("actions.record", json!({"name":"Import template"})).unwrap();
    session.execute("file.fileInfo", step).unwrap();
    session.execute("actions.stop", json!({})).unwrap();
    let first = session.active().unwrap().doc.metadata.xmp.clone().unwrap();
    assert!(first.contains("From the template") && first.contains("Retain"));

    session.execute("file.new", json!({"width":8,"height":8})).unwrap();
    session
        .edit("Second document metadata", |doc, _| {
            doc.metadata.xmp = Some(packet("<dc:title>Second</dc:title><fixture:second>Only on the second</fixture:second>").into());
            Ok(())
        })
        .unwrap();
    session.execute("actions.play", json!({"action":"Import template"})).unwrap();
    let played = session.active().unwrap().doc.metadata.xmp.clone().unwrap();
    assert_eq!(read_file_info(Some(&played))["title"], "Imported");
    assert!(played.contains("Only on the second"), "the document keeps its own property");
    assert!(played.contains("From the template"));
    assert!(!played.contains("Retain"), "nothing of the first document's metadata is copied");

    // An import and a finished packet are two ways to say the same thing: one is enough.
    assert!(session.execute("file.fileInfo", json!({"imports":[{"packet":template,"mode":"append"}],"packet":template})).is_err());
    assert!(session.execute("file.fileInfo", json!({"imports":"template"})).is_err());
}

#[test]
fn applying_a_template_also_returns_the_pages_of_the_merged_metadata() {
    let mut session = session();
    session
        .edit("History text", |doc, _| {
            doc.metadata.xmp = Some(
                packet("<dc:title>Opening</dc:title><photoshop:History>Old history</photoshop:History>")
                    .replace("xmlns:dc=", "xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\" xmlns:dc=")
                    .into(),
            );
            Ok(())
        })
        .unwrap();
    assert_eq!(session.execute("file.fileInfo", json!({})).unwrap()["history"], "Old history");
    let template = packet("<dc:title>Imported</dc:title>");
    let cleared = session.execute("file.fileInfo", json!({"template":{"action":"apply","packet":template,"mode":"replaceAll"}})).unwrap();
    assert_eq!(cleared["history"], "");
    let kept = session.execute("file.fileInfo", json!({"template":{"action":"apply","packet":template,"mode":"replaceMatching"}})).unwrap();
    assert_eq!(kept["history"], "Old history");
    assert!(cleared["camera"].is_object() && cleared["gps"].is_object());
}
