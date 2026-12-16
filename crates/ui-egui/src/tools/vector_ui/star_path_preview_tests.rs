//! #19197: independent editable Star preview preferences, native picker and restart/reset.

use craft::draw::ui::PathOptionsSettings;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const GEAR: &str = "Set additional shape and path options";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Star;
    app.ui.panels.context_task_bar = false;
    app
}

fn style() -> PathOptionsSettings {
    let mut style = PathOptionsSettings::default();
    style.thickness = Some(4.0);
    style.color = Some([197, 37, 93]);
    style
}

#[test]
fn the_gear_edits_thickness_and_uses_picker_ok_cancel_and_default_without_paint_edits() {
    let mut h = super::super::test_input::harness(Tool::Star);
    let before = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    let pen = h.state().ui.tool_options.path_options;
    let fill = h.state().ui.tool_options.shape_fill;
    h.get_by_label(GEAR).click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::SpinButton, "Thickness").click();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("4".into()));
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().ui.tool_options.star_path_options.thickness, Some(4.0));
    for cancel in [true, false] {
        if h.query_by_role_and_label(Role::ColorWell, "Color").is_none() {
            h.get_by_label(GEAR).click();
            h.run_steps(3);
        }
        h.get_by_role_and_label(Role::ColorWell, "Color").click();
        h.run_steps(4);
        let picker = crate::color_picker_ui::top(h.state()).expect("Star's Color well opens the native picker");
        crate::color_picker_ui::testing::set_color(h.state_mut(), picker, "#c5255d");
        if cancel {
            crate::dialogs::testing::cancel(h.state_mut(), picker).unwrap();
        } else {
            crate::dialogs::testing::confirm(h.state_mut(), picker).unwrap();
        }
        h.run_steps(4);
        assert_eq!(h.state().ui.tool_options.star_path_options.color, if cancel { None } else { Some([197, 37, 93]) });
    }
    if h.query_by_label("Default").is_none() {
        h.get_by_label(GEAR).click();
        h.run_steps(3);
    }
    h.get_by_label("Default").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.tool_options.star_path_options.color, None);
    assert_eq!(h.state().ui.tool_options.path_options, pen, "Pen settings are independent");
    assert_eq!(h.state().ui.tool_options.shape_fill, fill, "preview color never becomes committed fill");
    assert_eq!(h.state().session.active().unwrap().doc, before);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
}

#[test]
fn star_preview_choices_survive_real_tool_memory_restore_and_reset_independently() {
    let mut first = app();
    first.ui.tool_options.star_path_options = style();
    first.ui.tool_options.star_fixed_size = true;
    first.ui.tool_options.star_outer_radius = Some(100.0);
    first.ui.tool_options.star_inner_radius = Some(40.0);
    first.ui.tool_options.path_options.color = Some([11, 22, 33]);
    let ctx = first.ctx().clone();
    crate::tool_memory::persist(&mut first, &ctx);
    let saved = first.session.prefs().tool_options.clone();
    let mut next = app();
    next.session.prefs.edit(|p| p.tool_options = saved);
    crate::tool_memory::restore(&mut next);
    assert_eq!(next.ui.tool_options.star_path_options, style());
    assert_eq!(
        (next.ui.tool_options.star_fixed_size, next.ui.tool_options.star_outer_radius, next.ui.tool_options.star_inner_radius),
        (true, Some(100.0), Some(40.0))
    );
    crate::tool_reset::reset_options(&mut next.ui.tool_options, Tool::Pen);
    assert_eq!(next.ui.tool_options.star_path_options, style());
    next.ui.tool_options.path_options.color = Some([11, 22, 33]);
    let ctx = next.ctx().clone();
    crate::menus::invoke(&mut next, &ctx, "tool.reset", json!({})).unwrap();
    assert_eq!(next.ui.tool_options.star_path_options.thickness, Some(1.0));
    assert_eq!(next.ui.tool_options.star_path_options.color, None);
    assert_eq!(next.ui.tool_options.path_options.color, Some([11, 22, 33]));
    crate::tool_memory::persist(&mut next, &ctx);
    assert!(next.session.prefs().tool_options.get("star_path_options").is_none(), "reset preferences are forgotten on the next save");
    // Old files have no new field and retain the measured starting width.
    let old: crate::state::ToolOptions = serde_json::from_value(json!({})).unwrap();
    assert_eq!(old.star_path_options.thickness, Some(1.0));
    assert_eq!(old.star_path_options.color, None);
}

#[test]
fn preview_style_and_fixed_click_preferences_do_not_change_committed_drag_geometry() {
    let draw = |custom, fixed, modifiers| {
        let mut app = app();
        if custom {
            app.ui.tool_options.star_path_options = style();
        }
        app.ui.tool_options.star_fixed_size = fixed;
        app.ui.tool_options.star_outer_radius = Some(100.0);
        app.ui.tool_options.star_inner_radius = Some(40.0);
        tool_event(&mut app, ToolEvent::Down { x: 400.0, y: 300.0, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x: 520.0, y: 340.0, pressure: 1.0 }, modifiers);
        tool_event(&mut app, ToolEvent::Up { x: 520.0, y: 340.0 }, modifiers);
        let layer = app.session.active().unwrap().active_layer.unwrap().0;
        let info: Value = app.run("shape.info", json!({"layer": layer})).unwrap();
        assert_eq!(info["kind"], "star", "{modifiers:?}: compare a committed Star drag");
        assert!(!info["path"]["subpaths"].as_array().unwrap().is_empty());
        (info["live"].clone(), info["path"].clone())
    };
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT] {
        assert_eq!(draw(true, true, modifiers), draw(false, false, modifiers), "{modifiers:?}: style/fixed defaults cannot alter a held drag");
    }
}
