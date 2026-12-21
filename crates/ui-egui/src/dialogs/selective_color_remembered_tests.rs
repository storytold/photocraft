//! #26546: Selective Color keeps Method on OK and Preview on either exit. The nine ink rows start fresh.

use super::{AdjustValue, DialogId, PhotocraftApp, hosted, hosted_mut, open, open_params};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

const COMMAND: &str = "image.adjustments.selectiveColor";
type App = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
}

fn check_rows(h: &App, method: &str) {
    let params = open_params(h.state()).unwrap();
    assert_eq!(params["method"], method);
    for key in photocraft_engine::adjust_cmds::RANGES {
        assert_eq!(params[key], json!([0.0, 0.0, 0.0, 0.0]), "{key}");
    }
}

fn reopen(h: &mut App, id: DialogId, ok: bool) -> DialogId {
    let ctx = h.ctx.clone();
    if ok {
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    } else {
        crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    }
    h.run_steps(2);
    let next = open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(3);
    next
}

#[test]
fn method_needs_ok_even_with_zero_inks_but_preview_survives_cancel() {
    let mut h = harness();
    let id = open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(3);
    check_rows(&h, "relative");
    assert!(hosted(h.state(), id).unwrap().is_previewing());
    h.get_by_label("Absolute").click();
    h.run_steps(3);
    h.get_by_label("Preview").click();
    h.run_steps(3);
    let id = reopen(&mut h, id, false);
    check_rows(&h, "relative");
    assert!(!hosted(h.state(), id).unwrap().is_previewing());

    h.get_by_label("Absolute").click();
    h.run_steps(3);
    let id = reopen(&mut h, id, true);
    check_rows(&h, "absolute");
    assert!(!hosted(h.state(), id).unwrap().is_previewing());
    h.get_by_label("Preview").click();
    h.run_steps(3);
    h.get_by_label("Relative").click();
    h.run_steps(3);
    let AdjustValue::SelectiveColor { value } = &mut hosted_mut(h.state_mut(), id).value_mut().value else { unreachable!() };
    value.ranges[0][0] = 25.0;
    let id = reopen(&mut h, id, true);
    check_rows(&h, "relative");
    assert!(hosted(h.state(), id).unwrap().is_previewing());
}

#[test]
fn alt_reset_clears_every_range_and_keeps_the_chosen_color_and_method() {
    let mut h = harness();
    let id = open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(3);
    let AdjustValue::SelectiveColor { value } = &mut hosted_mut(h.state_mut(), id).value_mut().value else { unreachable!() };
    value.ranges = [[12.0; 4]; 9];
    h.run_steps(3);
    h.get_by_label("Absolute").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ComboBox, "Colors").click();
    h.run_steps(2);
    h.get_by_label("Blues").click();
    h.run_steps(3);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
    h.run_steps(2);
    let pos = h.get_by_label("Reset").rect().center();
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(3);
    check_rows(&h, "absolute");
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Colors").value().as_deref(), Some("Blues"));
    reopen(&mut h, id, true);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Colors").value().as_deref(), Some("Reds"));
}
