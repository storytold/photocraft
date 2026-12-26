//! #31798: Filter › Distort › Ripple opens with Amount 100 and Size Medium on first use, in the dialog and for a Ripple
//! smart filter stored without a size, as the command already uses medium without `size`.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

const COMMAND: &str = "filter.distort.ripple";

fn dialog(smart_filter: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    if smart_filter {
        crate::filter_dialog::open_smart_edit(&mut app, COMMAND, &Map::new(), Value::Null).unwrap();
    } else {
        crate::filter_dialog::open(&mut app, COMMAND).unwrap();
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// The open dialog's `field` value.
fn field(h: &H, field: &str) -> Option<Value> {
    h.state().framework.dialogs.open_dialogs().iter().find_map(|d| d.fields.as_ref()?.get(field).cloned())
}

#[test]
fn ripple_opens_with_amount_100_and_size_medium() {
    for smart_filter in [false, true] {
        let h = dialog(smart_filter);
        assert_eq!(field(&h, "size"), Some(json!("medium")), "smart filter: {smart_filter}");
        let size = h.get_by_role_and_label(Role::ComboBox, "Size").accesskit_node().value().unwrap_or_default().to_string();
        assert_eq!(size, "Medium", "smart filter: {smart_filter}");
        let amount = h.get_by_role_and_label(Role::SpinButton, "Amount").accesskit_node().numeric_value();
        assert_eq!(amount, Some(100.0), "smart filter: {smart_filter}");
    }
}

#[test]
fn the_command_without_a_size_still_takes_medium_and_refuses_other_sizes() {
    let spec = photocraft_engine::commands::find(COMMAND).unwrap();
    assert!(spec.params.contains(r#""size":"small|medium|large"="medium""#), "{}", spec.params);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    assert!(app.run(COMMAND, json!({"size": "huge"})).is_err(), "other sizes are refused");
}
