//! Window › Agent: the person's own command-line agent (Claude Code, Codex or OpenCode, with their own
//! sign-in) works on the open document from a panel docked on the right. The panel is the shared one
//! (`craft::agent`); its tools are PhotoCraft's MCP tool set, which the app answers on a thread of
//! their own (`Services::agent_tools`) through the agent link's control server: the same tools,
//! consent and agent folders as an outside agent's `photocraft-cli mcp`.
//!
//! Behind the suite's `AI-MCP` flag: without it the Window menu has no Agent item and the command is
//! refused. While the person does not let agents use PhotoCraft (Preferences › AI Integrations and
//! the ArtCraft Launcher's switch), the panel says so and starts nothing; a turn running then is
//! stopped. In a window with no agent link because its control server couldn't start
//! (`Services::agent_link_problem`), it says that instead. On the web it says agent programs run
//! only in the desktop app.

use std::sync::Arc;

use craft::agent::panel::{AgentPanel, AgentPanelState, AgentWords};
use craft::agent::{AgentContext, AgentTools, Roots, ToolResult};
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{Show as _, ShowContainer as _};
use craft::ui::layout_components::Stack;
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::runtime::env::Env;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The panel's id in the dock.
pub(crate) const PANEL: &str = "agent";

/// Window › Agent.
pub(crate) const COMMAND: &str = "window.panel.agent";

/// The panel's state, made the first time the panel shows with agents allowed.
#[derive(Default)]
pub(crate) struct Agent {
    state: Option<AgentPanelState>,
    /// Whether the first frame has closed a panel the remembered layout restored while this run does not offer it.
    launch_checked: bool,
}

/// Whether this run offers the agent panel: the suite's `AI-MCP` flag is on (desktop only).
pub(crate) fn offered(app: &PhotocraftApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.services.agent_switch.as_ref().is_some_and(|switch| switch.mcp_flag())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        false
    }
}

/// Whether the agent may work now: the panel is offered, the person lets agents use PhotoCraft and
/// the agent link listens, and the app has the tools.
pub(crate) fn allowed(app: &PhotocraftApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let legacy = app.session.prefs().integrations.connect_agents;
        offered(app)
            && app.services.agent_switch.as_ref().is_some_and(|switch| switch.allows(legacy))
            && app.services.agent_link.as_ref().is_some_and(|link| link.status().port.is_some())
            && app.services.agent_tools.is_some()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        false
    }
}

/// Why Window › Agent is refused while the panel is not [`offered`].
pub(crate) const NOT_OFFERED: &str = "the agent panel needs the suite's AI-MCP flag, which is off in this run";

/// Every frame, the panel shown or not: hands a new agent thread's tool calls to the app's tool
/// thread with the agent settings (their folders), takes in what the agent reported, and stops a running turn once
/// agents may not work any more. The first frame, after the app has its services, closes a panel the remembered layout
/// restored while this run does not offer it.
pub(crate) fn tick(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if !app.agent.launch_checked {
        app.agent.launch_checked = true;
        crate::panel_docking::close_unoffered_agent(app);
    }
    let allowed = allowed(app);
    let Some(state) = app.agent.state.as_mut() else { return };
    if !allowed && state.running() {
        state.stop();
    }
    let mut document = Document(&app.session);
    state.serve(ctx, &mut document, &Roots::default());
    // Not allowed, the bridge is dropped: the agent's calls fail and say the window closed.
    if let Some(bridge) = state.take_bridge()
        && allowed
    {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(tools) = &app.services.agent_tools {
            (tools.serve)(bridge, &app.session.prefs().integrations.agents);
        }
        #[cfg(target_arch = "wasm32")]
        drop(bridge);
    }
}

/// The panel's body.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    if cfg!(target_arch = "wasm32") {
        let words = Env::of(ui).words::<AgentWords>();
        let _ = Notice::new(Tone::Neutral, words.unsupported.clone()).layout(NoticeLayout::Centred).show(ui);
        return;
    }
    if !allowed(app) {
        off(app, ui);
        return;
    }
    let state = app.agent.state.get_or_insert_with(|| AgentPanelState::new(Arc::new(Context::of(&app.services))));
    let _ = AgentPanel::new(state).show(ui, &mut Document(&app.session));
}

/// The panel while agents may not use PhotoCraft: why, and the way to Preferences › AI Integrations.
/// With an `agent_link_problem` no setting there helps, so it shows the problem and no button.
fn off(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(why) = app.services.agent_link_problem {
        Stack::new().fill().show(ui, |ui, _| {
            let _ = Notice::new(Tone::Neutral, tl!(why)).layout(NoticeLayout::Inline).show(ui);
        });
        return;
    }
    let mut open = false;
    Stack::new().fill().show(ui, |ui, _| {
        let _ = Notice::new(Tone::Neutral, tl!("AI agents may not use PhotoCraft now. Let them in Preferences › AI Integrations, then ask the agent here."))
            .layout(NoticeLayout::Inline)
            .show(ui);
        open = Button::new(tl!("Open AI Integrations")).show(ui).clicked();
    });
    if open {
        let ctx = ui.ctx().clone();
        if let Err(e) = crate::menus::invoke(app, &ctx, "edit.preferences.integrations", json!({})) {
            log::warn!("can't open Preferences › AI Integrations: {e}");
        }
    }
}

/// What the panel's body shows changes without a command (the agent's answers stream in): its
/// version for the dock's replay. While a turn runs it moves every frame (the Working… spinner).
pub(crate) fn version(app: &PhotocraftApp, ctx: &egui::Context) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    allowed(app).hash(&mut hasher);
    if let Some(state) = &app.agent.state {
        state.entries().len().hash(&mut hasher);
        state.entries().last().map(crate::panels::region_versions::serialized).hash(&mut hasher);
        (state.running(), state.waiting_approvals(), state.permission() == craft::agent::Permission::Ask).hash(&mut hasher);
        crate::panels::region_versions::serialized(state.connection()).hash(&mut hasher);
        for kind in craft::agent::CliKind::ALL {
            format!("{:?}", state.status(kind)).hash(&mut hasher);
        }
        if state.running() {
            ctx.cumulative_pass_nr().hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// The document summary each request carries: the active document, its current layer and the
/// selection. The panel asks it on the UI thread; the tools themselves run on the tool thread.
struct Document<'a>(&'a photocraft_engine::Session);

impl AgentTools for Document<'_> {
    fn tools(&mut self) -> Vec<Value> {
        Vec::new()
    }

    fn call(&mut self, name: &str, _args: &Value, _roots: &Roots) -> ToolResult {
        ToolResult::error(format!("`{name}` runs on the agent's tool thread, not in the panel"))
    }

    fn context(&mut self) -> Option<String> {
        Some(summary(self.0))
    }
}

/// The open document as the agent is told about it.
fn summary(session: &photocraft_engine::Session) -> String {
    let Some(st) = session.active() else { return "No document is open in PhotoCraft.".into() };
    let doc = &st.doc;
    let mut lines = vec![format!(
        "Active document: \"{}\", {} x {} px, {} layers (document {} of {}).",
        doc.name,
        doc.size.width,
        doc.size.height,
        doc.layer_count(),
        session.active_index().map_or(1, |i| i + 1),
        session.documents().len()
    )];
    match st.active_layer().and_then(|id| doc.layer(id)) {
        Some(layer) => lines.push(format!("Current layer: \"{}\".", layer.name)),
        None => lines.push("No layer is current.".into()),
    }
    let bounds = doc.selection.as_ref().map(|mask| mask.content_bounds()).filter(|r| !r.is_empty());
    lines.push(match bounds {
        Some(r) => format!("Selection: {} x {} px at ({}, {}).", r.x1 - r.x0, r.y1 - r.y0, r.x0, r.y0),
        None => "No selection.".into(),
    });
    lines.join("\n")
}

/// What the agent thread knows about PhotoCraft.
struct Context {
    mcp_instructions: Option<String>,
}

impl Context {
    fn of(services: &crate::Services) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let mcp_instructions = services.agent_tools.as_ref().map(|tools| tools.instructions.to_string());
        #[cfg(target_arch = "wasm32")]
        let mcp_instructions = {
            let _ = services;
            None
        };
        Self { mcp_instructions }
    }
}

/// Tools that act outside the open document: they read or write files, close a document unsaved or
/// reach past the tools' own checks. The rest only change or read the open document.
fn outside_the_document(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "doc_open" | "doc_place" | "doc_replace_smart_object" | "doc_import_data_sets" => "reads a file from the agent folder",
        "doc_save" | "doc_export" | "doc_export_layers" | "doc_export_data_sets" => "writes a file in the agent folder",
        "doc_close" => "closes a document without saving it",
        "control_call" => "calls the window's control channel directly",
        _ => return None,
    })
}

/// Whether a command id acts outside the open document: files, the app, its preferences, and the action library,
/// whose playback runs recorded steps (a Close or a Save among them) that the request doesn't name. Reading the
/// library (`actions.get`, `actions.list`) stays inside.
fn command_outside(id: &str) -> bool {
    let actions = id.starts_with("actions.") && !matches!(id, "actions.get" | "actions.list");
    actions || ["file.", "app.", "edit.preferences"].iter().any(|prefix| id.starts_with(prefix))
}

impl AgentContext for Context {
    fn app_id(&self) -> &str {
        "photocraft"
    }

    fn app_name(&self) -> &str {
        "PhotoCraft"
    }

    fn instructions(&self) -> String {
        "You work in PhotoCraft, an image editor, on the documents open in its window, through PhotoCraft's tools only. \
         Each request starts with a summary of the active document. Look before you change: doc_inspect for the layers \
         and the selection, command_list for command ids and their parameters. Make changes with command_run or \
         command_batch, and check them with render_preview. Files open from and save to the agent folders only \
         (agent_folders names them). Each change is a step in PhotoCraft's history, which the person can undo. \
         Answer briefly and say what you changed."
            .into()
    }

    fn mcp_instructions(&self) -> Option<String> {
        self.mcp_instructions.clone()
    }

    fn approval(&self, tool: &str, args: &Value) -> Option<String> {
        if let Some(reason) = outside_the_document(tool) {
            return Some(reason.into());
        }
        let ids: Vec<&str> = match tool {
            "command_run" => args.get("id").and_then(Value::as_str).into_iter().collect(),
            "command_batch" => args
                .get("steps")
                .and_then(Value::as_array)
                .map(|steps| steps.iter().filter_map(|step| step.get("id").and_then(Value::as_str)).collect())
                .unwrap_or_default(),
            "ui_menu_invoke" => args.get("id").and_then(Value::as_str).into_iter().collect(),
            _ => Vec::new(),
        };
        ids.into_iter().find(|id| command_outside(id)).map(|id| format!("runs {id}, which acts outside the document"))
    }

    fn mutating(&self, tool: &str, _args: &Value) -> bool {
        matches!(tool, "command_run" | "command_batch" | "doc_new" | "doc_open" | "doc_place" | "doc_replace_smart_object" | "ui_menu_invoke" | "ui_pointer")
    }
}

#[cfg(test)]
#[path = "agent_panel_tests.rs"]
mod tests;
