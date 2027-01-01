//! #27601: W and H of the Clone Source panel run from 1 to 400 % with one decimal, typed in the panel or sent with
//! `cloneSource.set`; a value outside the range goes to the nearest end.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Clone Source panel over a document, the current slot's W/H link set to `linked`.
fn panel(linked: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("cloneSource.set", json!({"linked": linked})).unwrap();
    let mut h = Harness::builder().with_size(vec2(400.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::panels::preset_panels::clone_source_panel(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn field<'a>(h: &'a H, name: &str) -> Node<'a> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == name)).expect("the field")
}

/// `text` typed over field `name`, then Enter.
fn type_in(h: &mut H, name: &str, text: &str) {
    field(h, name).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

/// W and H as the slot stores them.
fn stored(h: &H) -> [f64; 2] {
    h.state().session.presets().clone.active().scale
}

/// The number field `name` shows, as text.
fn shown(h: &H, name: &str) -> String {
    field(h, name).accesskit_node().value().unwrap_or_default().trim_end_matches(['%', ' ']).to_owned()
}

#[test]
fn typed_values_outside_the_range_go_to_its_ends() {
    let mut h = panel(false);
    for (typed, kept) in [("5000", 400.0), ("0", 1.0), ("250", 250.0), ("-50", 1.0), ("0.5", 1.0)] {
        type_in(&mut h, "W", typed);
        assert_eq!(stored(&h)[0], kept, "{typed} in W");
        type_in(&mut h, "H", typed);
        assert_eq!(stored(&h), [kept, kept], "{typed} in H");
    }
}

#[test]
fn a_typed_value_is_kept_and_shown_with_one_decimal() {
    let mut h = panel(false);
    assert_eq!((shown(&h, "W"), shown(&h, "H")), ("100.0".into(), "100.0".into()));
    type_in(&mut h, "W", "33.33");
    assert_eq!((stored(&h)[0], shown(&h, "W")), (33.3, "33.3".into()));
}

/// A script can store more decimals than the field shows: going into the field and out again is not an edit.
#[test]
fn leaving_the_field_without_typing_keeps_the_stored_scale() {
    let mut h = panel(false);
    h.state_mut().run("cloneSource.set", json!({"width": 33.33})).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h, "W"), "33.3");
    field(&h, "W").click();
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert_eq!(stored(&h)[0], 33.33);
}

#[test]
fn with_the_link_on_neither_field_leaves_the_range() {
    let mut h = panel(true);
    for typed in ["5000", "0", "-50"] {
        for name in ["W", "H"] {
            type_in(&mut h, name, typed);
            assert!(stored(&h).iter().all(|v| (1.0..=400.0).contains(v)), "{typed} in {name}: {:?}", stored(&h));
        }
    }
}

#[test]
fn the_command_moves_a_scale_to_the_nearest_end_and_replies_with_it() {
    let mut s = photocraft_engine::session();
    for (params, stored) in [
        (json!({"width": 5000, "height": 0}), [400.0, 1.0]),
        (json!({"width": -50, "height": 0.5}), [1.0, 1.0]),
        (json!({"scale": [-5000, 401]}), [1.0, 400.0]),
        (json!({"scale": [1, 400]}), [1.0, 400.0]),
        (json!({"width": 33.33, "height": 70}), [33.33, 70.0]),
    ] {
        let reply: Value = s.execute("cloneSource.set", params.clone()).unwrap();
        assert_eq!([reply["width"].as_f64(), reply["height"].as_f64()], stored.map(Some), "{params}");
        assert_eq!(s.presets().clone.active().scale, stored, "{params}");
    }
}

/// A slot stored with 800 % before the range was 400: only an edit of W or H brings it into the range.
#[test]
fn an_older_larger_scale_stays_until_w_or_h_is_edited() {
    let mut s = photocraft_engine::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.presets_mut().clone.slots[0].scale = [800.0, 800.0];
    for params in [json!({"source": [8, 8]}), json!({"rotation": 90}), json!({"flipH": true}), json!({"linked": false})] {
        s.execute("cloneSource.set", params.clone()).unwrap();
        assert_eq!(s.presets().clone.active().scale, [800.0, 800.0], "{params}");
    }
    s.execute("cloneSource.set", json!({"width": 500})).unwrap();
    assert_eq!(s.presets().clone.active().scale, [400.0, 400.0]);
}

/// An older slot can hold a ratio that no pair inside the range has, such as 800:1: a typed value still goes in, and the
/// link goes off.
#[test]
fn a_linked_ratio_that_cannot_fit_the_range_still_takes_an_edit() {
    for (name, typed, kept) in [("W", "400", [400.0, 1.0]), ("W", "5000", [400.0, 1.0]), ("H", "200", [400.0, 200.0])] {
        let mut h = panel(true);
        h.state_mut().session.presets_mut().clone.slots[0].scale = [800.0, 1.0];
        h.run_steps(4);
        // One character at a time, as a keyboard sends them: the field applies each before the Enter.
        field(&h, name).click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        for c in typed.chars() {
            h.event(egui::Event::Text(c.into()));
            h.run_steps(2);
        }
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert_eq!(stored(&h), kept, "{typed} in {name}");
        assert!(!h.state().session.presets().clone.active().linked, "the link that cannot be kept is off");
    }
}

/// An older slot with 800 % shows 400: a 400 typed over it in one input event, whichever field, brings the slot into the
/// range, and going into a field and out again without typing does not.
#[test]
fn a_typed_value_equal_to_the_shown_one_brings_an_older_scale_into_the_range() {
    for name in ["W", "H"] {
        let mut h = panel(false);
        h.state_mut().session.presets_mut().clone.slots[0].scale = [800.0, 800.0];
        h.run_steps(4);
        assert_eq!((shown(&h, "W"), shown(&h, "H")), ("400.0".into(), "400.0".into()));
        field(&h, name).click();
        h.run_steps(2);
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
        assert_eq!(stored(&h), [800.0, 800.0], "a visit of {name} is no edit");
        type_in(&mut h, name, "400");
        assert_eq!(stored(&h), [400.0, 400.0], "400 typed in {name}");
    }
}

/// With the link on and a ratio that the range keeps, such as 1:8, the 400 typed over the shown H of an older slot brings
/// it into the range with W as it was: the typed H is not lost to the link.
#[test]
fn a_typed_value_equal_to_the_shown_one_keeps_the_other_field_of_a_linked_slot() {
    for (name, kept) in [("H", [100.0, 400.0]), ("W", [100.0, 400.0])] {
        let mut h = panel(true);
        h.state_mut().session.presets_mut().clone.slots[0].scale = [100.0, 800.0];
        h.run_steps(4);
        assert_eq!((shown(&h, "W"), shown(&h, "H")), ("100.0".into(), "400.0".into()));
        type_in(&mut h, name, if name == "H" { "400" } else { "100" });
        assert_eq!(stored(&h), kept, "the shown value typed in {name}");
        assert!(h.state().session.presets().clone.active().linked, "the link that can be kept stays on");
    }
}

/// The link of such a ratio can be turned on, whether the slot was stored with it on (and it shows off) or off: the values
/// come into the range with it.
#[test]
fn the_link_of_a_ratio_that_cannot_fit_can_be_turned_on() {
    for linked in [true, false] {
        let mut h = panel(linked);
        h.state_mut().session.presets_mut().clone.slots[0].scale = [800.0, 1.0];
        h.run_steps(4);
        h.get_by_label("Maintain aspect ratio").click();
        h.run_steps(4);
        let slot = h.state().session.presets().clone.active().clone();
        assert_eq!((slot.scale, slot.linked), ([400.0, 1.0], true), "stored with the link {linked}");
    }
}

/// A stroke that names its own scale is not held to the panel's range.
#[test]
fn a_scale_given_to_the_stroke_is_not_limited() {
    let red_at_the_edge = |scale: Value| {
        let mut s = photocraft_engine::session();
        s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        s.execute("select.rect", json!({"x": 30, "y": 30, "width": 2, "height": 2})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("paint.cloneStamp", json!({"points": [[31, 31]], "source": [31, 31], "scale": scale, "size": 40, "hardness": 100})).unwrap();
        let st = s.active().unwrap();
        // 5 px right of the middle: inside the 2 px square only when it is enlarged more than 5 times.
        let px = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(37, 31);
        px[1] < 0.5
    };
    assert!(!red_at_the_edge(json!([400, 400])), "4 times: the square ends 4 px from the middle");
    assert!(red_at_the_edge(json!([800, 800])), "8 times is still 8 times");
}
