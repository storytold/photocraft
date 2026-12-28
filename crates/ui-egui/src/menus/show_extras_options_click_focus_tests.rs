//! #31973: a click on a checkbox of Show Extras Options moves the focus to it, so Space toggles that box again and Tab
//! goes on from it.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::{PhotocraftApp, Services};

#[test]
fn a_clicked_box_takes_the_focus_from_the_box_that_had_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, super::EXTRAS_OPTIONS, json!({})).unwrap();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let id = h.state().framework.dialogs.open_dialogs().last().expect("the dialog").id;
    let boxes = |h: &Harness<'_, Box<PhotocraftApp>>| {
        let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog").fields();
        (fields.bool("selection_edges"), fields.bool("target_path"))
    };
    let opened = boxes(&h);

    h.get_by_role_and_label(Role::CheckBox, "Selection Edges").focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::CheckBox, "Selection Edges").is_focused());

    h.get_by_role_and_label(Role::CheckBox, "Target Path").click();
    h.run_steps(3);
    let clicked = boxes(&h);
    assert_eq!(clicked.0, opened.0);
    assert_ne!(clicked.1, opened.1, "the click toggles the box");

    h.key_press(Key::Space);
    h.run_steps(3);
    assert_eq!(boxes(&h), opened, "Space toggles the clicked box back");

    h.key_press(Key::Tab);
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::CheckBox, "Notes").is_focused(), "Tab goes on from the clicked box");
}
