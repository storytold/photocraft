use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::app::framework::BuildApp as _;
use crate::options_bar_mode_wheel_tests::harness;
use crate::state::Tool;

const TOGGLE: &str = "Ignore adjustment layers";

#[test]
fn ignore_adjustments_toggle_follows_sample_and_supports_keyboard_activation() {
    let mut h = harness(Tool::Healing);
    h.state_mut().run("cloneSource.set", json!({"source": [12, 12]})).unwrap();
    h.run_steps(3);
    let toggle = h.get_by_role_and_label(Role::Button, TOGGLE);
    let sample = h.query_all_by_role(Role::ComboBox).find(|n| n.value().as_deref() == Some("Current Layer")).unwrap();
    assert!(sample.rect().right() <= toggle.rect().left());
    assert!(toggle.accesskit_node().is_disabled());
    assert_eq!(toggle.accesskit_node().toggled(), Some(Toggled::False));
    let pos = toggle.rect().center();
    h.hover_at(pos);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    assert!(!h.state().ui.tool_options.healing_ignore_adjustments);

    h.state_mut().ui.tool_options.clone_sample = "currentAndBelow".into();
    h.run_steps(3);
    let toggle = h.get_by_role_and_label(Role::Button, TOGGLE);
    assert!(!toggle.accesskit_node().is_disabled());
    toggle.focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::Button, TOGGLE).accesskit_node().toggled(), Some(Toggled::True));
    assert_eq!(super::clone_params(h.state()).unwrap()["ignoreAdjustments"], true);

    h.state_mut().ui.tool_options.clone_sample = "all".into();
    h.run_steps(3);
    assert!(!h.get_by_role_and_label(Role::Button, TOGGLE).accesskit_node().is_disabled());
    h.state_mut().ui.tool = Tool::CloneStamp;
    h.run_steps(3);
    assert!(!h.query_all_by_role(Role::Button).any(|node| node.accesskit_node().label().as_deref() == Some(TOGGLE)));
    assert!(super::clone_params(h.state()).unwrap().get("ignoreAdjustments").is_none());
}

#[test]
fn healing_preset_stores_ignore_adjustments_and_reset_turns_it_off() {
    use crate::panels::preset_panels::tool_presets::{new_params, select};

    let mut h = harness(Tool::Healing);
    let app = h.state_mut();
    app.ui.tool_options.healing_ignore_adjustments = true;
    let params = new_params(app, Tool::Healing);
    assert_eq!(params["options"]["toolOptions"]["healing_ignore_adjustments"], true);
    let name = app.run("tool.presets.new", params).unwrap()["name"].as_str().unwrap().to_owned();
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, crate::tool_reset::RESET, json!({})).unwrap();
    assert!(!app.ui.tool_options.healing_ignore_adjustments);
    select(app, &name);
    assert!(app.ui.tool_options.healing_ignore_adjustments);
}

#[test]
fn ignoring_adjustments_refreshes_the_source_overlay_at_the_same_pointer_position() {
    use craft::ui::canvas::{PixelRect, RasterSource};

    let mut h = harness(Tool::Healing);
    let app = h.state_mut();
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.run("cloneSource.set", json!({"source": [16, 16]})).unwrap();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool_options.clone_sample = "all".into();
    let preview = |app: &mut crate::PhotocraftApp| {
        let source = crate::canvas::strokes::clone_source(app, [32.0, 32.0]).unwrap();
        let size = source.size();
        let mut image = egui::ColorImage::filled([size.width as usize, size.height as usize], egui::Color32::TRANSPARENT);
        source.read(PixelRect::of_size(size), 1, &mut image);
        image.pixels
    };
    let adjusted = preview(app);
    app.ui.tool_options.healing_ignore_adjustments = true;
    let unadjusted = preview(app);
    assert_ne!(adjusted, unadjusted);
    app.ui.tool_options.healing_ignore_adjustments = false;
    assert_eq!(preview(app), adjusted);
}
