//! #27173: a keystroke that takes the Art History Brush's typed Angle out of its range is not applied. The brush keeps
//! the angle of the last keystroke in range until Enter, Tab or a click elsewhere clamps the number, or Escape drops it.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use serde_json::json;

use crate::control::{ControlRequest, Reply, handle};
use crate::{PhotocraftApp, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

const INVALID: &str = "Invalid numeric entry. An integer between -180 ° and 180 ° is required. Restored last valid value.";
const RANGE: &str = "An integer between -180 ° and 180 ° is required. Closest value inserted.";

/// The Art History Brush's options bar over an 8-bit document in `mode`, the brush at `angle` degrees.
fn bar_in_mode(angle: f32, mode: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80, "mode": mode, "depth": 8})).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let _ = craft::ui::shell::AppShell::embedded(craft::ui::runtime::env::WindowKey::new("options"))
                .options_bar(true, |app| Some(crate::panels::region_versions::options_bar(app)), |ui, _, app| crate::panels::options_bar(app, ui))
                .options_bar_layout(|app| Some(crate::panels::region_versions::options_bar_layout(app)))
                .show(ui, app);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.state_mut().ui.tool = Tool::ArtHistoryBrush;
    h.run_steps(4);
    h.state_mut().run("tools.setBrush", json!({"brush": {"angle": angle}})).unwrap();
    h.run_steps(2);
    h
}

fn bar(angle: f32) -> H {
    bar_in_mode(angle, "rgb")
}

fn field(h: &H) -> Node<'_> {
    h.query_all_by_role(Role::SpinButton)
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.trim_end_matches(':') == "Angle"))
        .expect("the Art History Brush Angle field")
}

/// Clicks into the field and selects its text, so the first keystroke replaces it.
fn select_all(h: &mut H) {
    field(h).click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
}

/// The brush's angle after each keystroke of `text`, a frame or two apart.
fn type_keys(h: &mut H, text: &str) -> Vec<f32> {
    text.chars()
        .map(|c| {
            h.event(egui::Event::Text(c.into()));
            h.run_steps(2);
            angle(h)
        })
        .collect()
}

fn press(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

fn angle(h: &H) -> f32 {
    h.state().session.tools.brush.angle
}

/// The message of the one open alert, `None` with none open.
fn alert(h: &mut H) -> Option<String> {
    let ctx = h.state().ctx().clone();
    let (request, _reply) = ControlRequest::new("ui.inspect", json!({}));
    let Reply::Done(inspection) = handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect replies at once") };
    let dialogs = inspection["result"]["dialogs"].as_array().expect("the inspected dialogs");
    assert!(dialogs.len() <= 1, "{inspection}");
    dialogs.first().map(|dialog| dialog["fields"]["message"].as_str().expect("the alert's message").to_owned())
}

#[test]
fn an_angle_typed_out_of_range_keeps_the_last_keystroke_in_range() {
    let mut h = bar(0.0);
    select_all(&mut h);
    assert_eq!(type_keys(&mut h, "250"), [2.0, 25.0, 25.0]);
    assert_eq!(alert(&mut h), None, "no alert while typing");

    let mut h = bar(0.0);
    select_all(&mut h);
    let typed = type_keys(&mut h, "-250");
    assert_eq!(typed[1..], [-2.0, -25.0, -25.0], "below the range");
}

#[test]
fn an_angle_out_of_range_applies_again_once_an_edit_brings_it_back() {
    let mut h = bar(0.0);
    select_all(&mut h);
    assert_eq!(type_keys(&mut h, "1800"), [1.0, 18.0, 180.0, 180.0]);
    assert_eq!(type_keys(&mut h, "0"), [180.0]);
    for expected in [180.0, 180.0, 18.0] {
        press(&mut h, Key::Backspace);
        assert_eq!(angle(&h), expected);
    }
}

#[test]
fn an_edit_that_brings_a_number_back_to_the_end_of_the_range_applies_it_at_once() {
    for (text, end) in [("1180", 180.0), ("-1180", -180.0)] {
        let mut h = bar(0.0);
        select_all(&mut h);
        h.event(egui::Event::Text(text.into()));
        h.run_steps(2);
        assert_eq!(angle(&h), 0.0, "{text} pasted: past the range");
        press(&mut h, Key::Home);
        if end < 0.0 {
            press(&mut h, Key::ArrowRight);
        }
        press(&mut h, Key::Delete);
        assert_eq!(angle(&h), end, "{text} without its first 1");
        press(&mut h, Key::Enter);
        assert_eq!(alert(&mut h), None);
        assert_eq!(angle(&h), end);
    }
}

#[test]
fn an_unfinished_angle_is_gone_after_another_tool_was_selected() {
    let mut h = bar(0.0);
    select_all(&mut h);
    type_keys(&mut h, "250");
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(3);
    h.state_mut().ui.tool = Tool::ArtHistoryBrush;
    h.run_steps(3);
    assert_eq!(angle(&h), 25.0, "nothing past the range is applied on the way back");
    assert_eq!(field(&h).accesskit_node().numeric_value(), Some(25.0), "the field shows the brush's angle");
    assert_eq!(alert(&mut h), None);
}

#[test]
fn committing_an_out_of_range_angle_clamps_it_with_the_range_alert() {
    for key in [Key::Enter, Key::Tab] {
        for (text, clamped) in [("250", 180.0), ("-250", -180.0)] {
            let mut h = bar(0.0);
            select_all(&mut h);
            type_keys(&mut h, text);
            press(&mut h, key);
            assert_eq!(alert(&mut h).as_deref(), Some(RANGE), "{text} {key:?}");
            press(&mut h, Key::Enter);
            assert_eq!(angle(&h), clamped, "{text} {key:?}");
        }
    }
}

#[test]
fn a_click_elsewhere_clamps_an_out_of_range_angle_with_the_range_alert() {
    let mut h = bar(0.0);
    select_all(&mut h);
    type_keys(&mut h, "250");
    h.get_by_role_and_label(Role::Button, "Always use pressure for size").click();
    h.run_steps(4);
    assert_eq!(alert(&mut h).as_deref(), Some(RANGE));
    press(&mut h, Key::Enter);
    assert_eq!(angle(&h), 180.0);
}

#[test]
fn escape_after_an_out_of_range_angle_gives_back_the_value_from_before() {
    let mut h = bar(0.0);
    select_all(&mut h);
    type_keys(&mut h, "250");
    press(&mut h, Key::Escape);
    assert_eq!(angle(&h), 0.0);
    assert_eq!(alert(&mut h), None);
}

#[test]
fn a_letter_after_an_out_of_range_angle_restores_the_last_angle_in_range() {
    let mut h = bar(0.0);
    select_all(&mut h);
    type_keys(&mut h, "250x");
    press(&mut h, Key::Enter);
    assert_eq!(alert(&mut h).as_deref(), Some(INVALID));
    press(&mut h, Key::Enter);
    assert_eq!(angle(&h), 25.0);
    assert_eq!(field(&h).accesskit_node().numeric_value(), Some(25.0), "the field shows it too");
}

#[test]
fn a_fraction_in_range_still_applies_its_whole_part_and_alerts() {
    let mark = craft::i18n::Region::system().decimal.filter(|mark| *mark == ',').unwrap_or('.');
    let mut h = bar(45.0);
    select_all(&mut h);
    h.event(egui::Event::Text(format!("12{mark}5")));
    h.run_steps(2);
    assert_eq!(angle(&h), 12.0, "a pasted fraction applies its whole part");
    press(&mut h, Key::Enter);
    assert_eq!(alert(&mut h).as_deref(), Some(INVALID));
    press(&mut h, Key::Enter);
    assert_eq!(angle(&h), 12.0);
}
