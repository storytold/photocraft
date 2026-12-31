//! #28241: a brush preset made with the Eraser and Include Tool Settings brings the Eraser's Brush or Pencil mode back.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::new_layer_ui::testing::{set, top};
use crate::state::Tool;
use crate::{PhotocraftApp, dialogs::brush_preset_dialog};

#[test]
fn a_preset_made_with_tool_settings_brings_the_eraser_mode_back() {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default())
    });
    h.run_steps(6);
    h.state_mut().ui.tool = Tool::Eraser;
    for (name, mode, tool_settings) in [("Pencil", "pencil", true), ("Brush", "brush", true), ("Bare", "pencil", false)] {
        h.state_mut().ui.tool_options.eraser_mode = mode.into();
        brush_preset_dialog::open(h.state_mut(), None);
        h.run_steps(6);
        let id = top(h.state());
        set(h.state_mut(), id, "name", json!(name)).unwrap();
        set(h.state_mut(), id, "toolSettings", json!(tool_settings)).unwrap();
        h.run_steps(2);
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
    }
    let mut pick = |tool: Tool, mode: &str, name: &str| {
        let app = h.state_mut();
        app.ui.tool = tool;
        app.ui.tool_options.eraser_mode = mode.into();
        app.run("tools.setBrush", json!({"preset": name})).unwrap();
        app.ui.tool_options.eraser_mode.clone()
    };
    assert_eq!(pick(Tool::Eraser, "brush", "Pencil"), "pencil");
    assert_eq!(pick(Tool::Eraser, "pencil", "Brush"), "brush");
    assert_eq!(pick(Tool::Eraser, "brush", "Bare"), "brush", "made without the tool settings, it leaves the mode alone");
    assert_eq!(pick(Tool::Eraser, "block", "Pencil"), "block", "Block mode stays");
    assert_eq!(pick(Tool::Brush, "brush", "Pencil"), "brush", "another tool leaves the Eraser alone");
}

/// A pick an action step makes under another tool is not left pending for a later command to apply to the Eraser.
#[test]
fn an_action_pick_under_another_tool_does_not_reach_the_eraser_later() {
    use craft::automation::actions::ActionStep;
    use photocraft_engine::actions_cmds::{Action as RecordedAction, ActionsExt};

    let mut app = PhotocraftApp::with_context(egui::Context::default(), photocraft_engine::Session::new(), Default::default());
    app.run("brush.presets.save", json!({"name": "Pencil", "eraserMode": "pencil"})).unwrap();
    app.ui.tool = Tool::Brush;
    app.ui.tool_options.eraser_mode = "brush".into();
    app.session.actions_mut().list.push(RecordedAction::new("Pick", vec![ActionStep::new("tools.setBrush", json!({"preset": "Pencil"}))])).unwrap();
    let played = app.run("actions.play", json!({"action": "Pick"})).unwrap();
    assert_eq!(played["ran"], 1, "{played}");
    assert_eq!(app.session.tools.picked_eraser_mode, None, "the step took it");

    app.ui.tool = Tool::Eraser;
    app.run("tools.setBrush", json!({"brush": {"size": 12}})).unwrap();
    assert_eq!(app.ui.tool_options.eraser_mode, "brush", "a later command leaves the mode alone");
}

/// A preset an Open Document script event picks under another tool is not left pending either.
#[test]
fn a_script_event_pick_under_another_tool_does_not_reach_the_eraser_later() {
    use photocraft_engine::automate_cmds::ScriptBinding;

    let mut app = PhotocraftApp::with_context(egui::Context::default(), photocraft_engine::Session::new(), Default::default());
    app.run("brush.presets.save", json!({"name": "Pencil", "eraserMode": "pencil"})).unwrap();
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.session.edit_prefs(|prefs| {
        prefs.script_events.enabled = true;
        prefs.script_events.bindings = vec![ScriptBinding {
            event: "openDocument".into(),
            script: None,
            steps: Some(json!([["tools.setBrush", {"preset": "Pencil"}]])),
            name: "Pick".into(),
        }];
    });
    app.ui.tool = Tool::Brush;
    app.ui.tool_options.eraser_mode = "brush".into();
    let doc = app.session.active().unwrap().doc.id;
    crate::jobs_ui::after_open(&mut app, doc, ("opened.png", None), None, &[], None, None).unwrap();
    assert_eq!(app.session.tools.current_preset.as_deref(), Some("Pencil"), "the script picked the preset");
    assert_eq!(app.session.tools.picked_eraser_mode, None, "the hook took it");

    app.ui.tool = Tool::Eraser;
    app.run("tools.setBrush", json!({"brush": {"size": 12}})).unwrap();
    assert_eq!(app.ui.tool_options.eraser_mode, "brush", "a later command leaves the mode alone");
}

/// Picks of both modes within one script end the Shift-click line, though the Eraser's mode ends where it was.
#[test]
fn a_script_that_picks_both_eraser_modes_ends_the_shift_click_line() {
    use photocraft_engine::automate_cmds::ScriptBinding;

    let mut app = PhotocraftApp::with_context(egui::Context::default(), photocraft_engine::Session::new(), Default::default());
    app.run("brush.presets.save", json!({"name": "Pencil", "eraserMode": "pencil"})).unwrap();
    app.run("brush.presets.save", json!({"name": "Brush", "eraserMode": "brush"})).unwrap();
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let doc = app.session.active().unwrap().doc.id;
    app.ui.tool = Tool::Eraser;
    app.ui.tool_options.eraser_mode = "brush".into();
    for (picks, line_kept) in [(vec!["Brush"], true), (vec!["Pencil", "Brush"], false)] {
        let steps: Vec<_> = picks.iter().map(|name| json!(["tools.setBrush", {"preset": name}])).collect();
        app.session.edit_prefs(|prefs| {
            prefs.script_events.enabled = true;
            prefs.script_events.bindings = vec![ScriptBinding { event: "openDocument".into(), script: None, steps: Some(json!(steps)), name: "pick".into() }];
        });
        app.last_stroke_end = Some((doc, [1.0, 1.0, 1.0]));
        crate::jobs_ui::after_open(&mut app, doc, ("opened.png", None), None, &[], None, None).unwrap();
        assert_eq!(app.ui.tool_options.eraser_mode, "brush");
        assert_eq!(app.last_stroke_end.is_some(), line_kept, "{picks:?}");
    }
}
