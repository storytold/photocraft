//! #25565: Black & White's Properties edits share one undo step until another History action.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::Adjustment;
use serde_json::json;

use super::{app_harness, click, history_len, layer, open_picker, show_in_picker};
use crate::PhotocraftApp;

fn type_reds(h: &mut Harness<'_, Box<PhotocraftApp>>, value: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Reds").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(value.to_owned()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

fn preset(h: &mut Harness<'_, Box<PhotocraftApp>>, name: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Preset").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, name).click();
    h.run_steps(4);
}

#[test]
fn black_white_properties_preset_reset_tint_fields_and_auto_share_one_step() {
    let mut h = app_harness("blackWhite", "rgb", 8);
    // Leave room to choose any row of the preset menu, including while Custom is selected.
    h.set_size(vec2(1200.0, 1350.0));
    h.run_steps(3);
    let original = layer(&h).1;
    let history = history_len(&h);

    type_reds(&mut h, "123");
    let typed = layer(&h).1;
    assert_ne!(typed, original);
    assert_eq!(history_len(&h), history + 1);
    preset(&mut h, "Darker");
    assert_ne!(layer(&h).1, typed, "the preset changes the weights");
    assert_eq!(history_len(&h), history + 1, "the preset joins the field edit");

    let reset = h.get_by_role_and_label(Role::Button, "Reset to defaults").rect().center();
    click(&mut h, reset);
    assert_eq!(layer(&h).1, original, "Reset restores the defaults");
    assert_eq!(history_len(&h), history + 1);

    h.get_by_role_and_label(Role::CheckBox, "Tint").click();
    h.run_steps(4);
    let tinted = layer(&h).1;
    assert_ne!(tinted, original);
    let picker = open_picker(&mut h, "Tint Color");
    show_in_picker(&mut h, picker, "#336699");
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, picker).unwrap();
    h.run_steps(4);
    assert_ne!(layer(&h).1, tinted, "the colour pick changed the tint");
    assert_eq!(history_len(&h), history + 1, "the tint and colour pick join the prior edits");

    type_reds(&mut h, "123");
    let typed = layer(&h).1;
    h.get_by_role_and_label(Role::SpinButton, "Reds").click();
    h.run_steps(1);
    h.key_press(Key::ArrowUp);
    h.run_steps(4);
    let stepped = layer(&h).1;
    assert_ne!(stepped, typed, "the arrow key committed a change");

    let auto = h.query_all_by_label("Auto").last().unwrap().rect().center();
    click(&mut h, auto);
    let adjusted = layer(&h).1;
    assert_ne!(adjusted, stepped, "Auto committed new weights");
    let id = layer(&h).0;
    let auto = h.state_mut().run("image.adjustments.blackWhite.auto", json!({"layer": id.0})).unwrap();
    let Adjustment::BlackWhite { weights, .. } = &adjusted else { panic!("{adjusted:?}") };
    let want = photocraft_engine::adjust_params::HUE_RANGES.map(|key| auto[key].as_f64().unwrap() as f32);
    assert_eq!(*weights, want, "Auto sets the weights the engine finds for the image under the layer (#9269)");
    let state = h.state().session.active().unwrap();
    assert_eq!(state.history.past_len(), history + 1);
    assert_eq!(state.history.undo_label(), Some("Modify Black & White Layer"));

    h.state_mut().run("select.rect", json!({"x": 1, "y": 1, "width": 6, "height": 5})).unwrap();
    h.run_steps(4);
    preset(&mut h, "Darker");
    assert_ne!(layer(&h).1, adjusted);
    assert_eq!(history_len(&h), history + 3, "the selection ends the previous group");

    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(layer(&h).1, adjusted, "Undo stops at the selection action");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(layer(&h).1, adjusted, "Undo of the selection keeps the layer edits");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(layer(&h).1, original, "one Undo restores every edit in the first group");
}
