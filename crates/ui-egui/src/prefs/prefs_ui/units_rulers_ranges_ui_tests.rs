//! Edit › Preferences › Units & Rulers out-of-range alerts and clamping (#26006).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{apply_window, open_preferences};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn window() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.execute("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        open_preferences(&mut app, "unitsAndRulers");
        app
    });
    h.run_steps(4);
    h
}

fn field<'a>(h: &'a H, label: &str) -> egui_kittest::Node<'a> {
    let available: Vec<String> = h.query_all_by_role(Role::SpinButton).filter_map(|n| n.accesskit_node().label()).collect();
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':').eq_ignore_ascii_case(label)))
        .unwrap_or_else(|| panic!("missing number field `{label}`; available spinbuttons: {available:?}"))
}

fn shown(h: &H, label: &str) -> String {
    field(h, label).accesskit_node().value().unwrap_or_default()
}

fn type_number(h: &mut H, label: &str, text: &str) {
    field(h, label).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

fn dismiss_alert(h: &mut H) {
    let dialog = h.get_by_role_and_label(Role::AlertDialog, "Preferences");
    assert!(dialog.query_by_label("Cancel").is_none(), "Preferences range alert should have only an OK action");
    dialog.get_by_label("OK").click();
    h.run_steps(4);
}

#[test]
fn typing_out_of_range_units_and_rulers_values_alerts_and_clamps() {
    let mut h = window();

    // Column width: 0.1..=600
    let col_msg = "A number between 0.1 and 600 is required. Closest value inserted.";
    type_number(&mut h, "Column width", "0");
    assert_eq!(alerts(&h), [col_msg]);
    dismiss_alert(&mut h);
    assert_eq!(shown(&h, "Column width"), "0.1");

    type_number(&mut h, "Column width", "9999");
    assert_eq!(alerts(&h), [col_msg]);
    dismiss_alert(&mut h);
    assert_eq!(shown(&h, "Column width"), "600");

    // Gutter: 0..=600
    let gutter_msg = "A number between 0 and 600 is required. Closest value inserted.";
    type_number(&mut h, "Gutter", "9999");
    assert_eq!(alerts(&h), [gutter_msg]);
    dismiss_alert(&mut h);
    assert_eq!(shown(&h, "Gutter"), "600");

    type_number(&mut h, "Gutter", "-5");
    assert_eq!(alerts(&h), [gutter_msg]);
    dismiss_alert(&mut h);
    assert_eq!(shown(&h, "Gutter"), "0");

    // Print resolution: 0.025..=10000
    let res_msg = "A number between 0.025 and 10000 is required. Closest value inserted.";
    type_number(&mut h, "Print resolution", "0");
    assert_eq!(alerts(&h), [res_msg]);
    dismiss_alert(&mut h);
    assert_eq!(shown(&h, "Print resolution"), "0.025");

    type_number(&mut h, "Print resolution", "9999999");
    assert_eq!(alerts(&h), [res_msg]);
    dismiss_alert(&mut h);
    assert_eq!(shown(&h, "Print resolution"), "10000");

    // Screen resolution: 0.025..=10000
    type_number(&mut h, "Screen resolution", "0");
    assert_eq!(alerts(&h), [res_msg]);
    dismiss_alert(&mut h);
    assert_eq!(shown(&h, "Screen resolution"), "0.025");

    type_number(&mut h, "Screen resolution", "9999999");
    assert_eq!(alerts(&h), [res_msg]);
    dismiss_alert(&mut h);
    assert_eq!(shown(&h, "Screen resolution"), "10000");

    // In-range values produce no alert.
    type_number(&mut h, "Column width", "0.1");
    type_number(&mut h, "Gutter", "0");
    type_number(&mut h, "Print resolution", "0.025");
    type_number(&mut h, "Screen resolution", "72.5");
    assert!(alerts(&h).is_empty(), "in-range values must not show an alert");

    apply_window(h.state_mut()).unwrap();
    let ur = &h.state().session.prefs().units_and_rulers;
    assert_eq!(ur.column_width, 0.1);
    assert_eq!(ur.gutter, 0.0);
    assert_eq!(ur.print_resolution, 0.025);
    assert_eq!(ur.screen_resolution, 72.5);
}
