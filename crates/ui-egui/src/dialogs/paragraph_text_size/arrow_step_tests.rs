//! #29457: Up and Down add and take away 100 from the value as it is, 1000 with Shift, and stop at 0.

use std::cell::RefCell;
use std::rc::Rc;

use craft::ui::testing::Fixture;
use egui::{Key, Modifiers};

use super::*;
use crate::state::Tool;

/// One pass over the keys in the real dialog: Width and Height step from the numbers they show, the decimals stay,
/// nothing alerts at 0, and OK makes the box of the numbers shown.
#[test]
fn the_arrow_keys_step_by_a_hundred_from_the_value_as_it_is_and_stop_at_zero() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Type;
    let settings = crate::type_tool::TypeSnapshot::live(&app);
    let id = open(&mut app, [10.0, 10.0], 101.0, 12.53, &settings);
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    let mut f = Fixture::new(move |ui| {
        crate::i18n::with_language(crate::i18n::Lang::EN, || crate::dialogs::run(&mut shown.borrow_mut(), ui));
    });
    f.room(egui::vec2(900.0, 700.0)).settle();

    let (up, down) = (Key::ArrowUp, Key::ArrowDown);
    let (plain, shift) = (Modifiers::NONE, Modifiers::SHIFT);
    for (label, key, steps) in [
        (
            "Width",
            WIDTH,
            vec![
                (up, plain, 201.0),
                (up, shift, 1201.0),
                (down, shift, 201.0),
                (down, plain, 101.0),
                (down, shift, 0.0),
                (down, plain, 0.0),
                (up, plain, 100.0),
            ],
        ),
        ("Height", HEIGHT, vec![(up, plain, 112.5), (down, plain, 12.5), (up, plain, 112.5)]),
    ] {
        let field = f.by_label(label).expect("the field");
        f.click(&field);
        for (arrow, held, expected) in steps {
            f.key(arrow, held).settle();
            let app = app.borrow();
            let dialogs = app.framework.dialogs.open_dialogs();
            assert_eq!(dialogs.len(), 1, "{label} {arrow:?} {held:?}: no alert");
            assert_eq!(dialogs[0].fields.as_ref().unwrap()[key].as_f64(), Some(expected), "{label} {arrow:?} {held:?}");
        }
    }

    let mut app = app.borrow_mut();
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let layer = app.ui.text_edit.as_ref().expect("OK makes the text").layer;
    let doc = &app.session.active().unwrap().doc;
    let photocraft_doc::LayerContent::Text(text) = &doc.layer(photocraft_doc::LayerId(layer)).unwrap().content else { panic!("not a type layer") };
    let photocraft_doc::text::TextShape::Box { width, height, .. } = text.shape else { panic!("not paragraph text") };
    assert_eq!((width, height), (100.0, 112.5), "the box has the numbers shown");
}
