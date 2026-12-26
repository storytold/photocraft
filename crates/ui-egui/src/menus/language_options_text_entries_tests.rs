//! #32323: the digit and roman alignment entries of Type › Language Options.

use craft::menu::ItemKind;
use photocraft_doc::text::{CharStyle, Digits};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use super::*;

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
}

/// The roman row is checked while letters stand upright, and live only for a vertical type layer.
#[test]
fn the_roman_row_turns_vertical_type() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.sync_views();
    assert_eq!(marks(&app, ROMAN), (false, true), "no type layer");
    let made = app.run("type.create", json!({"text": "ab", "size": 20, "x": 100, "y": 20})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    assert_eq!(marks(&app, ROMAN), (false, true), "horizontal type");
    app.run("type.orientation.vertical", json!({})).unwrap();
    assert_eq!(marks(&app, ROMAN), (true, true), "vertical type");
    pick(&mut app, ROMAN);
    assert!(style(&app, id).rotate_roman, "unchecking turns the letters sideways");
    assert_eq!(marks(&app, ROMAN), (true, false));
}
