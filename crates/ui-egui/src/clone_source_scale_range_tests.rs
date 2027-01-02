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

/// #35533: pressing Escape while typing in W or H of a linked source with unequal values restores both values and
/// keeps the link on.
#[test]
fn escape_while_typing_in_linked_unequal_w_or_h_restores_both_values() {
    for (name, typed) in [("H", "6"), ("W", "6"), ("H", "50"), ("W", "50"), ("H", "70")] {
        let mut h = panel(true);
        h.state_mut().run("cloneSource.set", json!({"width": 70, "height": 120})).unwrap();
        h.run_steps(4);
        assert_eq!(stored(&h), [70.0, 120.0]);
        assert!(h.state().session.presets().clone.active().linked);

        field(&h, name).click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        for c in typed.chars() {
            h.event(egui::Event::Text(c.into()));
            h.run_steps(2);
        }
        h.key_press(egui::Key::Escape);
        h.run_steps(4);

        let slot = h.state().session.presets().clone.active().clone();
        assert_eq!(slot.scale, [70.0, 120.0], "Escape after typing {typed} in {name}");
        assert!(slot.linked, "link stays on after Escape in {name}");
        assert_eq!((shown(&h, "W"), shown(&h, "H")), ("70.0".into(), "120.0".into()), "shown values after Escape in {name}");
    }
}

/// Normal linked editing still commits both W and H and keeps the link on, including when starting from an unequal
/// W/H pair (it sets both axes to the typed value rather than keeping the ratio).
#[test]
fn linked_committed_edit_updates_both_fields_and_keeps_link_on() {
    let mut h = panel(true);
    type_in(&mut h, "W", "50");
    let slot = h.state().session.presets().clone.active().clone();
    assert_eq!((slot.scale, slot.linked), ([50.0, 50.0], true));
    type_in(&mut h, "H", "80");
    let slot = h.state().session.presets().clone.active().clone();
    assert_eq!((slot.scale, slot.linked), ([80.0, 80.0], true));

    // Unequal linked pair: typing 60 in W or H and pressing Enter sets both to 60 rather than keeping the 70:120 ratio.
    for name in ["W", "H"] {
        h.state_mut().run("cloneSource.set", json!({"width": 70, "height": 120})).unwrap();
        h.run_steps(4);
        assert_eq!(stored(&h), [70.0, 120.0]);
        type_in(&mut h, name, "60");
        let slot = h.state().session.presets().clone.active().clone();
        assert_eq!((slot.scale, slot.linked), ([60.0, 60.0], true), "typing 60 in {name}");
    }
}
