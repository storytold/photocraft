//! Smart Filter Blending Options (#26619). The picker and the script command differ at 8 bits.

use std::sync::Arc;

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::BlendMode;
use serde_json::json;

use super::tests::{cancel, confirm, smart};
use super::{COMMAND, open};
use crate::PhotocraftApp;

const RGB_32: &[&str] = &[
    "Color Burn",
    "Linear Burn",
    "Screen",
    "Color Dodge",
    "Overlay",
    "Soft Light",
    "Hard Light",
    "Vivid Light",
    "Linear Light",
    "Pin Light",
    "Hard Mix",
    "Exclusion",
];
const GRAY_8: &[&str] = &["Darker Color", "Lighter Color", "Hue", "Saturation", "Color", "Luminosity"];
const LAB_8: &[&str] = &["Darken", "Color Burn", "Lighten", "Color Dodge", "Difference", "Exclusion", "Subtract", "Divide"];

/// Keep the re-render small while exercising a real Smart Object on every accepted command.
fn with_filter(mode: &str, depth: u32) -> (Box<PhotocraftApp>, photocraft_doc::LayerId) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#305080"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    s.execute("image.adjustments.invert", json!({})).unwrap();
    let mut app = PhotocraftApp::new(s, Default::default());
    app.background_jobs = false;
    (app, layer)
}

#[test]
fn the_dialog_disables_only_the_measured_modes() {
    for (mode, depth, greyed) in [
        ("rgb", 32, RGB_32),
        ("grayscale", 8, GRAY_8),
        ("lab", 8, LAB_8),
        ("rgb", 8, &[][..]),
        ("cmyk", 8, &[][..]),
        ("lab", 16, &[][..]),
        ("grayscale", 16, &[][..]),
        ("rgb", 16, &[][..]),
    ] {
        let (mut app, layer) = with_filter(mode, depth);
        let id = open(&mut app, layer, 0).unwrap();
        let ctx = app.ctx().clone();
        for blend in BlendMode::LAYER_MODES {
            let result = app.framework.dialogs.set_json_field(&ctx, id, "blend", json!(blend.key()));
            assert_eq!(result.is_ok(), !greyed.contains(&blend.label()), "{mode} {depth}: {blend:?}");
        }
    }
}

#[test]
fn only_ok_replaces_an_unavailable_recorded_mode() {
    use BlendMode::{Luminosity, Normal};

    for (mode, expected) in [("grayscale", Normal), ("lab", Luminosity), ("cmyk", Luminosity)] {
        let (mut app, layer) = with_filter(mode, 8);
        app.session.execute(COMMAND, json!({"index": 0, "blend": "Luminosity", "opacity": 0.5})).unwrap();
        let id = open(&mut app, layer, 0).unwrap();
        let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
        assert_eq!(dialog.fields().text("blend"), Some(expected.key()), "{mode}");
        cancel(&mut app, id);
        assert_eq!(smart(&app, layer).smart_filters[0].blend, Luminosity);
        let id = open(&mut app, layer, 0).unwrap();
        confirm(&mut app, id);
        let filter = &smart(&app, layer).smart_filters[0];
        assert_eq!(filter.blend, expected, "{mode}");
        assert_eq!(filter.opacity, 0.5);
    }
}

#[test]
fn the_command_refuses_only_the_rgb_32_bit_exclusions_before_editing() {
    for (mode, depth) in [("rgb", 32), ("rgb", 8), ("lab", 8), ("grayscale", 8)] {
        let (mut app, layer) = with_filter(mode, depth);
        for blend in BlendMode::LAYER_MODES {
            let before = app.session.active().unwrap();
            let (doc, steps) = (before.doc.clone(), before.history.past_len());
            let result = app.session.execute(COMMAND, json!({"index": 0, "blend": blend.label(), "opacity": 0.25}));
            if depth == 32 && RGB_32.contains(&blend.label()) {
                let error = result.unwrap_err().to_string();
                assert!(error.contains(blend.label()) && error.contains("not available"), "{error}");
                let after = app.session.active().unwrap();
                assert!(Arc::ptr_eq(&doc, &after.doc));
                assert_eq!(after.history.past_len(), steps);
            } else {
                result.unwrap();
                assert_eq!(smart(&app, layer).smart_filters[0].blend, blend, "{mode} {depth}");
            }
        }
    }
}

#[test]
fn the_lab_picker_lists_darken_but_pointer_and_arrows_cannot_pick_it() {
    let (mut app, layer) = with_filter("lab", 8);
    open(&mut app, layer, 0).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    let click = |h: &mut Harness<'_, Box<PhotocraftApp>>, pos: Pos2| {
        h.event(Event::PointerMoved(pos));
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(3);
        }
    };
    let pos = h.get_by_role_and_label(Role::ComboBox, "Mode").rect().center();
    click(&mut h, pos);
    let darken = h.get_by_role_and_label(Role::ListBoxOption, "Darken");
    assert!(darken.accesskit_node().is_disabled());
    let pos = darken.rect().center();
    click(&mut h, pos);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Mode").accesskit_node().value().as_deref(), Some("Normal"));

    let pos = h.get_by_role_and_label(Role::ListBoxOption, "Multiply").rect().center();
    click(&mut h, pos);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Mode").accesskit_node().value().as_deref(), Some("Multiply"));
    let pos = h.get_by_role_and_label(Role::ComboBox, "Mode").rect().center();
    click(&mut h, pos);
    h.key_press(Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Mode").accesskit_node().value().as_deref(), Some("Dissolve"));
}
