use serde_json::json;

use super::{encode, open_bytes_as};

#[test]
fn file_info_reads_and_preserves_photoshop_history_in_psd_tiff_and_jpeg() {
    let cases = [
        (r#"<r:Description r:about="" p:History="  Opened&#10;   Saved &amp; closed  "/>"#, "  Opened\n   Saved & closed  "),
        (
            r#"<r:Description r:about=""><p:History>  Opened
  <![CDATA[<dc:title>example</dc:title>]]> &amp; closed  </p:History></r:Description>"#,
            "  Opened\n  <dc:title>example</dc:title> & closed  ",
        ),
    ];
    for (property, expected) in cases {
        let packet = format!(
            r#"<meta:xmpmeta xmlns:meta="adobe:ns:meta/"><r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:p="http://ns.adobe.com/photoshop/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/">{property}<r:Description r:about=""><dc:title xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Alt><rdf:li xml:lang="x-default">Original</rdf:li></rdf:Alt></dc:title></r:Description></r:RDF></meta:xmpmeta>"#
        );
        let mut source = crate::session();
        source.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
        source
            .edit("History fixture", |doc, _| {
                doc.metadata.xmp = Some(packet.clone().into());
                Ok(())
            })
            .unwrap();
        for name in ["history.psd", "history.tif", "history.jpg"] {
            let (bytes, _) = encode(&source.active().unwrap().doc, name, None).unwrap();
            let mut session = crate::session();
            open_bytes_as(&mut session, name, &bytes, None, None).unwrap();
            let mut info = session.execute("file.fileInfo", json!({})).unwrap();
            assert_eq!(info["history"], expected, "{name}");
            // The literal tag in the History CDATA must never be mistaken for the actual title.
            assert_eq!(info["title"], "Original", "{name}");
            let camera = info["camera"].clone();
            info["title"] = json!("Revised");
            info["history"] = json!("Cannot replace stored history");
            info["camera"] = json!({"make": "Cannot replace stored camera"});
            let edited = session.execute("file.fileInfo", info).unwrap();
            assert_eq!(edited["title"], "Revised", "{name}");
            assert_eq!(edited["history"], expected, "{name}");
            assert_eq!(edited["camera"], camera, "{name}");
            assert!(session.active().unwrap().doc.metadata.xmp.as_deref().unwrap().contains(property), "original property in {name}");
        }
    }
}

#[test]
fn file_info_does_not_take_history_from_a_foreign_namespace_or_nested_description() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    assert_eq!(session.execute("file.fileInfo", json!({})).unwrap()["history"], "");
    let packet = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:p="http://ns.adobe.com/photoshop/1.0/" xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/"><rdf:Description><p:History xmlns:p="urn:foreign">Foreign</p:History><xmpMM:History><rdf:Seq><rdf:li><rdf:Description p:History="Nested"/></rdf:li></rdf:Seq></xmpMM:History></rdf:Description></rdf:RDF>"#;
    session
        .edit("History decoys", |doc, _| {
            doc.metadata.xmp = Some(packet.into());
            Ok(())
        })
        .unwrap();
    assert_eq!(session.execute("file.fileInfo", json!({})).unwrap()["history"], "");
}

const PS: &str = "http://ns.adobe.com/photoshop/1.0/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

fn with_history_of(packet: &str, text: &str) -> String {
    let written = super::with_history(Some(packet), text).unwrap_or_else(|| panic!("the packet cannot take the text: {packet}"));
    assert_eq!(super::file_history(Some(&written)), text, "{written}");
    written
}

/// The writer changes the property the reader reads and nothing else: a History of a foreign
/// namespace and one on a nested description are not it, and both survive a logged save.
#[test]
fn the_history_writer_leaves_foreign_and_nested_history_alone_through_a_logged_save() {
    let foreign = r#"<p:History xmlns:p="urn:foreign">Foreign</p:History>"#;
    let nested = r#"<rdf:Description p:History="Nested"/>"#;
    let packet = format!(
        r#"<rdf:RDF xmlns:rdf="{RDF}" xmlns:p="{PS}" xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/"><rdf:Description>{foreign}<xmpMM:History><rdf:Seq><rdf:li>{nested}</rdf:li></rdf:Seq></xmpMM:History></rdf:Description></rdf:RDF>"#
    );
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    session
        .edit("History decoys", |doc, _| {
            doc.metadata.xmp = Some(packet.clone().into());
            Ok(())
        })
        .unwrap();
    assert!(session.active_mut().unwrap().append_logged_history("Logged\n"));
    let xmp = session.active().unwrap().doc.metadata.xmp.clone().unwrap();
    assert!(xmp.contains(&packet[..packet.len() - "</rdf:RDF>".len()]), "the packet is kept as it was, with the property added: {xmp}");
    let (bytes, _) = encode(&session.active().unwrap().doc, "history.psd", None).unwrap();
    let mut reopened = crate::session();
    open_bytes_as(&mut reopened, "history.psd", &bytes, None, None).unwrap();
    let kept = reopened.active().unwrap().doc.metadata.xmp.clone().unwrap();
    assert!(kept.contains(foreign) && kept.contains(nested), "{kept}");
    assert_eq!(reopened.execute("file.fileInfo", json!({})).unwrap()["history"], "Logged\n");
}

/// A History whose namespace is declared on the property itself, or that is in the default
/// namespace, is read, so it is the one extended: its start tag stays, and no second property
/// is added beside it.
#[test]
fn a_history_with_its_own_declaration_or_in_the_default_namespace_is_extended_in_place() {
    let head = format!(r#"<rdf:RDF xmlns:rdf="{RDF}"><rdf:Description rdf:about="">"#);
    for property in [
        format!(r#"<p:History xmlns:p="{PS}">Earlier</p:History>"#),
        format!(r#"<History xmlns="{PS}">Earlier</History>"#),
        format!(r#"<p:History xmlns:p="{PS}" xml:lang="en">Earlier</p:History>"#),
    ] {
        let packet = format!("{head}{property}</rdf:Description></rdf:RDF>");
        let written = with_history_of(&packet, "Earlier\nLogged\n");
        let tag = &property[..property.find('>').unwrap() + 1];
        assert!(written.contains(tag), "the start tag with its declaration stays: {written}");
        assert_eq!(written.matches("History").count(), 2, "one property: {written}");
    }
}

/// An empty History element, one held as an attribute and one beside other attributes take the
/// text where they are.
#[test]
fn an_empty_or_attribute_history_takes_the_text_in_place() {
    let head = format!(r#"<rdf:RDF xmlns:rdf="{RDF}">"#);
    let cases = [
        format!(r#"{head}<rdf:Description xmlns:p="{PS}"><p:History/></rdf:Description></rdf:RDF>"#),
        format!(
            r#"{head}<rdf:Description xmlns:p="{PS}" p:History='Earlier "quoted"' xmlns:dc="http://purl.org/dc/elements/1.1/" dc:format="image/png"/></rdf:RDF>"#
        ),
    ];
    for packet in cases {
        let written = with_history_of(&packet, "Logged 'one' & \"two\"\nnext\n");
        let names = if packet.contains("<p:History/>") { 2 } else { 1 };
        assert_eq!(written.matches("History").count(), names, "no second property: {written}");
        if packet.contains("dc:format") {
            assert!(written.contains(r#"dc:format="image/png""#) && written.contains(r#"xmlns:dc="http://purl.org/dc/elements/1.1/""#), "{written}");
        }
    }
}

/// A restored document keeps its own History when nothing was logged, and takes the lines the
/// log wrote when it did, whichever way it was brought back: Revert's Undo and Redo.
#[test]
fn undoing_a_revert_restores_the_files_own_history_and_only_adds_what_was_logged() {
    let packet = |history: &str| {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="{RDF}"><rdf:Description rdf:about="" xmlns:photoshop="{PS}" photoshop:History="{history}"/></rdf:RDF></x:xmpmeta>"#
        )
    };
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.edit("History A", |doc, _| {
        doc.metadata.xmp = Some(packet("A&#xA;").into());
        Ok(())
    })
    .unwrap();
    let mut on_disk = (*s.active().unwrap().doc).clone();
    on_disk.metadata.xmp = Some(packet("B&#xA;").into());
    let (bytes, _) = encode(&on_disk, "reverted.psd", None).unwrap();
    s.active_mut().unwrap().path = Some("/nowhere/reverted.psd".into());
    let history = |s: &crate::Session| super::file_history(s.active().unwrap().doc.metadata.xmp.as_deref());

    super::revert_with(&mut s, &bytes).unwrap();
    assert_eq!(history(&s), "B\n");
    assert!(s.undo());
    assert_eq!(history(&s), "A\n", "nothing was logged: the restored document keeps its own History");
    assert!(s.redo());
    assert_eq!(history(&s), "B\n");

    assert!(s.active_mut().unwrap().append_logged_history("Logged\n"));
    assert_eq!(history(&s), "B\nLogged\n");
    assert!(s.undo());
    assert_eq!(history(&s), "A\nLogged\n", "the logged line is carried, the file's own text is not");
    assert!(s.redo());
    assert_eq!(history(&s), "B\nLogged\n");
}

#[test]
fn undo_keeps_the_logged_lines_when_the_restored_packet_cannot_take_them() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.edit("Packet without RDF", |doc, _| {
        doc.metadata.xmp = Some("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"></x:xmpmeta>".into());
        Ok(())
    })
    .unwrap();
    s.edit("Packet with RDF", |doc, _| {
        doc.metadata.xmp = super::with_history(None, "Earlier\n").map(Into::into);
        Ok(())
    })
    .unwrap();
    assert!(s.active_mut().unwrap().append_logged_history("Logged\n"));
    let history = |s: &crate::Session| super::file_history(s.active().unwrap().doc.metadata.xmp.as_deref());
    assert_eq!(history(&s), "Earlier\nLogged\n");
    assert!(s.undo());
    assert_eq!(history(&s), "Logged\n", "the restored packet has no place for the line: it gives way to one that holds it");
    assert!(s.redo());
    assert_eq!(history(&s), "Earlier\nLogged\n");
}

#[test]
fn undo_leaves_a_restored_packet_with_properties_as_it_is_when_it_cannot_take_the_lines() {
    let cut_off = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Kept</rdf:li></rdf:Alt></dc:title>"#;
    assert!(!super::holds_no_metadata(cut_off));
    for empty in ["", "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">", "<?xpacket begin=''?><!-- <dc:title/> --><x:xmpmeta><rdf:RDF>", "<rdf:RDF/>"] {
        assert!(super::holds_no_metadata(empty), "{empty}");
    }
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.edit("Cut-off packet", |doc, _| {
        doc.metadata.xmp = Some(cut_off.into());
        Ok(())
    })
    .unwrap();
    s.edit("Packet with RDF", |doc, _| {
        doc.metadata.xmp = super::with_history(None, "Earlier\n").map(Into::into);
        Ok(())
    })
    .unwrap();
    assert!(s.active_mut().unwrap().append_logged_history("Logged\n"));
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.metadata.xmp.as_deref(), Some(cut_off), "the title is still there");
    assert_eq!(s.active().unwrap().logged_history(), "Logged\n", "the line stays kept for a packet that can take it");
    assert!(s.redo());
    assert_eq!(super::file_history(s.active().unwrap().doc.metadata.xmp.as_deref()), "Earlier\nLogged\n");
}
