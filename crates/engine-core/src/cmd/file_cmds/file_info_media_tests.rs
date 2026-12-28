use super::*;
use photocraft_doc::Document;

const FOREIGN: &str = "<keep:property keep:note='untouched'><!-- retain -->  value &amp; more </keep:property>";
const TIMECODE_FORMAT: &str = "dm:timeFormat='25Timecode'";

fn packet() -> String {
    format!(
        r#"<m:xmpmeta xmlns:m="adobe:ns:meta/">
<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<r:Description r:about="" xmlns:dm="http://ns.adobe.com/xmp/1.0/DynamicMedia/"
 xmlns:dim="http://ns.adobe.com/xap/1.0/sType/Dimensions#" xmlns:keep="urn:photocraft:test" dm:artist='Prior artist' dm:loop="True"
 dm:trackNumber='4' dm:audioSampleRate="48000" dm:takeNumber="14">
 {FOREIGN}
 <dm:duration r:parseType="Resource"><dm:value>320</dm:value><dm:scale>1/25</dm:scale></dm:duration>
 <dm:videoFrameSize><r:Description dim:w="2048" dim:h="1080"/></dm:videoFrameSize>
 <dm:startTimecode r:parseType="Resource"><dm:timeValue>01:00:00:04</dm:timeValue></dm:startTimecode>
 <dm:altTimecode><r:Description {TIMECODE_FORMAT} dm:timeValue='00:09:00:03'/></dm:altTimecode>
</r:Description></r:RDF></m:xmpmeta>"#
    )
}

fn with_packet(packet: Option<&str>) -> Session {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    session
        .edit("Fixture", |doc, _| {
            doc.metadata.xmp = packet.map(Into::into);
            Ok(())
        })
        .unwrap();
    session
}

fn document(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

#[test]
fn file_info_media_reads_namespaced_rdf_and_optional_struct_members() {
    let mut s = with_packet(Some(&packet()));
    let info = s.execute("file.fileInfo", json!({})).unwrap();
    assert_eq!(info["artist"], "Prior artist");
    assert_eq!(info["sampleRate"], "48000");
    assert_eq!(info["trackNumber"], "4");
    assert_eq!(info["shotTake"], "14");
    assert_eq!(info["loop"], true);
    assert_eq!(info["durationValue"], "320");
    assert_eq!(info["durationScale"], "1/25");
    assert_eq!(info["frameWidth"], "2048");
    assert_eq!(info["frameHeight"], "1080");
    assert_eq!(info["startTimecode"], "01:00:00:04");
    assert_eq!(info["alternateTimecode"], "00:09:00:03");
    assert_eq!(info["sampleType"], "");
    assert_eq!(s.execute("file.fileInfo", json!({"trackNumber": "17", "frameWidth": "1", "loop": false})).unwrap(), info);
}

#[test]
fn file_info_media_edits_keep_other_bytes_and_are_one_undoable_psd_roundtrip() {
    let before = packet();
    let mut s = with_packet(Some(&before));
    let params = json!({
        "title": "Music & Film", "copyright": "Our copyright",
        "artist": "A < B", "comments": "First\nSecond", "releaseDate": "2024/05/06 07:08:09",
        "shotDate": "2024", "shotTake": "Workshop", "alternateTimecode": "00:19:12:02",
    });
    let info = s.execute("file.fileInfo", params.clone()).unwrap();
    let after = document(&s).metadata.xmp.clone().unwrap();
    assert!(after.contains(FOREIGN));
    assert!(after.contains(TIMECODE_FORMAT));
    assert!(after.contains("dm:takeNumber=\"14\""));
    assert!(!after.contains("Prior artist"));
    for (key, value) in params.as_object().unwrap() {
        if key != "releaseDate" {
            assert_eq!(&info[key], value);
        }
    }
    assert_eq!(info["releaseDate"], "2024-05-06T07:08:09");

    s.execute("file.fileInfo", json!({"artist": "A < B", "releaseDate": "2024/05/06 07:08:09"})).unwrap();
    assert!(s.undo());
    assert_eq!(document(&s).metadata.xmp.as_deref(), Some(before.as_str()));
    assert!(s.redo());
    assert_eq!(document(&s).metadata.xmp.as_ref(), Some(&after));

    let (bytes, _) = encode(document(&s), "media.psd", None).unwrap();
    let imported = photocraft_io::import("media.psd", &bytes).unwrap().document;
    assert_eq!(imported.metadata.xmp.as_ref(), Some(&after));
}

#[test]
fn file_info_media_rejects_hostile_values_without_admitting_other_edits() {
    let before = packet();
    let mut s = with_packet(Some(&before));
    for bad in [
        json!({"title": "No", "artist": ["unexpected"]}),
        json!({"scene": "No", "releaseDate": "2025/02/30 25:61:00"}),
        json!({"scene": "No", "shotDate": "letters"}),
        json!({"album": "x".repeat(128 * 1024)}),
        json!({"comments": "bad\u{0}XML"}),
        json!({"tempo": "NaN"}),
    ] {
        assert!(matches!(s.execute("file.fileInfo", bad), Err(EngineError::BadParams { .. })));
        assert_eq!(document(&s).metadata.xmp.as_deref(), Some(before.as_str()));
    }
    assert!(s.undo());
    assert_ne!(document(&s).metadata.xmp.as_deref(), Some(before.as_str()));
}

#[test]
fn file_info_media_rejects_invalid_basic_xml_atomically() {
    let before = packet();
    let mut s = with_packet(Some(&before));
    let history = s.active().unwrap().history.past_len();
    for (key, value) in [
        ("author", json!("bad\u{0}XML")),
        ("authorTitle", json!("bad\u{1}XML")),
        ("description", json!("bad\u{fffe}XML")),
        ("keywords", json!("fine; bad\u{0}XML")),
        ("copyrightUrl", json!("bad\u{ffff}XML")),
        ("author", json!(["fine", "bad\u{0}XML"])),
        ("keywords", json!(["fine", "bad\u{0}XML"])),
    ] {
        let mut edit = json!({"artist": "Must not be saved"});
        edit[key] = value;
        let preview = checked_file_info_preview(Some(&before), &edit);
        assert!(matches!(preview, Err(EngineError::BadParams { msg, .. }) if msg.starts_with(key)));
        let accepted = s.execute("file.fileInfo", edit);
        assert!(matches!(accepted, Err(EngineError::BadParams { msg, .. }) if msg.starts_with(key)));
        assert_eq!(document(&s).metadata.xmp.as_deref(), Some(before.as_str()));
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
}

#[test]
fn file_info_media_keeps_valid_basic_text_arrays_and_clearing() {
    let before = packet();
    let mut s = with_packet(Some(&before));
    let edit = json!({
        "artist": "New & Artist",
        "author": ["Ada & Co", "B < C"],
        "authorTitle": "Director",
        "description": "First\nSecond < third & fourth",
        "keywords": ["one & two", "three < four"],
        "copyrightUrl": "https://example.invalid/?a=1&b=2",
    });
    let preview = checked_file_info_preview(Some(&before), &edit).unwrap();
    let info = s.execute("file.fileInfo", edit.clone()).unwrap();
    assert_eq!(document(&s).metadata.xmp.as_deref(), Some(preview.as_str()));
    assert_eq!(info["author"], "Ada & Co; B < C");
    for key in ["artist", "authorTitle", "description", "keywords", "copyrightUrl"] {
        assert_eq!(info[key], edit[key]);
    }
    let later = s.execute("file.fileInfo", json!({"artist": "Later artist", "author": null, "keywords": null, "copyrightUrl": null})).unwrap();
    assert_eq!(later["artist"], "Later artist");
    assert_eq!(later["author"], "");
    assert_eq!(later["keywords"], json!([]));
    assert_eq!(later["copyrightUrl"], "");
    assert_eq!(later["description"], edit["description"]);
}

#[test]
fn file_info_media_noop_does_not_create_xmp_and_edit_works_without_packet() {
    let mut s = with_packet(None);
    let absent = s.execute("file.fileInfo", json!({"album": "", "title": "", "loop": true})).unwrap();
    assert_eq!(absent["loop"], Value::Null);
    assert_eq!(document(&s).metadata.xmp, None);
    let back = s.execute("file.fileInfo", json!({"album": "Sessions", "shotDate": "2025-05", "alternateTimecode": "00:01:00:01"})).unwrap();
    assert_eq!(back["album"], "Sessions");
    assert_eq!(back["shotDate"], "2025-05");
    assert_eq!(back["alternateTimecode"], "00:01:00:01");
    assert!(s.undo());
    assert_eq!(document(&s).metadata.xmp, None);
}

#[test]
fn file_info_media_artist_preview_matches_ok_for_a_self_closing_rdf_root() {
    let packet = r#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#"/>"#;
    for initial in [Some(packet), Some("  \n"), None] {
        let mut session = with_packet(initial);
        let edit = json!({"artist": "Synthetic Ensemble"});
        let preview = checked_file_info_preview(initial, &edit).unwrap();
        assert_eq!(document(&session).metadata.xmp.as_deref(), initial, "preview never writes");
        assert_eq!(session.execute("file.fileInfo", edit).unwrap()["artist"], "Synthetic Ensemble");
        assert_eq!(document(&session).metadata.xmp.as_deref(), Some(preview.as_str()));
    }
}

#[test]
fn file_info_media_artist_edit_preserves_an_unchanged_keyword_draft() {
    let stored = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:dc="http://purl.org/dc/elements/1.1/"><rdf:Description rdf:about=""><dc:subject><rdf:Bag><rdf:li>Harbor, East</rdf:li><rdf:li>Night</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF>"#;
    assert_eq!(read_file_info(Some(stored))["keywords"], json!(["Harbor, East", "Night"]));
    let mut session = with_packet(Some(stored));
    let edit = json!({"artist": "Synthetic Ensemble", "keywords": "Harbor, East; Night"});
    let preview = checked_file_info_preview(Some(stored), &edit).unwrap();
    assert_eq!(read_file_info(Some(&preview))["keywords"], json!(["Harbor, East", "Night"]));
    let accepted = session.execute("file.fileInfo", edit).unwrap();
    assert_eq!(accepted["artist"], "Synthetic Ensemble");
    assert_eq!(accepted["keywords"], json!(["Harbor, East", "Night"]));
    assert_eq!(document(&session).metadata.xmp.as_deref(), Some(preview.as_str()));
}

#[test]
fn file_info_media_fills_the_existing_shorthand_alternate_timecode() {
    // This packet is synthesized here, including the shorthand resource and aliased field prefix.
    let before = packet().replace(
        &format!("<dm:altTimecode><r:Description {TIMECODE_FORMAT} dm:timeValue='00:09:00:03'/></dm:altTimecode>"),
        "<dm:altTimecode xmlns:tc='http://ns.adobe.com/xmp/1.0/DynamicMedia/' tc:timeFormat='25Timecode' keep:note='retain'/>",
    );
    let mut s = with_packet(Some(&before));
    assert_eq!(s.execute("file.fileInfo", json!({})).unwrap()["alternateTimecode"], "");
    let value = "00:19:12:02";
    assert_eq!(s.execute("file.fileInfo", json!({"alternateTimecode": value})).unwrap()["alternateTimecode"], value);

    let after = document(&s).metadata.xmp.clone().unwrap();
    let xml = roxmltree::Document::parse(&after).unwrap();
    let dm = "http://ns.adobe.com/xmp/1.0/DynamicMedia/";
    let mut alternate = xml.descendants().filter(|node| node.has_tag_name((dm, "altTimecode")));
    let property = alternate.next().unwrap();
    assert!(alternate.next().is_none(), "setting the value must not create a second alternate timecode");
    assert_eq!(property.attribute((dm, "timeFormat")), Some("25Timecode"));
    assert_eq!(property.attribute((dm, "timeValue")), Some(value));
    assert_eq!(property.attribute(("urn:photocraft:test", "note")), Some("retain"));
    assert!(after.contains(FOREIGN));

    s.execute("file.fileInfo", json!({"alternateTimecode": value})).unwrap();
    assert_eq!(document(&s).metadata.xmp.as_ref(), Some(&after));
    assert!(s.undo());
    assert_eq!(document(&s).metadata.xmp.as_deref(), Some(before.as_str()));
}

fn assert_file_info_refuses_an_unsupported_alternate_timecode(node: &str) {
    // Synthetic packet: keep unrelated properties and make the old timecode form explicit.
    let before = packet().replace(&format!("<dm:altTimecode><r:Description {TIMECODE_FORMAT} dm:timeValue='00:09:00:03'/></dm:altTimecode>"), node);
    let mut s = with_packet(Some(&before));
    let history = s.active().unwrap().history.past_len();
    let result = s.execute("file.fileInfo", json!({"alternateTimecode": "00:19:12:02", "artist": "Must not be saved"}));
    assert!(matches!(result, Err(EngineError::BadParams { msg, .. }) if msg.starts_with("alternateTimecode:")));
    assert_eq!(document(&s).metadata.xmp.as_deref(), Some(before.as_str()));
    assert_eq!(s.active().unwrap().history.past_len(), history);
}

#[test]
fn file_info_media_refuses_an_existing_empty_alternate_timecode() {
    assert_file_info_refuses_an_unsupported_alternate_timecode("<dm:altTimecode/>");
}

#[test]
fn file_info_media_refuses_an_existing_literal_alternate_timecode() {
    assert_file_info_refuses_an_unsupported_alternate_timecode("<dm:altTimecode>01:02:03:04</dm:altTimecode>");
}

#[test]
fn file_info_media_dates_refuse_noncanonical_time_precision_without_writing() {
    let before = packet();
    for (key, typed) in [("releaseDate", "2024-05-06 07:8:09"), ("shotDate", "2024-05-06T07:08:9")] {
        let mut session = with_packet(Some(&before));
        let history = session.active().unwrap().history.past_len();
        let edit = json!({(key): typed, "artist": "Synthetic Ensemble"});
        let preview = checked_file_info_preview(Some(&before), &edit);
        let accepted = session.execute("file.fileInfo", edit);
        assert!(matches!(accepted, Err(EngineError::BadParams { msg, .. }) if msg.starts_with(key)), "{typed}");
        assert!(preview.is_err(), "Raw Data must refuse the same date as OK");
        assert_eq!(document(&session).metadata.xmp.as_deref(), Some(before.as_str()));
        assert_eq!(session.active().unwrap().history.past_len(), history);
    }
}

#[test]
fn file_info_media_dates_keep_valid_partial_and_full_precision() {
    let mut session = with_packet(Some(&packet()));
    for key in ["releaseDate", "shotDate"] {
        for (typed, stored) in [
            ("2024", "2024"),
            ("2024-05", "2024-05"),
            ("2024-05-06", "2024-05-06"),
            ("2024/05/06 07:08:09", "2024-05-06T07:08:09"),
            ("2024-05-06T07:08", "2024-05-06T07:08"),
            ("2024-05-06T07:08:09.123Z", "2024-05-06T07:08:09.123Z"),
        ] {
            let current = document(&session).metadata.xmp.clone().unwrap();
            let edit = json!({(key): typed});
            let preview = checked_file_info_preview(Some(&current), &edit).unwrap();
            assert_eq!(session.execute("file.fileInfo", edit).unwrap()[key], stored);
            assert_eq!(document(&session).metadata.xmp.as_deref(), Some(preview.as_str()));
        }
    }
}

fn packet_envelope(packet: &str) -> (String, String, Vec<String>) {
    let xml = roxmltree::Document::parse(packet).unwrap();
    let tag = xml.root_element().tag_name();
    let instructions =
        xml.descendants().filter_map(|node| node.pi()).filter(|pi| pi.target == "xpacket").map(|pi| pi.value.unwrap_or_default().to_owned()).collect();
    (tag.namespace().unwrap_or_default().to_owned(), tag.name().to_owned(), instructions)
}

#[test]
fn file_info_media_uses_the_basic_packet_envelope_only_for_a_fresh_packet() {
    for initial in [None, Some(" \n")] {
        let mut session = with_packet(initial);
        let basic = checked_file_info_preview(initial, &json!({"title": "Synthetic Title"})).unwrap();
        let unchanged = checked_file_info_preview(initial, &json!({})).unwrap();
        let expected = packet_envelope(&basic);
        assert!(!expected.2.is_empty(), "the standard starting packet has xpacket instructions");
        assert_eq!(packet_envelope(&unchanged), expected);
        let edit = json!({"artist": "Synthetic Ensemble"});
        let preview = checked_file_info_preview(initial, &edit).unwrap();
        assert_eq!(document(&session).metadata.xmp.as_deref(), initial, "preview never writes");
        assert_eq!(session.execute("file.fileInfo", edit).unwrap()["artist"], "Synthetic Ensemble");
        assert_eq!(document(&session).metadata.xmp.as_deref(), Some(preview.as_str()));
        assert_eq!(packet_envelope(&preview), expected, "a media-only edit starts from the same packet envelope as Basic");
    }

    let before = packet();
    let mut session = with_packet(Some(&before));
    let edit = json!({"artist": "Synthetic Ensemble"});
    let preview = checked_file_info_preview(Some(&before), &edit).unwrap();
    assert_eq!(session.execute("file.fileInfo", edit).unwrap()["artist"], "Synthetic Ensemble");
    assert_eq!(document(&session).metadata.xmp.as_deref(), Some(preview.as_str()));
    assert_eq!(packet_envelope(&preview), packet_envelope(&before), "an existing packet keeps its own envelope");
    assert!(preview.contains(FOREIGN));
}

#[test]
fn file_info_result_sent_back_with_a_new_title_keeps_nonconforming_media_values() {
    let stored = r#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><r:Description xmlns:dm="http://ns.adobe.com/xmp/1.0/DynamicMedia/" dm:tempo="120 BPM" dm:key="Db" dm:releaseDate="2024:05:06"/></r:RDF>"#;
    let unreadable = ["<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>", "<r:RDF xmlns:r=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><unclosed>"];
    for packet in std::iter::once(stored).chain(unreadable) {
        let mut s = with_packet(Some(packet));
        let mut info = s.execute("file.fileInfo", json!({})).unwrap();
        info["title"] = json!("Changed title");
        let sent_back = s.execute("file.fileInfo", info.clone()).unwrap();
        assert_eq!(sent_back["title"], "Changed title", "{packet}");
        for key in ["tempo", "rootNote", "releaseDate"] {
            assert_eq!(sent_back[key], info[key], "{packet}: {key}");
        }
    }
    let mut s = with_packet(Some(stored));
    s.execute("file.fileInfo", json!({"title": "Changed title"})).unwrap();
    assert!(document(&s).metadata.xmp.as_deref().unwrap().contains("dm:tempo=\"120 BPM\""), "the untouched media value stays in the packet");
}

#[test]
fn file_info_null_title_and_copyright_clear_the_stored_values() {
    let mut s = with_packet(Some(&packet()));
    let set = s.execute("file.fileInfo", json!({"title": "Keep?", "copyright": "Notice"})).unwrap();
    assert_eq!((set["title"].as_str(), set["copyright"].as_str()), (Some("Keep?"), Some("Notice")));
    let cleared = s.execute("file.fileInfo", json!({"title": null, "copyright": null})).unwrap();
    assert_eq!(cleared["title"], "");
    assert_eq!(cleared["copyright"], "");
}

#[test]
fn file_info_media_clearing_an_abbreviated_alternate_timecode_leaves_it_settable() {
    let compact = "<dm:altTimecode dm:timeValue='00:09:00:03'/>".to_owned();
    let with_format = format!("<dm:altTimecode {TIMECODE_FORMAT} dm:timeValue='00:09:00:03'/>");
    let nested = format!("<dm:altTimecode><r:Description {TIMECODE_FORMAT} dm:timeValue='00:09:00:03'/></dm:altTimecode>");
    for (node, element_stays) in [(compact, false), (with_format, true), (nested.clone(), true)] {
        let before = packet().replace(&nested, &node);
        let mut s = with_packet(Some(&before));
        assert_eq!(s.execute("file.fileInfo", json!({"alternateTimecode": ""})).unwrap()["alternateTimecode"], "", "{node}");
        let cleared = document(&s).metadata.xmp.clone().unwrap();
        assert_eq!(cleared.contains("altTimecode"), element_stays, "{node}");
        assert!(cleared.contains(FOREIGN));
        let value = "00:19:12:02";
        let info = s.execute("file.fileInfo", json!({"alternateTimecode": value, "artist": "Also saved"})).unwrap();
        assert_eq!(info["alternateTimecode"], value, "{node}");
        assert_eq!(info["artist"], "Also saved");
        let after = document(&s).metadata.xmp.clone().unwrap();
        let xml = roxmltree::Document::parse(&after).unwrap();
        let alternates = xml.descendants().filter(|n| n.has_tag_name(("http://ns.adobe.com/xmp/1.0/DynamicMedia/", "altTimecode"))).count();
        assert_eq!(alternates, 1, "{node}: one alternate timecode");
    }
}
