//! #26983: Select > Modify > Expand has a whole-pixel radius. Its slider used to keep the fraction under the pointer, so
//! the field read 12 while OK expanded by 11.85 and left half-selected pixels along straight edges.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::command_params;
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set, top};

type H = Harness<'static, Box<PhotocraftApp>>;

const EXPAND: &str = "select.modify.expand";

/// The whole app on a 400x400 document with a rectangular selection and the dialog of `command` open. `prepare` runs
/// before the dialog opens.
fn dialog(command: &str, prepare: impl FnOnce(&mut PhotocraftApp) + 'static) -> (H, DialogId) {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.use_en_us_number_region();
        app.run("file.new", json!({"width": 400, "height": 400, "background": "white"})).unwrap();
        app.run("select.rect", json!({"x": 180, "y": 180, "width": 40, "height": 40})).unwrap();
        prepare(&mut app);
        app
    });
    h.run_steps(3);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    (h, id)
}

/// The dialog window's rectangle: the area that draws its OK button.
fn window(h: &H) -> Rect {
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    h.ctx.layer_id_at(ok.center()).and_then(|layer| h.ctx.memory(|m| m.area_rect(layer.id))).expect("the dialog's window")
}

/// The dialog's number field: its centre and the text it shows.
fn field(h: &H) -> (Pos2, String) {
    let window = window(h);
    let node = h.query_all_by_role(Role::SpinButton).find(|n| window.contains(n.rect().center())).expect("the radius field");
    (node.rect().center(), node.accesskit_node().value().unwrap_or_default())
}

/// The field's text without its unit.
fn shown(h: &H) -> String {
    field(h).1.trim_end_matches("px").trim().to_owned()
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// Types `text` over the field and leaves it with Tab.
fn type_radius(h: &mut H, text: &str) {
    let at = field(h).0;
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    button(h, at, true);
    button(h, at, false);
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

/// Drags the slider from its left end to `share` of its track.
fn drag_slider(h: &mut H, share: f32) {
    let window = window(h);
    let track = h.query_all_by_role(Role::Slider).find(|n| window.contains(n.rect().center())).expect("the radius slider").rect();
    let at = |share: f32| Pos2::new(egui::lerp(track.left()..=track.right(), share), track.center().y);
    h.event(Event::PointerMoved(at(0.02)));
    h.run_steps(1);
    button(h, at(0.02), true);
    for part in [0.4, 1.0] {
        h.event(Event::PointerMoved(at(0.02 + (share - 0.02) * part)));
        h.run_steps(1);
    }
    button(h, at(share), false);
    h.run_steps(2);
}

/// The radius OK sends to `command`.
fn sent(h: &H, id: DialogId, command: &str) -> f64 {
    command_params(command, fields(h.state(), id)).get("radius").and_then(Value::as_f64).expect("the dialog sends a radius")
}

/// The values the dialog of `command` kept from an earlier OK.
fn remember(app: &mut PhotocraftApp, command: &str, radius: f64) {
    let key = SaveKey::named(crate::dialogs::params::memory_scope(command));
    let values = DialogFields::from_pairs([("radius", FieldValue::Number(radius))]);
    set_saved_value::<Option<DialogFields>>(app.ctx(), &key, Some(values));
}

#[test]
fn a_dragged_radius_is_the_whole_number_the_field_shows() {
    let (mut h, id) = dialog(EXPAND, |_| {});
    for share in [0.05, 0.13, 0.37, 0.61, 0.9] {
        drag_slider(&mut h, share);
        let radius = sent(&h, id, EXPAND);
        assert!((1.0..=500.0).contains(&radius) && radius > 1.0, "the drag moved the radius: {radius}");
        assert_eq!(radius.fract(), 0.0, "dragged to {share}: OK would expand by {radius}");
        assert_eq!(shown(&h), radius.to_string(), "dragged to {share}: the field shows what OK sends");
    }
}

/// A rectangle grown by whole pixels keeps hard straight edges: along its middle row every pixel is in or out.
#[test]
fn expanding_a_rectangle_by_a_dragged_radius_leaves_no_half_selected_edge() {
    let (mut h, id) = dialog(EXPAND, |_| {});
    drag_slider(&mut h, 0.13);
    let radius: i32 = shown(&h).parse().expect("a whole number");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(2);
    let doc = &h.state().session.active().unwrap().doc;
    let row = doc.selection.as_ref().expect("a selection").read_region(photocraft_geom::Rect::new(0, 200, 400, 201));
    let partial: Vec<(usize, f32)> = row.iter().copied().enumerate().filter(|(_, v)| *v > 0.0 && *v < 1.0).collect();
    assert_eq!(partial, [], "radius {radius}: pixels between selected and not selected");
    let selected = row.iter().filter(|v| **v == 1.0).count();
    assert_eq!(selected, usize::try_from(40 + 2 * radius).unwrap(), "40 px and the shown radius on both sides");
}

/// A radius remembered with a fraction, from before the slider moved in whole pixels.
#[test]
fn a_remembered_fraction_expands_by_the_number_shown() {
    for (kept, whole) in [(11.85, 12.0), (250.5, 250.0), (7.2, 7.0)] {
        let (h, id) = dialog(EXPAND, move |app| remember(app, EXPAND, kept));
        assert_eq!(shown(&h), whole.to_string(), "{kept} remembered");
        assert_eq!(sent(&h, id, EXPAND), whole, "{kept} remembered: OK expands by the number in the field");
    }
}

#[test]
fn typing_and_the_arrow_keys_still_set_whole_radii_up_to_500() {
    let (mut h, id) = dialog(EXPAND, |_| {});
    type_radius(&mut h, "12");
    assert_eq!(sent(&h, id, EXPAND), 12.0);
    let at = field(&h).0;
    button(&mut h, at, true);
    button(&mut h, at, false);
    h.key_press(Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(sent(&h, id, EXPAND), 13.0, "one press is one pixel");
    type_radius(&mut h, "500");
    assert_eq!(sent(&h, id, EXPAND), 500.0);
}

/// The slider takes the keyboard focus too: an arrow key moves it by one pixel, not by a share of its range.
#[test]
fn an_arrow_key_on_the_slider_moves_the_radius_by_a_pixel() {
    let (mut h, id) = dialog(EXPAND, |_| {});
    type_radius(&mut h, "12");
    let window = window(&h);
    h.query_all_by_role(Role::Slider).find(|n| window.contains(n.rect().center())).expect("the radius slider").focus();
    h.run_steps(2);
    h.key_press(Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(sent(&h, id, EXPAND), 13.0);
    assert_eq!(shown(&h), "13", "the field shows what OK sends");
}

/// Feather takes fractions of a pixel, so its radius is not made whole.
#[test]
fn a_feather_radius_keeps_its_fraction() {
    let (mut h, id) = dialog("select.modify.feather", |_| {});
    set(h.state_mut(), id, "radius", json!(2.5)).unwrap();
    assert_eq!(sent(&h, id, "select.modify.feather"), 2.5);
}
