//! #32323: the digit and roman alignment entries of Type › Language Options.

use craft::menu::ItemKind;
use photocraft_doc::text::{CharStyle, Digits};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use super::*;
use crate::canvas::testing::{ToolEvent, tool_event};

const LTR: &str = "type.languageOptions.ltrArabicDigits";
const HINDI: &str = "type.languageOptions.hindiDigits";
const FARSI: &str = "type.languageOptions.farsiDigits";
const ROMAN: &str = "type.languageOptions.standardVerticalRomanAlignment";

/// The (enabled, checked) marks of the menu's own row for `id`, from the kept menu model.
fn marks(app: &PhotocraftApp, id: &str) -> (bool, bool) {
    let row = menu_rows(app).into_iter().find(|r| r.command.id == id).expect("a menu row");
    (row.enabled, matches!(row.kind, ItemKind::Check(true) | ItemKind::Radio(true)))
}

fn pick(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    invoke(app, &ctx, id, json!({})).unwrap();
}

fn style(app: &PhotocraftApp, id: LayerId) -> CharStyle {
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("a type layer") };
    t.char_runs()[0].style.clone()
}

/// A picked digit style becomes the next type's without a type layer, and every selected layer's in one state with
/// two; the checks follow each, none for digits as typed.
#[test]
fn digits_set_the_next_type_or_every_selected_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    assert_eq!(marks(&app, HINDI), (false, false), "greyed without a document");
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.sync_views();
    assert_eq!([LTR, HINDI, FARSI].map(|id| marks(&app, id)), [(true, false); 3], "as typed: no check");
    let past = |app: &PhotocraftApp| app.session.active().unwrap().history.past_len();
    let before = past(&app);
    pick(&mut app, FARSI);
    assert_eq!((past(&app), marks(&app, FARSI)), (before, (true, true)), "the next type's, without a history state");

    let ids: [LayerId; 2] = std::array::from_fn(|i| {
        let made = app.run("type.create", json!({"text": "45 ab", "size": 20, "x": 10, "y": 30 + i * 40})).unwrap();
        LayerId(made["layer"].as_u64().unwrap())
    });
    assert_eq!([LTR, HINDI, FARSI].map(|id| marks(&app, id).1), [false; 3], "the layer's digits, not the next type's");
    app.run("layer.select", json!({"layer": ids[0].0, "mode": "add"})).unwrap();
    let before = past(&app);
    pick(&mut app, HINDI);
    assert_eq!(ids.map(|id| style(&app, id).digits), [Digits::ArabicIndic; 2]);
    let history = &app.session.active().unwrap().history;
    assert_eq!((history.past_len(), history.undo_label()), (before + 1, Some("Set Character Style")));
    assert_eq!([LTR, HINDI, FARSI].map(|id| marks(&app, id).1), [false, true, false]);
    pick(&mut app, HINDI);
    assert_eq!(past(&app), before + 2, "picking the checked entry again is a state too");
    pick(&mut app, LTR);
    assert_eq!(ids.map(|id| style(&app, id).digits), [Digits::Western; 2]);
    assert_eq!([LTR, HINDI, FARSI].map(|id| marks(&app, id).1), [true, false, false]);
}

/// The next type's digit style reaches the text a Type tool click creates, not only the menu's check.
#[test]
fn the_next_types_digits_reach_a_type_tool_click() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.sync_views();
    pick(&mut app, FARSI);
    app.ui.tool = crate::state::Tool::Type;
    let (x, y) = (60.0, 60.0);
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x, y }, egui::Modifiers::NONE);
    let id = LayerId(app.ui.text_edit.as_ref().expect("an open type session").layer);
    assert_eq!(style(&app, id).digits, Digits::Persian, "the new text takes the picked digit style");
}

/// While text is edited a digit style sets the selected characters only and keeps the edit open; the check follows the
/// caret, where a pick sets the whole layer. All of it is one Edit Type Layer state.
#[test]
fn digits_set_the_selected_characters_of_an_edit() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.sync_views();
    let made = app.run("type.create", json!({"text": "45 67", "size": 20, "x": 10, "y": 30})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    let edit = |caret, anchor| crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret,
        anchor,
        session: "digits-edit".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    };
    app.ui.tool = crate::state::Tool::Type;
    app.ui.text_edit = Some(edit(2, 0));
    let before = app.session.active().unwrap().history.past_len();
    pick(&mut app, HINDI);
    assert_eq!(app.ui.text_edit, Some(edit(2, 0)), "the edit stays open");
    let state = |app: &PhotocraftApp| {
        let history = &app.session.active().unwrap().history;
        (history.past_len(), history.undo_label().map(str::to_owned))
    };
    assert_eq!(state(&app), (before + 1, Some("Edit Type Layer".to_owned())));
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("a type layer") };
    let runs: Vec<_> = t.char_runs().iter().map(|r| (r.len, r.style.digits)).collect();
    assert_eq!(runs, [(2, Digits::ArabicIndic), (3, Digits::AsTyped)], "only the selected characters");
    assert_eq!(marks(&app, HINDI), (true, true));
    app.ui.text_edit = Some(edit(5, 5));
    assert_eq!(marks(&app, HINDI), (true, false), "the caret stands in digits as typed");
    pick(&mut app, HINDI);
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("a type layer") };
    assert!(t.char_runs().iter().all(|r| r.style.digits == Digits::ArabicIndic), "at a caret: the whole layer");
    assert_eq!(state(&app), (before + 1, Some("Edit Type Layer".to_owned())));
}

/// The roman row is checked while letters stand upright, live only for vertical type, and turns every selected vertical
/// layer and back, each in one state. Partly turned type shows its first letters.
#[test]
fn the_roman_row_turns_vertical_type() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.sync_views();
    assert_eq!(marks(&app, ROMAN), (false, true), "no type layer");
    let ids: [LayerId; 2] = std::array::from_fn(|i| {
        let made = app.run("type.create", json!({"text": "ab", "size": 20, "x": 60 + i * 60, "y": 20})).unwrap();
        LayerId(made["layer"].as_u64().unwrap())
    });
    app.run("layer.select", json!({"layer": ids[0].0, "mode": "add"})).unwrap();
    assert_eq!(marks(&app, ROMAN), (false, true), "horizontal type");
    pick(&mut app, "type.orientation.vertical");
    assert_eq!(marks(&app, ROMAN), (true, true), "vertical type");
    let before = app.session.active().unwrap().history.past_len();
    for (step, turned) in [(1, true), (2, false)] {
        pick(&mut app, ROMAN);
        assert_eq!(ids.map(|id| style(&app, id).rotate_roman), [turned; 2]);
        assert_eq!(marks(&app, ROMAN), (true, !turned));
        assert_eq!(app.session.active().unwrap().history.past_len(), before + step, "one state for both layers");
    }
    for (range, upright) in [([1, 2], true), ([0, 1], false)] {
        for id in ids {
            app.run("type.setStyle", json!({"layer": id.0, "rotateRoman": false})).unwrap();
            app.run("type.setStyle", json!({"layer": id.0, "range": range, "rotateRoman": true})).unwrap();
        }
        assert_eq!(marks(&app, ROMAN), (true, upright), "characters {range:?} turned");
    }
}

/// A bad `on` changes nothing: neither a value that is no boolean, nor switching off a digit style, which has no off.
#[test]
fn a_bad_on_is_refused() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.sync_views();
    app.run("type.create", json!({"text": "45", "size": 20, "x": 100, "y": 20})).unwrap();
    app.run("type.orientation.vertical", json!({})).unwrap();
    let revision = app.session.active().unwrap().revision;
    let ctx = app.ctx().clone();
    for (id, on) in [(ROMAN, json!("true")), (HINDI, json!(false))] {
        assert!(invoke(&mut app, &ctx, id, json!({ "on": on })).is_err(), "{id}");
    }
    assert_eq!(app.session.active().unwrap().revision, revision);
}
