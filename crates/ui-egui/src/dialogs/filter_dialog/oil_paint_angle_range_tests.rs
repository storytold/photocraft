//! #31306: the Oil Paint dialog's Angle takes whole degrees from -360 to 360 and keeps what was typed, while a click on
//! its dial gives an angle within half a turn.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};

const CMD: &str = "filter.stylize.oilPaint";

type H = Harness<'static, Box<PhotocraftApp>>;

fn open() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let id = super::open(&mut app, CMD).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1000.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, id)
}

fn angle(h: &H, id: DialogId) -> f64 {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().number("angle").unwrap()
}

fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

/// Types `input` over the Angle field and leaves it with Tab.
fn type_angle(h: &mut H, input: &str) {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Angle"))).expect("the field").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(input.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

#[test]
fn a_typed_angle_past_half_a_turn_stays_and_is_remembered() {
    let (mut h, id) = open();
    assert_ne!(angle(&h, id), 300.0);
    type_angle(&mut h, "300");
    assert_eq!((angle(&h, id), alerts(&h)), (300.0, Vec::new()));
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let id = super::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    assert_eq!(angle(&h, id), 300.0);
}

#[test]
fn a_typed_angle_past_a_whole_turn_inserts_the_closest_limit_with_an_alert() {
    for (typed, limit) in [("999", 360.0), ("-999", -360.0)] {
        let (mut h, id) = open();
        type_angle(&mut h, typed);
        assert_eq!(angle(&h, id), limit, "{typed}");
        let alerts = alerts(&h);
        assert!(alerts.len() == 1 && alerts[0].contains("integer") && alerts[0].contains("-360") && alerts[0].contains("360"), "{typed}: {alerts:?}");
    }
}

#[test]
fn a_typed_fraction_leaves_a_whole_number() {
    let (mut h, id) = open();
    type_angle(&mut h, "12.5");
    let left = angle(&h, id);
    assert!(left.fract() == 0.0 && (left - 12.5).abs() < 1.0, "{left}");
}

#[test]
fn the_dial_shows_the_light_and_a_click_stays_within_half_a_turn() {
    let find = |h: &H| {
        let node = h.query_all_by_role(Role::Slider).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Angle"))).expect("the Angle dial");
        (node.accesskit_node().numeric_value().expect("the dial's value"), node.rect())
    };
    // A whole turn is the light of 0 in Oil Paint, not Emboss's 180.
    for (typed, shown) in [("300", -60.0), ("360", 0.0), ("-360", 0.0)] {
        let (mut h, id) = open();
        type_angle(&mut h, typed);
        let (value, dial) = find(&h);
        assert_eq!(value, shown, "{typed}");
        let pos = dial.center() + vec2(-1.0, 1.0).normalized() * dial.width().min(dial.height()) * 0.35;
        h.event(Event::PointerMoved(pos));
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        assert!((angle(&h, id) + 135.0).abs() <= 2.0, "{typed}: {}", angle(&h, id));
    }
}

#[test]
fn a_script_must_set_a_whole_angle() {
    let (mut h, id) = open();
    let ctx = h.ctx.clone();
    let before = angle(&h, id);
    for (value, ok) in [(300.5, false), (300.0, true)] {
        let (request, _reply) = ControlRequest::new("ui.dialog.set", json!({"dialog": id, "field": "angle", "value": value}));
        let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("ui.dialog.set answers at once") };
        assert_eq!(reply["ok"], ok, "{reply}");
        assert_eq!(angle(&h, id), if ok { value } else { before });
    }
}
