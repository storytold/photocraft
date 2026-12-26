//! Pencil Behind and Clear remain stored while a restricted target displays Normal (#17551).

use craft::ui::patterns::blend_keys::{BlendShortcut, BlendStep};
use egui::{accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::BlendMode;
use serde_json::json;

use crate::app::framework::BuildApp as _;
use crate::blend_keys::{fired, test_fired};
use crate::brush_mode_menu::{self, Item, PaintModes};
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::{PhotocraftApp, state::Tool};

fn app(depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30, "depth": depth, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Pencil layer"})).unwrap();
    app.ui.tool = Tool::Pencil;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app
}

fn key(app: &mut PhotocraftApp, shortcut: BlendShortcut) {
    assert!(fired(app, &test_fired(shortcut.into())), "{shortcut:?} is taken");
}

fn both_unavailable(app: &PhotocraftApp) {
    let modes = PaintModes::of(app);
    for (item, choice) in [(Item::Behind, (None, true)), (Item::Clear, (None, false))] {
        assert!(modes.disabled.contains(&choice), "{item:?} is disabled in the options bar");
        assert!(!brush_mode_menu::enabled(app, item), "{item:?} is disabled in the canvas menu");
    }
}

#[test]
fn pencil_locks_and_layer_masks_disable_both_choices_and_their_keys() {
    let mut app = app(8);
    key(&mut app, BlendShortcut::Clear);
    assert_eq!(brush_mode_menu::current(&app, Tool::Pencil), Some(Item::Clear));
    app.run("layer.lockLayers", json!({"transparency": true})).unwrap();
    both_unavailable(&app);
    assert_eq!(brush_mode_menu::current(&app, Tool::Pencil), Some(Item::Blend(BlendMode::Normal)));
    key(&mut app, BlendShortcut::Behind);
    assert_eq!(brush_mode_menu::stored(&app, Tool::Pencil), Some(Item::Clear));
    app.run("layer.lockLayers", json!({"transparency": false})).unwrap();
    assert_eq!(brush_mode_menu::current(&app, Tool::Pencil), Some(Item::Clear));

    key(&mut app, BlendShortcut::Behind);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "mask"})).unwrap();
    both_unavailable(&app);
    key(&mut app, BlendShortcut::Clear);
    assert_eq!(brush_mode_menu::stored(&app, Tool::Pencil), Some(Item::Behind));
    key(&mut app, BlendShortcut::Multiply);
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    assert_eq!(brush_mode_menu::current(&app, Tool::Pencil), Some(Item::Blend(BlendMode::Multiply)));
}

#[test]
fn pencil_options_bar_shows_normal_without_overwriting_the_stored_mode() {
    let mut app = app(16);
    key(&mut app, BlendShortcut::Behind);
    assert_eq!(brush_mode_menu::current(&app, Tool::Pencil), Some(Item::Behind));
    app.run("layer.lockLayers", json!({"transparency": true})).unwrap();
    let mut h = Harness::builder().with_size(vec2(1800.0, 900.0)).with_step_dt(1.0 / 60.0).build_app(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    let combo = h.get_by_role_and_label(Role::ComboBox, "Mode");
    assert_eq!(combo.accesskit_node().value().as_deref(), Some("Normal"));
    combo.click();
    h.run_steps(3);
    assert!(h.get_by_label("Behind").accesskit_node().is_disabled());
    assert!(h.get_by_label("Clear").accesskit_node().is_disabled());
    assert_eq!(brush_mode_menu::stored(h.state(), Tool::Pencil), Some(Item::Behind));
}

#[test]
fn pencil_keeps_the_mode_in_quick_mask_alpha_and_on_the_rgb32_background() {
    let mut a = app(8);
    key(&mut a, BlendShortcut::Behind);
    a.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert_eq!(brush_mode_menu::current(&a, Tool::Pencil), Some(Item::Blend(BlendMode::Normal)));
    key(&mut a, BlendShortcut::Clear);
    assert_eq!(brush_mode_menu::stored(&a, Tool::Pencil), Some(Item::Behind));
    a.run("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(brush_mode_menu::current(&a, Tool::Pencil), Some(Item::Behind));

    key(&mut a, BlendShortcut::Clear);
    a.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    assert_eq!(brush_mode_menu::current(&a, Tool::Pencil), Some(Item::Blend(BlendMode::Normal)));
    key(&mut a, BlendShortcut::Behind);
    assert_eq!(brush_mode_menu::stored(&a, Tool::Pencil), Some(Item::Clear));
    a.run("channel.target", json!({"channel": "composite"})).unwrap();
    assert_eq!(brush_mode_menu::current(&a, Tool::Pencil), Some(Item::Clear));

    let mut thirty_two = app(32);
    thirty_two.run("tools.setBrush", json!({"brush": {"behind": true}})).unwrap();
    // #28568: a pixel layer takes both modes in 32-bit RGB as well, by key and in the lists.
    assert_eq!(brush_mode_menu::current(&thirty_two, Tool::Pencil), Some(Item::Behind));
    key(&mut thirty_two, BlendShortcut::Clear);
    assert_eq!(brush_mode_menu::current(&thirty_two, Tool::Pencil), Some(Item::Clear));
    let disabled = PaintModes::of(&thirty_two).disabled;
    assert!(disabled.iter().all(|(mode, _)| mode.is_some()), "Behind and Clear are enabled: {disabled:?}");
    assert!(disabled.contains(&(Some(BlendMode::Screen), false)), "the other greyed modes stay grey");
    // A single channel and the Background keep them grey.
    thirty_two.run("channel.target", json!({"colors": [0]})).unwrap();
    both_unavailable(&thirty_two);
    thirty_two.run("channel.target", json!({"channel": "composite"})).unwrap();
    let background = thirty_two.session.active().unwrap().doc.background().unwrap().id.0;
    thirty_two.run("layer.select", json!({"layer": background})).unwrap();
    both_unavailable(&thirty_two);
    assert_eq!(brush_mode_menu::current(&thirty_two, Tool::Pencil), Some(Item::Blend(BlendMode::Normal)));
    assert_eq!(brush_mode_menu::stored(&thirty_two, Tool::Pencil), Some(Item::Clear));
}

#[test]
fn pencil_mode_stepping_starts_from_displayed_normal() {
    for shortcut in [BlendShortcut::Behind, BlendShortcut::Clear] {
        let mut app = app(8);
        key(&mut app, shortcut);
        app.run("layer.lockLayers", json!({"transparency": true})).unwrap();
        assert_eq!(brush_mode_menu::current(&app, Tool::Pencil), Some(Item::Blend(BlendMode::Normal)));

        assert!(fired(&mut app, &test_fired(BlendStep::Next.into())));
        assert_eq!(brush_mode_menu::current(&app, Tool::Pencil), Some(Item::Blend(BlendMode::Dissolve)));

        app.run("layer.lockLayers", json!({"transparency": false})).unwrap();
        assert_eq!(brush_mode_menu::current(&app, Tool::Pencil), Some(Item::Blend(BlendMode::Dissolve)));
    }
}

#[test]
fn a_background_stroke_keeps_the_chosen_pencil_mode() {
    let mut app = app(8);
    key(&mut app, BlendShortcut::Clear);
    let st = app.session.active().unwrap();
    let layer = st.active_layer.unwrap().0;
    let background = st.doc.background().unwrap().id.0;
    app.run("layer.select", json!({"layer": background})).unwrap();
    both_unavailable(&app);
    assert_eq!(brush_mode_menu::current(&app, Tool::Pencil), Some(Item::Blend(BlendMode::Normal)));
    let modifiers = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, modifiers);
    tool_event(&mut app, ToolEvent::Up { x: 16.0, y: 16.0 }, modifiers);
    app.run("layer.select", json!({"layer": layer})).unwrap();
    assert_eq!(brush_mode_menu::current(&app, Tool::Pencil), Some(Item::Clear));
}
