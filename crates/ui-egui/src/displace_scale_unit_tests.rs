//! #29513: Displace's scales are percentages: no "px" after them, and their range alert is titled "Displace".

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

fn dialog(command: &str, smart_filter: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    if smart_filter {
        crate::filter_dialog::open_smart_edit(&mut app, command, &Map::new(), Value::Null).unwrap();
    } else {
        crate::filter_dialog::open(&mut app, command).unwrap();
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

/// The text the number field labelled `label` shows.
fn text(h: &H, label: &str) -> String {
    h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().value().unwrap_or_default().to_string()
}

fn messages(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

#[test]
fn the_scales_have_no_unit_and_their_alert_is_titled_displace() {
    for smart_filter in [false, true] {
        for label in ["Horizontal", "Vertical"] {
            for (typed, kept) in [("5000", 999.0), ("-5000", -999.0)] {
                let mut h = dialog("filter.distort.displace", smart_filter);
                assert!(!text(&h, label).contains("px"), "{label}: {}", text(&h, label));
                h.get_by_role_and_label(Role::SpinButton, label).click();
                h.run_steps(1);
                h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
                h.event(egui::Event::Text(typed.into()));
                h.run_steps(1);
                h.key_press(egui::Key::Tab);
                h.run_steps(4);
                assert_eq!(messages(&h), ["A value between -999 and 999 is required. Closest value inserted."], "{label} {typed}");
                h.get_by_role_and_label(Role::AlertDialog, "Displace");
                let held = h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().numeric_value();
                assert_eq!(held, Some(kept), "{label} {typed}");
            }
        }
    }
}

#[test]
fn box_blur_keeps_its_pixel_unit() {
    let h = dialog("filter.blur.boxBlur", false);
    assert!(text(&h, "Radius").contains("px"), "{}", text(&h, "Radius"));
}
