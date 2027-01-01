//! #32481: Alt with the underlined letter targets the editable control in ZigZag.
#![cfg(not(target_os = "macos"))]

use crate::{PhotocraftApp, filter_dialog};
use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

#[test]
fn alt_selects_the_amount_and_ridges_numbers_and_focuses_style() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    filter_dialog::open(&mut app, "filter.distort.zigZag").unwrap();
    let mut h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200., 900.))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);

    for (key, label, replacement) in [(Key::R, "Ridges", "8"), (Key::A, "Amount", "37")] {
        h.key_press_modifiers(Modifiers::ALT, key);
        h.run_steps(3);
        assert!(h.get_by_role_and_label(Role::SpinButton, label).is_focused(), "{label}");
        h.event(Event::Text(replacement.into()));
        h.run_steps(2);
        let field = h.get_by_role_and_label(Role::SpinButton, label);
        assert_eq!(field.accesskit_node().value().unwrap_or_default().trim_end_matches('%').trim(), replacement, "{label}");
    }

    h.key_press_modifiers(Modifiers::ALT, Key::S);
    h.run_steps(3);
    let style = h.get_by_role_and_label(Role::ComboBox, "Style");
    assert!(style.is_focused());
    let before = style.accesskit_node().value().unwrap().to_string();
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    let style = h.get_by_role_and_label(Role::ComboBox, "Style");
    assert_ne!(style.accesskit_node().value().as_deref(), Some(before.as_str()));
}
