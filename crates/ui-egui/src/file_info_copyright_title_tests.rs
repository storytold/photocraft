//! #13821: a document File Info marks Copyrighted shows "© " before its name in the document tab
//! and the floating document window's title; Public Domain and Unknown show no prefix.

use photocraft_engine::file_cmds::copyright_marked;
use serde_json::json;

use crate::PhotocraftApp;

use super::{tab_title_at, titled_name};

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "name": "oracle"})).unwrap();
    app
}

/// The tab's title; the tab's modified mark is not part of the text.
fn title(app: &PhotocraftApp) -> String {
    tab_title_at(app, 0, 100.0)
}

fn status(app: &mut PhotocraftApp, status: &str) {
    app.run("file.fileInfo", json!({"copyrightStatus": status})).unwrap();
}

#[test]
fn the_tabs_name_has_the_copyright_sign_while_the_document_is_copyrighted() {
    let mut app = app();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8)");
    status(&mut app, "copyrighted");
    assert_eq!(title(&app), "\u{a9} oracle @ 100% (RGB/8)");
    assert_eq!(titled_name(&app, &app.session.documents()[0]), "\u{a9} oracle", "the floating window's title has it too");
    assert!(app.session.undo());
    assert_eq!(title(&app), "oracle @ 100% (RGB/8)", "undone");
    assert!(app.session.redo());
    assert_eq!(title(&app), "\u{a9} oracle @ 100% (RGB/8)", "redone");
    for other in ["publicDomain", "unknown"] {
        status(&mut app, "copyrighted");
        status(&mut app, other);
        assert_eq!(title(&app), "oracle @ 100% (RGB/8)", "{other}");
        assert_eq!(titled_name(&app, &app.session.documents()[0]), "oracle", "{other}");
    }
}

/// #13993: the main window title (the OS title bar, taskbar and Alt-Tab entry) has the prefix too.
#[test]
fn the_main_window_title_has_the_prefix() {
    let window = crate::panels::window_title;
    let mut app = app();
    assert_eq!(window(&app), "oracle \u{2014} PhotoCraft");
    assert_eq!(crate::panels::title_bar::title_text(&app), "oracle");
    status(&mut app, "copyrighted");
    assert_eq!(window(&app), "*\u{a9} oracle \u{2014} PhotoCraft");
    assert_eq!(crate::panels::title_bar::title_text(&app), "\u{a9} oracle  \u{2022}", "the app-drawn title bar has it too");
    // With the file name hidden the prefix stays, before the app name that stands in for it.
    app.session.prefs.edit(|p| p.interface.show_file_name_in_title = false);
    assert_eq!(window(&app), "*\u{a9} PhotoCraft");
    assert_eq!(crate::panels::title_bar::title_text(&app), "\u{a9} PhotoCraft  \u{2022}");
    status(&mut app, "publicDomain");
    assert_eq!(window(&app), "*PhotoCraft");
    assert_eq!(crate::panels::title_bar::title_text(&app), "PhotoCraft  \u{2022}");
}

#[test]
fn a_document_whose_packet_carries_the_mark_is_copyrighted() {
    let packets = [
        // Element form, as Photoshop writes it.
        (
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmpRights="http://ns.adobe.com/xap/1.0/rights/"><xmpRights:Marked> True </xmpRights:Marked></rdf:Description></rdf:RDF></x:xmpmeta>"#,
            true,
        ),
        // Attribute form.
        (r#"<rdf:Description xmlns:xmpRights="http://ns.adobe.com/xap/1.0/rights/" xmpRights:Marked="True"/>"#, true),
        (r#"<rdf:Description xmlns:xmpRights="http://ns.adobe.com/xap/1.0/rights/" xmpRights:Marked="False"/>"#, false),
        (r#"<rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/"/>"#, false),
        // Single quotes, and the name on its own line or after a tab, with space around the '='.
        ("<rdf:Description xmlns:xmpRights='http://ns.adobe.com/xap/1.0/rights/' xmpRights:Marked='True'/>", true),
        ("<rdf:Description\n   xmpRights:Marked=\"True\"/>", true),
        ("<rdf:Description\txmpRights:Marked = 'True'/>", true),
        ("<rdf:Description\n   xmpRights:Marked='False'/>", false),
        // Not an attribute: a longer name, or the name with no '='.
        ("<rdf:Description xmpRights:MarkedX=\"True\"/>", false),
        ("<rdf:Description xmpRights:Marked/>", false),
    ];
    for (xmp, marked) in packets {
        assert_eq!(copyright_marked(Some(xmp)), marked, "{xmp}");
    }
    // The title reads the mark from the document's packet.
    let mut app = app();
    std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).metadata.xmp = Some(packets[0].0.into());
    assert_eq!(title(&app), "\u{a9} oracle @ 100% (RGB/8)");
}

/// The packet of a document that carried the packet `xmp`, after its copyright status is set to `status`.
fn packet_after(xmp: &str, status: &str) -> String {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 4, "height": 3})).unwrap();
    std::sync::Arc::make_mut(session.active_mut().unwrap().doc_mut()).metadata.xmp = Some(xmp.into());
    session.execute("file.fileInfo", json!({"copyrightStatus": status})).unwrap();
    session.documents()[0].doc.metadata.xmp.as_deref().unwrap_or_default().to_string()
}

#[test]
fn changing_the_status_of_a_document_replaces_every_attribute_form() {
    for attr in ["\n   xmpRights:Marked='True'", "\txmpRights:Marked = \"True\"", " xmpRights:Marked=\"True\""] {
        let xmp = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmpRights="http://ns.adobe.com/xap/1.0/rights/"{attr}/></rdf:RDF></x:xmpmeta>"#
        );
        assert!(copyright_marked(Some(&xmp)), "{attr:?}");
        // A status writes the mark anew, as an element with its two tags; Unknown leaves none.
        for (status, marks) in [("copyrighted", 2), ("publicDomain", 2), ("unknown", 0)] {
            let packet = packet_after(&xmp, status);
            assert_eq!(copyright_marked(Some(&packet)), status == "copyrighted", "{attr:?} then {status}: {packet}");
            assert_eq!(packet.matches("xmpRights:Marked").count(), marks, "{attr:?} then {status}: {packet}");
            assert!(packet.contains("rdf:about=\"\""), "the rest of the description stays: {packet}");
        }
    }
}

#[test]
fn the_name_inside_other_text_is_neither_read_nor_removed() {
    const RDF: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">"#;
    const END: &str = "</rdf:RDF></x:xmpmeta>";
    let headline = r#"photoshop:Headline="Example xmpRights:Marked='True' text""#;
    let quoted = [
        format!("<rdf:Description rdf:about=\"\" {headline}/>"),
        "<rdf:Description rdf:about=\"\"><photoshop:Credit>a xmpRights:Marked=\"True\" b</photoshop:Credit></rdf:Description>".to_string(),
        "<rdf:Description rdf:about=\"\"><!-- <x xmpRights:Marked='True'/> --></rdf:Description>".to_string(),
        "<rdf:Description rdf:about=\"\"><![CDATA[<x xmpRights:Marked='True'/>]]></rdf:Description>".to_string(),
    ];
    for desc in quoted {
        assert!(!copyright_marked(Some(&format!("{RDF}{desc}{END}"))), "text is not the mark: {desc}");
    }
    // Beside a real attribute: the status change removes the attribute and keeps the headline.
    let xmp = format!("{RDF}<rdf:Description rdf:about=\"\" {headline}\n   xmpRights:Marked='True'/>{END}");
    assert!(copyright_marked(Some(&xmp)));
    let packet = packet_after(&xmp, "unknown");
    assert!(!copyright_marked(Some(&packet)), "{packet}");
    assert!(packet.contains(headline), "the headline is unchanged: {packet}");
    assert_eq!(packet.matches("xmpRights:Marked").count(), 1, "only the headline's text is left: {packet}");
}
