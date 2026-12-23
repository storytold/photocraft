use egui::{Shape, accesskit::Role};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

use super::tests::{app, choose_open, work_path};
use crate::{PhotocraftApp, app::framework::BuildApp, state::Tool};

fn dialog() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = app();
    work_path(&mut app);
    app.ui.tool = Tool::Pen;
    choose_open(&mut app, "path.toSelection");
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).build_app(|ui, app| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    h
}

fn painted(shape: &Shape, text: &str, positions: &mut Vec<egui::Pos2>) {
    match shape {
        Shape::Text(t) if t.galley.text() == text => positions.push(t.pos),
        Shape::Vec(v) => v.iter().for_each(|s| painted(s, text, positions)),
        _ => {}
    }
}

#[test]
fn feather_unit_follows_the_focused_field_and_operation_has_one_heading() {
    let h = dialog();
    let positions = |text| {
        let mut out = Vec::new();
        for item in &h.output().shapes {
            painted(&item.shape, text, &mut out);
        }
        out
    };
    let field = h.get_by_role(Role::SpinButton);
    assert!(field.accesskit_node().label().unwrap().starts_with("Feather Radius"));
    assert!(field.is_focused());
    assert!(positions("Feather Radius").iter().any(|p| p.x < field.rect().left()));
    let value = positions("0")[0];
    assert!(positions("pixels").iter().any(|p| p.x > value.x && field.rect().y_range().contains(p.y)));
    assert_eq!(positions("Operation").len(), 1);
    let group = h.get_by_role_and_label(Role::RadioGroup, "Operation");
    assert!(!group.get_by_label("New Selection").accesskit_node().is_disabled());
}

#[test]
fn feather_range_alert_omits_the_display_unit_at_both_limits() {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;

    for (input, limit) in [("5000", 250.0), ("-3", 0.0)] {
        let mut h = dialog();
        h.event(egui::Event::Text(input.into()));
        h.run_steps(2);
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
        let dialogs = &h.state().framework.dialogs;
        let open = dialogs.open_dialogs();
        let message = open.iter().find_map(|d| d.fields.as_ref()?.get("message")?.as_str()).expect("range alert");
        assert!(message.contains("Closest value inserted") && !message.contains("pixels"), "{message}");
        assert_eq!(dialogs.get::<HostedParamDialog>().unwrap().fields().number("feather"), Some(limit));
    }
}
