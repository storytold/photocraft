//! #29756: the Emboss dialog's Angle takes whole degrees from -360 to 360 and keeps what was typed, while a click on
//! its dial gives an angle within half a turn.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

const CMD: &str = "filter.stylize.emboss";

type H = Harness<'static, Box<PhotocraftApp>>;

/// The dialog over a layer that is black on the left and white on the right.
fn open(cmd: &str) -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 32, "height": 64})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let id = super::open(&mut app, cmd).unwrap();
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

/// Clicks into the number field whose name starts with `name`.
fn focus(h: &mut H, name: &str) {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(name))).expect("the field").click();
    h.run_steps(2);
}

/// Types `input` over the Angle field, without leaving it.
fn enter_angle(h: &mut H, input: &str) {
    focus(h, "Angle");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(input.into()));
    h.run_steps(2);
}

/// Types `input` over the Angle field and leaves it with Tab.
fn type_angle(h: &mut H, input: &str) {
    enter_angle(h, input);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

fn pixels(app: &PhotocraftApp) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 64, 64))
}

#[test]
fn a_typed_angle_past_half_a_turn_stays_and_ok_applies_it() {
    let (mut h, id) = open(CMD);
    type_angle(&mut h, "200");
    assert_eq!(alerts(&h), Vec::<String>::new());
    assert_eq!(angle(&h, id), 200.0);
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);

    let (mut scripted, _) = open(CMD);
    scripted.state_mut().run(CMD, json!({"angle": 200})).unwrap();
    assert!(pixels(h.state()) == pixels(scripted.state()), "OK runs with 200");
}

#[test]
fn a_typed_angle_past_a_whole_turn_inserts_the_closest_limit_with_an_alert() {
    for (typed, limit) in [("400", 360.0), ("-400", -360.0)] {
        let (mut h, id) = open(CMD);
        type_angle(&mut h, typed);
        assert_eq!(angle(&h, id), limit, "{typed}");
        let alerts = alerts(&h);
        assert!(alerts.len() == 1 && alerts[0].contains("-360") && alerts[0].contains("360") && alerts[0].contains("integer"), "{typed}: {alerts:?}");
    }
}

#[test]
fn enter_past_the_range_alerts_and_leaves_the_dialog_open() {
    let (mut h, id) = open(CMD);
    enter_angle(&mut h, "400");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(angle(&h, id), 360.0);
    assert_eq!(alerts(&h).len(), 1);
}

#[test]
fn the_dialog_opens_with_the_last_confirmed_angle() {
    let (mut h, id) = open(CMD);
    let first = angle(&h, id);
    type_angle(&mut h, "200");
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let id = super::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    assert_eq!(angle(&h, id), 200.0);

    // Cancel keeps the confirmed one.
    type_angle(&mut h, "45");
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let id = super::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    assert_eq!(angle(&h, id), 200.0);
    assert_ne!(first, 200.0);
}

/// Emboss as a New Filter Layer keeps its Angle apart from Emboss's own.
#[test]
fn the_filter_layer_dialog_opens_with_its_last_confirmed_angle() {
    const LAYER: &str = "layer.newFilterLayer.stylize.emboss";
    let (mut h, id) = open(LAYER);
    let first = angle(&h, id);
    type_angle(&mut h, "200");
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let id = super::open(h.state_mut(), LAYER).unwrap();
    h.run_steps(4);
    assert_eq!(angle(&h, id), 200.0);
    assert_ne!(first, 200.0);

    // Emboss itself still opens with its default.
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let id = super::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    assert_eq!(angle(&h, id), first);
}

/// Undo in the Angle field after the dialog took another row's change back is the dialog's next step, not one through
/// the text typed into the field before.
#[test]
fn the_dialogs_undo_starts_the_fields_text_afresh() {
    let (mut h, id) = open(CMD);
    let first = angle(&h, id);
    // Two groups in the field's own history: a pause seals the first.
    enter_angle(&mut h, "4");
    h.run_steps(150);
    h.event(Event::Text("5".into()));
    h.run_steps(150);
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert_eq!(angle(&h, id), 45.0);

    let height = |h: &H| h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().number("height").unwrap();
    let before = height(&h);
    focus(&mut h, "Height");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("20".into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert_ne!(height(&h), before);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(4);
    assert_eq!((height(&h), angle(&h, id)), (before, 45.0), "the dialog took Height back");

    focus(&mut h, "Angle");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(4);
    assert_eq!(angle(&h, id), first);
}

/// What the dial says it shows.
fn dial_value(h: &H) -> f64 {
    h.query_all_by_role(Role::Slider)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Angle")))
        .and_then(|n| n.accesskit_node().numeric_value())
        .expect("the Angle dial's value")
}

#[test]
fn the_dial_shows_the_direction_emboss_draws() {
    for (typed, shown) in [("200", -160.0), ("360", 180.0), ("-360", 180.0), ("0", 0.0)] {
        let (mut h, _) = open(CMD);
        type_angle(&mut h, typed);
        assert_eq!(dial_value(&h), shown, "{typed}");
    }
}

#[test]
fn a_click_on_the_dial_gives_an_angle_within_half_a_turn() {
    // From the opening 135, and from a typed angle past half a turn.
    for typed in [None, Some("200"), Some("-359")] {
        dial_gives_half_a_turn(CMD, typed);
    }
}

fn dial_gives_half_a_turn(command: &str, typed: Option<&str>) {
    let (mut h, id) = open(command);
    if let Some(typed) = typed {
        type_angle(&mut h, typed);
    }
    let dial = h.query_all_by_role(Role::Slider).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Angle"))).expect("the Angle dial").rect();
    let reach = dial.width().min(dial.height()) * 0.35;
    // Screen offsets, y down: right of the centre, above it, and its lower left.
    for (offset, want) in [(vec2(1.0, 0.0), 0.0), (vec2(0.0, -1.0), 90.0), (vec2(-1.0, 1.0), -135.0)] {
        let pos = dial.center() + offset.normalized() * reach;
        h.event(Event::PointerMoved(pos));
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        assert!((angle(&h, id) - want).abs() <= 2.0, "{typed:?} {offset:?}: {}", angle(&h, id));
    }
}

#[test]
fn oil_paints_angle_keeps_its_range() {
    let (mut h, id) = open("filter.stylize.oilPaint");
    let before = angle(&h, id);
    type_angle(&mut h, "200");
    assert_ne!(angle(&h, id), 200.0, "still one turn (it was {before})");
}

#[test]
fn motion_blurs_field_accepts_a_full_turn_but_its_dial_keeps_its_range() {
    for (typed, shown) in [("200", -160.0), ("360", 0.0), ("-360", 0.0)] {
        let (mut h, id) = open(super::MOTION_BLUR);
        type_angle(&mut h, typed);
        assert!(alerts(&h).is_empty(), "{typed}");
        assert_eq!(angle(&h, id), typed.parse::<f64>().unwrap());
        assert_eq!(dial_value(&h), shown, "{typed}");
        let ctx = h.ctx.clone();
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(4);
        let (mut scripted, _) = open(super::MOTION_BLUR);
        let kept = if typed == "200" { 20.0 } else { 0.0 };
        scripted.state_mut().run(super::MOTION_BLUR, json!({"angle": kept})).unwrap();
        assert!(pixels(h.state()) == pixels(scripted.state()), "applied direction for {typed}");
        let next = super::open(h.state_mut(), super::MOTION_BLUR).unwrap();
        h.run_steps(4);
        assert_eq!(angle(&h, next), kept);
        dial_gives_half_a_turn(super::MOTION_BLUR, Some(typed));
    }
}
