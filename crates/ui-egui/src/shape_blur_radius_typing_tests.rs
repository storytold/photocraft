//! Typed separators must leave the selection and surrounding digits intact (#31916).

use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

use crate::{PhotocraftApp, Services, filter_dialog};

#[test]
fn shape_blur_radius_ignores_typed_separators_in_both_number_regions() {
    for region in ["en-US", "de-DE"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        app.framework.use_number_region(region);
        let input = craft::ui::runtime::frame::FrameInput::new(Default::default()).host(std::sync::Arc::clone(app.framework.host()));
        craft::ui::runtime::frame::set_input(app.ctx(), input);
        app.run("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
        filter_dialog::open(&mut app, "filter.blur.shapeBlur").unwrap();
        let mut h = Harness::builder()
            .with_context(app.ctx().clone())
            .with_size(egui::vec2(1200.0, 900.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
        h.run_steps(4);
        for (separator, digit, expected) in [(".", "7", 76.0), (",", "8", 86.0)] {
            let field = h.get_by_role_and_label(Role::SpinButton, "Radius");
            let before = field.accesskit_node().value();
            field.click();
            h.run_steps(1);
            h.key_press_modifiers(Modifiers::COMMAND, Key::A);
            h.event(Event::Text(separator.into()));
            h.run_steps(1);
            assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Radius").accesskit_node().value(), before);
            for text in [digit, separator, "6"] {
                h.event(Event::Text(text.into()));
                h.run_steps(1);
            }
            h.key_press(Key::Tab);
            h.run_steps(3);
            assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Radius").accesskit_node().numeric_value(), Some(expected), "{region} {separator}");
        }
    }
}
