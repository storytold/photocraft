//! #27210: Select > Modify > Feather takes a radius in tenths of a pixel. The field used to round what was typed to a
//! whole pixel, although the command runs from 0.1 to 1000 pixels.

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

const FEATHER: &str = "select.modify.feather";

/// The whole app on a 200x200 document with a rectangular selection and the dialog of `command` open. `prepare` runs
/// before the dialog opens.
fn dialog(command: &str, prepare: impl FnOnce(&mut PhotocraftApp) + 'static) -> (H, DialogId) {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.use_en_us_number_region();
        app.run("file.new", json!({"width": 200, "height": 200, "background": "white"})).unwrap();
        app.run("select.rect", json!({"x": 60, "y": 60, "width": 80, "height": 80})).unwrap();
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
fn a_radius_is_sent_as_the_tenths_the_field_shows() {
    let (mut h, id) = dialog(FEATHER, |_| {});
    // The window shows the dialog's texts (#27217).
    let bounds = window(&h);
    assert!(h.query_all_by_label("Feather Selection").any(|n| bounds.contains(n.rect().center())), "the window's title");
    let names = |role| -> Vec<String> {
        let inside = h.query_all_by_role(role).filter(|n| bounds.contains(n.rect().center()));
        inside.map(|n| n.accesskit_node().label().unwrap_or_default().trim_end_matches(':').to_owned()).collect()
    };
    assert_eq!(names(Role::SpinButton), ["Feather Radius"]);
    assert_eq!(names(Role::CheckBox), ["Apply effect at canvas bounds"]);

    for (typed, kept) in [("0.1", 0.1), ("12.36", 12.4), ("2", 2.0)] {
        type_radius(&mut h, typed);
        assert_eq!(sent(&h, id, FEATHER), kept, "{typed} typed");
        assert_eq!(shown(&h), kept.to_string(), "{typed} typed");
    }

    let at = field(&h).0;
    button(&mut h, at, true);
    button(&mut h, at, false);
    h.key_press(Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(sent(&h, id, FEATHER), 3.0, "an arrow key still moves it by a pixel");

    drag_slider(&mut h, 0.31);
    let radius = sent(&h, id, FEATHER);
    assert!(radius > 0.1 && radius < 1000.0 && radius != 3.0, "the drag moved the radius: {radius}");
    assert_eq!(shown(&h), radius.to_string(), "dragged: the field shows what OK sends");

    set(h.state_mut(), id, "radius", json!(2.5)).unwrap();
    assert_eq!(sent(&h, id, FEATHER), 2.5, "before the next draw");
    h.run_steps(3);
    assert_eq!((shown(&h).as_str(), sent(&h, id, FEATHER)), ("2.5", 2.5), "a script's fraction is kept");
}

#[test]
fn feather_radius_increases_evenly_along_the_track() {
    let (mut h, id) = dialog(FEATHER, |_| {});
    // The accessible rectangle includes the thumb's end margins.
    for (share, expected) in [(0.25, 250.0), (0.5, 500.0), (0.75, 750.0)] {
        drag_slider(&mut h, share);
        let radius = sent(&h, id, FEATHER);
        assert!((radius - expected).abs() < 25.0, "at {share} of the track the radius is {radius}");
    }
}

/// A slider position kept with more digits than the field shows.
#[test]
fn a_remembered_radius_reopens_in_tenths_and_is_sent_that_way() {
    let (mut h, mut id) = dialog(FEATHER, |app| remember(app, FEATHER, 0.25));
    // Both sit halfway between two tenths as they are written; the field rounds one down and one up.
    for (kept, tenths) in [(0.25, 0.2), (2.45, 2.5)] {
        if kept != 0.25 {
            let ctx = h.ctx.clone();
            crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
            h.run_steps(2);
            remember(h.state_mut(), FEATHER, kept);
            crate::menus::invoke(h.state_mut(), &ctx, FEATHER, json!({})).unwrap();
            id = top(h.state());
            h.run_steps(4);
        }
        assert_eq!(shown(&h), tenths.to_string(), "{kept} remembered");
        assert_eq!(sent(&h, id, FEATHER), tenths, "{kept} remembered");
    }
}

/// Contract works in whole pixels, like every Modify dialog but Feather.
#[test]
fn contract_rounds_a_typed_fraction() {
    const CONTRACT: &str = "select.modify.contract";
    let (mut h, id) = dialog(CONTRACT, |_| {});
    type_radius(&mut h, "7.4");
    assert_eq!(sent(&h, id, CONTRACT), 7.0);
}
