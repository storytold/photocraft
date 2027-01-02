//! #18146: a value typed with a unit into a Fixed Size field ("3 in", "50%") switches the marquee's size unit to the
//! typed one; a bare number keeps the unit the fields show.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::Unit;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of the Rectangular Marquee in Fixed Size, 100 x 50 px in pixels, over an 800 x 600 px document
/// at 72 ppi.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "resolution": 72})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::RectMarquee;
    let o = &mut app.ui.tool_options;
    (o.rect_marquee.style, o.rect_marquee.width, o.rect_marquee.height, o.rect_marquee.unit) = ("fixedSize".into(), 100.0, 50.0, Unit::Pixels.name().into());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1400.0, 360.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::panels::options_bar(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// Whether a number field shows `v`.
fn shows(h: &H, v: f64) -> bool {
    h.query_all_by_role(Role::SpinButton).any(|n| n.accesskit_node().numeric_value().is_some_and(|shown| (shown - v).abs() < 1e-6))
}

/// `text` typed over the field that shows `v`, then Enter.
fn type_over(h: &mut H, v: f64, text: &str) {
    let field = h.query_all_by_role(Role::SpinButton).position(|n| n.accesskit_node().numeric_value() == Some(v)).expect("the field shows the value");
    h.query_all_by_role(Role::SpinButton).nth(field).unwrap().click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

/// Whether the units menu of the field that shows `v` has `unit` checked.
fn checked_in_menu(h: &mut H, v: f64, unit: &str) -> bool {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().numeric_value() == Some(v)).expect("the field shows the value").click_secondary();
    h.run_steps(3);
    let checked = h.get_by_label(unit).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    checked
}

#[test]
fn a_typed_unit_switches_the_fields_to_it_and_a_bare_number_keeps_theirs() {
    let mut h = harness();
    type_over(&mut h, 100.0, "3 in");
    let o = &h.state().ui.tool_options;
    assert_eq!(Unit::parse(&o.rect_marquee.unit), Some(Unit::Inches), "the typed unit becomes the fields' unit");
    assert_eq!(o.rect_marquee.width, 216.0, "3 in at 72 ppi is 216 px");
    assert_eq!(o.rect_marquee.height, 50.0);
    assert!(shows(&h, 3.0), "Width shows 3 in");
    assert!(checked_in_menu(&mut h, 3.0, "Inches"), "the units menu has Inches checked");

    type_over(&mut h, 3.0, "2");
    let o = &h.state().ui.tool_options;
    assert_eq!(Unit::parse(&o.rect_marquee.unit), Some(Unit::Inches), "a bare number keeps the unit");
    assert_eq!(o.rect_marquee.width, 144.0, "2 in at 72 ppi");

    type_over(&mut h, 2.0, "50%");
    let o = &h.state().ui.tool_options;
    assert_eq!(Unit::parse(&o.rect_marquee.unit), Some(Unit::Percent));
    assert_eq!(o.rect_marquee.width, 400.0, "50 % of an 800 px wide document");
    assert!(shows(&h, 50.0), "Width shows 50 %");
    assert!(checked_in_menu(&mut h, 50.0, "Percent"), "the units menu has Percent checked");
}
