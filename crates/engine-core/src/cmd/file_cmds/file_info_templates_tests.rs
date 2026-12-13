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
    let listed = session.execute("file.fileInfo", json!({"template":{"action":"list","folder":dir.path()}})).unwrap();
    assert_eq!(listed["templates"].as_array().unwrap().iter().map(|entry| entry["name"].as_str().unwrap()).collect::<Vec<_>>(), ["A", "B"]);
    let bad = dir.path().join("bad.xmp");
    for bytes in [vec![0xff, 0xfe, 0x00], vec![b' '; MAX_TEMPLATE_BYTES + 1]] {
        std::fs::write(&bad, bytes).unwrap();
        assert!(session.execute("file.fileInfo", json!({"template":{"action":"apply","path":bad}})).is_err());
    }
    assert_eq!(session.execute("file.fileInfo", json!({})).unwrap()["title"], "Opening");
}
