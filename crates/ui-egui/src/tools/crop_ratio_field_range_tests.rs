//! #19769: the Crop tool's ratio fields take 1 to 300000. A typed value past either end keeps the closest end and,
//! once the field is left, the range alert with OK says so, as for the W x H x Resolution cells.

use craft::draw::ui::crop::{RATIO_MAX, RATIO_MIN};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};

use crate::PhotocraftApp;
use crate::state::Tool;

/// A 200 x 100 document with the Crop tool in its default free ratio; the harness draws the options bar.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let doc = Document::with_background("crop", Size::new(200, 100), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut session = photocraft_engine::Session::new();
    session.add_document(doc, None);
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.sync_views();
    app.ui.tool = Tool::Crop;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1600.0, 120.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            crate::panels::options_bar(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    h
}

/// Types `text` into the first ratio field, then Tabs out of it.
fn type_ratio_width(h: &mut Harness<'static, Box<PhotocraftApp>>, text: &str) {
    // Typed with the system's decimal mark, as a user types it (a comma locale reads "0.125" as no number).
    let mark = craft::i18n::Region::system().decimal.filter(|c| *c == ',').unwrap_or('.');
    let text = &text.replace('.', &mark.to_string());
    h.query_all_by_role(egui::accesskit::Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Width")))
        .expect("the ratio's Width field")
        .click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

/// The messages of the dialogs open now.
fn messages(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

/// The first ratio field's kept value.
fn ratio_width(h: &Harness<'static, Box<PhotocraftApp>>) -> f64 {
    h.state().ui.tool_options.crop.ratio_fields[0]
}

#[test]
fn an_out_of_range_ratio_alerts_once_and_keeps_a_value_in_range() {
    // Each typed value keeps the end it is past.
    for (typed, closest) in [("0.125", RATIO_MIN), ("300001", RATIO_MAX)] {
        let mut h = harness();
        type_ratio_width(&mut h, typed);
        h.run_steps(5);
        let kept = ratio_width(&h);
        assert_eq!(kept, closest, "{typed}: the closest end is kept");
        let open = crate::dialogs::alerts::alerts(h.state());
        assert_eq!(open.len(), 1, "{typed}: one alert for one typed commit");
        let messages = messages(&h);
        assert!(messages.iter().any(|m| m.contains("Closest value inserted")), "{typed}: the range alert: {messages:?}");
        crate::dialogs::testing::confirm(h.state_mut(), open[0]).unwrap();
        h.run_steps(5);
        assert!(crate::dialogs::alerts::alerts(h.state()).is_empty(), "{typed}: OK closes the alert and later passes don't reopen it");
        assert_eq!(ratio_width(&h), kept, "{typed}: the closest value stays after OK");
    }
}

#[test]
fn an_in_range_ratio_is_kept_without_an_alert() {
    let mut h = harness();
    type_ratio_width(&mut h, "1.5");
    assert_eq!(ratio_width(&h), 1.5, "1.5 is kept as typed");
    assert!(crate::dialogs::alerts::alerts(h.state()).is_empty());
}
