//! Fill opacity reports the shared clamp through PhotoCraft's existing alert host.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.session.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#808080"})).unwrap();
    app.session.execute("select.rect", json!({"x": 12, "y": 12, "width": 8, "height": 8})).unwrap();
    app.sync_views();
    super::open(&mut app).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1440.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    // The section Group shares its label with the clickable heading.
    let headings: Vec<_> = h.query_all_by_role(Role::Heading).filter(|node| node.accesskit_node().label() == Some("Sampling Area Overlay")).collect();
    assert_eq!(headings.len(), 1, "one Sampling Area Overlay section heading");
    headings[0].click();
    h.run_steps(4);
    h
}

#[test]
fn clamped_opacity_shows_one_alert_and_ok_leaves_the_fill_workspace_open() {
    for (typed, kept, reports) in [("150", 100.0, true), ("-5", 0.0, true), ("25", 25.0, false)] {
        let mut h = harness();
        let at = h
            .query_all_by_role(Role::SpinButton)
            .find(|node| node.accesskit_node().label().is_some_and(|label| label.trim_end_matches(':') == "Opacity"))
            .expect("the overlay opacity field")
            .rect()
            .center();
        h.hover_at(at);
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
            h.run_steps(1);
        }
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(egui::Event::Text(typed.into()));
        h.run_steps(1);
        h.key_press(Key::Tab);
        h.run_steps(6);
        assert_eq!(super::describe(h.state()).unwrap()["settings"]["opacity"].as_f64(), Some(kept));
        let alerts: Vec<_> = h.state().framework.dialogs.open_dialogs().into_iter().filter(|dialog| dialog.key.as_deref() == Some("alert")).collect();
        assert_eq!(alerts.len(), usize::from(reports));
        if let Some(alert) = alerts.first() {
            assert_eq!(alert.fields.as_ref().unwrap()["message"], "An integer between 0% and 100% is required. Closest value inserted.");
            let id = alert.id;
            let ctx = h.ctx.clone();
            assert!(h.state_mut().framework.dialogs.confirm_by_id(&ctx, id));
            h.run_steps(4);
            assert!(h.state().caf.is_some(), "OK leaves the workspace open");
            assert!(!h.state().framework.dialogs.open_dialogs().iter().any(|dialog| dialog.key.as_deref() == Some("alert")), "no repeated alert");
        }
    }
}
