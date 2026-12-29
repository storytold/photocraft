//! The colour setting does not apply to a grayscale image (#31748).

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn only_the_colour_control_is_blank_and_disabled_in_gray() {
    for mode in ["gray", "rgb", "lab", "cmyk"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width":32, "height":32, "mode":mode})).unwrap();
        crate::filter_dialog::open(&mut app, "filter.noise.reduceNoise").unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_context(app.ctx().clone())
            .with_size(egui::vec2(1200.0, 900.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
        h.run_steps(4);
        for role in [Role::SpinButton, Role::Slider] {
            let colour = h.get_by_role_and_label(role, "Reduce Color Noise");
            assert_eq!(colour.accesskit_node().is_disabled(), mode == "gray", "{mode}");
            if mode == "gray" && role == Role::SpinButton {
                assert!(colour.accesskit_node().value().unwrap_or_default().is_empty());
            }
            assert!(!h.get_by_role_and_label(role, "Strength").accesskit_node().is_disabled());
        }
    }
}

#[test]
fn grayscale_ok_keeps_the_last_colour_amount_and_remembers_strength() {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;

    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let mut h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let ctx = h.ctx.clone();
    let mut open = |mode: &str, edit: Option<(&str, i32)>| {
        h.state_mut().run("file.new", json!({"width":32, "height":32, "mode":mode, "background":"#808080"})).unwrap();
        let id = crate::filter_dialog::open(h.state_mut(), "filter.noise.reduceNoise").unwrap();
        h.run_steps(4);
        if let Some((key, value)) = edit {
            h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, json!(value)).unwrap();
            h.run_steps(2);
            h.get_by_label("OK").click();
            h.run_steps(5);
            assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none());
        }
        id
    };
    open("rgb", Some(("reduceColorNoise", 73)));
    open("gray", Some(("strength", 8)));
    let id = open("rgb", None);
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(dialog.fields().number("reduceColorNoise"), Some(73.0));
    assert_eq!(dialog.fields().number("strength"), Some(8.0));
}
