//! The in-app agent's tools (Window › Agent): PhotoCraft's MCP tool set, run against the open
//! window the way an outside agent's `photocraft-cli mcp` runs it.
//!
//! The panel (craft-agent's) hands its tool calls to a thread of their own ([`serve`]): every call
//! goes through this crate's MCP server ([`PhotocraftMcp`]) and its window client to the control
//! server the agent link runs while the person lets agents use PhotoCraft. So the in-app agent gets
//! the same tools, the same consent and the same agent folders as an outside agent, and it waits for
//! the window without holding up its UI thread. Only this process's own window is used: a call while
//! it does not accept agents fails and says so, it never reaches another PhotoCraft or goes headless.

use std::path::PathBuf;
use std::time::Duration;

use craft::agent::bridge::Bridge;
use craft::agent::{AgentTools, Roots, ToolResult};
use rmcp::model::CallToolRequestParams;
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::Value;

use crate::PhotocraftMcp;

/// What the agent's MCP endpoint tells it about PhotoCraft's tools: the server's own instructions.
pub use crate::server::MCP_INSTRUCTIONS as INSTRUCTIONS;

/// The app's name in the connection lookup's messages.
const APP_NAME: &str = "PhotoCraft";

/// How long [`serve`]'s thread waits for a call before it looks whether the agent thread is gone.
const POLL: Duration = Duration::from_millis(250);

/// PhotoCraft's tools for the in-app agent, on the thread that answers its calls.
pub struct InAppTools {
    /// The app's settings folder, where the agent link publishes its connection.
    config_dir: PathBuf,
    /// The process whose window the tools may use: this one.
    pid: u32,
    runtime: tokio::runtime::Runtime,
    /// The MCP session with the window, and the port it reached it on.
    session: Option<(u16, RunningService<RoleClient, ()>)>,
}

impl InAppTools {
    /// Tools on the window of process `pid` (the app's own: `std::process::id()`), found through the
    /// connection file in `config_dir`.
    pub fn new(config_dir: PathBuf, pid: u32) -> Result<Self, String> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| format!("can't start the agent's tools: {e}"))?;
        Ok(Self { config_dir, pid, runtime, session: None })
    }

    /// The MCP session with this process's window, started (or started again on a new port) as
    /// needed.
    fn connect(&mut self) -> Result<(), String> {
        let window = craft::control::agents::find_window(&self.config_dir, APP_NAME)?.filter(|w| w.pid == self.pid).ok_or_else(|| {
            "PhotoCraft doesn't let agents in now: turn on AI agents for PhotoCraft (Preferences › AI Integrations) and try again".to_string()
        })?;
        if self.session.as_ref().is_none_or(|(port, _)| *port != window.port) {
            self.session = None;
            let server = PhotocraftMcp::bridge(&format!("127.0.0.1:{}", window.port), &window.token).map_err(|e| e.to_string())?;
            let client = self.runtime.block_on(async move {
                let (server_end, client_end) = tokio::io::duplex(1 << 20);
                tokio::spawn(async move {
                    if let Ok(running) = server.serve(server_end).await {
                        let _ = running.waiting().await;
                    }
                });
                ().serve(client_end).await.map_err(|e| format!("can't reach PhotoCraft's tools: {e}"))
            })?;
            self.session = Some((window.port, client));
        }
        Ok(())
    }

    /// The session [`Self::connect`] made, and the runtime to drive it.
    fn client(&mut self) -> Result<(&RunningService<RoleClient, ()>, &tokio::runtime::Runtime), String> {
        self.connect()?;
        let client = self.session.as_ref().map(|(_, client)| client).ok_or_else(|| "can't reach PhotoCraft's tools".to_string())?;
        Ok((client, &self.runtime))
    }

    fn list(&mut self) -> Result<Vec<Value>, String> {
        let (client, runtime) = self.client()?;
        let tools = runtime.block_on(client.list_all_tools()).map_err(|e| e.to_string())?;
        tools.iter().map(|tool| serde_json::to_value(tool).map_err(|e| e.to_string())).collect()
    }

    fn run(&mut self, name: &str, args: &Value) -> Result<ToolResult, String> {
        let (client, runtime) = self.client()?;
        let mut params = CallToolRequestParams::new(name.to_owned());
        if let Value::Object(map) = args {
            params = params.with_arguments(map.clone());
        }
        let result = match runtime.block_on(client.call_tool(params)) {
            Ok(result) => result,
            Err(e) => {
                // The next call starts a new session: this one may be broken.
                self.session = None;
                return Err(e.to_string());
            }
        };
        let value = serde_json::to_value(&result).map_err(|e| e.to_string())?;
        let content = value.get("content").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(ToolResult::from_content(content, result.is_error == Some(true)))
    }
}

impl AgentTools for InAppTools {
    fn tools(&mut self) -> Vec<Value> {
        self.list().unwrap_or_else(|e| {
            log::warn!("the agent's tools: {e}");
            Vec::new()
        })
    }

    /// Runs `name` in the window. The window applies its agent folders to every file the call opens
    /// or saves; `roots` are the same folders, which `agent_folders` names (the window client alone
    /// can't say which it applies).
    fn call(&mut self, name: &str, args: &Value, roots: &Roots) -> ToolResult {
        if name == craft::control::agents::FOLDERS_TOOL {
            // `AgentFolders` is non-exhaustive: filled field by field.
            let mut folders = craft::control::agents::AgentFolders::default();
            (folders.read, folders.write) = (roots.read().first().cloned(), roots.write().first().cloned());
            return ToolResult::json(&craft::control::agents::folders_answer(&folders));
        }
        self.run(name, args).unwrap_or_else(ToolResult::error)
    }
}

/// Answers the agent panel's tool calls from `bridge` with [`InAppTools`] on a thread of its own,
/// `roots` being the agent folders, until the agent thread is gone.
pub fn serve(bridge: Bridge, roots: Roots, config_dir: PathBuf) {
    let spawned = std::thread::Builder::new().name("photocraft-agent-tools".into()).spawn(move || {
        let mut tools = match InAppTools::new(config_dir, std::process::id()) {
            Ok(tools) => tools,
            Err(e) => {
                log::warn!("{e}");
                return;
            }
        };
        while bridge.serve_wait(&mut tools, &roots, POLL).is_some() {}
    });
    if let Err(e) = spawned {
        log::warn!("can't start the agent's tools: {e}");
    }
}
