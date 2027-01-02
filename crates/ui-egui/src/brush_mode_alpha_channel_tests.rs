//! #27015: with an ordinary alpha channel as the target the Brush has no Behind and Clear. A Brush left on one of them
//! reads and paints Normal there, and has its mode back once the layer is the target again.

use craft::ui::patterns::blend_keys::BlendShortcut;
use egui::{Modifiers, accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::BlendMode;
use serde_json::json;

use super::{Item, current};
use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::blend_keys::{fired, test_fired};
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;

const NORMAL: Option<Item> = Some(Item::Blend(BlendMode::Normal));

/// The Brush on a pixel layer.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 40, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 12, "hardness": 1.0}})).unwrap();
    app.sync_views();
    app
}

fn key(app: &mut PhotocraftApp, shortcut: BlendShortcut) {
    assert!(fired(app, &test_fired(shortcut.into())), "{shortcut:?} is taken");
}

/// Draws a line on the canvas over a new white alpha channel, with a gray foreground and a black background colour; the
/// channel's level on the line, near its start (smoothing ends a quick line short of the pointer).
fn line_on_white_channel(app: &mut PhotocraftApp) -> f32 {
    app.run("channel.new", json!({"fill": "white"})).unwrap();
    // After the channel is the target: channels have a colour pair of their own.
    app.run("tools.setColors", json!({"foreground": "#808080", "background": "#000000"})).unwrap();
    tool_event(app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: 60.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 60.0, y: 20.0 }, Modifiers::NONE);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let surface = &app.session.active().unwrap().doc.channels[0].surface;
    assert!(surface.sample_channel(26, 2, 0) > 0.99, "the channel is white beside the line");
    surface.sample_channel(26, 20, 0)
}

#[test]
fn a_brush_left_on_behind_or_clear_reads_normal_on_an_alpha_channel_only() {
    for (shortcut, other, chosen) in [(BlendShortcut::Clear, BlendShortcut::Behind, Item::Clear), (BlendShortcut::Behind, BlendShortcut::Clear, Item::Behind)] {
        let mut app = app();
        key(&mut app, shortcut);
        app.run("channel.new", json!({})).unwrap();
        assert_eq!(current(&app, Tool::Brush), NORMAL, "{chosen:?} on the channel");
        key(&mut app, other);

        let mut h = Harness::builder().with_size(vec2(1800.0, 900.0)).with_step_dt(1.0 / 60.0).build_app(|ui, app| crate::panels::options_bar(app, ui), app);
        h.run_steps(4);
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Mode").accesskit_node().value().as_deref(), Some("Normal"), "{chosen:?} in the options bar");

        h.state_mut().run("channel.target", json!({"channel": "composite"})).unwrap();
        assert_eq!(current(h.state(), Tool::Brush), Some(chosen), "the choice is kept, and the greyed mode's key did nothing");
    }
}

#[test]
fn a_brush_left_on_behind_or_clear_paints_the_foreground_on_an_alpha_channel() {
    let normal = line_on_white_channel(&mut app());
    assert!((0.4..0.6).contains(&normal), "the gray foreground: {normal}");
    // Multiply stays stored under Clear and must not come through either.
    for shortcuts in [vec![BlendShortcut::Behind], vec![BlendShortcut::Clear], vec![BlendShortcut::Multiply, BlendShortcut::Clear]] {
        let mut app = app();
        for shortcut in &shortcuts {
            key(&mut app, *shortcut);
        }
        assert_eq!(line_on_white_channel(&mut app), normal, "{shortcuts:?}");
    }

    // Erasing stays erasing: the Eraser, and the Brush while `~` is held, paint the background colour.
    let mut eraser = app();
    eraser.ui.tool = Tool::Eraser;
    crate::paint_mouse::sync_tool_brush(&mut eraser);
    let erased = line_on_white_channel(&mut eraser);
    assert!(erased < 0.01, "the Eraser paints the black background: {erased}");
    let mut held = app();
    key(&mut held, BlendShortcut::Clear);
    held.held_erase = true;
    let erased = line_on_white_channel(&mut held);
    assert!(erased < 0.01, "a held erase paints the black background: {erased}");
}
