//! #29457: Up and Down add and take away 100 from the value as it is, 1000 with Shift, and stop at 0.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;
use crate::state::Tool;

/// One pass over the keys in the real dialog: Width and Height step from the numbers they show, the decimals stay,
/// nothing alerts at 0, and OK makes the box of the numbers shown. The dialog stores a step only at OK, so the steps are
/// read from the fields.
#[test]
fn the_arrow_keys_step_by_a_hundred_from_the_value_as_it_is_and_stop_at_zero() {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.use_en_us_number_region();
        app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::Type;
        app
    });
    h.run_steps(3);
    let settings = crate::type_tool::TypeSnapshot::live(h.state());
    open(h.state_mut(), [10.0, 10.0], 101.0, 12.53, [111.0, 22.53], &settings);
    h.run_steps(4);

    let (up, down) = (Key::ArrowUp, Key::ArrowDown);
    let (plain, shift) = (Modifiers::NONE, Modifiers::SHIFT);
    for (label, steps) in [
        (
            "Width",
            vec![
                (up, plain, "201"),
                (up, shift, "1201"),
                (down, shift, "201"),
                (down, plain, "101"),
                (down, shift, "0"),
                (down, plain, "0"),
                (up, plain, "100"),
            ],
        ),
        ("Height", vec![(up, plain, "112.5"), (down, plain, "12.5"), (up, plain, "112.5")]),
    ] {
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(3);
        for (arrow, held, expected) in steps {
            h.key_press_modifiers(held, arrow);
            h.run_steps(3);
            assert_eq!(h.state().framework.dialogs.open_dialogs().len(), 1, "{label} {arrow:?} {held:?}: no alert");
            let field = h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().value().unwrap_or_default();
            assert_eq!(field.trim_end_matches("px").trim(), expected, "{label} {arrow:?} {held:?}");
        }
    }

    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    let app = h.state();
    let layer = app.ui.text_edit.as_ref().expect("OK makes the text").layer;
    let doc = &app.session.active().unwrap().doc;
    let photocraft_doc::LayerContent::Text(text) = &doc.layer(photocraft_doc::LayerId(layer)).unwrap().content else { panic!("not a type layer") };
    let photocraft_doc::text::TextShape::Box { width, height, .. } = text.shape else { panic!("not paragraph text") };
    assert_eq!((width, height), (100.0, 112.5), "the box has the numbers shown");
}
