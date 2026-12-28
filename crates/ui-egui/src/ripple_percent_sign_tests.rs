//! Ripple's Amount is a percentage expressed in whole percent units (#31808).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services, filter_dialog};

const RIPPLE: &str = "filter.distort.ripple";

pub(crate) fn edit_amount(smart: bool, text: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    if smart {
        filter_dialog::open_smart_edit(&mut app, RIPPLE, &Map::new(), Value::Null).unwrap();
    } else {
        filter_dialog::open(&mut app, RIPPLE).unwrap();
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let field = h.get_by_role_and_label(Role::SpinButton, "Amount");
    assert!(field.accesskit_node().value().unwrap_or_default().contains('%'));
    field.click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    h
}

#[test]
fn ripple_accepts_the_same_amount_with_or_without_the_percent_sign() {
    for (smart, text) in [(false, "50"), (true, "50%")] {
        let h = edit_amount(smart, text);
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Amount").accesskit_node().numeric_value(), Some(50.0));
        let dialogs = h.state().framework.dialogs.open_dialogs();
        let fields = dialogs.iter().find_map(|d| d.fields.as_ref()?.get("amount")).expect("Ripple amount");
        assert_eq!(fields.as_f64(), Some(50.0));
    }
}
