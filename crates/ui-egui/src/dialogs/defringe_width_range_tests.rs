//! Defringe corrects Width without a modal alert. Other matting dialogs still report range errors (#30574).

use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

#[test]
fn defringe_clamps_width_quietly_while_color_decontaminate_still_alerts() {
    const DEFRINGE: &str = "layer.matting.defringe";
    for (command, label, typed, key, expected) in [
        (DEFRINGE, "Width", "500", Key::Tab, 200.0),
        (DEFRINGE, "Width", "0", Key::Tab, 1.0),
        (DEFRINGE, "Width", "-5", Key::Tab, 1.0),
        (DEFRINGE, "Width", "500", Key::Enter, 200.0),
        ("layer.matting.colorDecontaminate", "Amount", "500", Key::Tab, 100.0),
    ] {
        let mut app = app();
        app.use_en_us_number_region_in_raw_ui();
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        if command != DEFRINGE {
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
            app.run("channel.target.composite", json!({})).unwrap();
        }
        let mut h = harness(app);
        crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
        let id = super::open(h.state_mut(), command).unwrap();
        h.run_steps(4);
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(1);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text(typed.into()));
        h.run_steps(1);
        h.key_press(key);
        h.run_steps(4);
        let field = if command == DEFRINGE { "width" } else { "amount" };
        assert_eq!(fields(h.state(), id).number(field), Some(expected), "{command} {typed} {key:?}");
        assert_eq!(h.query_by_role(Role::AlertDialog).is_some(), command != DEFRINGE, "{command} {typed} {key:?}");
    }
}
