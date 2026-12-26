//! #31462: a negative space before or after typed into the Paragraph panel is stored on the selected type layer as
//! `type.setStyle` stores it, and a value past either end stops at the measured limit.

use std::cell::RefCell;
use std::rc::Rc;

use craft::ui::testing::Fixture;
use egui::{Key, Modifiers};
use photocraft_doc::LayerId;
use photocraft_doc::text::ParagraphStyle;
use serde_json::{Value, json};

use super::vertical_align_buttons_tests::new_app;
use crate::PhotocraftApp;
use crate::state::Tool;

/// A selected type layer of two paragraphs.
fn document() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = new_app(Tool::Move);
    app.run("prefs.set", json!({"path": "unitsAndRulers.typeUnits", "value": "points"})).unwrap();
    let made = app.run("type.create", json!({"text": "One\nTwo", "x": 300, "y": 80})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    (app, id)
}

fn styles(app: &PhotocraftApp, id: LayerId) -> Vec<ParagraphStyle> {
    let text = super::text_layer(&app.session.active().unwrap().doc, id).unwrap();
    text.paragraph_runs().iter().map(|run| run.style.clone()).collect()
}

/// What `type.setStyle` with `props` stores on a twin layer.
fn twin(mut props: Value) -> Vec<ParagraphStyle> {
    let (mut app, id) = document();
    props["layer"] = json!(id.0);
    app.run("type.setStyle", props).unwrap();
    styles(&app, id)
}

#[test]
fn the_space_fields_store_negative_values_down_to_the_limit() {
    let (app, id) = document();
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    let mut f = Fixture::new(move |ui| {
        crate::i18n::with_language(crate::i18n::Lang::EN, || {
            ui.set_width(340.0);
            super::character_panel(&mut shown.borrow_mut(), ui, true);
        });
    });
    f.room(egui::vec2(420.0, 900.0)).settle();
    let mut enter = |field: &str, text: &str| {
        let target = f.by_label(field).unwrap_or_else(|| panic!("the {field} field"));
        f.click(&target).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
        styles(&app.borrow(), id)
    };
    for (typed, before) in [("-10", -10), ("-5000", -1296), ("5000", 1296)] {
        assert_eq!(enter("Add space before paragraph", typed), twin(json!({"spaceBefore": before})), "space before {typed}");
    }
    for (typed, after) in [("-10", -10), ("-5000", -1296), ("5000", 1296)] {
        assert_eq!(enter("Add space after paragraph", typed), twin(json!({"spaceBefore": 1296, "spaceAfter": after})), "space after {typed}");
    }
}
