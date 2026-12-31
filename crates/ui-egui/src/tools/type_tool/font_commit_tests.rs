//! Selected-range font choices, caret typing styles and the commit. The first test and the hover test go through the
//! family field of the options bar in a window; the others set the font with `apply`, the function that field calls,
//! and run without a window.
use crate::{PhotocraftApp, Services};
use egui::{Key, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_doc::{Document, LayerContent, LayerId};
use serde_json::{Value, json};

const FONTS: [&str; 2] = ["Inter", "JetBrains Mono"];

type H = Harness<'static, Box<PhotocraftApp>>;

use super::commit_tests::{ime, type_keys};

/// A key press through the window host, as the platform's reaches the focused editor.
fn key(app: &mut PhotocraftApp, key: Key) {
    crate::canvas::testing::key(app, key, egui::Modifiers::NONE);
}

fn layer(doc: &Document, id: LayerId) -> &photocraft_doc::TextLayer {
    let LayerContent::Text(t) = &doc.layer(id).unwrap().content else { panic!("text layer") };
    t
}

fn styles(doc: &Document, id: LayerId) -> Value {
    let t = layer(doc, id);
    let mut at = 0;
    let mut chars = Vec::new();
    for r in t.char_runs() {
        let end = at + r.len;
        for ch in t.text.get(at..end).unwrap().chars() {
            chars.push(json!({"char": ch.to_string(), "font": r.style.font_family,
                "face": r.style.postscript_name, "weight": r.style.weight, "italic": r.style.italic}));
        }
        at = end;
    }
    json!({"text": t.text, "summary": t.font_family, "chars": chars})
}

fn saved(h: &H, id: LayerId) -> Value {
    styles(&h.state().session.active().unwrap().doc, id)
}

fn families(s: &Value) -> Vec<String> {
    s["chars"].as_array().unwrap().iter().map(|c| c["font"].as_str().unwrap().to_owned()).collect()
}

fn select(h: &mut H, range: [usize; 2]) {
    let e = h.state_mut().ui.text_edit.as_mut().unwrap();
    e.anchor = range[0];
    e.caret = range[1];
}

/// Takes the keyboard off the family field and gives it to the session's editor, as the field's Enter does in the app:
/// the pass that shows the editor asks for the focus and the next one applies it, so input sent after this reaches it.
fn surrender_focus(h: &mut H) {
    h.ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    super::editing::focus_editor(&h.ctx);
    h.run();
}

/// A text layer `content` in an edit session in `FONTS[pattern % 2]`; patterns 2 and 3 style characters 2..4 in the other font.
/// The full app frame, so the options bar and the Character panel both show their family fields.
fn fixture(pattern: usize, content: &str) -> (H, LayerId) {
    let mut h = document();
    let id = text_layer(&mut h, pattern, content);
    (h, id)
}

/// [`fixture`]'s app with its document and the Type tool, before the text layer.
fn document() -> H {
    Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.session.edit_prefs(|p| p.type_.font_preview = photocraft_engine::prefs::FontPreview::Off);
        app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
        app.sync_views();
        app.ui.tool = crate::state::Tool::Type;
        app
    })
}

/// [`fixture`]'s text layer, made on `h` and edited.
fn text_layer(h: &mut H, pattern: usize, content: &str) -> LayerId {
    h.state_mut().run("type.create", json!({"text": content, "font": FONTS[pattern % 2], "size": 18})).unwrap();
    // Settle as the harness does after its first frame.
    let _ = h.run_ok();
    let id = h.state().session.active().unwrap().active_layer.unwrap();
    let ctx = h.ctx.clone();
    super::edit_active(h.state_mut(), &ctx).unwrap();
    if pattern >= 2 {
        let key = h.state().ui.text_edit.as_ref().unwrap().session.clone();
        h.state_mut().run("type.setStyle", json!({"layer": id.0, "range": [2, 4], "font": FONTS[1 - pattern % 2], "coalesce": key})).unwrap();
    }
    h.run_steps(3);
    id
}

/// The past states of the document's history.
fn past_len(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// Undo back to `steps` past states: the document before the last case's text layer.
fn undo_to(h: &mut H, steps: usize) {
    while past_len(h) > steps {
        let before = past_len(h);
        h.state_mut().run("edit.undo", json!({})).unwrap_or_else(|e| panic!("undo: {e}"));
        assert!(past_len(h) < before, "Undo takes back the last case");
    }
    let _ = h.run_ok();
}

const STEP: [&str; 3] = ["Caret Step Probe", "Caret Step Probe Alpha", "Caret Step Probe Beta"];

/// Runs the caret test with three matching families. Registration lasts for the process and
/// would displace other tests' visible rows, so only the child adds faces and opens the picker.
fn step_catalog() -> bool {
    const CHILD: &str = "PHOTOCRAFT_TEST_CARET_STEP_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let test = "tools::type_tool::font_commit_tests::caret_font_choices_style_only_subsequent_typing_including_ime";
        let result = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", test, "--nocapture"]).env(CHILD, "1").output().unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        // A stale filter also exits successfully, with zero tests.
        assert!(result.status.success() && stdout.contains("1 passed"), "{stdout}\n{}", String::from_utf8_lossy(&result.stderr));
        return false;
    }
    let _catalog = crate::served_fonts::changing_catalog();
    let mut text = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    for family in STEP {
        let ps = family.replace(' ', "");
        text.fonts.register_font_data(renamed_face(&photocraft_text::fonts::INTER_REGULAR, family, "Regular", &ps, 400));
    }
    true
}

/// Picks or previews `font` in the first family field. The arrow route searches for a whole family
/// name and moves to its sibling, so accepting the unchanged query would pick the wrong font.
fn choose(h: &mut H, font: &str, accept: &str) {
    h.query_all_by_label("Font family").next().unwrap().click();
    h.run();
    h.query_all_by_label("Font family").next().unwrap().type_text(if accept == "arrow-enter" { STEP[0] } else { font });
    h.run();
    match accept {
        "enter" => h.key_press(Key::Enter),
        "arrow-enter" => {
            // The first Down enters the results. The banner follows the lead while the field keeps the query.
            for family in [STEP[0], font] {
                h.key_press(Key::ArrowDown);
                h.run();
                h.get_by_role_and_label(egui::accesskit::Role::ListBoxOption, &format!("{family} Regular"));
                h.get_by_label(&format!("Font preview: {family}"));
                assert!(super::insertion_style::pending(h.state()).is_none(), "a preview must not choose {family}");
            }
            h.key_press(Key::Enter);
        }
        // The search lists the family's faces as "Family Style" rows (#17345); the bundled faces are Regular.
        "click" => h.get_by_role_and_label(egui::accesskit::Role::ListBoxOption, &format!("{font} Regular")).click(),
        "hover" => h.get_by_role_and_label(egui::accesskit::Role::ListBoxOption, &format!("{font} Regular")).hover(),
        _ => panic!("unknown acceptance"),
    }
    h.run();
}

/// Commits the edit through the bar's check mark.
fn checkmark(h: &mut H) {
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Commit any current edits").click();
    h.run();
}

/// Independent of `choose`: one Down enters the first result. Only the character inserted
/// between two existing letters may take the accepted family.
fn one_down_at_the_caret(h: &mut H) {
    let id = text_layer(h, 0, "ab");
    // Enter on the exact family alone keeps the inherited weight. Picking the row takes Regular.
    h.state_mut().run("type.setStyle", json!({"layer": id.0, "fontStyle": "SemiBold"})).unwrap();
    select(h, [1, 1]);
    h.run();
    let before = saved(h, id);
    let steps = past_len(h);
    h.query_all_by_label("Font family").next().unwrap().click();
    h.run();
    h.query_all_by_label("Font family").next().unwrap().type_text(STEP[0]);
    h.run();
    let tops = STEP.map(|family| h.get_by_role_and_label(egui::accesskit::Role::ListBoxOption, &format!("{family} Regular")).rect().top());
    assert!(tops[0] < tops[1] && tops[1] < tops[2], "the exact match precedes both siblings: {tops:?}");
    h.key_press(Key::ArrowDown);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(super::insertion_style::pending(h.state()).unwrap().style.font_family, STEP[0]);
    assert_eq!(saved(h, id), before, "accepting a face at the caret leaves existing text alone");
    assert_eq!(past_len(h), steps, "accepting a face at the caret creates no history entry");
    surrender_focus(h);
    type_keys(h.state_mut(), "X");
    h.run();
    checkmark(h);
    let committed = saved(h, id);
    assert_eq!(committed["text"], "aXb");
    assert_eq!(families(&committed), [FONTS[0], STEP[0], FONTS[0]]);
    assert_eq!([0, 1, 2].map(|i| char_style(h.state(), id, i).weight), [600, 400, 600]);
}

/// A matching prefix alone lets the wrong sibling survive typing and commit. Follow the
/// exact choice through the real field, both IME replacements and the committed layer.
#[test]
fn caret_font_choices_style_only_subsequent_typing_including_ime() {
    if !step_catalog() {
        return;
    }
    let _catalog = crate::served_fonts::steady_catalog();
    // Reuse one full app for the raw key control and every route through the options bar (#34095).
    // Undo each layer before the next case, rotating the caret between the start, a letter
    // after a paragraph break and a joined emoji.
    let mut h = document();
    let base = past_len(&h);
    one_down_at_the_caret(&mut h);
    let original = 0;
    for (accept, text, end) in [("enter", "abcdef", false), ("click", "ab\ncdé", true), ("arrow-enter", "AéB👩‍💻", true)] {
        let caret = if end { text.chars().count() } else { 0 };
        let label = (accept, text, caret);
        undo_to(&mut h, base);
        let id = text_layer(&mut h, original, text);
        select(&mut h, [caret, caret]);
        h.run();
        let before = saved(&h, id);
        let steps = h.state().session.active().unwrap().history.entries().len();
        let font = if accept == "arrow-enter" { STEP[1] } else { FONTS[1 - original] };
        choose(&mut h, font, accept);
        assert_eq!(super::insertion_style::pending(h.state()).unwrap().style.font_family, font, "{label:?}");
        assert_eq!(saved(&h, id), before, "a font choice at a caret never restyles existing characters: {label:?}");
        assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "{label:?}");
        crate::type_font_preview::set(h.state_mut(), font.into());
        assert!(crate::type_font_preview::display_doc(h.state_mut(), 0).is_none());
        // A correct commit can hide a wrong preedit. Check the layer while each replacement
        // is marked, then commit different text so a dropped commit cannot go unnoticed.
        let check_insert = |h: &H, inserted: &str| {
            let actual = saved(h, id);
            let mut expected_text: Vec<_> = text.chars().collect();
            expected_text.splice(caret..caret, inserted.chars());
            assert_eq!(actual["text"], expected_text.into_iter().collect::<String>(), "{label:?} inserting {inserted}");
            let mut expected = families(&before);
            expected.splice(caret..caret, inserted.chars().map(|_| font.to_owned()));
            assert_eq!(families(&actual), expected, "{label:?} inserting {inserted}");
        };
        surrender_focus(&mut h);
        for preedit in ["é", "éx"] {
            ime(h.state_mut(), egui::ImeEvent::Preedit { text: preedit.into(), active_range_chars: None });
            h.run();
            check_insert(&h, preedit);
        }
        ime(h.state_mut(), egui::ImeEvent::Commit("éX".into()));
        h.run();
        check_insert(&h, "éX");
        type_keys(h.state_mut(), "Z");
        h.run();
        check_insert(&h, "éXZ");
        let typed = saved(&h, id);
        assert!(h.state().ui.type_insertion_style.is_some(), "the pending font is still set before the commit: {label:?}");
        checkmark(&mut h);
        assert_eq!(saved(&h, id), typed, "{label:?}");
        assert!(h.state().ui.type_insertion_style.is_none(), "the commit clears the pending font: {label:?}");
    }
}

/// A commit with a hover preview running ends the preview first, so it never spreads over the whole layer.
#[test]
fn global_commit_clears_hover_before_preview_can_expand_to_the_whole_layer() {
    let (mut h, id) = fixture(2, "abcdef");
    select(&mut h, [2, 4]);
    h.run();
    choose(&mut h, FONTS[1], "hover");
    checkmark(&mut h);
    assert!(h.state().ui.text_edit.is_none());
    let (shown, _) = crate::canvas::display_doc(h.state_mut(), 0);
    assert_eq!(styles(&shown, id), saved(&h, id), "the first committed frame shows real runs, not a full-layer hover preview");
}

/// The app with a text layer `content` in an edit session, the caret at `caret` and no window: a font picked in the family
/// field at a caret is `apply`'s, which the first test connects to the field.
fn caret_at(content: &str, caret: usize) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    app.run("type.create", json!({"text": content, "font": FONTS[0], "size": 18})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    let ctx = app.ctx().clone();
    super::edit_active(&mut app, &ctx).unwrap();
    let e = app.ui.text_edit.as_mut().unwrap();
    (e.anchor, e.caret) = (caret, caret);
    (app, id)
}

/// Picks the other font for the characters typed next at the caret.
fn choose_at_caret(app: &mut PhotocraftApp) {
    super::apply(app, json!({"font": FONTS[1]}), None);
    assert_eq!(super::insertion_style::pending(app).expect("a pending font at the caret").style.font_family, FONTS[1]);
}

fn doc(app: &PhotocraftApp) -> &Document {
    &app.session.active().unwrap().doc
}

/// The font family of each character of layer `id`.
fn fonts_of(app: &PhotocraftApp, id: LayerId) -> Vec<String> {
    families(&styles(doc(app), id))
}

/// The pending caret style goes with a caret move, a cancel, an undo and a document switch.
#[test]
fn caret_style_is_discarded_by_navigation_cancel_undo_and_document_switch() {
    let (mut app, id) = caret_at("abcdef", 3);
    // The editor shows and takes the keyboard.
    crate::canvas::testing::frame(&mut app);
    choose_at_caret(&mut app);
    key(&mut app, Key::ArrowLeft);
    key(&mut app, Key::ArrowRight);
    assert_eq!(app.ui.text_edit.as_ref().unwrap().caret, 3, "the caret is back where the font was chosen");
    super::host::type_text(&mut app, "Z");
    assert_eq!(fonts_of(&app, id), [FONTS[0]; 7]);

    choose_at_caret(&mut app);
    app.run("type.setStyle", json!({"layer": id.0, "range": [0, 1], "font": FONTS[1]})).unwrap();
    assert!(app.session.undo());
    assert!(super::insertion_style::pending(&app).is_none(), "undo");

    choose_at_caret(&mut app);
    super::cancel(&mut app);
    assert!(app.ui.type_insertion_style.is_none(), "cancel");

    let ctx = app.ctx().clone();
    super::edit_active(&mut app, &ctx).unwrap();
    let e = app.ui.text_edit.as_mut().unwrap();
    e.anchor = e.caret;
    choose_at_caret(&mut app);
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    super::end_if_left(&mut app);
    app.session.set_active(0);
    assert!(app.ui.type_insertion_style.is_none(), "a document switch");
}

/// Delete keeps the pending caret font where the caret stays; Backspace, which moves the caret, is the next test's.
#[test]
fn delete_preserves_the_pending_caret_font() {
    let (mut app, id) = caret_at("abcdef", 3);
    crate::canvas::testing::frame(&mut app);
    choose_at_caret(&mut app);
    key(&mut app, Key::Delete);
    assert!(super::insertion_style::pending(&app).is_some());
    super::host::type_text(&mut app, "Z");
    assert_eq!(styles(doc(&app), id)["text"], "abcZef");
    assert_eq!(fonts_of(&app, id), [FONTS[0], FONTS[0], FONTS[0], FONTS[1], FONTS[0], FONTS[0]]);
}

#[test]
fn backspace_keeps_the_chosen_font_and_inherits_metrics_from_the_new_neighbor() {
    let (mut app, id) = caret_at("ABC", 2);
    // Gives B a run of its own.
    app.run("type.setStyle", json!({"layer": id.0, "range": [1, 2], "size": 48})).unwrap();
    // A and B carry finite metrics a PSD can supply outside the authored range, different ones so that they show which
    // letter was inherited from. The font is chosen on B's; the X typed after Backspace takes A's.
    let (size, shift) = (1536.0, -5001.0);
    let chosen_on = (1400.0, 6000.0);
    app.session
        .edit("Imported type metrics", |doc, _| {
            let LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content else { panic!("text layer") };
            t.runs = t.char_runs();
            (t.runs[0].style.size_pt, t.runs[0].style.baseline_shift_pt) = (size, shift);
            (t.runs[1].style.size_pt, t.runs[1].style.baseline_shift_pt) = chosen_on;
            t.sync_summary();
            Ok(())
        })
        .unwrap();
    crate::canvas::testing::frame(&mut app);
    choose_at_caret(&mut app);
    let (shown, _) = super::options_bar::styles_at(&app).unwrap();
    assert_eq!((shown.size_pt, shown.baseline_shift_pt), chosen_on, "the font choice keeps B's metrics");
    key(&mut app, Key::Backspace);
    let (shown, _) = super::options_bar::styles_at(&app).unwrap();
    assert_eq!((shown.size_pt, shown.baseline_shift_pt), (size, shift));
    super::host::type_text(&mut app, "X");
    super::commit(&mut app);
    let t = layer(doc(&app), id);
    assert_eq!(t.text, "AXC");
    assert_eq!(fonts_of(&app, id), [FONTS[0], FONTS[1], FONTS[0]]);
    let metrics: Vec<_> = t.char_runs().iter().map(|r| (r.style.size_pt, r.style.baseline_shift_pt)).collect();
    assert_eq!(metrics[0], (size, shift), "A keeps its metrics");
    assert_eq!(metrics[1], (size, shift), "the typed X inherits them untouched by the font choice");
    assert_eq!(metrics.last().copied(), Some((18.0, 0.0)), "C keeps its own");
}

#[test]
fn caret_font_insertion_preserves_variable_axes_and_style_changes_can_clear_weight_axis() {
    let (mut app, id) = caret_at("abcdef", 3);
    app.run("type.setStyle", json!({"layer": id.0, "variations": {"wght": 650, "wdth": 95}})).unwrap();
    choose_at_caret(&mut app);
    super::host::type_text(&mut app, "X");
    let axes = char_style(&app, id, 3).variations;
    assert!(axes.iter().any(|v| v.axis == "wght" && v.value == 650.0));
    assert!(axes.iter().any(|v| v.axis == "wdth" && v.value == 95.0));
    super::apply(&mut app, json!({"fontStyle": "Bold"}), None);
    super::host::type_text(&mut app, "Y");
    let axes = char_style(&app, id, 4).variations;
    assert!(!axes.iter().any(|v| v.axis == "wght"));
    assert!(axes.iter().any(|v| v.axis == "wdth" && v.value == 95.0));
}

#[test]
fn caret_font_and_face_persist_across_more_font_choices_and_paste() {
    let (mut app, id) = caret_at("abcdef", 3);
    crate::canvas::testing::frame(&mut app);
    choose_at_caret(&mut app);
    super::apply(&mut app, json!({"fontStyle": "Bold"}), None);
    super::apply(&mut app, json!({"font": FONTS[0]}), None);
    crate::canvas::testing::raw_frame(&mut app, vec![egui::Event::Paste("éX".into())]);
    let applied = styles(doc(&app), id);
    assert_eq!(applied["text"], "abcéXdef");
    for (i, c) in applied["chars"].as_array().unwrap().iter().enumerate() {
        assert_eq!(c["font"], FONTS[0]);
        assert_eq!(c["weight"], if (3..5).contains(&i) { 700 } else { 400 });
    }
    super::commit(&mut app);
    assert_eq!(styles(doc(&app), id), applied);
    for name in ["probe.pcraft", "probe.psd"] {
        let out = photocraft_io::export(doc(&app), name, &Default::default()).unwrap();
        let back = photocraft_io::import(name, &out.bytes).unwrap().document;
        let imported_id = back.walk().into_iter().find_map(|(_, _, l)| matches!(l.content, LayerContent::Text(_)).then_some(l.id)).unwrap();
        assert_eq!(families(&styles(&back, imported_id)), families(&applied));
    }
    assert!(app.session.undo());
    assert_eq!(styles(doc(&app), id)["text"], "abcdef");
    assert!(app.session.redo());
    assert_eq!(styles(doc(&app), id), applied);
}

#[test]
fn an_existing_empty_layer_keeps_its_font_when_committed() {
    let (mut app, id) = caret_at("abcdef", 0);
    app.run("type.edit", json!({"layer": id.0, "text": ""})).unwrap();
    super::apply(&mut app, json!({"font": FONTS[1]}), None);
    super::commit(&mut app);
    assert_eq!(styles(doc(&app), id)["summary"], FONTS[1]);
    let ctx = app.ctx().clone();
    super::edit_active(&mut app, &ctx).unwrap();
    super::host::type_text(&mut app, "X");
    assert_eq!(fonts_of(&app, id), [FONTS[1]]);
}

/// A font chosen at the caret survives a Digits change there before typing (#10996): the typed digit takes the
/// chosen font and the picked digit style.
#[test]
fn a_digits_change_at_the_caret_keeps_the_chosen_typing_font() {
    let (mut app, id) = caret_at("abcdef", 3);
    choose_at_caret(&mut app);
    super::apply(&mut app, json!({"digits": "devanagari"}), None);
    assert!(super::insertion_style::pending(&app).is_some(), "the Digits change keeps the pending font");
    super::host::type_text(&mut app, "5");
    let typed = char_style(&app, id, 3);
    assert_eq!(typed.font_family, FONTS[1], "the typed digit takes the chosen font");
    assert_eq!(typed.digits, photocraft_doc::text::Digits::Devanagari, "the typed digit takes the picked digit style");
}

/// An axis change at the caret after a font was chosen there wins over the chosen font's saved axes; the axes it does
/// not set keep their chosen values.
#[test]
fn an_axis_change_at_the_caret_keeps_its_value_with_the_chosen_typing_font() {
    let (mut app, id) = caret_at("abcdef", 3);
    app.run("type.setStyle", json!({"layer": id.0, "variations": {"wght": 650, "wdth": 95}})).unwrap();
    choose_at_caret(&mut app);
    super::apply(&mut app, json!({"variations": {"wdth": 110}}), None);
    super::host::type_text(&mut app, "X");
    let typed = char_style(&app, id, 3);
    assert_eq!(typed.font_family, FONTS[1], "the typed letter takes the chosen font");
    let axes = typed.variations;
    assert!(axes.iter().any(|v| v.axis == "wdth" && v.value == 110.0), "the changed axis holds: {axes:?}");
    assert!(axes.iter().any(|v| v.axis == "wght" && v.value == 650.0), "an axis the change left keeps its value: {axes:?}");
}

/// `source` in the family "Caret Face Test" at weight 400, so two faces share a weight and slant and only the
/// subfamily tells them apart.
fn caret_face(source: &[u8], style: &str, ps: &str) -> Vec<u8> {
    renamed_face(source, "Caret Face Test", style, ps, 400)
}

/// `source` renamed into `family` as the subfamily `style` with PostScript name `ps` (none when empty) and `weight`;
/// a style named Italic gets the italic flag.
pub(super) fn renamed_face(source: &[u8], family: &str, style: &str, ps: &str, weight: u16) -> Vec<u8> {
    let mut bytes = source.to_vec();
    let count = u16::from_be_bytes(bytes[4..6].try_into().unwrap()) as usize;
    let mut name_record = 0;
    for i in 0..count {
        let r = 12 + i * 16;
        let offset = u32::from_be_bytes(bytes[r + 8..r + 12].try_into().unwrap()) as usize;
        match &bytes[r..r + 4] {
            b"name" => name_record = r,
            b"OS/2" => {
                bytes[offset + 4..offset + 6].copy_from_slice(&weight.to_be_bytes());
                if style.contains("Italic") {
                    // fsSelection: ITALIC alone, without REGULAR.
                    bytes[offset + 62..offset + 64].copy_from_slice(&1u16.to_be_bytes());
                }
            }
            _ => {}
        }
    }
    let legacy = format!("{family} {style}");
    let names = [(1u16, legacy.as_str()), (2, "Regular"), (6, ps), (16, family), (17, style)];
    let mut table = Vec::new();
    let mut strings = Vec::new();
    for value in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
        table.extend(value.to_be_bytes());
    }
    for (id, value) in names {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            table.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    table.extend(strings);
    let offset = bytes.len() as u32;
    bytes[name_record + 8..name_record + 12].copy_from_slice(&offset.to_be_bytes());
    bytes[name_record + 12..name_record + 16].copy_from_slice(&(table.len() as u32).to_be_bytes());
    bytes.extend(table);
    bytes
}

/// The style of the character after `at` characters of layer `id`.
fn char_style(app: &PhotocraftApp, id: LayerId, at: usize) -> photocraft_doc::text::CharStyle {
    let t = layer(doc(app), id);
    let byte = t.text.char_indices().nth(at).map_or(t.text.len(), |(i, _)| i);
    let mut end = 0;
    t.char_runs()
        .into_iter()
        .find_map(|r| {
            end += r.len;
            (end > byte).then_some(r.style)
        })
        .unwrap()
}

/// #20850 review: a face chosen at the caret that has no PostScript name, next to a Regular face of the same weight
/// and slant, is the face the typed letter takes, also after another character change at that caret (a rebase).
#[test]
fn a_named_face_without_a_postscript_name_survives_typing_at_the_caret() {
    {
        let _catalog = crate::served_fonts::changing_catalog();
        let mut text = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        text.fonts.register_font_data(caret_face(&photocraft_text::fonts::INTER_SEMIBOLD, "Outline", ""));
        text.fonts.register_font_data(caret_face(&photocraft_text::fonts::INTER_REGULAR, "Regular", "CaretFaceTestRegular"));
    }
    let (mut app, id) = caret_at("abcdef", 3);
    super::apply(&mut app, json!({"font": "Caret Face Test", "fontStyle": "Outline"}), None);
    assert!(super::insertion_style::pending(&app).is_some(), "a pending face at the caret");
    super::apply(&mut app, json!({"tracking": 50}), None);
    assert!(super::insertion_style::pending(&app).is_some(), "the tracking change keeps the pending face");
    super::host::type_text(&mut app, "X");
    let typed = char_style(&app, id, 3);
    assert_eq!(typed.font_family, "Caret Face Test");
    assert_eq!(typed.font_style, "Outline", "the chosen face, not the family's Regular");
    assert_eq!(typed.postscript_name, None, "no Regular PostScript name");
}
