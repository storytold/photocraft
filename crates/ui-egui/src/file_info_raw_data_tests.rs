//! File Info's Raw Data page (#13841): the packet OK would write, read-only, through the real menu, dialog host,
//! widgets and control channel.

use std::sync::Arc;
use std::time::Instant;

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::file_info_ui::raw_data_text;

type H = Harness<'static, Box<PhotocraftApp>>;

const BASIC_KEYS: [&str; 8] = ["title", "author", "authorTitle", "description", "keywords", "copyrightStatus", "copyright", "copyrightUrl"];

/// A one-line packet with its `<?xpacket?>` wrapper, as producers often store it.
const PACKET: &str = concat!(
    "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>",
    r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">"#,
    r#"<rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:xmp="http://ns.adobe.com/xap/1.0/">"#,
    r#"<dc:format>image/vnd.adobe.photoshop</dc:format><xmp:Rating>3</xmp:Rating><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Old title</rdf:li></rdf:Alt></dc:title>"#,
    "</rdf:Description></rdf:RDF></x:xmpmeta>",
    "<?xpacket end=\"w\"?>",
);

fn harness(xmp: Option<&str>) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "name": "raw.psd"})).unwrap();
    let xmp: Option<Arc<str>> = xmp.map(Arc::from);
    app.session
        .edit("Metadata fixture", |doc, _| {
            doc.metadata.xmp = xmp;
            Ok(())
        })
        .unwrap();
    app.sync_views();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 30.0)
        .with_max_steps(64)
        .build_app(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn call(h: &mut H, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _rx) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(h.state_mut(), &ctx, &request) {
        crate::control::Reply::Done(reply) => reply,
        _ => panic!("{method} should complete immediately"),
    }
}

fn fields(h: &mut H) -> Value {
    let inspection = call(h, "ui.inspect", json!({}));
    let dialogs = inspection["result"]["dialogs"].as_array().unwrap();
    let file_info = dialogs.iter().find(|dialog| dialog["key"] == "file.fileInfo").unwrap_or_else(|| panic!("File Info is open: {inspection}"));
    file_info["fields"].clone()
}

fn open(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.fileInfo", json!({})).unwrap();
    h.run_steps(5);
}

fn set(h: &mut H, field: &str, value: Value) {
    let reply = call(h, "ui.dialog.set", json!({"dialog": "top", "field": field, "value": value}));
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(3);
}

fn show_raw_data(h: &mut H) {
    h.get_by_role_and_label(Role::ListItem, "Raw Data").click();
    h.run_steps(5);
}

/// The text of every Raw Data piece the page laid out, in order.
fn shown_pieces(h: &H) -> Vec<String> {
    h.query_all_by(|node| node.role() == Role::Label && node.label().as_deref() == Some("Raw Data") && node.value().is_some())
        .map(|node| node.accesskit_node().value().unwrap().to_owned())
        .collect()
}

/// The packet `file.fileInfo` writes for these Basic fields, run on a twin document without the dialog.
fn written_directly(xmp: Option<&str>, fields: &Value) -> Option<Arc<str>> {
    let mut h = harness(xmp);
    let params: serde_json::Map<String, Value> = BASIC_KEYS.iter().map(|key| ((*key).to_owned(), fields[*key].clone())).collect();
    h.state_mut().run("file.fileInfo", Value::Object(params)).unwrap();
    h.state().session.active().unwrap().doc.metadata.xmp.clone()
}

#[test]
fn raw_data_text_is_the_xmpmeta_element_indented_without_the_xpacket_lines() {
    let text = raw_data_text(PACKET);
    let expected = [
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">"#,
        r#"   <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">"#,
        r#"      <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:xmp="http://ns.adobe.com/xap/1.0/">"#,
        "         <dc:format>image/vnd.adobe.photoshop</dc:format>",
        "         <xmp:Rating>3</xmp:Rating>",
        "         <dc:title>",
        "            <rdf:Alt>",
        r#"               <rdf:li xml:lang="x-default">Old title</rdf:li>"#,
        "            </rdf:Alt>",
        "         </dc:title>",
        "      </rdf:Description>",
        "   </rdf:RDF>",
        "</x:xmpmeta>",
    ]
    .join("\n");
    assert_eq!(text, expected);
    // An already indented packet comes out the same, and text, CDATA and quoted `>` keep their characters.
    assert_eq!(raw_data_text(&text.replace('\n', "\n \n")), expected);
    let kept = r#"<x:xmpmeta><a b="1 > 0"><p:History><![CDATA[ one < two ]]></p:History><c>x &amp; y</c><d/></a></x:xmpmeta>"#;
    assert_eq!(raw_data_text(r#"<a><v xml:space="preserve"> </v></a>"#), "<a>\n   <v xml:space=\"preserve\"> </v>\n</a>", "a value of only whitespace is kept");
    assert_eq!(
        raw_data_text("<a><xmp:Label> <![CDATA[ ]]></xmp:Label><b><![CDATA[x]]> </b></a>"),
        "<a>\n   <xmp:Label> <![CDATA[ ]]></xmp:Label>\n   <b><![CDATA[x]]> </b>\n</a>",
        "whitespace next to CDATA is part of the value"
    );
    assert_eq!(
        raw_data_text("<a><v xml:space=\"preserve\">\n </v></a>"),
        "<a>\n   <v xml:space=\"preserve\">\n </v>\n</a>",
        "a value of only whitespace keeps its line break"
    );
    assert_eq!(
        raw_data_text("<x:xmpmeta>\n <rdf:RDF>\n </rdf:RDF>\n</x:xmpmeta>"),
        "<x:xmpmeta>\n   <rdf:RDF>\n   </rdf:RDF>\n</x:xmpmeta>",
        "an empty RDF container's line break is layout"
    );
    let deep = format!("{}{}", "<a>".repeat(20_000), "</a>".repeat(20_000));
    assert_eq!(raw_data_text(&deep), deep, "nesting past the indent budget is shown as it is");
    assert_eq!(
        raw_data_text(kept),
        "<x:xmpmeta>\n   <a b=\"1 > 0\">\n      <p:History><![CDATA[ one < two ]]></p:History>\n      <c>x &amp; y</c>\n      <d/>\n   </a>\n</x:xmpmeta>"
    );
}

#[test]
fn a_malformed_packet_is_shown_as_it_is() {
    for malformed in [
        "<x:xmpmeta><rdf:RDF>",
        "<a></b></a></a>",
        "<a><b></a></b>",
        "<a>",
        "< >",
        "</a>",
        "<a><b v=unquoted/></a>",
        "<a b=\"1\"c=\"2\"/>",
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><a k="1" k="2"/></x:xmpmeta>"#,
        "<a k='1' j=\"2\" k = \"3\"></a>",
        "<a><b k=\"<\"/></a>",
        "text outside <a/>",
        "<a b=\"unterminated",
        "<!-- open",
        "<a><![CDATA[ open </a>",
        "<",
        "",
        "<a/><b/>",
        "<a></a><b/>",
        "<a><1bad/></a>",
        "<a><b 1k=\"v\"/></a>",
        "<a><-b/></a>",
        "<a>one<!--note-->two</a>",
        "<a>one<b/>two</a>",
        "<a><!--note-->two</a>",
        "<a>one<?pi x?></a>",
        "<?xpacket begin=\"\u{feff}\"?><?xpacket end=\"w\"?>",
        "<!-- only a comment -->",
        "<a><!-- a--b --><b/></a>",
        "<a><!-- ends in a dash ---><b/></a>",
        "<a><b>&bogus;</b></a>",
        "<a><b>fish & chips</b></a>",
        "<a><b>&#0;</b></a>",
        "<a><b>&#xZZ;</b></a>",
        "<a><b>&#+65;</b></a>",
        "<a>\u{A0}<b/></a>",
        "\u{A0}<a/>",
        "<a/>\u{A0}",
        "<a><b\u{A0}k=\"v\"/></a>",
        "<a><b></b\u{A0}></a>",
        "<a><b k=\"&bogus;\"/></a>",
        "<a><b>\u{1}</b></a>",
        "<a><b k=\"\u{1}\"/></a>",
        "<a><!--\u{1}--><b/></a>",
        "<a><b>\u{FFFE}</b></a>",
        "<a><!bogus><b/></a>",
        "<a> <!--note--> </a>",
        "<x:xmpmeta><rdf:RDF><rdf:Description><xmp:Label> <!--note--> </xmp:Label></rdf:Description></rdf:RDF></x:xmpmeta>",
        "<a><b>\n<?pi x?></b></a>",
        "<a><b>x]]>y</b></a>",
    ] {
        assert_eq!(raw_data_text(malformed), malformed);
    }
    let mut h = harness(Some("<x:xmpmeta>broken <rdf:RDF"));
    open(&mut h);
    show_raw_data(&mut h);
    assert_eq!(fields(&mut h)["rawData"], "<x:xmpmeta>broken <rdf:RDF");
    assert_eq!(shown_pieces(&h), ["<x:xmpmeta>broken <rdf:RDF"]);
}

#[test]
fn raw_data_shows_the_unsaved_edits_and_cancel_leaves_the_document_unchanged() {
    let mut h = harness(Some(PACKET));
    let before = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.entries();
    open(&mut h);
    show_raw_data(&mut h);
    assert_eq!(fields(&mut h)["category"], "rawData");
    let shown = shown_pieces(&h).join("\n");
    assert!(shown.starts_with("<x:xmpmeta") && shown.ends_with("</x:xmpmeta>"), "{shown}");
    assert!(shown.contains("Old title") && !shown.contains("xpacket"), "{shown}");

    set(&mut h, "category", json!("basic"));
    set(&mut h, "title", json!("New <title>"));
    set(&mut h, "author", json!("Ada; Grace"));
    show_raw_data(&mut h);
    let draft = fields(&mut h);
    let raw = draft["rawData"].as_str().unwrap().to_owned();
    // Exactly what OK would write, from <x:xmpmeta> to </x:xmpmeta>, indented.
    let written = written_directly(Some(PACKET), &draft).unwrap();
    assert_eq!(raw, raw_data_text(&written));
    assert!(raw.contains("New &lt;title&gt;") && raw.contains("<rdf:li>Ada</rdf:li>") && !raw.contains("Old title"), "{raw}");
    assert_eq!(shown_pieces(&h).join("\n"), raw, "the page shows the inspected text");

    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(5);
    assert!(h.state().framework.dialogs.is_empty());
    let state = h.state().session.active().unwrap();
    assert!(Arc::ptr_eq(&before, &state.doc), "Cancel leaves the document unchanged");
    assert_eq!(state.history.entries(), history);
}

#[test]
fn the_raw_text_is_read_only_and_ok_writes_only_the_other_pages_edits() {
    let mut h = harness(Some(PACKET));
    open(&mut h);
    set(&mut h, "category", json!("basic"));
    set(&mut h, "title", json!("Kept title"));
    show_raw_data(&mut h);
    let draft = fields(&mut h);
    let shown = draft["rawData"].as_str().unwrap().to_owned();
    let refused = call(&mut h, "ui.dialog.set", json!({"dialog": "top", "field": "rawData", "value": "<x:xmpmeta/>"}));
    assert_eq!(refused["ok"], false, "{refused}");
    // Typing into the text view changes nothing.
    h.query_all_by(|node| node.role() == Role::Label && node.label().as_deref() == Some("Raw Data")).next().unwrap().click();
    h.run_steps(2);
    h.event(egui::Event::Text("ZZ".into()));
    h.key_press(egui::Key::Backspace);
    h.run_steps(3);
    assert_eq!(fields(&mut h)["rawData"], shown);
    assert!(!shown_pieces(&h).join("\n").contains("ZZ"));

    let history = h.state().session.active().unwrap().history.entries().len();
    let mut twin = harness(Some(PACKET));
    let twin_history = twin.state().session.active().unwrap().history.entries().len();
    let params: serde_json::Map<String, Value> = BASIC_KEYS.iter().map(|key| ((*key).to_owned(), draft[*key].clone())).collect();
    twin.state_mut().run("file.fileInfo", Value::Object(params)).unwrap();
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(5);
    assert!(h.state().framework.dialogs.is_empty());
    let state = h.state().session.active().unwrap();
    let expected = twin.state().session.active().unwrap();
    assert_eq!(state.doc.metadata.xmp, expected.doc.metadata.xmp, "OK writes what the Basic edits write");
    assert_eq!(state.history.entries().len() - history, expected.history.entries().len() - twin_history, "no history step for the typing");
    assert_eq!(raw_data_text(state.doc.metadata.xmp.as_deref().unwrap()), shown, "the page showed what OK wrote");
}

#[test]
fn the_page_follows_a_packet_changed_while_the_dialog_is_open() {
    let mut h = harness(Some(PACKET));
    open(&mut h);
    show_raw_data(&mut h);
    assert!(fields(&mut h)["rawData"].as_str().unwrap().contains("<xmp:Rating>3</xmp:Rating>"));
    let changed = PACKET.replace("<xmp:Rating>3</xmp:Rating>", "<xmp:Rating>5</xmp:Rating>");
    h.state_mut()
        .session
        .edit("Rating", |doc, _| {
            doc.metadata.xmp = Some(changed.into());
            Ok(())
        })
        .unwrap();
    h.run_steps(3);
    let raw = fields(&mut h)["rawData"].as_str().unwrap().to_owned();
    assert!(raw.contains("<xmp:Rating>5</xmp:Rating>"), "{raw}");
    assert_eq!(shown_pieces(&h).join("\n"), raw);
}

#[test]
fn a_document_without_xmp_shows_the_packet_ok_would_create() {
    let mut h = harness(None);
    open(&mut h);
    show_raw_data(&mut h);
    // #21953: OK writes the empty starting packet, so the page shows it, indented, without the xpacket lines.
    let empty =
        [r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">"#, r#"   <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">"#, "   </rdf:RDF>", "</x:xmpmeta>"]
            .join("\n");
    let unchanged = fields(&mut h);
    assert_eq!(unchanged["rawData"], empty.as_str());
    assert_eq!(raw_data_text(&written_directly(None, &unchanged).unwrap()), empty, "what OK writes without edits");
    assert_eq!(shown_pieces(&h), [empty.as_str()]);
    set(&mut h, "category", json!("basic"));
    set(&mut h, "description", json!("Fresh"));
    set(&mut h, "category", json!("rawData"));
    let draft = fields(&mut h);
    let written = written_directly(None, &draft).unwrap();
    assert_eq!(draft["rawData"], raw_data_text(&written));
    assert!(draft["rawData"].as_str().unwrap().contains(r#"<rdf:li xml:lang="x-default">Fresh</rdf:li>"#), "{draft}");
    assert_eq!(h.state().session.active().unwrap().doc.metadata.xmp, None, "the preview writes nothing");
}

/// A synthetic packet of about `bytes` bytes: many small properties, as a long edit history or a big
/// Photoshop:DocumentAncestors bag makes.
fn large_packet(bytes: usize) -> String {
    let mut items = String::new();
    let mut at = 0;
    while items.len() < bytes {
        items.push_str(&format!("<rdf:li>xmp.did:{at:032x}</rdf:li>"));
        at += 1;
    }
    PACKET.replace(
        "<xmp:Rating>3</xmp:Rating>",
        &format!(
            "<photoshop:DocumentAncestors xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\"><rdf:Bag>{items}</rdf:Bag></photoshop:DocumentAncestors>"
        ),
    )
}

#[test]
fn a_four_megabyte_packet_lays_out_only_the_pieces_in_view() {
    let packet = large_packet(4 << 20);
    let mut h = harness(Some(&packet));
    open(&mut h);
    let started = Instant::now();
    show_raw_data(&mut h);
    let first = started.elapsed();
    let raw = fields(&mut h)["rawData"].as_str().unwrap().to_owned();
    assert!(raw.len() > 4 << 20 && raw.lines().count() > 70_000, "{} bytes, {} lines", raw.len(), raw.lines().count());
    let shown = shown_pieces(&h);
    assert!(!shown.is_empty() && shown.len() < 10, "only the pieces in view lay out: {}", shown.len());
    assert!(shown.iter().all(|piece| piece.lines().count() <= 64));
    assert!(raw.starts_with(&shown.join("\n")), "the view starts at the packet's start");
    let started = Instant::now();
    h.run_steps(10);
    let frames = started.elapsed();
    eprintln!("4 MB Raw Data: first show {first:?} (5 frames), 10 more frames {frames:?}");
}

#[test]
fn a_long_line_under_the_whole_text_budget_is_still_cut_into_runs() {
    // Malformed, so shown as it is: one 120 KiB line, under the one-piece byte and line budgets.
    let line = format!("<x:xmpmeta>{}", "a".repeat(120 << 10));
    let mut h = harness(Some(&line));
    open(&mut h);
    show_raw_data(&mut h);
    let shown = shown_pieces(&h);
    assert!(!shown.is_empty());
    assert!(shown.iter().flat_map(|piece| piece.lines()).all(|run| run.len() <= 2048), "{:?}", shown.iter().map(String::len).collect::<Vec<_>>());
}

#[test]
fn only_the_xpacket_instruction_is_left_out() {
    assert_eq!(raw_data_text("<?xpacket-note kept?><a/>"), "<?xpacket-note kept?>\n<a/>");
    assert_eq!(raw_data_text("<?xpacket begin=\"\"?><a/><?xpacket end=\"w\"?>"), "<a/>");
}

#[test]
fn one_huge_line_is_shown_in_bounded_runs() {
    let line = format!("<x:xmpmeta>{}", "é".repeat(1 << 20));
    let mut h = harness(Some(&line));
    open(&mut h);
    show_raw_data(&mut h);
    assert_eq!(fields(&mut h)["rawData"], line.as_str(), "malformed, so shown as it is");
    let shown = shown_pieces(&h);
    assert!(!shown.is_empty() && shown.len() < 10, "{}", shown.len());
    assert!(shown.iter().flat_map(|piece| piece.lines()).all(|run| run.len() <= 2048));
    assert!(line.starts_with(&shown.concat().replace('\n', "")));
}

/// The rect of the node with `role` named `label`.
fn rect_of(h: &H, role: Role, label: &str) -> egui::Rect {
    h.query_all_by(|node| node.role() == role && node.label().as_deref() == Some(label)).next().unwrap_or_else(|| panic!("no {role:?} {label:?}")).rect()
}

/// #21953: the text view takes the page's room down to the footer, at every dialog size.
#[test]
fn the_text_view_uses_the_room_the_dialog_has() {
    let packet = large_packet(16 << 10);
    let mut heights = Vec::new();
    // The screen's height bounds the dialog's, so a shorter screen gives a shorter dialog.
    for size in [vec2(1200.0, 900.0), vec2(1200.0, 560.0)] {
        let mut h = harness(Some(&packet));
        h.set_size(size);
        h.run_steps(3);
        open(&mut h);
        show_raw_data(&mut h);
        let dialog = rect_of(&h, Role::Dialog, "raw");
        let view = rect_of(&h, Role::Group, "Raw Data");
        let ok = rect_of(&h, Role::Button, "OK");
        let gap = ok.top() - view.bottom();
        assert!((-1.0..=16.0).contains(&gap), "{size:?}: the view {view:?} reaches the footer {ok:?} without covering it");
        heights.push((dialog.height(), view.height()));
    }
    let [(tall_dialog, tall_view), (short_dialog, short_view)]: [(f32, f32); 2] = heights.clone().try_into().unwrap();
    assert!(tall_dialog - short_dialog > 50.0, "{heights:?}");
    assert!(((tall_view - short_view) - (tall_dialog - short_dialog)).abs() < 1.0, "the view grows with the dialog: {heights:?}");
}

/// One frame with `events`, through the app's `raw_input_hook` as on the desktop; the text it copied.
fn frame(h: &mut H, events: Vec<Event>) -> Vec<String> {
    let ctx = h.ctx.clone();
    let mut raw = h.input_mut().clone();
    raw.events.extend(events);
    eframe::App::raw_input_hook(h.state_mut(), &ctx, &mut raw);
    *h.input_mut() = raw;
    h.step();
    h.output().platform_output.commands.iter().filter_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None }).collect()
}

/// #21953: a packet longer than one 64-line piece is one selection: Select All then Copy in the
/// view copies the whole text.
#[test]
fn select_all_in_the_view_copies_the_whole_text() {
    let packet = large_packet(16 << 10);
    let mut h = harness(Some(&packet));
    open(&mut h);
    show_raw_data(&mut h);
    let raw = fields(&mut h)["rawData"].as_str().unwrap().to_owned();
    assert!(raw.lines().count() > 300, "{} lines", raw.lines().count());
    let at =
        h.query_all_by(|node| node.role() == Role::Label && node.label().as_deref() == Some("Raw Data")).next().unwrap().rect().left_top() + vec2(20.0, 8.0);
    frame(&mut h, vec![Event::PointerMoved(at)]);
    frame(&mut h, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    frame(&mut h, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    frame(&mut h, vec![Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }]);
    frame(&mut h, vec![Event::Key { key: Key::A, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::COMMAND }]);
    let copied = frame(&mut h, vec![Event::Copy]);
    assert_eq!(copied.len(), 1, "one copy: {}", copied.len());
    assert!(copied[0] == raw, "copied {} of {} bytes", copied[0].len(), raw.len());
}

/// A packet just under the one-piece budget (1024 lines) lays out as one piece, and one just over it
/// in 64-line pieces; the frame times are printed for the PR's measurements.
#[test]
fn a_packet_under_the_budget_is_one_piece() {
    let packet = large_packet(54 << 10);
    let mut h = harness(Some(&packet));
    open(&mut h);
    let started = Instant::now();
    show_raw_data(&mut h);
    let first = started.elapsed();
    let raw = fields(&mut h)["rawData"].as_str().unwrap().to_owned();
    let lines = raw.lines().count();
    assert!((900..=1024).contains(&lines), "{lines} lines");
    assert_eq!(shown_pieces(&h), [raw.as_str()]);
    let started = Instant::now();
    h.run_steps(10);
    eprintln!("{} KB, {lines} lines of Raw Data as one piece: first show {first:?} (5 frames), 10 more frames {:?}", raw.len() >> 10, started.elapsed());
    let packet = large_packet(70 << 10);
    let mut h = harness(Some(&packet));
    open(&mut h);
    show_raw_data(&mut h);
    let raw = fields(&mut h)["rawData"].as_str().unwrap().to_owned();
    assert!(raw.lines().count() > 1024, "{} lines", raw.lines().count());
    let shown = shown_pieces(&h);
    assert!(shown.first().is_some_and(|piece| piece.lines().count() == 64 && raw.starts_with(piece.as_str())), "{}", shown.len());
}

/// #21942 review: names follow the XML name rules, so letters of any script, `_`, `:`, and after the
/// first character digits, `-` and `.` still format; element-only content around a comment does too.
#[test]
fn valid_names_and_comments_between_elements_still_format() {
    assert_eq!(raw_data_text("<_a><é-1.b x:k2=\"v\"/></_a>"), "<_a>\n   <é-1.b x:k2=\"v\"/>\n</_a>");
    assert_eq!(raw_data_text("<a><!--note--><b>x</b></a>"), "<a>\n   <!--note-->\n   <b>x</b>\n</a>");
    assert_eq!(raw_data_text("<a><!-- a-b --><b/></a>"), "<a>\n   <!-- a-b -->\n   <b/>\n</a>");
    // Whitespace beside a comment is layout when the element also holds a child element, or is an RDF container.
    assert_eq!(raw_data_text("<a>\n <!--note-->\n <b/>\n</a>"), "<a>\n   <!--note-->\n   <b/>\n</a>");
    assert_eq!(raw_data_text("<rdf:RDF>\n <!--note-->\n</rdf:RDF>"), "<rdf:RDF>\n   <!--note-->\n</rdf:RDF>");
    // An escaped `]]&gt;` is text.
    assert_eq!(raw_data_text("<a><b>x]]&gt;y</b></a>"), "<a>\n   <b>x]]&gt;y</b>\n</a>");
    assert_eq!(
        raw_data_text("<a><b k=\"&quot;&#65;\">&amp;&lt;&gt;&apos;&quot;&#x42;&#67;</b></a>"),
        "<a>\n   <b k=\"&quot;&#65;\">&amp;&lt;&gt;&apos;&quot;&#x42;&#67;</b>\n</a>"
    );
    // Tab, line feed and characters up to U+10FFFF outside the excluded ranges are text.
    assert_eq!(raw_data_text("<a><b>x\ty\u{E000}\u{FFFD}\u{10000}</b></a>"), "<a>\n   <b>x\ty\u{E000}\u{FFFD}\u{10000}</b>\n</a>");
}

#[test]
fn raw_data_and_ok_share_an_iptc_edit_without_rewriting_an_untouched_creator() {
    let creator = "<dc:creator><rdf:Seq><rdf:li>Smith, John</rdf:li></rdf:Seq></dc:creator>";
    let packet = PACKET.replace("</rdf:Description>", &format!("{creator}</rdf:Description>"));
    let mut h = harness(Some(&packet));
    open(&mut h);
    assert_eq!(fields(&mut h)["author"], "Smith, John");
    set(&mut h, "category", json!("iptc"));
    set(&mut h, "city", json!("Synthetic Station"));
    show_raw_data(&mut h);
    let draft = fields(&mut h)["rawData"].as_str().unwrap().to_owned();
    assert!(draft.contains("<photoshop:City>Synthetic Station</photoshop:City>"));
    assert!(draft.contains("<rdf:li>Smith, John</rdf:li>"));
    let active = h.state().session.active().unwrap();
    assert_eq!(active.doc.metadata.xmp.as_deref(), Some(packet.as_str()));
    let history = active.history.entries().len();

    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(5);
    assert!(h.state().framework.dialogs.is_empty());
    let active = h.state().session.active().unwrap();
    let stored = active.doc.metadata.xmp.as_deref().unwrap();
    assert!(stored.contains(creator), "the creator source range is unchanged");
    assert_eq!(raw_data_text(stored), draft);
    assert_eq!(active.history.entries().len(), history + 1);
}

#[test]
fn untouched_ok_initializes_only_missing_or_blank_packets() {
    let malformed = "<x:xmpmeta>unfinished";
    for input in [None, Some("  \n"), Some(PACKET), Some(malformed)] {
        let mut h = harness(input);
        open(&mut h);
        show_raw_data(&mut h);
        let draft = fields(&mut h)["rawData"].as_str().unwrap().to_owned();
        let history = h.state().session.active().unwrap().history.entries().len();

        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(5);
        assert!(h.state().framework.dialogs.is_empty());
        let active = h.state().session.active().unwrap();
        let stored = active.doc.metadata.xmp.as_deref().unwrap();
        assert_eq!(raw_data_text(stored), draft);
        if let Some(nonblank) = input.filter(|value| !value.trim().is_empty()) {
            assert_eq!(stored, nonblank);
            assert_eq!(active.history.entries().len(), history);
        } else {
            assert_eq!(stored, photocraft_engine::file_cmds::write_file_info(None, &json!({})));
            assert_eq!(active.history.entries().len(), history + 1);
        }
    }
}

#[test]
fn iptc_raw_preview_and_ok_create_the_same_packet_from_blank_or_no_xmp() {
    let mut absent_result = None;
    for input in [None, Some(" \t\r\n ")] {
        let mut h = harness(input);
        open(&mut h);
        set(&mut h, "category", json!("iptc"));
        set(&mut h, "city", json!("Synthetic Harbor"));
        show_raw_data(&mut h);
        let preview = fields(&mut h)["rawData"].as_str().unwrap().to_owned();
        assert!(preview.contains("<photoshop:City>Synthetic Harbor</photoshop:City>"));
        let history = h.state().session.active().unwrap().history.entries().len();
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(5);
        assert!(h.state().framework.dialogs.is_empty());
        let active = h.state().session.active().unwrap();
        let stored = active.doc.metadata.xmp.as_deref().unwrap();
        assert_eq!(raw_data_text(stored), preview);
        assert_eq!(active.history.entries().len(), history + 1);
        if let Some(absent) = &absent_result {
            assert_eq!(stored, absent);
        } else {
            absent_result = Some(stored.to_owned());
        }
    }
}

#[test]
fn author_edits_keep_comma_names_as_ordered_creator_items() {
    let creator = "<dc:creator><rdf:Seq><rdf:li>Smith, John</rdf:li></rdf:Seq></dc:creator>";
    let packet = PACKET.replace("</rdf:Description>", &format!("{creator}</rdf:Description>"));
    let mut h = harness(Some(&packet));
    let mut opening = "Smith, John";
    for (input, canonical, items) in [
        ("Smith, Jane", "Smith, Jane", "<rdf:li>Smith, Jane</rdf:li>"),
        (" Smith, Jane ; ; Díaz, Alex ; ", "Smith, Jane; Díaz, Alex", "<rdf:li>Smith, Jane</rdf:li><rdf:li>Díaz, Alex</rdf:li>"),
        ("", "", ""),
    ] {
        open(&mut h);
        assert_eq!(fields(&mut h)["author"], opening);
        set(&mut h, "category", json!("basic"));
        set(&mut h, "author", json!(input));
        show_raw_data(&mut h);
        let draft = fields(&mut h)["rawData"].as_str().unwrap().to_owned();
        let old_history = h.state().session.active().unwrap().history.entries().len();
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(5);
        assert!(h.state().framework.dialogs.is_empty());
        let active = h.state().session.active().unwrap();
        let stored = active.doc.metadata.xmp.as_deref().unwrap();
        assert_eq!(raw_data_text(stored), draft);
        assert_eq!(active.history.entries().len(), old_history + 1);
        if items.is_empty() {
            assert!(!stored.contains("<dc:creator>"), "{stored}");
        } else {
            assert!(stored.contains(&format!("<dc:creator><rdf:Seq>{items}</rdf:Seq></dc:creator>")), "{stored}");
        }
        let before = active.doc.metadata.xmp.clone();
        open(&mut h);
        assert_eq!(fields(&mut h)["author"], canonical);
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(5);
        assert!(h.state().framework.dialogs.is_empty());
        let active = h.state().session.active().unwrap();
        assert_eq!(active.doc.metadata.xmp, before);
        assert_eq!(active.history.entries().len(), old_history + 1);
        opening = canonical;
    }
}
