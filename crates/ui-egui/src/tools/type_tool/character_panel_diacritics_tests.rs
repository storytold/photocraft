//! #32331: the Character panel's horizontal and vertical diacritic positions. They stand under the anti-aliasing select
//! while Type > Language Options > Middle Eastern Features is chosen, and a typed value restyles the selected layer.

use std::cell::RefCell;
use std::rc::Rc;

use craft::ui::testing::Fixture;
use egui::{Key, Modifiers};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

const X: &str = "Horizontal Diacritic Position";
const Y: &str = "Vertical Diacritic Position";

#[test]
fn middle_eastern_features_show_two_positions_that_restyle_the_selected_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let id = LayerId(app.run("type.create", json!({"text": "Hello", "size": 30, "x": 40, "y": 100})).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    let mut f = Fixture::new(move |ui| {
        crate::i18n::with_language(crate::i18n::Lang::EN, || {
            ui.set_width(340.0);
            super::character_panel(&mut shown.borrow_mut(), ui, false);
        });
    });
    f.room(egui::vec2(420.0, 1100.0)).settle();
    let choose = |features: &str| {
        let id = format!("type.languageOptions.{features}");
        crate::menus::invoke(&mut app.borrow_mut(), &egui::Context::default(), &id, json!({})).unwrap();
    };
    for features in ["defaultFeatures", "eastAsianFeatures"] {
        choose("middleEasternFeatures");
        f.settle();
        choose(features);
        f.settle();
        assert!(f.by_label(X).is_none() && f.by_label(Y).is_none(), "{features} hides both");
    }
    choose("middleEasternFeatures");
    f.settle();
    let below = |name: &str| f.by_label(name).unwrap_or_else(|| panic!("the {name} control")).rect;
    let select = below("Anti-aliasing method");
    for field in [X, Y] {
        assert!(below(field).top() >= select.bottom(), "{field} stands under the anti-aliasing select");
    }
    let shows = |field: &str, text: &str| f.texts().iter().any(|t| t.text == text && below(field).intersects(t.rect));
    assert!(shows(X, "0") && shows(Y, "100"), "each field shows its own default");
    let steps = app.borrow().session.active().unwrap().history.entries().len();
    for (field, text) in [(X, "-250"), (Y, "300")] {
        let target = f.by_label(field).unwrap_or_else(|| panic!("the {field} field"));
        f.click(&target).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
    }
    let target = f.by_label(X).expect("the horizontal field");
    f.click(&target).key(Key::A, Modifiers::COMMAND).type_text("2000").key(Key::Enter, Modifiers::NONE).settle();
    let app = app.borrow();
    let alerts = app.framework.dialogs.open_dialogs().len();
    assert_eq!(alerts, 1, "a value past the range names the range");
    let st = app.session.active().unwrap();
    let style = super::super::text_layer(&st.doc, id).unwrap().char_runs()[0].style.clone();
    assert_eq!((style.diacritic_x, style.diacritic_y), (1000.0, 300.0), "each field sets its own position, held to the range");
    assert_eq!(st.history.entries().len(), steps + 3, "one history state each");
}
