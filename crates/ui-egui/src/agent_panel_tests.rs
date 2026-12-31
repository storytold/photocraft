#![cfg(not(target_arch = "wasm32"))]
//! Window › Agent (`agent_panel`): behind the suite's AI-MCP flag, off while agents may not use
//! PhotoCraft, and Ask's rules. The tools' path to the window has its trial in photocraft-automation
//! (`tests/it/mcp_live.rs`), the panel itself in craft-agent.

use super::*;
use craft::automation::agents::{AgentLink, AgentSettings, AgentSwitch};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

/// The whole app with a document, `switch` as the launcher's switch and an agent link over `dir`.
fn harness(switch: AgentSwitch, dir: &std::path::Path) -> Harness<'static, Box<PhotocraftApp>> {
    launched(switch, dir, None)
}

/// [`harness`], launched with `saved` as the remembered layout: as on the desktop, the layout is restored before the
/// launcher's switch is installed.
fn launched(switch: AgentSwitch, dir: &std::path::Path, saved: Option<Value>) -> Harness<'static, Box<PhotocraftApp>> {
    let dir = dir.to_path_buf();
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(16).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        if let Some(saved) = &saved {
            crate::panel_docking::load_at_launch(&mut app, saved);
        }
        app.services.agent_switch = Some(switch);
        app.services.agent_link = Some(AgentLink::new(Some(dir), "PhotoCraft test").jobs(std::sync::Arc::new(craft::host::InlineJobs)));
        app.services.agent_automation = Some(Box::new(|_: &AgentSettings| (crate::AutomationServices::default(), None)));
        // The tools are never reached here: no request is sent.
        app.services.agent_tools = Some(crate::AgentToolsService { serve: Box::new(|_, _| {}), instructions: "" });
        app
    });
    h.run_steps(4);
    h
}

fn has_agent_row(app: &PhotocraftApp) -> bool {
    crate::menus::menu_rows(app).iter().any(|row| row.command.id == COMMAND)
}

fn open_panel(h: &mut Harness<'static, Box<PhotocraftApp>>) -> Result<Value, String> {
    let ctx = h.ctx.clone();
    let opened = crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({}));
    h.run_steps(4);
    opened
}

const OFF: &str = "AI agents may not use PhotoCraft now";

#[test]
fn without_the_flag_window_has_no_agent_item_and_the_command_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(AgentSwitch::fixed(false, true), dir.path());
    assert!(!has_agent_row(h.state()), "no Agent item without the AI-MCP flag");
    assert!(open_panel(&mut h).is_err(), "the command is refused too");
    let ctx = h.ctx.clone();
    for (id, params) in
        [("window.toggle.agent", json!({})), ("window.panel.activate", json!({"panel": "agent"})), ("ui.dock", json!({"operation": "open", "panel": "agent"}))]
    {
        assert!(crate::menus::invoke(h.state_mut(), &ctx, id, params.clone()).is_err(), "{id} {params} opens nothing");
    }
    h.run_steps(4);
    assert!(!crate::panel_docking::is_shown(h.state(), PANEL));

    h.state_mut().services.agent_switch = Some(AgentSwitch::fixed(true, false));
    assert!(has_agent_row(h.state()), "the flag brings the item");
    assert!(crate::menus::is_enabled(h.state(), COMMAND));

    // A layout saved with the panel open does not bring it back once the flag is off.
    open_panel(&mut h).unwrap();
    assert!(crate::panel_docking::is_shown(h.state(), PANEL));
    let saved = crate::panel_docking::snapshot(h.state());
    h.state_mut().services.agent_switch = Some(AgentSwitch::fixed(false, true));
    crate::panel_docking::load(h.state_mut(), &saved);
    assert!(!crate::panel_docking::is_shown(h.state(), PANEL), "a workspace switch");
}

/// A launch restores the layout before the launcher's switch is installed: the panel it saved open opens again with
/// the flag on, and stays closed with the flag off.
#[test]
fn a_launch_restores_the_open_panel_only_with_the_flag() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(AgentSwitch::fixed(true, false), dir.path());
    open_panel(&mut h).unwrap();
    let saved = crate::panel_docking::snapshot(h.state());

    let on = launched(AgentSwitch::fixed(true, false), dir.path(), Some(saved.clone()));
    assert!(crate::panel_docking::is_shown(on.state(), PANEL), "the flag on");
    let off = launched(AgentSwitch::fixed(false, true), dir.path(), Some(saved));
    assert!(!crate::panel_docking::is_shown(off.state(), PANEL), "the flag off");
}

/// While the person does not let agents use PhotoCraft the panel says so, starts nothing and opens Preferences › AI
/// Integrations; once the launcher's switch lets them in (the agent link listens), the conversation shows instead.
#[test]
fn the_panel_is_off_until_agents_may_use_photocraft() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(AgentSwitch::fixed(true, false), dir.path());
    open_panel(&mut h).unwrap();
    assert!(crate::panel_docking::is_shown(h.state(), PANEL), "the panel docks");
    assert!(h.query_by_label_contains(OFF).is_some(), "the panel says why it is off");
    assert!(h.query_by_label("Message to the agent").is_none(), "nothing to send");
    assert!(h.state().agent.state.is_none(), "no agent thread");

    h.get_by_label("Open AI Integrations").click();
    h.run_steps(4);
    assert!(crate::prefs_ui::window_open(h.state()), "the button opens Preferences › AI Integrations");

    h.state_mut().services.agent_switch = Some(AgentSwitch::fixed(true, true));
    // The link starts in the upkeep pass; a slow token file start (#21400) gets more passes.
    for _ in 0..8 {
        h.run_steps(4);
        if allowed(h.state()) {
            break;
        }
    }
    assert!(allowed(h.state()), "the launcher's switch lets agents in: {:?}", h.state().services.agent_link.as_ref().map(|l| l.status().clone()));
    h.run_steps(4);
    assert!(h.query_by_label_contains(OFF).is_none());
    assert!(h.query_by_label("Message to the agent").is_some(), "the conversation shows");
}

/// #35237: a window whose control server couldn't start has no agent link, and no setting helps. The panel and the
/// Agents page (with and without the AI-MCP flag) say why instead of asking the person to allow agents.
#[test]
fn a_window_without_a_link_says_why_instead_of_asking_to_allow_agents() {
    let dir = tempfile::tempdir().unwrap();
    for flag in [true, false] {
        let mut h = harness(AgentSwitch::fixed(flag, true), dir.path());
        h.state_mut().services.agent_link = None;
        h.state_mut().services.agent_link_problem = Some(crate::CONTROL_SERVER_FAILED);
        if flag {
            open_panel(&mut h).unwrap();
            assert!(h.query_by_label_contains(crate::CONTROL_SERVER_FAILED).is_some(), "the panel says why");
            assert!(h.query_by_label_contains(OFF).is_none() && h.query_by_label("Open AI Integrations").is_none());
            open_panel(&mut h).unwrap();
        }
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "edit.preferences.integrations", json!({})).unwrap();
        h.run_steps(4);
        assert!(h.query_by_label_contains(crate::CONTROL_SERVER_FAILED).is_some(), "the Agents page says why, flag {flag}");
    }
}

#[test]
fn ask_holds_what_acts_outside_the_document() {
    let context = Context { mcp_instructions: None };
    for (tool, args) in [
        ("doc_save", json!({"path": "a.png"})),
        ("doc_open", json!({"path": "a.png"})),
        ("doc_close", json!({})),
        ("control_call", json!({"method": "app.quit"})),
        ("command_run", json!({"id": "file.saveAs"})),
        ("command_batch", json!({"steps": [{"id": "layer.new.layer"}, {"id": "file.close"}]})),
        // Playing an action runs its recorded steps, which the request doesn't name.
        ("command_run", json!({"id": "actions.play", "params": {"set": "Default Actions", "name": "Close"}})),
        ("ui_menu_invoke", json!({"id": "actions.conditional"})),
    ] {
        assert!(context.approval(tool, &args).is_some(), "{tool} {args}");
    }
    for (tool, args) in [
        ("doc_inspect", json!({})),
        ("command_run", json!({"id": "layer.new.layer"})),
        ("command_run", json!({"id": "actions.list"})),
        ("command_batch", json!({"steps": [{"id": "layer.new.layer"}, {"id": "image.adjustments.invert"}]})),
    ] {
        assert!(context.approval(tool, &args).is_none(), "{tool} {args}");
    }
}

#[test]
fn a_request_carries_the_document_its_layer_and_the_selection() {
    let mut session = photocraft_engine::Session::new();
    assert!(summary(&session).contains("No document"));
    session.execute("file.new", json!({"width": 64, "height": 48, "name": "Poster"})).unwrap();
    let before = summary(&session);
    assert!(before.contains("Poster") && before.contains("64 x 48") && before.contains("No selection"), "{before}");
    session.execute("select.all", json!({})).unwrap();
    let after = summary(&session);
    assert!(after.contains("Selection: 64 x 48"), "{after}");
}
