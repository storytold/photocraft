//! Typed Layers percentages validate before their commands change the document.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layer.new.layer", json!({"name": "Percentages"})).unwrap();
    app.run("layer.setProps", json!({"opacity": 0.5, "fill": 0.5})).unwrap();
    app.sync_views();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(500.0, 700.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            super::super::layers::layers(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn field<'a>(h: &'a H, caption: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.trim_end_matches(':') == caption))
        .expect("the Layers percent field")
}

fn type_over(h: &mut H, caption: &str, text: &str) {
    let at = field(h, caption).rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.run_steps(1);
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

fn amount(h: &H, caption: &str) -> f32 {
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    if caption == "Opacity" { layer.opacity } else { layer.fill_opacity }
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn alert(h: &H) -> Option<String> {
    h.state()
        .framework
        .dialogs
        .open_dialogs()
        .iter()
        .find(|dialog| dialog.key.as_deref() == Some("alert"))
        .and_then(|dialog| dialog.fields.as_ref()?.get("message")?.as_str().map(str::to_owned))
}

#[test]
fn out_of_range_percentages_show_the_alert_and_commit_one_clamped_step() {
    for caption in ["Opacity", "Fill"] {
        for (typed, kept) in [("150", 1.0), ("-5", 0.0), ("5040", 1.0)] {
            let mut h = harness();
            let before = steps(&h);
            type_over(&mut h, caption, typed);
            assert_eq!(amount(&h, caption), kept, "{caption}: {typed}");
            assert_eq!(steps(&h), before + 1, "the clamped commit is one History step");
            assert_eq!(alert(&h).as_deref(), Some("An integer between 0% and 100% is required. Closest value inserted."));
            assert!(h.query_all_by_role(Role::Button).any(|node| node.accesskit_node().label().as_deref() == Some("OK")), "the alert has OK");
            h.state_mut().run("edit.undo", json!({})).unwrap();
            assert_eq!(amount(&h, caption), 0.5, "Undo restores the previous percentage");
        }
    }
}

#[test]
fn fractions_raise_the_alert_without_a_document_or_history_change() {
    let format = crate::i18n::framework_i18n().format();
    let symbol: String = format.number_ungrouped(0.5, 1).chars().filter(|c| !c.is_ascii_digit()).collect();
    for caption in ["Opacity", "Fill"] {
        let mut h = harness();
        let before = steps(&h);
        type_over(&mut h, caption, &format!("33{symbol}6"));
        assert_eq!(amount(&h, caption), 0.5);
        assert_eq!(field(&h, caption).accesskit_node().numeric_value(), Some(50.0), "the control keeps the old percentage too");
        assert_eq!(steps(&h), before);
        assert!(alert(&h).is_some(), "{caption} reports the refused fraction");
    }
}

#[test]
fn letters_do_nothing_and_whole_percentages_apply() {
    for caption in ["Opacity", "Fill"] {
        let mut h = harness();
        let before = steps(&h);
        type_over(&mut h, caption, "letters");
        assert_eq!(amount(&h, caption), 0.5);
        assert_eq!(steps(&h), before);
        assert_eq!(alert(&h), None);
        type_over(&mut h, caption, "25");
        assert_eq!(amount(&h, caption), 0.25);
        assert_eq!(steps(&h), before + 1);
        assert_eq!(alert(&h), None);
    }
}
