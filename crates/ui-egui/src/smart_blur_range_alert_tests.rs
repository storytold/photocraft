//! Smart Blur names the filter and gives both bounds in tenths (#31997).

use std::sync::Arc;

use craft::ui::runtime::env::RootEnv;
use craft::ui::runtime::frame::{FrameInput, set_input};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services, filter_dialog};

const COMMAND: &str = "filter.blur.smartBlur";

fn check(smart: bool, region: &str, field: &str, typed: &str, limit: f64, message: &str) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.framework.use_number_region(region);
    set_input(app.ctx(), FrameInput::new(RootEnv::default()).host(Arc::clone(app.framework.host())));
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    if smart {
        filter_dialog::open_smart_edit(&mut app, COMMAND, &Map::new(), Value::Null).unwrap();
    } else {
        filter_dialog::open(&mut app, COMMAND).unwrap();
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h.get_by_role_and_label(Role::SpinButton, field).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(typed.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);

    h.get_by_role_and_label(Role::AlertDialog, "Smart Blur");
    let dialogs = h.state().framework.dialogs.open_dialogs();
    let messages: Vec<_> = dialogs.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str()).collect();
    assert_eq!(messages, [message]);
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, field).accesskit_node().numeric_value(), Some(limit));
}

#[test]
fn tab_shows_one_smart_blur_alert_and_keeps_the_clamped_value() {
    for smart in [false, true] {
        for field in ["Radius", "Threshold"] {
            for (typed, limit) in [("0", 0.1), ("150", 100.0)] {
                check(smart, "en-US", field, typed, limit, "A value between 0.1 and 100.0 is required. Closest value inserted.");
            }
        }
    }
}

#[test]
fn both_bounds_use_the_number_region() {
    check(true, "de-DE", "Threshold", "150", 100.0, "A value between 0,1 and 100,0 is required. Closest value inserted.");
}
