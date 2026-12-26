//! `plugin.panel.*`: ABI v2 panel plug-ins — one live instance the host drives with events, which
//! answers with operations for the host to carry out.
//!
//! A panel keeps one instance per plug-in id, owned by the session that opened it. Hiding it only
//! tells it so: its state, timers and blobs stay, while timers, document notices, commands and UI
//! wakeups stay dormant. Only a failure, `plugin.remove`, replacement or an explicit
//! `plugin.panel.close {"stop":true}` ends the instance, so a panel's own model survives hiding
//! and is isolated from other sessions.
//!
//! Every command that touches a panel drives it the same way — queue an event, pump the queue, carry
//! out what comes back, repeat until the panel settles — so a click in the panel and the same
//! `plugin.panel.event` from a test or an agent are one code path.
//!
//! What this build carries out, and what it refuses:
//!
//! | Operation | Here |
//! |---|---|
//! | `ui.view`, `ui.set`, `ui.progress`, `ui.notice` | kept for the UI to render (`plugin.panel.inspect`) |
//! | `timer.set`, `timer.clear` | armed on the instance; `plugin.panel.tick` fires them |
//! | `storage.set` | kept per plug-in in memory when the manifest grants storage |
//! | `blob.free` | releases the blob |
//! | `doc.info` | answered from [`crate::inspect::document`] — the size, the layer stack, the selection bounds |
//! | `doc.command` | run, if the manifest asks for the capability and the host's own list allows it (see `plugin_panel_cmds/permissions.rs`) |
//! | `doc.capture`, `doc.commit`, `http.request` | **refused**, with an `ok: false` result |
//!
//! Those refusals are answers, not silence: the panel is told what happened, so it can say so. The
//! pixels and the network are the host work still to come; the sandbox, the limits and the failure
//! handling they will run under are already here.
//!
//! A host call gives Wasm execution and engine-command dispatch separate deadlines and caps both
//! at 64 commands. The Wasm runtime checks its deadline at fuel boundaries. Engine commands run
//! outside the panel lock, and the host checks its own deadline before dispatching each one, so a
//! slow engine command neither holds the panel lock nor counts as a plug-in failure.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use photocraft_plugins::instance::{Failures, Instance};
use photocraft_plugins::ops::{self, NoticeLevel, OpId, Operation};
use photocraft_plugins::view::{self, Widget};
use photocraft_plugins::{Capabilities, Deadline, DocumentCap, Error as PluginError, Plugin, registry};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{CommandSpec, EngineError, Result, Session, SessionId};

/// Most events one command pumps through a panel before giving up: a panel that answers every event
/// with an event of its own would otherwise never return.
const MAX_PUMP_STEPS: usize = 64;
/// Most document commands accepted across all replies in one call to a panel.
const MAX_COMMANDS_PER_CALL: usize = 64;
/// Most document commands one panel may run in a rolling minute, across host calls.
const MAX_COMMANDS_PER_MINUTE: usize = 64;
/// Most bytes of a `doc.changed` document view sent to a panel. Above this the host sends a compact
/// bounded summary and directs the panel to `doc.info`.
const MAX_DOC_CHANGED_BYTES: usize = 256 << 10;
/// Notices kept per panel for `plugin.panel.inspect`.
const MAX_NOTICES: usize = 32;
/// Stored values one panel may keep.
const MAX_STORAGE_KEYS: usize = 256;
/// Total bytes of those stored values, written as JSON: the ABI documents a 1 MiB store per
/// plug-in (see `docs/plugins-v2.md`), and without a byte cap 256 keys could hold 256 MiB.
const MAX_STORAGE_BYTES: usize = 1 << 20;
/// Input values one panel may keep for the UI and its events.
///
/// A `ui.set` may arrive in reply after reply, each within the 1 MiB reply cap, so the map needs a
/// bound of its own: without one a panel could grow host memory far past the sandbox's limits. One
/// key per possible widget is plenty ([`photocraft_plugins::view::MAX_WIDGETS`]).
const MAX_VALUE_KEYS: usize = 512;
/// Total bytes of those values, written as JSON — generous beside the 1 MiB reply cap, small beside
/// the 512 MiB a panel's own linear memory is allowed.
const MAX_VALUE_BYTES: usize = 4 << 20;
/// The locale the host reports in `init` (PhotoCraft's UI is English).
const LOCALE: &str = "en-US";

/// A refused operation, as the panel's `result` event reports it.
const NO_CAPTURE: &str = "this host does not capture pixels yet: `doc.capture` was not carried out";
const NO_COMMIT: &str = "this host does not add layers yet: `doc.commit` was not carried out";
const NO_NETWORK: &str = "this host makes no network requests: `http.request` was not carried out";

/// A live panel behind its own lock. The outer map is held only to look an instance up or update
/// the set; Wasm execution and host replies happen with the panel's lock alone, so one panel's work
/// does not block every other session.
type PanelHandle = Arc<Mutex<Panel>>;

/// The one open panel per plug-in id in this process. The panel records the session that owns it:
/// another session cannot inspect, drive, restart, replace or close that instance.
static PANELS: Mutex<BTreeMap<String, PanelHandle>> = Mutex::new(BTreeMap::new());
/// The failure window per plug-in. Deliberately outside [`Panel`]: it has to outlive the instance it
/// is about, or a crash-looping plug-in could never be recognised as one.
static FAILURES: Mutex<BTreeMap<String, Failures>> = Mutex::new(BTreeMap::new());
/// What plug-ins have stored, by plug-in id — outside [`Panel`] for the same reason as [`FAILURES`],
/// and because the ABI says storage belongs to the plug-in rather than to a run of it: a panel that
/// lost its settings when it was restarted, or hidden and shown again, would have nowhere to keep
/// anything. In memory here; a file per plug-in (the ABI's 1 MiB) is the next step, at which point
/// this map becomes the cache in front of it.
static STORAGE: Mutex<BTreeMap<String, Map<String, Value>>> = Mutex::new(BTreeMap::new());
/// Mixed into each `init` so a panel can seed a PRNG; v2 gives a plug-in no other randomness.
static ENTROPY: AtomicU64 = AtomicU64::new(0);

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn err(e: PluginError) -> EngineError {
    EngineError::Other(e.to_string())
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

fn panels() -> MutexGuard<'static, BTreeMap<String, PanelHandle>> {
    PANELS.lock().unwrap_or_else(|e| e.into_inner())
}

fn lock_panel(handle: &PanelHandle) -> MutexGuard<'_, Panel> {
    handle.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether `handle` is still the live instance for `id`. Safe to call while holding the panel's
/// lock: the map lock is always released before a panel lock is taken.
fn is_current(id: &str, handle: &PanelHandle) -> bool {
    panels().get(id).is_some_and(|current| Arc::ptr_eq(current, handle))
}

fn failures() -> MutexGuard<'static, BTreeMap<String, Failures>> {
    FAILURES.lock().unwrap_or_else(|e| e.into_inner())
}

fn storages() -> MutexGuard<'static, BTreeMap<String, Map<String, Value>>> {
    STORAGE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Milliseconds since the Unix epoch: the `now` every event carries, and the only clock a plug-in
/// gets. `web_time` supplies the clock in both native and web builds.
fn now_ms() -> u64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// 32 bytes of hex from the clock and a counter — not cryptographic, and not meant to be: the ABI
/// promises randomness only so a panel can seed a PRNG.
fn entropy() -> String {
    let counter = ENTROPY.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut h = now_ms() ^ counter;
    if h == 0 {
        h = 0x9e37_79b9_7f4a_7c15;
    }
    let mut out = String::with_capacity(64);
    for _ in 0..4 {
        h ^= h << 13;
        h ^= h >> 7;
        h ^= h << 17;
        out.push_str(&format!("{h:016x}"));
    }
    out
}

/// The host facts an `init` carries.
fn host_info() -> Value {
    json!({
        "name": "PhotoCraft",
        "version": crate::build_info::VERSION,
        "build": crate::build_info::short_sha(),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
    })
}

/// What the host has actually granted, which is narrower than what the manifest requested.
///
/// `document` is the capabilities whose operations this build carries out: reading (`doc.info`) and
/// changing the document (`doc.command`) both work, so a manifest that asked for them has them;
/// pixels (`doc.capture`) and added layers from blobs (`doc.commit`) do not, and no network
/// transport exists, so `network` is always null. `commands` names the exact engine commands
/// [`permissions`] lets this panel run — a panel offers what it was granted, not what it requested.
fn grants(caps: &Capabilities) -> Value {
    json!({
        "storage": caps.storage,
        "document": caps.document,
        "network": Value::Null,
        "commands": permissions::granted(caps),
    })
}

/// The panel's progress bar, if it asked for one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// `None` while the total is unknown: an indeterminate bar.
    pub fraction: Option<f64>,
    pub text: Option<String>,
    pub cancellable: bool,
    /// Set on the operation that retires the bar.
    pub done: bool,
}

/// One `ui.notice`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    pub level: NoticeLevel,
    pub text: String,
}

/// What a panel asks the UI to show: its widget tree, the values typed into it, its progress bar and
/// the notices it has raised. The UI renders this; it never sees the plug-in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelView {
    pub view: Option<Widget>,
    pub values: Map<String, Value>,
    pub progress: Option<Progress>,
    pub notices: Vec<Notice>,
}

/// One engine command queued by the current host call for dispatch outside the panel lock.
struct Ask {
    id: OpId,
    command: String,
    params: Value,
}

/// A running panel: its instance, and everything the host holds on its behalf.
struct Panel {
    instance: Instance,
    /// The session that opened this panel. Process-wide installation does not cross this boundary.
    owner: SessionId,
    /// Keeps pending commands and replies tied to this instance through replacement or restart.
    identity: Arc<()>,
    view: PanelView,
    storage: Map<String, Value>,
    visible: bool,
    /// The active document and revision the panel last heard about, so one change is announced once.
    seen: Option<(u64, u64)>,
    /// Events pumped since the panel was started (a runaway panel is visible in `plugin.panel.inspect`).
    steps: u64,
    /// Total bytes of [`PanelView::values`], kept as it changes so the cap costs no rescan.
    value_bytes: usize,
    /// Total bytes of [`Panel::storage`], likewise.
    storage_bytes: usize,
    /// Times of recent `doc.command` dispatches, for the persistent rolling-minute rate limit.
    command_times: VecDeque<u64>,
}

impl Panel {
    fn new(plugin: Arc<Plugin>, owner: SessionId, deadline: &Deadline) -> Panel {
        let storage = if plugin.manifest().capabilities.storage { storages().get(plugin.id()).cloned().unwrap_or_default() } else { Map::new() };
        let storage_bytes = storage.values().map(json_bytes).sum();
        let instance = match Instance::start_with_deadline(Arc::clone(&plugin), deadline) {
            Ok(instance) => instance,
            Err(error) => Instance::stopped(plugin, error),
        };
        Panel {
            instance,
            owner,
            identity: Arc::new(()),
            view: PanelView::default(),
            storage,
            visible: false,
            seen: None,
            steps: 0,
            value_bytes: 0,
            storage_bytes,
            command_times: VecDeque::new(),
        }
    }

    fn owned_by(&self, owner: SessionId) -> bool {
        self.owner == owner
    }

    fn visible_to(&self, owner: SessionId) -> bool {
        self.owned_by(owner) && self.visible
    }

    /// Why the panel has stopped, if it has.
    fn stopped(&self) -> Option<&PluginError> {
        self.instance.stopped_reason()
    }

    /// What this panel's manifest asked for — a request, which [`permissions`] or a capability check
    /// turns into an answer.
    fn caps(&self) -> &Capabilities {
        &self.instance.plugin().manifest().capabilities
    }

    /// Whether this panel may use a document capability, or why it may not.
    ///
    /// A manifest is a request, not a grant: what it asks for is checked here against what this
    /// build actually carries out, and the refusal is what the panel hears back.
    fn granted(&self, cap: DocumentCap) -> std::result::Result<(), String> {
        if self.caps().document.contains(&cap) {
            Ok(())
        } else {
            Err(format!(
                "this panel's manifest does not ask for `{}` in `capabilities.document`",
                match cap {
                    DocumentCap::Read => "read",
                    DocumentCap::AddLayers => "addLayers",
                }
            ))
        }
    }
}

/// What a UI needs to draw one panel, and nothing else.
///
/// A snapshot, deliberately: the UI must never draw while the panel lock is held, because drawing
/// sends events back into the panel. So the panel is read under the lock, the snapshot is let go of,
/// and only then is anything drawn — and drawing may drive the panel again, freely.
#[derive(Clone, Debug)]
pub struct PanelDraw {
    pub id: String,
    /// The dock-tab label: the plug-in's `panel.title`, which is what a letterer recognises.
    pub title: String,
    /// Narrowest the user may drag it, from the manifest.
    pub min_width: u32,
    /// Set when the panel has stopped: the UI shows this and offers to restart it.
    pub error: Option<String>,
    pub visible: bool,
    pub view: Option<Widget>,
    pub values: Map<String, Value>,
    pub progress: Option<Progress>,
    pub notices: Vec<Notice>,
}

/// Clones every panel handle without holding the map lock while a panel is locked.
fn panel_handles() -> Vec<PanelHandle> {
    panels().values().cloned().collect()
}

/// Clones every panel id and handle without holding the map lock while a panel is locked.
fn panel_entries() -> Vec<(String, PanelHandle)> {
    panels().iter().map(|(id, handle)| (id.clone(), Arc::clone(handle))).collect()
}

/// A snapshot of every open panel owned by `owner`, in id order, for the UI to draw.
pub fn draw_list(owner: SessionId) -> Vec<PanelDraw> {
    panel_handles()
        .into_iter()
        .filter_map(|handle| {
            let panel = lock_panel(&handle);
            if !panel.owned_by(owner) {
                return None;
            }
            let plugin = panel.instance.plugin();
            Some(PanelDraw {
                id: plugin.id().to_string(),
                title: plugin.manifest().panel.as_ref().map(|p| p.title.clone()).unwrap_or_else(|| plugin.manifest().name.clone()),
                min_width: plugin.manifest().panel.as_ref().map(|p| p.min_width).unwrap_or(260),
                error: panel.stopped().map(ToString::to_string),
                visible: panel.visible,
                view: panel.view.view.clone(),
                values: panel.view.values.clone(),
                progress: panel.view.progress.clone(),
                notices: panel.view.notices.clone(),
            })
        })
        .collect()
}

/// Whether any panel is open in `owner`, including a hidden one or a retained stopped instance.
pub fn any_open(owner: SessionId) -> bool {
    panel_handles().into_iter().any(|handle| lock_panel(&handle).owned_by(owner))
}

/// Whether any panel owned by `owner` is currently visible. Hidden panels keep their instance but
/// are dormant, so the UI's per-frame wakeup must not count them.
pub fn any_visible(owner: SessionId) -> bool {
    panel_handles().into_iter().any(|handle| {
        let panel = lock_panel(&handle);
        panel.owned_by(owner) && panel.visible
    })
}

/// Milliseconds until the next timer of a visible, running panel is due; `None` when no panel is
/// waiting.
///
/// Timers are the one thing a panel asks for that happens without the user: an editor repaints only
/// when something changes, so without this a panel whose timer polls a printer would fire when the
/// pointer next moved rather than when it was due.
pub fn next_timer_in(owner: SessionId) -> Option<u64> {
    let now = now_ms();
    panel_handles()
        .into_iter()
        .filter_map(|handle| {
            let panel = lock_panel(&handle);
            (panel.visible_to(owner) && panel.stopped().is_none()).then(|| panel.instance.timers().next_due_in(now)).flatten()
        })
        .min()
}

/// What the host knows while it is carrying out a batch of operations.
struct HostCtx<'a> {
    now: u64,
    /// The active document, as [`crate::inspect::document`] describes it.
    doc: Option<&'a Value>,
}

/// Queues the `result` event for an operation that carried an id.
fn queue_result(panel: &mut Panel, ctx: &HostCtx, id: &OpId, outcome: std::result::Result<Value, String>) {
    let event = match outcome {
        Ok(fields) => ops::result(ctx.now, id, true, fields),
        Err(message) => ops::result(ctx.now, id, false, json!({"error": message})),
    };
    panel.instance.queue_mut().push(event);
}

/// Bytes a value takes as JSON: what [`MAX_VALUE_BYTES`] counts.
fn json_bytes(value: &Value) -> usize {
    serde_json::to_vec(value).map(|b| b.len()).unwrap_or(0)
}

/// Records one input value, refusing a map that would grow past the caps.
fn insert_value(panel: &mut Panel, key: String, value: Value) -> photocraft_plugins::Result<()> {
    if !panel.view.values.contains_key(&key) && panel.view.values.len() >= MAX_VALUE_KEYS {
        return Err(PluginError::Limit(format!("a panel may keep {MAX_VALUE_KEYS} input values")));
    }
    let old = panel.view.values.get(&key).map(json_bytes).unwrap_or(0);
    let total = panel.value_bytes.saturating_sub(old).saturating_add(json_bytes(&value));
    if total > MAX_VALUE_BYTES {
        return Err(PluginError::Limit(format!("a panel may keep {MAX_VALUE_BYTES} bytes of input values")));
    }
    panel.value_bytes = total;
    panel.view.values.insert(key, value);
    Ok(())
}

/// Stores one value for the plug-in, refusing one that would grow the store past the caps, and
/// writes through only that key.
///
/// The clone-and-replace this replaces copied the whole map on every operation: a reply of 64
/// `storage.set`s copied a 1 MiB store 64 times, and the copies were thrown away.
fn set_storage(panel: &mut Panel, key: String, value: Value) -> photocraft_plugins::Result<()> {
    if !panel.caps().storage {
        return Err(PluginError::Ops("`storage.set` requires `capabilities.storage`".into()));
    }
    let id = panel.instance.plugin().id().to_string();
    if value.is_null() {
        // The ABI's delete (see `ops::Operation::StorageSet`). Without it a panel could only ever add
        // keys, and its 256 would be a one-way door.
        if let Some(old) = panel.storage.remove(&key) {
            panel.storage_bytes = panel.storage_bytes.saturating_sub(json_bytes(&old));
        }
        if let Some(store) = storages().get_mut(&id) {
            store.remove(&key);
        }
        return Ok(());
    }
    if !panel.storage.contains_key(&key) && panel.storage.len() >= MAX_STORAGE_KEYS {
        return Err(PluginError::Limit(format!("a panel may keep {MAX_STORAGE_KEYS} stored values")));
    }
    let old = panel.storage.get(&key).map(json_bytes).unwrap_or(0);
    let total = panel.storage_bytes.saturating_sub(old).saturating_add(json_bytes(&value));
    if total > MAX_STORAGE_BYTES {
        return Err(PluginError::Limit(format!("a panel may keep {MAX_STORAGE_BYTES} bytes of stored values")));
    }
    panel.storage_bytes = total;
    // Written through, so the next instance of this plug-in — a restart after a failure, or the
    // panel reopened after `stop` — reads back what this one stored.
    storages().entry(id).or_default().insert(key.clone(), value.clone());
    panel.storage.insert(key, value);
    Ok(())
}

/// Carries out one operation.
///
/// The match is exhaustive on purpose: a new operation in the ABI must be decided here, not fall
/// into a default that quietly ignores it.
fn apply(panel: &mut Panel, ctx: &HostCtx, op: Operation, budget: &mut Budget) -> photocraft_plugins::Result<()> {
    match op {
        // What the panel asks the UI to show.
        Operation::UiView { view } => {
            // `ui.click` and `ui.change` carry "every input's current value", and a value the view
            // declares is as current as one set with `ui.set`. Seeding leaves an explicit value in
            // place, so a panel that patched one field keeps it across a view declaring the rest.
            for (key, value) in view::input_values(&view) {
                if !panel.view.values.contains_key(&key) {
                    // Best effort: a view that alone fills the cap still draws. The UI falls back to
                    // the declared value for rendering, so the map is a convenience, not the source.
                    let _ = insert_value(panel, key, value);
                }
            }
            panel.view.view = Some(view);
        }
        Operation::UiSet { values } => {
            for (key, value) in values {
                insert_value(panel, key, value)?;
            }
        }
        // `done` retires the bar rather than showing a full one.
        Operation::UiProgress { fraction, text, cancellable, done } => {
            panel.view.progress = (!done).then_some(Progress { fraction, text, cancellable, done });
        }
        Operation::UiNotice { level, text } => {
            panel.view.notices.push(Notice { level, text });
            if panel.view.notices.len() > MAX_NOTICES {
                panel.view.notices.remove(0);
            }
        }
        // The instance's own state.
        Operation::TimerSet { id, ms } => panel.instance.timers_mut().set(&id, ms, ctx.now)?,
        Operation::TimerClear { id } => {
            panel.instance.timers_mut().clear(&id);
        }
        Operation::StorageSet { key, value } => set_storage(panel, key, value)?,
        Operation::BlobFree { blob } => {
            panel.instance.blobs_mut().free(&blob);
        }
        // The document and the network: answered, at least one of them not yet performed.
        Operation::DocInfo { id } => match (panel.granted(DocumentCap::Read), ctx.doc) {
            (Err(why), _) => queue_result(panel, ctx, &id, Err(why)),
            (Ok(()), Some(doc)) => queue_result(panel, ctx, &id, Ok(doc.clone())),
            (Ok(()), None) => queue_result(panel, ctx, &id, Err("no document is open".to_string())),
        },
        // Run by the caller, with the panel lock released: see [`Ask`]. A command the host does not
        // let a panel run, or a capability the manifest did not ask for, is answered here and now,
        // so a panel hears why rather than waiting for a result that never comes.
        Operation::DocCommand { id, command, params } => match (panel.visible, permissions::check(panel.caps(), &command)) {
            (false, _) => queue_result(panel, ctx, &id, Err("the panel is hidden; document commands run only while visible".into())),
            (true, Err(why)) => queue_result(panel, ctx, &id, Err(why)),
            (true, Ok(())) => budget.queue_command(panel, Ask { id, command, params })?,
        },
        Operation::DocCapture { id, .. } => queue_result(panel, ctx, &id, Err(NO_CAPTURE.to_string())),
        Operation::DocCommit { id, .. } => queue_result(panel, ctx, &id, Err(NO_COMMIT.to_string())),
        Operation::HttpRequest { id, .. } => queue_result(panel, ctx, &id, Err(NO_NETWORK.to_string())),
    }
    Ok(())
}

/// Records a failure against the plug-in, returning whether the window is now tripped — three
/// failures inside a minute, after which only the user's `plugin.panel.restart` starts it again.
fn note_failure(id: &str, now: u64) -> bool {
    let mut all = failures();
    all.entry(id.to_string()).or_default().record(now)
}

/// Stops the instance, discards its pending commands from this call, and counts the failure. A
/// panel that was already stopped is not counted a second time.
fn stop_panel(panel: &mut Panel, error: PluginError, now: u64, budget: &mut Budget) {
    budget.asked.clear();
    if panel.instance.is_stopped() {
        return;
    }
    panel.instance.stop(error);
    note_failure(panel.instance.plugin().id(), now);
}

/// Limits and pending engine commands for one host call driving one panel. Wasm execution and
/// engine-command dispatch use separate deadlines: engine time is host work, not a plug-in failure.
struct Budget {
    wasm_deadline: Deadline,
    command_deadline: Deadline,
    commands_left: usize,
    asked: Vec<Ask>,
    identity: Option<Arc<()>>,
}

impl Budget {
    fn after_ms(ms: u64) -> Budget {
        Budget {
            wasm_deadline: Deadline::after_ms(ms),
            command_deadline: Deadline::after_ms(ms),
            commands_left: MAX_COMMANDS_PER_CALL,
            asked: Vec::new(),
            identity: None,
        }
    }

    /// The budget of one host call driving `panel`.
    fn of(panel: &Panel) -> Budget {
        Budget::after_ms(panel.instance.plugin().limits().panel_wall_time_ms)
    }

    fn reset_wasm_deadline(&mut self, ms: u64) {
        self.wasm_deadline = Deadline::after_ms(ms);
    }

    fn queue_command(&mut self, panel: &Panel, ask: Ask) -> photocraft_plugins::Result<()> {
        self.commands_left =
            self.commands_left.checked_sub(1).ok_or_else(|| PluginError::Limit(format!("document command budget ({MAX_COMMANDS_PER_CALL} per host call)")))?;
        self.identity.get_or_insert_with(|| Arc::clone(&panel.identity));
        self.asked.push(ask);
        // The persistent limit is enforced when commands are dispatched (see `run_asked`), because
        // that is where the host records their times and the owning panel is mutable.
        Ok(())
    }
}

/// Sends one event and carries out everything the panel answers with, until it settles.
fn drive(panel: &mut Panel, event: Value, ctx: &HostCtx, budget: &mut Budget) -> Result<()> {
    panel.instance.queue_mut().push(event);
    drain(panel, ctx, budget)
}

/// Sends a host-built event without turning an oversized or unserializable event into a panel
/// failure. The rejection surfaces to the caller, but the panel remains alive and uncounted.
fn send_host_event(panel: &mut Panel, event: &Value, budget: &Budget) -> std::result::Result<Vec<Operation>, PluginError> {
    let bytes = serde_json::to_vec(event).map_err(|e| PluginError::Ops(format!("could not serialize an event: {e}")))?;
    if bytes.len() > ops::MAX_EVENT_BYTES {
        return Err(PluginError::Limit(format!("event is {} bytes (limit {})", bytes.len(), ops::MAX_EVENT_BYTES)));
    }
    panel.instance.send_prepared(&bytes, &budget.wasm_deadline)
}

/// Carries out what the panel has queued: send each event, apply the operations it answers with,
/// and keep going while those operations queue events of their own.
///
/// A host-built event that cannot be serialized or exceeds the event limit is a host-call error and
/// does not stop or count against the panel. A trap, invalid reply, oversized reply or expired
/// deadline is a panel failure and is counted once.
fn drain(panel: &mut Panel, ctx: &HostCtx, budget: &mut Budget) -> Result<()> {
    let mut pumped = 0usize;
    while let Some(event) = panel.instance.queue_mut().pop() {
        pumped += 1;
        if pumped > MAX_PUMP_STEPS {
            let error = PluginError::Failed(format!("the panel queued more than {MAX_PUMP_STEPS} events without settling"));
            stop_panel(panel, error.clone(), ctx.now, budget);
            return Err(err(error));
        }
        let ops = match send_host_event(panel, &event, budget) {
            Ok(ops) => ops,
            Err(error) => {
                if panel.instance.is_stopped() {
                    note_failure(panel.instance.plugin().id(), ctx.now);
                }
                return Err(err(error));
            }
        };
        for op in ops {
            if let Err(error) = budget.wasm_deadline.check() {
                stop_panel(panel, error.clone(), ctx.now, budget);
                return Err(err(error));
            }
            if let Err(error) = apply(panel, ctx, op, budget) {
                stop_panel(panel, error.clone(), ctx.now, budget);
                return Err(err(error));
            }
        }
    }
    panel.steps += pumped as u64;
    Ok(())
}

/// Runs the current call's commands one at a time outside every panel lock and sends each result
/// back to the instance that asked. Recording the dispatch before execution means the rolling-minute
/// rate counts every command that actually ran, and an expired host-command deadline drops only the
/// commands not yet started without stopping or counting a failure.
fn run_asked(s: &mut Session, id: &str, owner: SessionId, ctx: &HostCtx, budget: &mut Budget) -> Result<()> {
    let Some(identity) = budget.identity.clone() else { return Ok(()) };
    while !budget.asked.is_empty() {
        if budget.command_deadline.check().is_err() {
            // Host work, not a plug-in failure: drop the queue and leave the panel running.
            budget.asked.clear();
            return Ok(());
        }
        let ask = budget.asked.remove(0);
        let Some(handle) = panels().get(id).cloned() else {
            budget.asked.clear();
            return Ok(());
        };
        {
            let mut panel = lock_panel(&handle);
            if !is_current(id, &handle) || !Arc::ptr_eq(&panel.identity, &identity) || !panel.owned_by(owner) || !panel.visible || panel.stopped().is_some() {
                budget.asked.clear();
                return Ok(());
            }
            while panel.command_times.front().is_some_and(|at| ctx.now.saturating_sub(*at) >= 60_000) {
                panel.command_times.pop_front();
            }
            if panel.command_times.len() >= MAX_COMMANDS_PER_MINUTE {
                let error = PluginError::Limit(format!("document command rate ({MAX_COMMANDS_PER_MINUTE} per minute)"));
                stop_panel(&mut panel, error.clone(), ctx.now, budget);
                return Err(err(error));
            }
            panel.command_times.push_back(ctx.now);
        }
        // A replacement or close between taking the handle and dispatching the command must not
        // let that old instance edit the session.
        if !is_current(id, &handle) {
            budget.asked.clear();
            return Ok(());
        }
        let outcome = s.execute(&ask.command, ask.params).map_err(|e| e.to_string());
        let Some(handle) = panels().get(id).cloned() else {
            budget.asked.clear();
            return Ok(());
        };
        {
            let mut panel = lock_panel(&handle);
            if !is_current(id, &handle) || !Arc::ptr_eq(&panel.identity, &identity) || !panel.owned_by(owner) || !panel.visible || panel.stopped().is_some() {
                budget.asked.clear();
                return Ok(());
            }
            queue_result(&mut panel, ctx, &ask.id, outcome);
            budget.reset_wasm_deadline(panel.instance.plugin().limits().panel_wall_time_ms);
            drain(&mut panel, ctx, budget)?;
        }
    }
    Ok(())
}

fn id_param(cmd: &str, p: &Value) -> Result<String> {
    p.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).ok_or_else(|| bad(cmd, "missing `id` (see plugin.list)"))
}

/// The installed panel plug-in `id` names, ready to start.
fn panel_plugin(cmd: &str, id: &str) -> Result<Arc<Plugin>> {
    let plugin = registry::get(id).ok_or_else(|| err(PluginError::NotFound(id.into())))?;
    if !plugin.is_panel() {
        return Err(bad(cmd, format!("plug-in {id:?} is a filter, not a panel")));
    }
    Ok(plugin)
}

/// The active document as `doc.info` describes it, or the one `doc` names, or `None`.
fn active_doc(s: &Session, p: &Value) -> Option<Value> {
    let doc = match p.get("doc").and_then(Value::as_u64) {
        Some(i) => usize::try_from(i).ok().and_then(|i| s.documents().get(i)).map(std::ops::Deref::deref),
        None => s.active(),
    };
    doc.map(crate::inspect::document)
}

/// Everything the host knows about one panel, for `plugin.panel.inspect` and `ui.inspect`.
fn inspect_panel(panel: &Panel) -> Value {
    let plugin = panel.instance.plugin();
    let caps = &plugin.manifest().capabilities;
    json!({
        "id": plugin.id(),
        "name": plugin.manifest().name,
        "abi": plugin.abi(),
        "state": if panel.stopped().is_some() { "stopped" } else { "running" },
        "error": panel.stopped().map(ToString::to_string),
        "visible": panel.visible,
        "view": panel.view.view.as_ref().and_then(|v| serde_json::to_value(v).ok()),
        "values": &panel.view.values,
        "progress": &panel.view.progress,
        "notices": &panel.view.notices,
        "storage": &panel.storage,
        "capabilities": serde_json::to_value(caps).unwrap_or(Value::Null),
        "grants": grants(caps),
        "timers": panel.instance.timers().len(),
        "blobs": panel.instance.blobs().len(),
        "blobBytes": panel.instance.blobs().total(),
        "queued": panel.instance.queue().len(),
        "events": panel.steps,
    })
}

// ---------- Commands ----------

fn owned_panel_handle(id: &str, owner: SessionId) -> Result<Option<PanelHandle>> {
    let Some(handle) = panels().get(id).cloned() else {
        return Ok(None);
    };
    if !lock_panel(&handle).owned_by(owner) {
        return Err(EngineError::Other(format!("plug-in {id:?} is not open in this session")));
    }
    Ok(Some(handle))
}

fn inspect_id(id: &str) -> Option<Value> {
    let handle = panels().get(id).cloned()?;
    let panel = lock_panel(&handle);
    Some(inspect_panel(&panel))
}

fn open(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plugin.panel.open";
    let id = id_param(CMD, p)?;
    let plugin = panel_plugin(CMD, &id)?;
    let doc = active_doc(s, p);
    let ctx = HostCtx { now: now_ms(), doc: doc.as_ref() };
    let owner = s.id();
    let mut budget = Budget::after_ms(plugin.limits().panel_wall_time_ms);
    let caps = plugin.manifest().capabilities.clone();
    let existing = {
        let all = panels();
        all.get(&id).cloned()
    };
    let (handle, fresh) = if let Some(handle) = existing {
        if !lock_panel(&handle).owned_by(owner) {
            return Err(EngineError::Other(format!("plug-in {id:?} is already open in another session")));
        }
        (handle, false)
    } else {
        if failures().get(&id).is_some_and(|f| f.tripped_at(ctx.now)) {
            return Err(EngineError::Other(format!("plug-in {id:?} failed repeatedly; start it again with plugin.panel.restart")));
        }
        let mut panel = Panel::new(plugin, owner, &budget.wasm_deadline);
        panel.visible = true;
        let handle = Arc::new(Mutex::new(panel));
        let mut all = panels();
        if let Some(existing) = all.get(&id).cloned() {
            drop(all);
            if !lock_panel(&existing).owned_by(owner) {
                return Err(EngineError::Other(format!("plug-in {id:?} is already open in another session")));
            }
            (existing, false)
        } else {
            all.insert(id.clone(), Arc::clone(&handle));
            (handle, true)
        }
    };
    let outcome = (|| -> Result<()> {
        {
            let mut panel = lock_panel(&handle);
            if !is_current(&id, &handle) {
                return Err(EngineError::Other(format!("plug-in {id:?} changed while it was opening")));
            }
            if fresh {
                let init = ops::init(ctx.now, host_info(), LOCALE, &panel.storage, &entropy(), &grants(&caps));
                // A panel that fails here stays as a visible stopped instance: its failure is
                // counted, and the window shows the reason with a Restart button instead of
                // vanishing. A later automatic open refuses it until it is restarted.
                drive(&mut panel, init, &ctx, &mut budget)?;
                panel.seen = s.active().map(|d| (d.doc.id.0, d.revision));
            } else {
                if let Some(reason) = panel.stopped() {
                    return Err(EngineError::Other(format!("plug-in {id:?} is stopped ({reason}); start it again with plugin.panel.restart")));
                }
                panel.visible = true;
                let event = ops::panel_visible(ctx.now, true);
                drive(&mut panel, event, &ctx, &mut budget)?;
            }
        }
        run_asked(s, &id, owner, &ctx, &mut budget)?;
        settle_seen(s, &id, &handle);
        Ok(())
    })();
    outcome?;
    Ok(inspect_id(&id).unwrap_or(Value::Null))
}

fn close(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plugin.panel.close";
    let id = id_param(CMD, p)?;
    let owner = s.id();
    if p.get("stop").and_then(Value::as_bool).unwrap_or(false) {
        // The one way to end an instance without a failure: everything it held goes with it.
        let handle = {
            let current = panels().get(&id).cloned();
            match current {
                Some(handle) if lock_panel(&handle).owned_by(owner) => Some(handle),
                Some(_) => return Err(EngineError::Other(format!("plug-in {id:?} is not open in this session"))),
                None => None,
            }
        };
        let Some(handle) = handle else {
            return Ok(json!({"id": id, "visible": false, "open": false, "stopped": false}));
        };
        let removed = {
            let mut all = panels();
            if all.get(&id).is_some_and(|current| Arc::ptr_eq(current, &handle)) {
                all.remove(&id);
                true
            } else {
                false
            }
        };
        if removed {
            failures().remove(&id);
            // Wait out any host call already driving this instance and release its Wasmi store
            // immediately. Calls that cloned the handle before removal recheck `is_current` under
            // the panel lock and stop without touching the session.
            let mut panel = lock_panel(&handle);
            panel.visible = false;
            panel.instance.stop(PluginError::Failed("the panel was closed".into()));
        }
        return Ok(json!({"id": id, "visible": false, "open": false, "stopped": removed}));
    }
    let Some(handle) = owned_panel_handle(&id, owner)? else {
        return Ok(json!({"id": id, "visible": false, "open": false}));
    };
    let doc = active_doc(s, p);
    let ctx = HostCtx { now: now_ms(), doc: doc.as_ref() };
    let mut budget = {
        let mut panel = lock_panel(&handle);
        if !is_current(&id, &handle) {
            return Err(EngineError::Other(format!("plug-in {id:?} is not open in this session")));
        }
        let mut budget = Budget::of(&panel);
        panel.visible = false;
        if panel.stopped().is_none() {
            let event = ops::panel_visible(ctx.now, false);
            drive(&mut panel, event, &ctx, &mut budget)?;
        }
        budget
    };
    // A hidden panel must not run commands. Any `doc.command` it emits while being hidden is
    // answered with `ok: false` by the event handler below.
    run_asked(s, &id, owner, &ctx, &mut budget)?;
    Ok(json!({"id": id, "visible": false, "open": true}))
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = id_param("plugin.panel.inspect", p)?;
    let Some(handle) = owned_panel_handle(&id, s.id())? else {
        return Ok(json!({"id": id, "state": "closed", "open": false}));
    };
    let panel = lock_panel(&handle);
    Ok(inspect_panel(&panel))
}

/// What a click or an edit in the panel does. The host supplies `now` and the panel's own values: a
/// caller names a widget and a value, and nothing else.
fn event(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plugin.panel.event";
    let id = id_param(CMD, p)?;
    let owner = s.id();
    let event = p.get("event").ok_or_else(|| bad(CMD, "missing `event`"))?;
    let kind = event.get("type").and_then(Value::as_str).ok_or_else(|| bad(CMD, "`event.type` must be a string"))?;
    let widget = |kind: &str| event.get("id").and_then(Value::as_str).ok_or_else(|| bad(CMD, format!("`{kind}` needs a widget `id`")));
    let doc = active_doc(s, p);
    let ctx = HostCtx { now: now_ms(), doc: doc.as_ref() };
    let Some(handle) = owned_panel_handle(&id, owner)? else {
        return Err(EngineError::Other(format!("plug-in {id:?} has no open panel (see plugin.panel.open)")));
    };
    let mut budget = {
        let mut panel = lock_panel(&handle);
        if !is_current(&id, &handle) {
            return Err(EngineError::Other(format!("plug-in {id:?} has no open panel (see plugin.panel.open)")));
        }
        if !panel.visible {
            return Err(EngineError::Other(format!("plug-in {id:?} is hidden; show it before sending events")));
        }
        if let Some(reason) = panel.stopped() {
            return Err(EngineError::Other(format!("plug-in {id:?} is stopped ({reason}); start it again with plugin.panel.restart")));
        }
        let mut budget = Budget::of(&panel);
        let event = match kind {
            "ui.click" => ops::ui_click(ctx.now, widget("ui.click")?, &panel.view.values),
            "ui.change" => {
                // The committed value is the input's current value from now on: this event's own
                // `values` and the next click carry what the user typed, not what was there before.
                // A rejected map leaves the panel running and uncounted, but the event is not sent.
                if let Some(w) = event.get("id").and_then(Value::as_str) {
                    let value = event.get("value").cloned().unwrap_or(Value::Null);
                    insert_value(&mut panel, w.to_string(), value).map_err(err)?;
                }
                ops::ui_change(ctx.now, widget("ui.change")?, event.get("value").unwrap_or(&Value::Null), &panel.view.values)
            }
            "cancel" => ops::cancel(ctx.now),
            other => return Err(bad(CMD, format!("`{other}` is not a panel event (`ui.click`, `ui.change` or `cancel`)"))),
        };
        drive(&mut panel, event, &ctx, &mut budget)?;
        budget
    };
    run_asked(s, &id, owner, &ctx, &mut budget)?;
    settle_seen(s, &id, &handle);
    Ok(inspect_id(&id).unwrap_or(Value::Null))
}

/// Advance the panels' clock: fire the timers that came due, and tell a panel when the active
/// document has changed. A UI calls this once a frame; a test calls it to make time pass.
///
/// A panel that fails while being ticked is stopped and named in `errors`, and the other panels are
/// ticked anyway: a UI calls this every frame, and one broken panel must not silence the rest — nor
/// fill the status bar with the same complaint sixty times a second. Timers, document changes and
/// document commands run only for visible panels owned by the calling session.
fn tick(s: &mut Session, p: &Value) -> Result<Value> {
    let only = p.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let owner = s.id();
    let seen = s.active().map(|d| (d.doc.id.0, d.revision));
    let revision = seen.map_or(0, |(_, revision)| revision);
    let all = panel_entries();
    let owned: Vec<(String, PanelHandle)> =
        all.iter().filter(|(_, handle)| lock_panel(handle).owned_by(owner)).map(|(id, handle)| (id.clone(), Arc::clone(handle))).collect();
    if let Some(id) = only {
        if !all.iter().any(|(panel_id, _)| panel_id == id) {
            return Err(EngineError::Other(format!("plug-in {id:?} has no open panel in this session")));
        }
        if !owned.iter().any(|(panel_id, _)| panel_id == id) {
            return Err(EngineError::Other(format!("plug-in {id:?} is not open in this session")));
        }
    }
    let panels_now = owned.len();
    let ids: Vec<(String, PanelHandle)> = owned.into_iter().filter(|(id, _)| only.is_none_or(|want| want == id)).collect();
    let needs_doc = ids.iter().any(|(id, handle)| {
        if !is_current(id, handle) {
            return false;
        }
        let panel = lock_panel(handle);
        panel.visible_to(owner) && panel.stopped().is_none() && panel.seen != seen && panel.granted(DocumentCap::Read).is_ok()
    });
    let doc = if needs_doc { active_doc(s, p) } else { None };
    let ctx = HostCtx { now: now_ms(), doc: doc.as_ref() };
    let mut fired = 0usize;
    let mut errors: Vec<Value> = Vec::new();
    for (id, handle) in ids {
        if let Err(e) = tick_panel(s, &id, owner, &handle, &ctx, seen, &mut fired) {
            errors.push(json!({"id": id, "error": e.to_string()}));
        }
    }
    Ok(json!({"id": only, "timers": fired, "revision": revision, "panels": panels_now, "errors": errors}))
}

/// Gives one visible panel owned by `owner` a contiguous turn for its timers, document notice and
/// engine commands. Hidden panels keep their state but do not run or receive document events.
fn tick_panel(s: &mut Session, id: &str, owner: SessionId, handle: &PanelHandle, ctx: &HostCtx, seen: Option<(u64, u64)>, fired: &mut usize) -> Result<()> {
    let mut budget = {
        let mut panel = lock_panel(handle);
        if !is_current(id, handle) || !panel.visible_to(owner) || panel.stopped().is_some() {
            return Ok(());
        }
        let mut budget = Budget::of(&panel);
        for timer in panel.instance.timers_mut().take_due(ctx.now) {
            *fired += 1;
            let event = ops::result(ctx.now, &OpId::Text(timer), true, json!({}));
            drive(&mut panel, event, ctx, &mut budget)?;
        }
        if seen != panel.seen {
            let (body, truncated) = match (panel.granted(DocumentCap::Read), ctx.doc) {
                (Ok(()), Some(doc)) => bounded_doc_changed(doc),
                _ => (Value::Null, false),
            };
            let event = ops::doc_changed(ctx.now, &body, seen.map_or(0, |(_, revision)| revision), truncated);
            drive(&mut panel, event, ctx, &mut budget)?;
            panel.seen = seen;
        }
        budget
    };
    run_asked(s, id, owner, ctx, &mut budget)?;
    settle_seen(s, id, handle);
    Ok(())
}

/// Full document JSON when it fits the event cap, otherwise a compact summary that still carries the
/// revision and points the panel at `doc.info` for the complete view.
fn bounded_doc_changed(doc: &Value) -> (Value, bool) {
    if serde_json::to_vec(doc).is_ok_and(|bytes| bytes.len() <= MAX_DOC_CHANGED_BYTES) {
        return (doc.clone(), false);
    }
    let compact = json!({
        "truncated": true,
        "revision": doc.get("revision").cloned().unwrap_or(Value::Null),
        "name": doc.get("name").cloned().unwrap_or(Value::Null),
        "width": doc.get("width").cloned().unwrap_or(Value::Null),
        "height": doc.get("height").cloned().unwrap_or(Value::Null),
        "activeLayer": doc.get("activeLayer").cloned().unwrap_or(Value::Null),
        "selectedLayers": doc.get("selectedLayers").cloned().unwrap_or(Value::Null),
        "layerCount": doc.get("layers").and_then(Value::as_array).map_or(0, Vec::len),
        "hint": "document is too large for doc.changed; call doc.info for the full view",
    });
    (compact, true)
}

/// Start a fresh panel instance. This is the user's explicit request, so it overrides a tripped
/// automatic-open failure window. The window is cleared only after initialization and every queued
/// engine command complete; a failed restart records one failure and retains the stopped panel so
/// the UI can show the reason and offer Restart again.
fn restart(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plugin.panel.restart";
    let id = id_param(CMD, p)?;
    let owner = s.id();
    let plugin = panel_plugin(CMD, &id)?;
    if let Some(current) = panels().get(&id).cloned()
        && !lock_panel(&current).owned_by(owner)
    {
        return Err(EngineError::Other(format!("plug-in {id:?} is not open in this session")));
    }
    let doc = active_doc(s, p);
    let ctx = HostCtx { now: now_ms(), doc: doc.as_ref() };
    let mut budget = Budget::after_ms(plugin.limits().panel_wall_time_ms);
    let caps = plugin.manifest().capabilities.clone();
    let mut panel = Panel::new(plugin, owner, &budget.wasm_deadline);
    panel.visible = true;
    let handle = Arc::new(Mutex::new(panel));

    // Replace the current instance only after confirming it still belongs to this session. Never
    // hold the map lock while taking a panel lock: `is_current` takes the map lock under the panel
    // lock in the other direction.
    loop {
        let current = panels().get(&id).cloned();
        if let Some(current) = &current
            && !lock_panel(current).owned_by(owner)
        {
            return Err(EngineError::Other(format!("plug-in {id:?} is not open in this session")));
        }
        let mut all = panels();
        let unchanged = match (current.as_ref(), all.get(&id)) {
            (None, None) => true,
            (Some(seen), Some(now)) if Arc::ptr_eq(seen, now) => true,
            _ => false,
        };
        if unchanged {
            all.insert(id.clone(), Arc::clone(&handle));
            break;
        }
    }

    let outcome = (|| -> Result<()> {
        {
            let mut panel = lock_panel(&handle);
            if !is_current(&id, &handle) {
                return Err(EngineError::Other(format!("plug-in {id:?} changed while it was restarting")));
            }
            let init = ops::init(ctx.now, host_info(), LOCALE, &panel.storage, &entropy(), &grants(&caps));
            drive(&mut panel, init, &ctx, &mut budget)?;
            panel.seen = s.active().map(|d| (d.doc.id.0, d.revision));
        }
        run_asked(s, &id, owner, &ctx, &mut budget)?;
        settle_seen(s, &id, &handle);
        // Hold the panel lock across the membership check and the clear so a concurrent replace or
        // close cannot have the freshly cleared window erase that replacement's own failures.
        let _panel = lock_panel(&handle);
        if !is_current(&id, &handle) {
            return Err(EngineError::Other(format!("plug-in {id:?} changed while it was restarting")));
        }
        failures().remove(&id);
        Ok(())
    })();

    if let Err(error) = outcome {
        let mut panel = lock_panel(&handle);
        // The new window stays on screen when the restart fails, so it can show the reason and
        // offer Restart again. The failure was counted when the instance stopped; a host-side
        // failure must stop and count it here instead.
        if is_current(&id, &handle) && !panel.instance.is_stopped() {
            panel.instance.stop(PluginError::Failed(error.to_string()));
            note_failure(&id, ctx.now);
        }
        return Err(error);
    }
    Ok(inspect_id(&id).unwrap_or(Value::Null))
}

/// Records the revision after all operations and commands for this host call settle, so a panel's
/// own edit does not immediately bounce back as `doc.changed`.
fn settle_seen(s: &Session, id: &str, handle: &PanelHandle) {
    let seen = s.active().map(|d| (d.doc.id.0, d.revision));
    let mut panel = lock_panel(handle);
    if is_current(id, handle) {
        panel.seen = seen;
    }
}

/// Retires a plug-in's panel instance when its module is replaced. Stored values and the failure
/// window are deliberately kept: replacing a plug-in is an upgrade of the same plug-in, so settings
/// survive and a crash-looping replacement is still recognised as the same failure window.
pub(crate) fn retire_panel(id: &str) {
    panels().remove(id);
}

/// Forgets everything the host held for a plug-in that is no longer installed: its panel instance,
/// stored values and failure window, so a future plug-in with the same id starts clean.
pub(crate) fn forget(id: &str) {
    panels().remove(id);
    failures().remove(id);
    storages().remove(id);
}

/// Every panel open in `owner`, for the UI and for `ui.inspect`.
pub fn inspect_open(owner: SessionId) -> Vec<Value> {
    panel_entries()
        .into_iter()
        .filter_map(|(_, handle)| {
            let panel = lock_panel(&handle);
            panel.owned_by(owner).then(|| inspect_panel(&panel))
        })
        .collect()
}

/// The ids of the panels open in `owner`, in order: every panel that has an instance, drawn or not.
pub fn open_ids(owner: SessionId) -> Vec<String> {
    panel_entries().into_iter().filter_map(|(id, handle)| lock_panel(&handle).owned_by(owner).then_some(id)).collect()
}

/// The ids of the panels that are actually on screen, in order.
///
/// Not the same as [`open_ids`]: closing a panel's window hides it and keeps its instance, so a panel
/// can be open without being shown. Anything a user reads as "is this panel up?" — a menu row's
/// checkmark, whether picking that row shows or hides — means this.
pub fn visible_ids(owner: SessionId) -> Vec<String> {
    panel_entries().into_iter().filter_map(|(id, handle)| lock_panel(&handle).visible_to(owner).then_some(id)).collect()
}

/// The plug-in panel command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "plugin.panel.open",
            label: "Open Plug-in Panel",
            // No menu item of its own: the UI lists the installed panels by name (Window › Plug-ins),
            // which is what a user picks from. This is the command behind those rows.
            menu: &[],
            shortcut: None,
            params: r##"{"id":text,"doc":index?} (start or reveal the panel owned by this session; refuses a stopped panel or a tripped failure window)"##,
            enabled: always,
            run: open,
            journal: false,
        },
        CommandSpec {
            id: "plugin.panel.close",
            label: "Close Plug-in Panel",
            menu: &[],
            shortcut: None,
            params: r##"{"id":text,"stop":bool=false} (default: hide and make dormant; stop: end the instance and clear its failure window)"##,
            enabled: always,
            run: close,
            journal: false,
        },
        CommandSpec {
            id: "plugin.panel.inspect",
            label: "Inspect Plug-in Panel",
            menu: &[],
            shortcut: None,
            params: r##"{"id":text}"##,
            enabled: always,
            run: inspect,
            journal: false,
        },
        CommandSpec {
            id: "plugin.panel.event",
            label: "Send Plug-in Panel Event",
            menu: &[],
            shortcut: None,
            params: r##"{"id":text,"event":{"type":"ui.click"|"ui.change"|"cancel","id":text?,"value":json?}} (requires a visible running panel owned by this session)"##,
            enabled: always,
            run: event,
            journal: false,
        },
        CommandSpec {
            id: "plugin.panel.tick",
            label: "Tick Plug-in Panels",
            menu: &[],
            shortcut: None,
            params: r##"{"id":text?} (visible panels of the calling session only; fires due timers and announces a changed document)"##,
            enabled: always,
            run: tick,
            journal: false,
        },
        CommandSpec {
            id: "plugin.panel.restart",
            label: "Restart Plug-in Panel",
            menu: &[],
            shortcut: None,
            params: r##"{"id":text} (explicitly starts a fresh instance, even when the failure window is tripped; clears the window only on success)"##,
            enabled: always,
            run: restart,
            journal: false,
        },
    ]
}

#[cfg(test)]
#[path = "plugin_panel_cmds/tests.rs"]
mod tests;

mod permissions;
