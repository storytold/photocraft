#![cfg(not(target_arch = "wasm32"))]
//! Agents in the open window (`agents.rs`): the agent link follows the preferences and the
//! ArtCraft Launcher's switch, and agent requests get the app's policy while it runs. The link, the
//! switch and the Agents page have their own trials in craft-automation (`tests/it/agents.rs`).

use super::tests::app_with_store;
use super::*;
use craft::automation::agents::{AgentLink, AgentLinkStatus, AgentSettings, AgentSwitch, LinkProblem};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// One upkeep pass.
fn tick(app: &mut PhotocraftApp, ctx: &egui::Context) {
    super::save::tick(app, ctx, Instant::now());
}

/// An app whose agent link keeps its files in a fresh folder, with `switch` as the launcher's
/// switch. The policy it installs refuses commands, names a folder `/missing` as not used, and
/// records the settings it was asked for.
fn linked_app(switch: AgentSwitch) -> (Box<PhotocraftApp>, tempfile::TempDir, Arc<Mutex<Vec<AgentSettings>>>) {
    let (mut app, _) = app_with_store();
    let dir = tempfile::tempdir().unwrap();
    app.services.agent_link = Some(link_over(dir.path()));
    app.services.agent_switch = Some(switch);
    let asked: Arc<Mutex<Vec<AgentSettings>>> = Arc::default();
    let seen = asked.clone();
    app.services.agent_automation = Some(Box::new(move |settings: &AgentSettings| {
        seen.lock().unwrap().push(settings.clone());
        let services = crate::AutomationServices {
            command: Some(Box::new(|_, _| Err(photocraft_engine::EngineError::Other("policy".into())))),
            authorize: Some(|_, _| Ok(())),
            ..Default::default()
        };
        (services, (settings.read_root == "/missing").then(|| "Automation Read Folder is not used".to_string()))
    }));
    (app, dir, asked)
}

fn link_over(dir: &std::path::Path) -> AgentLink {
    AgentLink::new(Some(dir.to_path_buf()), "PhotoCraft test")
}

/// How many starts a check that expects the link to listen allows.
const STARTS: usize = 4;

/// One upkeep pass that should start the link, tried again while the start fails. On Windows the
/// start creates the token file through whoami and PowerShell, which craft-libs ends after 10 s; a
/// busy runner took that long, and the link then waits for a settings change before it tries again
/// (#21400, storytold/craft-libs#5388). A fresh link over the same folder is that change. A link
/// that fails every start still fails the check, which names its status.
fn tick_to_start(app: &mut PhotocraftApp, ctx: &egui::Context, dir: &std::path::Path) {
    tick(app, ctx);
    for _ in 1..STARTS {
        let failed = app.services.agent_link.as_ref().is_some_and(|link| link.status().port.is_none() && link.status().problem.is_some());
        if !failed {
            return;
        }
        app.services.agent_link = Some(link_over(dir));
        tick(app, ctx);
    }
}

fn port(app: &PhotocraftApp) -> Option<u16> {
    app.services.agent_link.as_ref().and_then(|link| link.status().port)
}

/// The link's status, for a failed check to name why it has no port (#20447: on a busy Windows
/// runner the token file's PowerShell run can be ended, and the link reports the token file).
fn link_status(app: &PhotocraftApp) -> Option<AgentLinkStatus> {
    app.services.agent_link.as_ref().map(|link| link.status().clone())
}

#[test]
fn preferences_start_and_stop_the_agent_link_and_the_policy_follows() {
    let (mut app, dir, asked) = linked_app(AgentSwitch::fixed(false, false));
    let ctx = egui::Context::default();
    // Off as saved: nothing listens, agent requests get nothing.
    tick(&mut app, &ctx);
    tick(&mut app, &ctx);
    assert!(app.control.is_none() && port(&app).is_none() && app.services.automation_command.is_none());
    assert!(asked.lock().unwrap().is_empty());
    // On: the control channel and the policy over the chosen folder, without a restart.
    app.run("prefs.set", json!({"values": {"integrations.connectAgents": true, "integrations.readRoot": "/work"}})).unwrap();
    tick_to_start(&mut app, &ctx, dir.path());
    assert!(port(&app).is_some() && app.control.is_some(), "{:?}", link_status(&app));
    assert!(app.services.automation_command.is_some());
    assert!(app.session.automation_gate.is_some(), "actions agents record keep the policy");
    assert_eq!(asked.lock().unwrap().last().map(|s| s.read_root.clone()).as_deref(), Some("/work"));
    // An unrelated preference doesn't touch the link.
    app.run("prefs.set", json!({"values": {"performance.historyStates": 12}})).unwrap();
    tick(&mut app, &ctx);
    assert_eq!(asked.lock().unwrap().len(), 1);
    // A folder the policy can't use is named on the page, and the server keeps running.
    let running = port(&app);
    app.run("prefs.set", json!({"values": {"integrations.readRoot": "/missing"}})).unwrap();
    tick(&mut app, &ctx);
    assert_eq!(port(&app), running);
    let problem = app.services.agent_link.as_ref().and_then(|link| link.status().problem.clone());
    assert!(matches!(problem, Some(LinkProblem::App(_))), "{problem:?}");
    // ui.inspect reports the link.
    let inspected = crate::control::inspect(&app, &ctx);
    assert_eq!(inspected["agentLink"]["port"], json!(running));
    assert_eq!(inspected["agentLink"]["mcpFlag"], json!(false));
    // Off: the channel and the policy go.
    app.run("prefs.set", json!({"values": {"integrations.connectAgents": false}})).unwrap();
    tick(&mut app, &ctx);
    assert!(app.control.is_none() && port(&app).is_none() && app.services.automation_command.is_none());
}

/// With the AI-MCP flag the ArtCraft Launcher's switch is the one consent: it starts the link,
/// turning it off there stops it again, and a Control Port saved before doesn't keep it on.
#[test]
fn with_the_flag_the_launcher_switch_alone_turns_the_agent_link_on_and_off() {
    let (mut app, dir, asked) = linked_app(AgentSwitch::fixed(true, false));
    app.run("prefs.set", json!({"values": {"integrations.connectAgents": true}})).unwrap();
    let ctx = egui::Context::default();
    tick(&mut app, &ctx);
    assert!(port(&app).is_none(), "a saved Control Port needs the launcher's switch");
    app.services.agent_switch = Some(AgentSwitch::fixed(true, true));
    tick_to_start(&mut app, &ctx, dir.path());
    let on = port(&app);
    assert!(on.is_some() && app.control.is_some(), "the launcher's switch alone starts it: {:?}", link_status(&app));
    tick(&mut app, &ctx);
    assert_eq!((port(&app), asked.lock().unwrap().len()), (on, 1), "no change, no restart");
    app.services.agent_switch = Some(AgentSwitch::fixed(true, false));
    tick(&mut app, &ctx);
    assert!(port(&app).is_none() && app.control.is_none(), "off in the launcher stops it");
}

/// Without the AI-MCP flag nothing changes from before: the launcher's switch means nothing, and a
/// Control Port saved in the preferences keeps its connection.
#[test]
fn without_the_flag_the_launcher_switch_means_nothing() {
    let (mut app, dir, _) = linked_app(AgentSwitch::fixed(false, true));
    let ctx = egui::Context::default();
    tick(&mut app, &ctx);
    assert!(port(&app).is_none(), "the launcher's switch needs the flag");
    app.run("prefs.set", json!({"values": {"integrations.connectAgents": true}})).unwrap();
    tick_to_start(&mut app, &ctx, dir.path());
    assert!(port(&app).is_some(), "a saved Control Port still counts: {:?}", link_status(&app));
}

#[test]
fn agent_choices_and_paths_validate_through_prefs_set() {
    let (mut app, _) = app_with_store();
    for v in ["launch", "headless", "error"] {
        app.run("prefs.set", json!({"values": {"integrations.whenAppClosed": v}})).unwrap();
        assert_eq!(app.session.prefs().integrations.agents.when_app_closed.name(), v);
    }
    assert!(app.run("prefs.set", json!({"values": {"integrations.whenAppClosed": "sometimes"}})).is_err());
    assert!(app.run("prefs.set", json!({"values": {"integrations.controlPort": 70000}})).is_err());
    app.run("prefs.set", json!({"values": {"integrations.writeRoot": "/tmp/out"}})).unwrap();
    assert_eq!(app.session.prefs().integrations.agents.write_root, "/tmp/out");
}

/// The window builds no rows for the desktop's Agents page, so Generative Fill's server settings are drawn on it:
/// without them a server can't be set up and Generative Fill stays greyed. Typing a host reaches the saved settings.
#[test]
fn the_integrations_page_sets_up_the_generative_fill_server() {
    use egui_kittest::kittest::Queryable;
    let (_, store) = super::tests::app_with_store();
    let mut h = super::tests::prefs_harness(&store, "integrations", egui::vec2(1280.0, 1600.0), |app| {
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
    });
    assert!(h.query_by_label("Model Server").is_some(), "the backend choice is on the page");
    h.get_by_label("Server Address").click();
    h.run_steps(2);
    h.get_by_label("Server Address").type_text("192.168.1.20:8188");
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert_eq!(h.state().session.prefs().integrations.generative_fill_host, "192.168.1.20:8188");
}

// ---- Let Agents Connect (#18201) ---------------------------------------------------------------

/// A Preferences window on AI Integrations over an app whose agent link keeps its files in `dir`,
/// with `switch` as the launcher's switch.
fn agents_page(
    files: &Arc<craft::settings::testing::MemoryFiles>,
    dir: &std::path::Path,
    switch: AgentSwitch,
) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    let dir = dir.to_path_buf();
    super::tests::prefs_harness(files, "integrations", egui::vec2(1280.0, 800.0), move |app| {
        app.services.agent_link = Some(AgentLink::new(Some(dir), "PhotoCraft test"));
        app.services.agent_switch = Some(switch);
        app.services.agent_automation = Some(Box::new(|_: &AgentSettings| (crate::AutomationServices::default(), None)));
    })
}

/// The Let Agents Connect checkbox, if the page shows it.
fn connect_box<'a>(h: &'a egui_kittest::Harness<'static, Box<PhotocraftApp>>) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_label("Let Agents Connect").find(|n| n.accesskit_node().role() == egui::accesskit::Role::CheckBox)
}

fn checked(h: &egui_kittest::Harness<'static, Box<PhotocraftApp>>) -> bool {
    connect_box(h).and_then(|n| n.accesskit_node().toggled()) == Some(egui::accesskit::Toggled::True)
}

fn harness_port(h: &egui_kittest::Harness<'static, Box<PhotocraftApp>>) -> Option<u16> {
    port(h.state())
}

/// `tick_to_start` for the window: more passes while the start failed, each over a fresh link in `dir` (#21400). A
/// link that fails every start still fails the check.
fn steps_to_start(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>, dir: &std::path::Path) {
    h.run_steps(4);
    for _ in 1..STARTS {
        let failed = h.state().services.agent_link.as_ref().is_some_and(|link| link.status().port.is_none() && link.status().problem.is_some());
        if !failed {
            return;
        }
        h.state_mut().services.agent_link = Some(link_over(dir));
        h.run_steps(4);
    }
}

/// Without the AI-MCP flag the page offers Let Agents Connect, off on a fresh install; ticking it
/// and pressing OK starts the agent link at once, and unticking it stops the link again.
#[test]
fn let_agents_connect_turns_the_agent_link_on_and_off_without_the_flag() {
    let (_, files) = super::tests::app_with_store();
    let dir = tempfile::tempdir().unwrap();
    let mut h = agents_page(&files, dir.path(), AgentSwitch::fixed(false, false));
    assert!(connect_box(&h).is_some(), "the page offers Let Agents Connect");
    assert!(!checked(&h), "off on a fresh install");
    assert!(!h.state().session.prefs().integrations.connect_agents);
    h.run_steps(2);
    assert!(harness_port(&h).is_none(), "nothing listens before the box is ticked");

    connect_box(&h).unwrap().click();
    h.run_steps(2);
    assert!(checked(&h));
    assert!(!h.state().session.prefs().integrations.connect_agents, "only the draft changes before OK");
    h.get_by_label("OK").click();
    h.run_steps(1);
    assert!(h.state().session.prefs().integrations.connect_agents, "OK saves the consent");
    steps_to_start(&mut h, dir.path());
    assert!(harness_port(&h).is_some() && h.state().control.is_some(), "the link starts at once: {:?}", link_status(h.state()));

    open_preferences(h.state_mut(), "integrations");
    h.run_steps(4);
    assert!(checked(&h), "the box shows the saved consent");
    connect_box(&h).unwrap().click();
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert!(!h.state().session.prefs().integrations.connect_agents);
    assert!(harness_port(&h).is_none() && h.state().control.is_none(), "the link stops at once");
}

/// With the AI-MCP flag the ArtCraft Launcher's switch decides, as before: the page has no box of
/// its own, and the launcher's switch alone starts the link.
#[test]
fn with_the_flag_the_page_has_no_let_agents_connect_box() {
    let (_, files) = super::tests::app_with_store();
    let dir = tempfile::tempdir().unwrap();
    let mut h = agents_page(&files, dir.path(), AgentSwitch::fixed(true, false));
    assert!(connect_box(&h).is_none(), "the launcher's switch decides");
    assert!(h.query_by_label("Let Agents Connect").is_none());
    h.run_steps(2);
    assert!(harness_port(&h).is_none());
    h.state_mut().services.agent_switch = Some(AgentSwitch::fixed(true, true));
    steps_to_start(&mut h, dir.path());
    assert!(harness_port(&h).is_some(), "the launcher's switch alone starts it: {:?}", link_status(h.state()));
}

/// Without the AI-MCP flag the page draws no link status of its own, so a link the box turned on that can't start
/// says why under the box; with the box off, nothing is said.
#[test]
fn let_agents_connect_names_why_the_link_did_not_start() {
    let (_, files) = super::tests::app_with_store();
    let dir = tempfile::tempdir().unwrap();
    let refused = "Allow Agent Control is off";
    let mut h = agents_page(&files, dir.path(), AgentSwitch::fixed(false, false));
    h.state_mut().run("prefs.set", json!({"values": {"integrations.allowAgentControl": false}})).unwrap();
    h.run_steps(4);
    assert!(h.query_by_label_contains(refused).is_none(), "the box is off: no message");

    // Saved on, with Allow Agent Control off: the window opens over both.
    let link_dir = dir.path().to_path_buf();
    let mut h = super::tests::prefs_harness(&files, "integrations", egui::vec2(1280.0, 800.0), move |app| {
        app.services.agent_link = Some(AgentLink::new(Some(link_dir), "PhotoCraft test"));
        app.services.agent_switch = Some(AgentSwitch::fixed(false, false));
        app.services.agent_automation = Some(Box::new(|_: &AgentSettings| (crate::AutomationServices::default(), None)));
        app.run("prefs.set", json!({"values": {"integrations.allowAgentControl": false, "integrations.connectAgents": true}})).unwrap();
    });
    h.run_steps(4);
    assert!(checked(&h));
    assert!(harness_port(&h).is_none(), "Allow Agent Control refuses the link");
    assert!(h.query_by_label_contains(refused).is_some(), "the page says why: {:?}", link_status(h.state()));
}
