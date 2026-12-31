//! Shape Blur range alert is titled "Shape Blur" and asks for an integer between 5 and 1000 without units (#31917).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services, filter_dialog};

const SHAPE_BLUR: &str = "filter.blur.shapeBlur";

fn edit_radius(smart: bool, text: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    if smart {
        filter_dialog::open_smart_edit(&mut app, SHAPE_BLUR, &Map::new(), Value::Null).unwrap();
    } else {
        filter_dialog::open(&mut app, SHAPE_BLUR).unwrap();
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let field = h.get_by_role_and_label(Role::SpinButton, "Radius");
    assert!(field.accesskit_node().value().unwrap_or_default().contains("px"));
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
fn shape_blur_names_the_filter_and_clamps_to_the_nearest_integer_limit() {
    for (smart, text, limit) in [(false, "0", 5.0), (false, "5000", 1000.0), (true, "0", 5.0), (true, "5000", 1000.0)] {
        let h = edit_radius(smart, text);
        h.get_by_role_and_label(Role::AlertDialog, "Shape Blur");
        let dialogs = h.state().framework.dialogs.open_dialogs();
        let messages: Vec<_> = dialogs.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str()).collect();
        assert_eq!(messages, ["An integer between 5 and 1000 is required. Closest value inserted."]);
        let radius = h.get_by_role_and_label(Role::SpinButton, "Radius");
        assert_eq!(radius.accesskit_node().numeric_value(), Some(limit));
        assert!(radius.accesskit_node().value().unwrap_or_default().contains("px"));
    }
}
