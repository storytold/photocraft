//! #30926: Content-Aware Scale's Amount holds whole percents 0-100. A value typed above 100 becomes
//! 100 and opens an alert; a typed fraction rounds to a whole percent; 0 and 5 are accepted. The
//! field shows no decimals (it opens at 100, not 100.0).

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

thread_local! {
    /// The decimal mark the bar's fields read, from the env they are drawn in.
    static MARK: std::cell::Cell<char> = const { std::cell::Cell::new('.') };
}

/// The bar group of an open Content-Aware Scale box, with the dialog host its alerts open on.
fn bar() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    app.sync_views();
    begin(&mut app, &ctx).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 200.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            MARK.set(craft::ui::runtime::env::Env::of(ui).format().separators().0);
            ui.horizontal(|ui| {
                if let Some(t) = app.ui.transform.clone() {
                    fields(app, ui, &t);
                }
            });
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn amount_field(h: &H) -> egui_kittest::Node<'_> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Amount")).expect("the Amount field")
}

/// What the Amount field shows.
fn shown(h: &H) -> String {
    amount_field(h).accesskit_node().value().map(|v| v.to_string()).unwrap_or_default()
}

/// The session's Amount.
fn amount(h: &H) -> f32 {
    h.state().ui.transform.as_ref().and_then(|t| t.content_aware.as_ref()).map(|o| o.amount).expect("Content-Aware Scale options")
}

/// The messages of the open framework alerts.
fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

/// Types `text` into Amount and commits it with Enter.
fn type_amount(h: &mut H, text: &str) {
    amount_field(h).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

#[test]
fn amount_opens_at_a_whole_100_percent() {
    let h = bar();
    assert_eq!(amount(&h), 100.0);
    let text = shown(&h);
    assert!(text.contains("100") && !text.contains(['.', ',']), "shows whole percent, got {text:?}");
}

#[test]
fn a_value_above_100_becomes_100_and_alerts() {
    let mut h = bar();
    type_amount(&mut h, "50");
    assert_eq!(amount(&h), 50.0);
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    type_amount(&mut h, "150");
    assert_eq!(amount(&h), 100.0);
    let a = alerts(&h);
    assert_eq!(a.len(), 1, "one alert: {a:?}");
    assert!(a[0].contains("0") && a[0].contains("100"), "names the range: {a:?}");
    assert!(!shown(&h).contains(['.', ',']), "{}", shown(&h));
}

#[test]
fn zero_and_five_are_accepted_without_an_alert() {
    for (typed, want) in [("0", 0.0), ("5", 5.0)] {
        let mut h = bar();
        type_amount(&mut h, typed);
        assert_eq!(amount(&h), want, "typed {typed}");
        assert!(alerts(&h).is_empty(), "typed {typed}: {:?}", alerts(&h));
    }
}

#[test]
fn a_typed_fraction_leaves_a_whole_percent() {
    let mut h = bar();
    let mark = MARK.get();
    type_amount(&mut h, &format!("33{mark}4"));
    assert_eq!(amount(&h), 33.0);
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    assert!(!shown(&h).contains(['.', ',']), "{}", shown(&h));
}
