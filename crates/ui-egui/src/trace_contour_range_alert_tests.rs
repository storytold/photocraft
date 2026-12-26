//! #32272: Trace Contour's range alert is titled "Trace Contour", with the same text, in the dialog and in its
//! smart filter's dialog.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

fn dialog(smart_filter: bool) -> H {
    let command = "filter.stylize.traceContour";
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

fn messages(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

#[test]
fn a_level_out_of_range_opens_an_alert_titled_trace_contour() {
    for smart_filter in [false, true] {
        let mut h = dialog(smart_filter);
        h.get_by_role_and_label(Role::SpinButton, "Level").click();
        h.run_steps(1);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text("300".into()));
        h.run_steps(1);
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
        assert_eq!(messages(&h), ["An integer between 0 and 255 is required. Closest value inserted."], "smart filter: {smart_filter}");
        h.get_by_role_and_label(Role::AlertDialog, "Trace Contour");
        let held = h.get_by_role_and_label(Role::SpinButton, "Level").accesskit_node().numeric_value();
        assert_eq!(held, Some(255.0), "smart filter: {smart_filter}");
    }
}
