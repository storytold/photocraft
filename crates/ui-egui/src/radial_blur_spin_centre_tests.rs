//! #30127: Radial Blur's Center row (the box with the crosshair and two percent fields) shows for Spin as well as
//! for Zoom, also when the dialog first opens on Spin. The centre keeps its value when the method changes, and Spin
//! with the dialog's centre gives the pixels of `filter.blur.radialBlur` with that `centerX` and `centerY`.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};
use crate::dialogs::filter_dialog::{command_params, open};

const CMD: &str = "filter.blur.radialBlur";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 48 × 32 document with a red square, so that a blur around different centres gives different pixels.
fn session() -> photocraft_engine::Session {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    s.edit("square", |doc, active| {
        let fmt = doc.pixel_format();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(30, 4, 40, 14), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    s
}

fn open_dialog() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(session(), crate::Services::default());
    let id = open(&mut app, CMD).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, id)
}

fn fields(h: &H, id: DialogId) -> craft::ui::patterns::form_dialogs::DialogFields {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone()
}

fn set(h: &mut H, id: DialogId, field: &str, value: Value) {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new("ui.dialog.set", json!({"dialog": id, "field": field, "value": value}));
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("ui.dialog.set answers at once") };
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(4);
}

/// The labels of the Center row's two percent fields the dialog shows.
fn centre_fields(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::SpinButton)
        .filter_map(|n| n.accesskit_node().label())
        .map(|l| l.trim_end_matches(':').to_string())
        .filter(|l| l.contains("Center"))
        .collect()
}

/// The dialog's Center value, in percent.
fn centre(h: &H, id: DialogId) -> [f64; 2] {
    serde_json::from_value(serde_json::to_value(fields(h, id)).unwrap()["center"].clone()).unwrap()
}

fn params(h: &H, id: DialogId) -> Value {
    command_params(CMD, &fields(h, id))
}

/// The document after `filter.blur.radialBlur` with `params`, as pixels.
fn blurred(params: Value) -> Vec<[f32; 4]> {
    let mut s = session();
    s.execute(CMD, params).unwrap();
    let doc = s.active().unwrap().doc.clone();
    photocraft_compose::render(&doc, doc.bounds()).into_px()
}

/// The Center row's box with the crosshair: the smaller of the two nodes named Center.
fn picker(h: &H) -> Option<egui::Rect> {
    h.query_all_by_label("Center").map(|n| n.rect()).min_by(|a, b| a.width().total_cmp(&b.width()))
}

/// A click in the box, a quarter of the way in from its top left corner.
fn click_upper_left(h: &mut H) {
    let rect = picker(h).expect("the Center box is shown");
    let at = rect.min + 0.25 * rect.size();
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
    }
    h.run_steps(4);
}

fn assert_moved_up_left(c: [f64; 2]) {
    assert!(c[0] < 50.0 && c[1] < 50.0, "a click in the upper left of the box moves the centre there: {c:?}");
}

#[test]
fn spin_opens_with_the_center_row() {
    let (h, id) = open_dialog();
    assert_eq!(fields(&h, id).text("method"), Some("spin"), "Method opens on Spin");
    assert_eq!(centre_fields(&h), ["Center X", "Center Y"], "the Center fields are shown on Spin");
    assert!(picker(&h).is_some(), "the Center box is shown on Spin");
    assert_eq!(centre(&h, id), [50.0, 50.0]);
}

#[test]
fn zoom_still_shows_the_center_row() {
    let (mut h, id) = open_dialog();
    set(&mut h, id, "method", json!("zoom"));
    assert_eq!(centre_fields(&h), ["Center X", "Center Y"]);
    assert!(picker(&h).is_some());
}

#[test]
fn the_center_row_stays_while_the_method_changes() {
    let (mut h, id) = open_dialog();
    for method in ["zoom", "spin", "zoom"] {
        set(&mut h, id, "method", json!(method));
        assert_eq!(centre_fields(&h), ["Center X", "Center Y"], "{method}");
    }
}

#[test]
fn a_centre_set_on_spin_survives_zoom_and_comes_back() {
    let (mut h, id) = open_dialog();
    set(&mut h, id, "center", json!([10.0, 20.0]));
    set(&mut h, id, "method", json!("zoom"));
    assert_eq!(centre(&h, id), [10.0, 20.0], "Spin to Zoom");
    set(&mut h, id, "method", json!("spin"));
    assert_eq!(centre(&h, id), [10.0, 20.0], "and back to Spin");
}

#[test]
fn a_centre_set_on_zoom_survives_spin_and_comes_back() {
    let (mut h, id) = open_dialog();
    set(&mut h, id, "method", json!("zoom"));
    set(&mut h, id, "center", json!([70.0, 80.0]));
    set(&mut h, id, "method", json!("spin"));
    assert_eq!(centre(&h, id), [70.0, 80.0], "Zoom to Spin");
    assert_eq!((params(&h, id)["centerX"].as_f64(), params(&h, id)["centerY"].as_f64()), (Some(0.7), Some(0.8)));
    set(&mut h, id, "method", json!("zoom"));
    assert_eq!(centre(&h, id), [70.0, 80.0], "and back to Zoom");
}

/// The command's Spin pixels with the dialog's parameters, and with `centerX` and `centerY` given directly.
fn assert_spin_matches_the_command(h: &H, id: DialogId, centre: [f64; 2]) {
    let from_dialog = params(h, id);
    let [x, y] = centre.map(|v| v / 100.0);
    assert_eq!((from_dialog["method"].as_str(), from_dialog["centerX"].as_f64(), from_dialog["centerY"].as_f64()), (Some("spin"), Some(x), Some(y)));
    let direct = json!({"method": "spin", "amount": from_dialog["amount"], "centerX": x, "centerY": y});
    let (a, b) = (blurred(from_dialog), blurred(direct));
    assert!(a == b, "the dialog's Spin differs from the command with centerX {x} and centerY {y}");
    assert!(a != blurred(json!({"method": "spin", "amount": 10})), "the centre makes a difference in this image");
}

#[test]
fn spin_with_a_centre_set_on_spin_gives_the_pixels_of_the_command_with_that_centre() {
    let (mut h, id) = open_dialog();
    set(&mut h, id, "center", json!([10.0, 20.0]));
    assert_spin_matches_the_command(&h, id, [10.0, 20.0]);
}

#[test]
fn spin_with_a_centre_set_on_zoom_gives_the_pixels_of_the_command_with_that_centre() {
    let (mut h, id) = open_dialog();
    set(&mut h, id, "method", json!("zoom"));
    set(&mut h, id, "center", json!([10.0, 20.0]));
    set(&mut h, id, "method", json!("spin"));
    assert_spin_matches_the_command(&h, id, [10.0, 20.0]);
}

#[test]
fn spin_with_the_untouched_centre_is_the_commands_default() {
    let (h, id) = open_dialog();
    let p = params(&h, id);
    assert_eq!((p["centerX"].as_f64(), p["centerY"].as_f64()), (Some(0.5), Some(0.5)));
    assert!(blurred(p.clone()) == blurred(json!({"method": "spin", "amount": p["amount"]})));
}

#[test]
fn a_click_in_the_box_moves_the_centre_on_zoom() {
    // Not measured in the reference application: a click without a drag keeps moving the centre.
    let (mut h, id) = open_dialog();
    set(&mut h, id, "method", json!("zoom"));
    click_upper_left(&mut h);
    assert_moved_up_left(centre(&h, id));
}

#[test]
fn a_click_in_the_box_moves_the_centre_on_spin() {
    let (mut h, id) = open_dialog();
    click_upper_left(&mut h);
    assert_moved_up_left(centre(&h, id));
}

/// Focuses the Center X field and presses Arrow Up once.
fn step_centre_x_with_the_keyboard(h: &mut H) {
    h.get_by_role_and_label(Role::SpinButton, "Center X").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(4);
}

#[test]
fn the_center_field_takes_the_keyboard_on_zoom() {
    let (mut h, id) = open_dialog();
    set(&mut h, id, "method", json!("zoom"));
    step_centre_x_with_the_keyboard(&mut h);
    assert_ne!(centre(&h, id), [50.0, 50.0], "Arrow Up in Center X changes the centre");
}

#[test]
fn the_center_field_takes_the_keyboard_on_spin() {
    let (mut h, id) = open_dialog();
    step_centre_x_with_the_keyboard(&mut h);
    assert_ne!(centre(&h, id), [50.0, 50.0], "Arrow Up in Center X changes the centre");
}
