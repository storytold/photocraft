//! Preferences ▸ Type ▸ Check Spelling as You Type (#8204), through the real canvas: typed words the checker does not
//! know are underlined once the caret leaves them; words in all caps, URLs, e-mail addresses and words Ignore All took
//! are not; the preference off underlines nothing; words in a language without a dictionary are not checked and a
//! notice says so. Agents read the underlined words as `ui.inspect`'s `misspelledWords`.

use craft::keymap::Mods;
use egui::{pos2, vec2};
use egui_kittest::Harness;
use photocraft_doc::LayerId;
use photocraft_geom::Point;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::tools::type_tool::host::type_text;
use crate::tools::type_tool::layout;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A type layer in edit mode on the canvas, its text selected, with the preference set to `on`.
fn editing(on: bool) -> (H, LayerId) {
    editing_layer(on, json!({"text": "x", "size": 60, "x": 100, "y": 300}))
}

/// The type layer `type.create` makes with `params`, in edit mode on the canvas, its text selected.
fn editing_layer(on: bool, params: serde_json::Value) -> (H, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1600, "height": 900})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = crate::state::Tool::Type;
    app.run("prefs.set", json!({"path": "type.checkSpellingAsYouType", "value": on})).unwrap();
    let id = LayerId(app.run("type.create", params).unwrap()["layer"].as_u64().unwrap());
    let ctx = app.ctx().clone();
    super::super::edit_active(&mut app, &ctx).unwrap();
    let mut h = Harness::builder().allow_missing_glyphs().with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).with_size(vec2(1200.0, 800.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    (h, id)
}

/// Typed `s` over the selection, as the editor's typing does, then a pass to draw it.
fn typed(h: &mut H, s: &str) {
    type_text(h.state_mut(), s);
    h.run_steps(2);
}

/// The underlined words, as character ranges, as an agent reads them.
fn underlined(h: &H) -> Vec<[usize; 2]> {
    serde_json::from_value(crate::control::inspect(h.state(), &h.ctx)["misspelledWords"].clone()).unwrap()
}

/// The document point in the middle of character `i`, in the upper half of its line.
fn char_point(h: &mut H, id: LayerId, i: usize) -> [f64; 2] {
    let (l, aff, text) = layout(h.state_mut(), id).unwrap();
    let b = text.char_indices().nth(i).unwrap().0;
    let c = l.clusters.iter().find(|c| c.range.start == b).unwrap().clone();
    let ln = &l.lines[c.line];
    let p = aff.apply(Point::new(f64::from(c.x + c.advance * 0.5), f64::from(ln.baseline - ln.ascent * 0.35)));
    [p.x, p.y]
}

#[test]
fn typed_misspellings_are_underlined_once_the_caret_leaves_them() {
    let (mut h, _) = editing(true);
    typed(&mut h, "Teh cat zqxv");
    assert_eq!(underlined(&h), [[0, 3]], "\"Teh\" is marked; \"zqxv\" is still being typed");
    typed(&mut h, " ");
    assert_eq!(underlined(&h), [[0, 3], [8, 12]], "the caret has left \"zqxv\"");
    // A fixed word loses its mark: "Teh" selected and typed over.
    if let Some(ed) = h.state_mut().ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (0, 3);
    }
    typed(&mut h, "The");
    assert_eq!(underlined(&h), [[8, 12]], "only \"zqxv\" is left");
}

#[test]
fn preference_off_underlines_nothing() {
    let (mut h, _) = editing(false);
    typed(&mut h, "Teh cat zqxv ");
    assert!(underlined(&h).is_empty(), "{:?}", underlined(&h));
}

#[test]
fn caps_links_and_ignored_words_are_not_underlined() {
    let (mut h, id) = editing(true);
    // "ZQXV" 0..4, "www.zqxvshop.com" 5..21, "zqxv@mailhost.org" 22..39, "Zqxv" 40..44.
    typed(&mut h, "ZQXV www.zqxvshop.com zqxv@mailhost.org Zqxv ");
    assert_eq!(underlined(&h), [[40, 44]], "only the word that is not an acronym, a URL or an address");
    // Right-click the word, then Ignore All: its mark goes, and the text stays as it was.
    let doc = char_point(&mut h, id, 41);
    let ctx = h.ctx.clone();
    assert!(crate::canvas_tool_menu::open_at(h.state_mut(), crate::state::Tool::Type, Mods::NONE, pos2(10.0, 10.0), doc, None));
    let rows = crate::canvas_tool_menu::spelling_rows(h.state().ui.canvas_tool_menu.as_ref().unwrap());
    assert!(rows.iter().any(|(_, row)| row == "spelling.ignoreAll"), "{rows:?}");
    crate::canvas_tool_menu::choose(h.state_mut(), &ctx, "spelling.ignoreAll");
    h.run_steps(2);
    assert!(underlined(&h).is_empty(), "{:?}", underlined(&h));
    assert!(h.state().session.prefs().user_dictionary.is_empty(), "Ignore All is not Add to Dictionary");
}

#[test]
fn words_in_a_language_without_a_dictionary_are_not_checked_and_a_notice_says_so() {
    let (mut h, id) = editing(true);
    typed(&mut h, "bonjuor zqxv ");
    assert_eq!(underlined(&h).len(), 2, "checked as English first");
    h.state_mut().run("type.setStyle", json!({"layer": id.0, "range": [0, 12], "language": "fr"})).unwrap();
    h.run_steps(2);
    assert!(h.state().ui.text_edit.is_some(), "the edit stays open");
    assert!(underlined(&h).is_empty(), "{:?}", underlined(&h));
    let titles: Vec<String> = crate::notices::shown(h.state(), &h.ctx).into_iter().map(|(title, ..)| title).collect();
    assert!(titles.iter().any(|t| t.contains("dictionary") && t.ends_with("fr")), "{titles:?}");
}

#[test]
fn words_on_an_overset_line_are_not_reported_as_underlined() {
    // A paragraph box one line high: the second line does not fit and is not drawn.
    let (mut h, id) = editing_layer(true, json!({"text": "x", "size": 60, "box": [100, 200, 900, 80]}));
    typed(&mut h, "Teh cat\nzqxv brwon ");
    let st = h.state().session.active().unwrap();
    let layer = crate::tools::type_tool::text_layer(&st.doc, id).unwrap();
    let found = photocraft_text::spell::misspellings_for_layer(layer, &Default::default(), 0).len();
    assert!(found >= 3, "the overset words are misspelled too: {found}");
    assert_eq!(underlined(&h), [[0, 3]], "only the word on the drawn line has an underline");
}

#[test]
fn a_word_that_only_touches_the_selection_start_keeps_its_underline() {
    let (mut h, _) = editing(true);
    typed(&mut h, "Teh cat zqxv ");
    assert_eq!(underlined(&h), [[0, 3], [8, 12]]);
    // " cat " selected, from the end of "Teh" to the start of "zqxv", the caret at the selection's end.
    if let Some(ed) = h.state_mut().ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (3, 8);
    }
    h.run_steps(2);
    assert_eq!(underlined(&h), [[0, 3]], "\"Teh\" is not covered by the selection; the caret is at \"zqxv\"");
}

#[test]
fn a_new_edit_checks_its_text_even_at_the_same_document_revision() {
    let (mut h, id) = editing(true);
    typed(&mut h, "Teh cat zqxv ");
    assert_eq!(underlined(&h), [[0, 3], [8, 12]]);
    // The revision those underlines were checked at.
    let checked_at = h.state().session.active().unwrap().revision;
    super::super::commit(h.state_mut());
    h.run_steps(2);
    // Other text under the same document and layer ids, as a saved file opened again has.
    let doc = std::sync::Arc::make_mut(h.state_mut().session.active_mut().unwrap().doc_mut());
    if let Some(photocraft_doc::LayerContent::Text(t)) = doc.layer_mut(id).map(|l| &mut l.content) {
        t.text = "Teh brwon cat".into();
    }
    let ctx = h.ctx.clone();
    super::super::edit_active(h.state_mut(), &ctx).unwrap();
    // ... and at the same revision: a newly opened document starts its count again.
    h.state_mut().session.active_mut().unwrap().revision = checked_at;
    if let Some(ed) = h.state_mut().ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (0, 0);
    }
    h.run_steps(2);
    assert_eq!(underlined(&h), [[4, 9]], "\"brwon\" of the new text; the caret is at \"Teh\"");
}
