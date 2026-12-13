//! #17572: a Pencil Shift-click starts a fresh Auto Erase chain after relevant edits.

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, testing, tool_event};
use crate::control::{ControlRequest, Reply, handle};
use crate::state::Tool;
use craft::automation::actions::ActionStep;
use egui::accesskit::{Action, ActionRequest, Role};
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::actions_cmds::{Action as RecordedAction, ActionsExt};
use serde_json::{Value, json};

const Y: f64 = 36.0;
const BLACK: [u8; 4] = [0, 0, 0, 255];
const GREEN: [u8; 4] = [0, 200, 0, 255];
const RED: [u8; 4] = [220, 30, 30, 255];

fn scene(auto_erase: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 120, "height": 80, "background": "transparent"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000", "background": "#00c800"})).unwrap();
    app.ui.tool = Tool::Pencil;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 3, "smoothing": {"enabled": false}}})).unwrap();
    app.ui.tool_options.pencil_auto_erase = auto_erase;
    app
}

fn click(app: &mut PhotocraftApp, x: f64, mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x, y: Y, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x, y: Y }, mods);
}

fn pixel(app: &PhotocraftApp, x: i32) -> [u8; 4] {
    let st = app.session.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    surface.rgba(x, Y as i32).map(|v| (v * 255.0).round() as u8)
}

fn point_count(app: &PhotocraftApp) -> usize {
    let (command, params) = app.session.journal.last().unwrap();
    assert_eq!(command, "paint.pencil");
    params["points"].as_array().unwrap().len()
}

fn assert_restart(app: &mut PhotocraftApp, color: [u8; 4]) {
    assert_eq!(crate::stroke_constraint::line_preview_start(app, Tool::Pencil, true), None);
    let before = app.session.active().unwrap().history.past_len();
    click(app, 75.0, Modifiers::SHIFT);
    assert_eq!(point_count(app), 1);
    assert_eq!(pixel(app, 48)[3], 0, "the previous endpoint stays disconnected");
    assert_eq!(pixel(app, 75), color);
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);

    assert!(crate::stroke_constraint::line_preview_start(app, Tool::Pencil, true).is_some());
    click(app, 105.0, Modifiers::SHIFT);
    assert_eq!(point_count(app), 2);
    assert_eq!(pixel(app, 92)[3], 255, "the fresh dot starts its own chain");
}

fn toggle_auto_erase(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    let (target_node, target_tree) = h.get_by_role_and_label(Role::CheckBox, "Auto Erase").accesskit_node().locate();
    h.event(Event::AccessKitActionRequest(ActionRequest { action: Action::Click, target_node, target_tree, data: None }));
    h.run_steps(3);
}

fn script(app: &mut PhotocraftApp, command: &str, params: Value) {
    let (req, _rx) = ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
    let ctx = app.ctx().clone();
    let Reply::Done(reply) = handle(app, &ctx, &req) else { panic!("{command} should return immediately") };
    assert_eq!(reply["ok"], true, "{command}: {reply}");
}

#[test]
fn toggling_the_checkbox_on_or_back_on_starts_from_the_new_press() {
    for initially_on in [false, true] {
        let mut app = scene(initially_on);
        // The new press is on the foreground pixel, so a fresh Auto Erase probe chooses green.
        app.run("paint.pencil", json!({"points": [[75.5, 36.5]], "size": 3})).unwrap();
        click(&mut app, 20.0, Modifiers::NONE);
        let mut h = Harness::builder()
            .with_context(app.ctx().clone())
            .with_size(vec2(1050.0, 120.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar::options_bar(app, ui), app);
        h.run_steps(3);
        if initially_on {
            toggle_auto_erase(&mut h);
            assert!(!h.state().ui.tool_options.pencil_auto_erase);
        }
        toggle_auto_erase(&mut h);
        assert!(h.state().ui.tool_options.pencil_auto_erase);
        assert_restart(h.state_mut(), GREEN);
    }
}

#[test]
fn swapping_or_scripting_either_swatch_ends_the_chain() {
    let mut app = scene(true);
    click(&mut app, 20.0, Modifiers::NONE);
    testing::key(&mut app, Key::X, Modifiers::NONE);
    assert_restart(&mut app, GREEN);

    for (key, color) in [("foreground", RED), ("background", BLACK)] {
        let mut app = scene(true);
        click(&mut app, 20.0, Modifiers::NONE);
        script(&mut app, "tools.setColors", json!({key: "#dc1e1e"}));
        assert_restart(&mut app, color);
    }
}

#[test]
fn alt_picking_the_same_foreground_ends_the_chain() {
    let mut app = scene(true);
    click(&mut app, 20.0, Modifiers::NONE);
    let before = app.session.journal.len();
    click(&mut app, 20.0, Modifiers::ALT);
    assert!(app.session.journal[before..].iter().any(|(id, _)| id == "tools.setColors"));
    assert_eq!(app.session.tools.foreground, [0.0, 0.0, 0.0, 1.0]);
    assert_restart(&mut app, BLACK);
}

#[test]
fn a_successful_played_color_step_ends_the_chain_even_with_the_same_color() {
    let mut app = scene(true);
    for (name, command, params) in [
        ("Read Brush", "brush.get", json!({})),
        ("Invalid Foreground", "tools.setColors", json!({"foregroundCmyk": [0.0, 0.0, 0.0]})),
        ("Same Foreground", "tools.setColors", json!({"foreground": "#000000"})),
    ] {
        app.session.actions_mut().list.push(RecordedAction::new(name, vec![ActionStep::new(command, params)])).unwrap();
    }
    click(&mut app, 20.0, Modifiers::NONE);
    let history = app.session.active().unwrap().history.generation();
    let foreground = app.session.tools.foreground;

    let read = app.run("actions.play", json!({"action": "Read Brush"})).unwrap();
    assert_eq!(read["ran"], 1, "{read}");
    assert!(crate::stroke_constraint::line_preview_start(&app, Tool::Pencil, true).is_some());

    let refused = app.run("actions.play", json!({"action": "Invalid Foreground"})).unwrap();
    assert_eq!(refused["ran"], 0, "{refused}");
    assert_eq!(refused["failed"]["id"], "tools.setColors", "{refused}");
    assert!(crate::stroke_constraint::line_preview_start(&app, Tool::Pencil, true).is_some());

    let played = app.run("actions.play", json!({"action": "Same Foreground"})).unwrap();
    assert_eq!(played["ran"], 1, "{played}");
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(app.session.tools.foreground, foreground);
    assert_eq!(app.session.active().unwrap().history.generation(), history);
    assert_restart(&mut app, BLACK);
}

#[test]
fn adding_a_sampler_ends_the_chain_without_changing_history() {
    let mut app = scene(true);
    click(&mut app, 20.0, Modifiers::NONE);
    let generation = app.session.active().unwrap().history.generation();
    script(&mut app, "view.colorSamplers.add", json!({"x": 42, "y": 10}));
    let state = app.session.active().unwrap();
    assert_eq!(state.color_samplers.len(), 1);
    assert_eq!(state.history.generation(), generation);
    assert_restart(&mut app, BLACK);
}

#[test]
fn a_browse_script_restarts_the_chain_only_after_a_sampler_was_added() {
    for nested in [false, true] {
        let mut app = scene(true);
        click(&mut app, 20.0, Modifiers::NONE);
        let history = app.session.active().unwrap().history.generation();
        let add = json!(["view.colorSamplers.add", {"x": 42, "y": 10}]);
        let refused = json!(["view.colorSamplers.add", {"x": -1, "y": 10}]);

        script(&mut app, "file.scripts.browse", json!({"steps": [["brush.get", {}]]}));
        assert!(crate::stroke_constraint::line_preview_start(&app, Tool::Pencil, true).is_some());
        script(&mut app, "file.scripts.browse", json!({"steps": [refused.clone(), add.clone()]}));
        let state = app.session.active().unwrap();
        assert!(state.color_samplers.is_empty(), "a refused step does not add a sampler or run later steps");
        assert_eq!(state.history.generation(), history);
        assert!(crate::stroke_constraint::line_preview_start(&app, Tool::Pencil, true).is_some());
        click(&mut app, 35.0, Modifiers::SHIFT);
        assert_eq!(point_count(&app), 2);
        assert_eq!(pixel(&app, 29)[3], 255);

        let history = app.session.active().unwrap().history.generation();
        let steps = if nested {
            // A later refusal doesn't undo the sampler already added by the inner script.
            json!([["file.scripts.browse", {"steps": [add, refused]}]])
        } else {
            json!([add])
        };
        script(&mut app, "file.scripts.browse", json!({"steps": steps}));
        let state = app.session.active().unwrap();
        assert_eq!(state.color_samplers.len(), 1);
        assert_eq!(state.history.generation(), history);
        assert_restart(&mut app, BLACK);
    }
}

#[test]
fn a_browse_script_color_step_ends_the_chain_even_if_the_colors_end_unchanged() {
    for params in [
        json!({"script": "tools.swapColors\ntools.swapColors"}),
        json!({"steps": [[
            "file.scripts.browse",
            {"steps": [
                ["tools.setColors", {"foreground": "#000000"}],
                ["tools.setColors", {"foregroundCmyk": [0.0, 0.0, 0.0]}]
            ]}
        ]]}),
    ] {
        let mut app = scene(true);
        click(&mut app, 20.0, Modifiers::NONE);
        let colors = (app.session.tools.foreground, app.session.tools.background);
        let history = app.session.active().unwrap().history.generation();

        script(&mut app, "file.scripts.browse", json!({"steps": [["tools.setColors", {}], ["tools.setColors", {"foreground": null}]]}));
        assert!(crate::stroke_constraint::line_preview_start(&app, Tool::Pencil, true).is_some());
        script(&mut app, "file.scripts.browse", json!({"steps": [["tools.setColors", {"foregroundCmyk": [0.0, 0.0, 0.0]}], "tools.swapColors"]}));
        assert!(crate::stroke_constraint::line_preview_start(&app, Tool::Pencil, true).is_some());

        script(&mut app, "file.scripts.browse", params);
        assert_eq!((app.session.tools.foreground, app.session.tools.background), colors);
        assert_eq!(app.session.active().unwrap().history.generation(), history);
        assert_restart(&mut app, BLACK);
    }
}

#[test]
fn a_pencil_preset_restarts_the_chain_only_if_it_changes_auto_erase() {
    let mut app = scene(true);
    for (name, auto_erase) in [("Pencil Auto Erase On", true), ("Pencil Auto Erase Off", false)] {
        app.run(
            "tool.presets.new",
            json!({"name": name, "tool": "pencil", "includeColor": false, "options": {"toolOptions": {"pencil_auto_erase": auto_erase}}}),
        )
        .unwrap();
    }
    click(&mut app, 20.0, Modifiers::NONE);
    let history = app.session.active().unwrap().history.generation();
    let foreground = app.session.tools.foreground;
    let background = app.session.tools.background;

    crate::preset_panels::tool_presets::select(&mut app, "Missing Pencil Preset");
    assert!(crate::stroke_constraint::line_preview_start(&app, Tool::Pencil, true).is_some());
    crate::preset_panels::tool_presets::select(&mut app, "Pencil Auto Erase On");
    assert!(app.ui.tool_options.pencil_auto_erase);
    assert!(crate::stroke_constraint::line_preview_start(&app, Tool::Pencil, true).is_some());
    crate::preset_panels::tool_presets::select(&mut app, "Pencil Auto Erase Off");
    assert!(!app.ui.tool_options.pencil_auto_erase);
    crate::preset_panels::tool_presets::select(&mut app, "Pencil Auto Erase On");
    assert!(app.ui.tool_options.pencil_auto_erase);

    assert_eq!(app.session.active().unwrap().history.generation(), history);
    assert_eq!(app.session.tools.foreground, foreground);
    assert_eq!(app.session.tools.background, background);
    assert_restart(&mut app, BLACK);
}

#[test]
fn a_new_history_state_ends_the_chain() {
    let mut app = scene(true);
    click(&mut app, 20.0, Modifiers::NONE);
    let generation = app.session.active().unwrap().history.generation();
    script(&mut app, "layer.renameLayer", json!({"name": "Renamed during Pencil chain"}));
    assert_ne!(app.session.active().unwrap().history.generation(), generation);
    assert_restart(&mut app, BLACK);
}

#[test]
fn reads_keep_the_chain_and_auto_erase_off_keeps_ordinary_shift_clicks() {
    for auto_erase in [false, true] {
        let mut app = scene(auto_erase);
        click(&mut app, 20.0, Modifiers::NONE);
        if auto_erase {
            script(&mut app, "brush.get", json!({}));
            script(&mut app, "document.pixel", json!({"x": 20, "y": 36}));
        } else {
            script(&mut app, "tools.setColors", json!({"foreground": "#dc1e1e"}));
        }
        assert!(crate::stroke_constraint::line_preview_start(&app, Tool::Pencil, true).is_some());
        click(&mut app, 75.0, Modifiers::SHIFT);
        assert_eq!(point_count(&app), 2);
        assert_eq!(pixel(&app, 48)[3], 255);
    }
}
