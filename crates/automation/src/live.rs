//! `photocraft-cli mcp`: tools go to the open desktop app when the person lets agents use it,
//! found through its connection file, and otherwise to a session without a window, as `mcp`
//! always did (`--headless` forces that). The file is looked up again on every tool call, so the
//! app may start, quit or move to another port while the MCP client stays connected, and the MCP
//! client's own start never opens a window.
//!
//! While agents may use the app but it is closed, When PhotoCraft Is Closed (or `--when-closed`)
//! decides: start the app and wait for it, serve a headless session with the folders chosen in
//! the app, or report an error that says what to do. A session that went headless stays headless
//! for the rest of the MCP session, so documents don't move under the agent.
//!
//! The command's roots bound the window too (AGENTS.md rule 18): the open window is used only while
//! the agent folders it keeps agents to lie inside them, its read folder inside a read root and its
//! write folder inside the write root. Otherwise the session works headless inside the roots, and
//! stays there.
//!
//! The lookup itself is the framework's, shared by every Craft app
//! (`craft::automation::agents::Live`); this module supplies PhotoCraft's parts: its saved
//! preferences, its window client ([`BridgeClient`]) and its headless session ([`Headless`]).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use craft::automation::agents::{self, Consent, HeadlessFolders, Route, Window};
use photocraft_engine::prefs::WhenAppClosed;

use crate::AuthorizedWorkspace;
use crate::agent_link;
use crate::bridge::BridgeClient;
use crate::headless::Headless;

pub use craft::automation::agents::{LAUNCH_TIMEOUT, LaunchFn};

/// Prepares a headless session before its first call (see [`LiveConfig::prepare_headless`]).
pub type PrepareFn = Box<dyn Fn(&mut Headless) + Send + Sync>;

/// The app's name in the lookup's messages.
const APP_NAME: &str = "PhotoCraft";
/// The desktop app's file name beside the CLI (without `.exe`).
const APP_EXE: &str = "photocraft";

pub struct LiveConfig {
    /// The app's settings folder: connection file, token and preferences.
    pub config_dir: PathBuf,
    /// Overrides the app's preference (`--when-closed`).
    pub when_closed: Option<WhenAppClosed>,
    /// The folders a headless session may use (`--automation-read-root`, repeatable, and
    /// `--automation-write-root`); while agents may use the app, they override its folders. They
    /// also bound the open window: it is used only while its agent folders lie inside them.
    pub read_roots: Vec<PathBuf>,
    pub write_root: Option<PathBuf>,
    /// Starts the app; `None` when this install can't (Flatpak sandbox, no app beside the CLI).
    pub launch: Option<LaunchFn>,
    pub launch_timeout: Duration,
    /// Whether the person lets agents use the open app, given its saved preferences
    /// ([`agent_link::agents_allowed_now`]: the ArtCraft Launcher's switch); tests replace it.
    pub allowed: fn(&photocraft_engine::prefs::Integrations) -> bool,
    /// Prepares a headless session before its first call (the CLI's `--gpu` / `--no-gpu`).
    pub prepare_headless: Option<PrepareFn>,
    /// The default agent folder for an empty folder setting: `Documents/ArtCraft/Agents/PhotoCraft`
    /// (`craft::control::agents::default_folder`); tests replace it.
    pub default_folder: Option<PathBuf>,
}

impl LiveConfig {
    pub fn new(config_dir: PathBuf) -> Self {
        LiveConfig {
            config_dir,
            when_closed: None,
            read_roots: Vec::new(),
            write_root: None,
            launch: None,
            launch_timeout: LAUNCH_TIMEOUT,
            allowed: agent_link::agents_allowed_now,
            prepare_headless: None,
            default_folder: craft::control::agents::default_folder(APP_NAME),
        }
    }
}

/// Where a tool call goes once [`Live::resolve`] has run.
#[derive(Clone)]
pub(crate) enum Target {
    Bridge(Arc<BridgeClient>),
    Headless(Arc<Mutex<Headless>>),
}

impl From<Route<Arc<BridgeClient>, Arc<Mutex<Headless>>>> for Target {
    fn from(route: Route<Arc<BridgeClient>, Arc<Mutex<Headless>>>) -> Self {
        match route {
            Route::Window(b) => Target::Bridge(b),
            Route::Headless(h) => Target::Headless(h),
        }
    }
}

type Shared = agents::Live<Arc<BridgeClient>, Arc<Mutex<Headless>>>;
type HeadlessFn = Arc<dyn Fn(&HeadlessFolders) -> Result<Arc<Mutex<Headless>>, String> + Send + Sync>;

pub struct Live {
    shared: Arc<Shared>,
    /// The app's settings folder and default agent folder, for [`Self::window_folders`].
    config_dir: PathBuf,
    default_folder: Option<PathBuf>,
    /// The command's roots, which the window's agent folders must lie inside.
    roots: HeadlessFolders,
    headless: HeadlessFn,
    /// The headless session inside the roots, once the window's folders weren't: kept for the rest
    /// of the MCP session, as every headless session is.
    confined: Mutex<Option<Arc<Mutex<Headless>>>>,
}

impl Live {
    pub fn new(cfg: LiveConfig) -> Self {
        let LiveConfig { config_dir, when_closed, read_roots, write_root, launch, launch_timeout, allowed, prepare_headless, default_folder } = cfg;
        let consent = move |dir: &Path| {
            let integrations = agent_link::read_integrations(dir);
            Consent::new(allowed(&integrations), integrations.agents)
        };
        let connect = |w: &Window| BridgeClient::new(w.addr(), w.token.clone()).map(Arc::new).map_err(|e| e.to_string());
        let headless: HeadlessFn = Arc::new(move |folders: &HeadlessFolders| {
            let workspace =
                AuthorizedWorkspace::with_read_roots(folders.read.iter().map(PathBuf::as_path), folders.write.as_deref()).map_err(|e| e.to_string())?;
            let mut session = Headless::with_workspace(workspace);
            if let Some(prepare) = &prepare_headless {
                prepare(&mut session);
            }
            Ok(Arc::new(Mutex::new(session)))
        });
        let make = headless.clone();
        let mut shared = agents::LiveConfig::new(APP_NAME, config_dir.clone(), consent, connect, move |f: &HeadlessFolders| make(f));
        shared.when_closed = when_closed;
        shared.read_roots.clone_from(&read_roots);
        shared.write_root.clone_from(&write_root);
        shared.launch = launch;
        shared.launch_timeout = launch_timeout;
        shared.default_folder = default_folder.clone();
        // `HeadlessFolders` is non-exhaustive: filled field by field.
        let mut roots = HeadlessFolders::default();
        (roots.read, roots.write) = (read_roots, write_root);
        Live { shared: Arc::new(agents::Live::new(shared)), config_dir, default_folder, roots, headless, confined: Mutex::new(None) }
    }

    /// The folders the open window lets agents use: its saved agent folders, the default agent
    /// folder for an empty one, as the window's agent link opens them
    /// (`AgentSettings::folders`). Reads the settings file, so it runs off the async runtime.
    pub(crate) async fn window_folders(&self) -> Result<craft::control::agents::AgentFolders, String> {
        let (dir, default) = (self.config_dir.clone(), self.default_folder.clone());
        tokio::task::spawn_blocking(move || agent_link::read_integrations(&dir).agents.folders_with(default.as_deref()))
            .await
            .map_err(|e| format!("task failed: {e}"))
    }

    /// The folders `agent_folders` names: those the window in use applies, and the saved ones
    /// ([`Self::window_folders`]) while no window is in use. A window in use that can't say is an
    /// error: the saved folders may not be the ones it applies.
    pub(crate) async fn agent_folders(&self) -> Result<craft::control::agents::AgentFolders, String> {
        match self.current() {
            Some(Target::Bridge(window)) => {
                self.applied_folders(&window).await.ok_or_else(|| format!("{APP_NAME} didn't say which agent folders it uses; try again"))
            }
            _ => self.window_folders().await,
        }
    }

    /// Whether the session went headless because the window's agent folders lay outside the
    /// command's roots.
    pub(crate) fn confined(&self) -> bool {
        self.confined.lock().unwrap_or_else(PoisonError::into_inner).is_some()
    }

    pub(crate) fn current(&self) -> Option<Target> {
        if let Some(session) = self.confined.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            return Some(Target::Headless(session.clone()));
        }
        self.shared.current().map(Target::from)
    }

    /// The folders the open window applies to agent requests right now: its agent settings as it
    /// holds them (`agents.settings`), saved or not, and the default agent folder for an empty
    /// one. `None` when the window can't say, which counts as outside any roots.
    async fn applied_folders(&self, window: &BridgeClient) -> Option<craft::control::agents::AgentFolders> {
        let settings = window.call_read("agents.settings", serde_json::json!({})).await.ok()?;
        let settings: craft::automation::agents::AgentSettings = serde_json::from_value(settings).ok()?;
        let default = self.default_folder.clone();
        tokio::task::spawn_blocking(move || settings.folders_with(default.as_deref())).await.ok()
    }

    /// Find the app (or apply the closed-app choice) before a tool call. The error is the tool's
    /// result: it tells the agent, and through it the user, what to do. The lookup blocks (file
    /// reads, a loopback probe, polling while the app starts), so it runs off the async runtime.
    /// A window whose agent folders don't lie inside the command's roots isn't used: the session
    /// goes headless inside the roots and stays there. The window is checked by the folders it
    /// applies (`agents.settings`), which an unsaved Preferences change can have moved away from
    /// the saved ones.
    pub(crate) async fn resolve(&self) -> Result<(), String> {
        if self.confined() {
            return Ok(());
        }
        let shared = self.shared.clone();
        let route = tokio::task::spawn_blocking(move || shared.resolve()).await.map_err(|e| format!("task failed: {e}"))??;
        let Route::Window(window) = route else { return Ok(()) };
        if self.applied_folders(&window).await.is_some_and(|folders| inside(&folders, &self.roots)) {
            return Ok(());
        }
        let (headless, roots) = (self.headless.clone(), self.roots.clone());
        let session = tokio::task::spawn_blocking(move || headless(&roots))
            .await
            .map_err(|e| format!("task failed: {e}"))?
            .map_err(|e| format!("{APP_NAME}'s agent folders lie outside the automation roots, and the roots can't be used: {e}"))?;
        self.confined.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(session);
        Ok(())
    }
}

/// Whether the window's agent `folders` lie inside the command's `roots`: its read folder inside a
/// read root, its write folder inside the write root. A direction without a folder grants nothing,
/// so it is inside any roots; a folder that can't be resolved (missing, unreadable) is not. Links
/// are followed, so a link inside a root that leads out of it doesn't count as inside.
fn inside(folders: &craft::control::agents::AgentFolders, roots: &HeadlessFolders) -> bool {
    let within = |folder: &Path, root: &Path| match (std::fs::canonicalize(folder), std::fs::canonicalize(root)) {
        (Ok(folder), Ok(root)) => folder.starts_with(root),
        _ => false,
    };
    let read = folders.read.as_deref().is_none_or(|f| roots.read.iter().any(|root| within(f, root)));
    let write = folders.write.as_deref().is_none_or(|f| roots.write.as_deref().is_some_and(|root| within(f, root)));
    read && write
}

/// How to start the desktop app that ships with the CLI at `cli` (detached, with no standard
/// streams: the CLI's carry the MCP protocol, and the app must outlive the MCP client).
pub fn launcher(cli: &Path) -> Option<LaunchFn> {
    agents::launcher(cli, APP_EXE)
}
