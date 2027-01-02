//! `plugin.*` commands: sandboxed WebAssembly filter plug-ins (`photocraft-plugins`).
//!
//! Plug-ins are installed per process (`plugin.install`, or the Plug-ins preference folder),
//! persisted in the app's `Plugins` folder when configured (`set_user_dir`), listed with
//! `plugin.list` and run with `plugin.run` on the active pixel layer, a targeted channel, or a
//! smart object (recorded as a smart filter, re-run on re-render while the plug-in is installed).
//! Runs respect the selection and are one undo step.

use std::collections::BTreeSet;
use std::sync::{Condvar, Mutex, MutexGuard};

use photocraft_doc::{LayerContent, SmartFilter};
use photocraft_plugins::{Plugin, registry};
use photocraft_raster::Surface;
use serde_json::{Map, Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// The smart-filter command id plug-in runs are recorded under.
pub const RUN: &str = "plugin.run";

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn err(e: photocraft_plugins::Error) -> EngineError {
    EngineError::Other(e.to_string())
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

/// JSON description of an installed plug-in.
pub fn describe(p: &Plugin) -> Value {
    let m = p.manifest();
    json!({
        "id": m.id, "name": m.name, "version": m.version, "kind": m.kind, "author": m.author, "description": m.description,
        "params": m.params_notation(), "paramsSchema": serde_json::to_value(m).ok().and_then(|v| v.get("params").cloned()),
        "overlap": m.overlap, "area": m.area, "size": p.size(), "source": p.source(),
    })
}

/// The plug-in's own parameters from command params: `params` if given, else the top-level keys
/// minus the ones the command itself uses.
fn plugin_params(p: &Value) -> Value {
    if let Some(v) = p.get("params") {
        return v.clone();
    }
    match p {
        Value::Object(m) => Value::Object(m.iter().filter(|(k, _)| !command_key(k)).map(|(k, v)| (k.clone(), v.clone())).collect()),
        _ => Value::Object(Map::new()),
    }
}

/// A top-level `plugin.run` key the command itself uses (or a dialog's private `__` key), not a
/// plug-in parameter.
fn command_key(k: &str) -> bool {
    matches!(k, "id" | "layer" | "target" | "channel") || k.starts_with("__")
}

/// Proxy factor for a live preview of `plugin.run` with `p` on a document reduced `k` times: the
/// plug-in's [`photocraft_plugins::Manifest::preview_factor`] (its `"unit": "px"` parameters set
/// the limit, not the built-in filters' parameter names). `k` when the plug-in isn't installed. A folder still loading
/// is not waited for here (this runs on the interface thread); while it may yet bring the plug-in, its manifest is
/// unknown, so the preview stays at full resolution (1) and the run that waits for the plug-in needs no scaling.
pub fn preview_factor(p: &Value, k: u32) -> u32 {
    // Asked first: a plug-in that arrives between the two questions is then found by the second.
    if p.get("id").and_then(Value::as_str).is_some_and(plugin_pending) {
        return 1;
    }
    let Some(plugin) = installed_plugin(p) else { return k };
    match plugin_params(p) {
        Value::Object(params) => plugin.manifest().preview_factor(&params, k),
        // `null` means the defaults (see `Manifest::resolve_params`).
        Value::Null => plugin.manifest().preview_factor(&Map::new(), k),
        _ => k,
    }
}

/// Rewrites `plugin.run` params `p` for a live preview on a copy of the document reduced `k`
/// times: the plug-in's pixel-sized parameters (`"unit": "px"`, under `params` or at the top
/// level, as [`plugin_params`] reads them) are divided by `k`, so the preview shows the lengths OK
/// applies (#7524). Nothing changes when the plug-in isn't installed (the run then fails as usual;
/// a folder still loading is not waited for here, as this runs on the interface thread) or for
/// values of the wrong type (the run rejects them).
pub fn scale_for_preview(p: &mut Value, k: u32) {
    if k <= 1 {
        return;
    }
    let Some(plugin) = installed_plugin(p) else { return };
    let nested = p.get("params").is_some();
    let mut params = match plugin_params(p) {
        Value::Object(params) => params,
        Value::Null => Map::new(),
        _ => return,
    };
    plugin.manifest().scale_for_preview(&mut params, k);
    let Value::Object(o) = p else { return };
    if nested {
        o.insert("params".into(), Value::Object(params));
    } else {
        // Top-level form: write back only plug-in keys, never the command's own (`id`, `channel`…).
        o.extend(params.into_iter().filter(|(key, _)| !command_key(key)));
    }
}

fn plugin_by_id(cmd: &str, p: &Value) -> Result<std::sync::Arc<Plugin>> {
    let id = p.get("id").and_then(Value::as_str).ok_or_else(|| bad(cmd, "missing `id` (see plugin.list)"))?;
    await_plugin(id, &crate::jobs::JobCtx::new())?;
    registry::get(id).ok_or_else(|| err(photocraft_plugins::Error::NotFound(id.into())))
}

/// Fails unless the plug-in a recorded `plugin.run` smart filter names is installed (waiting for a folder still
/// loading), as a re-render would otherwise skip the filter and keep the pixels without its effect.
pub(crate) fn require_installed(params: &Value) -> Result<()> {
    plugin_by_id(RUN, params).map(drop)
}

/// [`plugin_by_id`] for a metadata query that runs on the interface thread before a cancellable worker starts (the
/// preview's scaling): it never waits for a folder that is still loading, so a plug-in that isn't installed yet counts
/// as missing, as the query's callers expect.
fn installed_plugin(p: &Value) -> Option<std::sync::Arc<Plugin>> {
    registry::get(p.get("id").and_then(Value::as_str)?)
}

/// The plug-in parameters of `plugin.run` params `p`, every one resolved against the manifest.
fn resolved_params(plugin: &Plugin, p: &Value) -> Result<Value> {
    Ok(Value::Object(plugin.manifest().resolve_params(&plugin_params(p)).map_err(|e| bad(RUN, e.to_string()))?))
}

/// The params a smart filter records for `plugin.run` params `p`, as a run records them:
/// `{"id", "params"}` with every plug-in parameter resolved. An editor of the filter replaces its
/// params with these, so the re-render reads the edited values (#17074).
pub fn recorded_params(p: &Value) -> Result<Value> {
    let plugin = plugin_by_id(RUN, p)?;
    Ok(json!({"id": plugin.id(), "params": resolved_params(&plugin, p)?}))
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let plugin = plugin_by_id(RUN, p)?;
    // Bad parameters fail before anything is touched.
    let resolved = resolved_params(&plugin, p)?;
    let layer = crate::commands::layer_param(s, p)?;
    let label = plugin.manifest().name.clone();
    let id = plugin.id().to_string();
    s.edit(&label, |doc, _| {
        let selection = doc.selection.clone();
        let canvas = doc.bounds();
        if let Some(surf) = crate::channel_cmds::channel_surface_for_filter(doc, Some(layer), p)? {
            *surf = plugin.apply(surf, canvas, selection.as_ref(), &resolved).map_err(err)?;
            return Ok(());
        }
        crate::commands::check_pixels_unlocked(doc, layer)?;
        let keep_alpha = doc.effective_locks(layer).transparency;
        let l = doc.layer_mut(layer).ok_or(EngineError::NoLayer(layer))?;
        match &mut l.content {
            LayerContent::Raster(surf) => {
                // Lock Transparency: the plug-in may change colour but not alpha (as built-in filters).
                let before = keep_alpha.then(|| surf.clone());
                *surf = plugin.apply(surf, canvas, selection.as_ref(), &resolved).map_err(err)?;
                if let Some(before) = &before {
                    crate::filters::keep_alpha(before, surf, &|| false)?;
                }
                Ok(())
            }
            LayerContent::Smart(_) => {
                let sf = SmartFilter {
                    command: RUN.into(),
                    params: json!({"id": id, "params": resolved}),
                    blend: photocraft_color::BlendMode::Normal,
                    opacity: 1.0,
                    visible: true,
                };
                crate::smart_cmds::add_smart_filter(doc, layer, sf, selection.as_ref())
            }
            other => Err(EngineError::Other(format!("plug-in filters need a pixel layer (active layer is {} {} layer)", other.article(), other.kind_name()))),
        }
    })?;
    Ok(json!({"layer": layer.0, "plugin": id}))
}

/// Smart-filter re-render of a recorded `plugin.run` (see `filters::apply_filter_to_surface`).
/// `None` when `command` isn't a plug-in run or the plug-in isn't installed (the smart filter is
/// then skipped, as for other unknown filters). A plug-in the folder is still loading is
/// waited for; `Err` when the job is cancelled meanwhile or when an installed plug-in fails to run (a
/// trapped module, params its manifest now rejects), so the re-render is refused instead of caching
/// pixels without the filter's effect.
pub(crate) fn apply_to_surface(
    command: &str,
    params: &Value,
    surf: &Surface,
    selection: Option<&Surface>,
    canvas: photocraft_geom::Rect,
    ctx: &crate::jobs::JobCtx,
) -> Result<Option<Surface>> {
    let Some(id) = params.get("id").and_then(Value::as_str).filter(|_| command == RUN) else { return Ok(None) };
    await_plugin(id, ctx)?;
    let Some(plugin) = registry::get(id) else { return Ok(None) };
    plugin.apply(surf, canvas, selection, params.get("params").unwrap_or(&Value::Null)).map(Some).map_err(err)
}

/// Largest base64 payload `plugin.install` accepts (the module limit, encoded).
const MAX_DATA_CHARS: usize = (32 << 20) / 3 * 4 + 4;

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    // plugin.install historically accepts both alphabet variants, including mixed input.
    // Keep that input policy while the library validates padding and decodes the bytes.
    photocraft_paint::tile::b64_decode(&s.replace('-', "+").replace('_', "/"))
}

/// Folder where installed plug-ins are persisted across restarts (the desktop app passes
/// `<config_dir>/Plugins`). `None` until set; when unset, installs live in memory only.
#[cfg(not(target_arch = "wasm32"))]
static USER_DIR: std::sync::RwLock<Option<std::path::PathBuf>> = std::sync::RwLock::new(None);

/// Store installed plug-ins in `path` (the desktop app passes its settings directory's `Plugins`
/// folder). `None` disables persistence.
#[cfg(not(target_arch = "wasm32"))]
pub fn set_user_dir(path: Option<std::path::PathBuf>) {
    *USER_DIR.write().unwrap_or_else(|e| e.into_inner()) = path;
}

/// The folder where `plugin.install` persists validated modules, when configured.
#[cfg(not(target_arch = "wasm32"))]
pub fn user_dir() -> Option<std::path::PathBuf> {
    USER_DIR.read().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(not(target_arch = "wasm32"))]
fn load_dir(dir: &std::path::Path) -> photocraft_plugins::registry::FolderReport {
    if !dir.exists() {
        return photocraft_plugins::registry::FolderReport::default();
    }
    match registry::load_folder(dir) {
        Ok(report) => report,
        Err(e) => photocraft_plugins::registry::FolderReport { loaded: Vec::new(), failed: vec![(dir.display().to_string(), e.to_string())] },
    }
}

/// Loads every `*.wasm` module persisted in [`user_dir`]. Missing or unconfigured folders are a
/// quiet no-op; bad modules are reported in `failed` while valid ones still load.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_user_dir() -> photocraft_plugins::registry::FolderReport {
    let guard = USER_DIR.read().unwrap_or_else(|e| e.into_inner());
    let Some(dir) = guard.as_deref() else {
        return photocraft_plugins::registry::FolderReport::default();
    };
    load_dir(dir)
}

#[cfg(not(target_arch = "wasm32"))]
fn stored_path(dir: &std::path::Path, id: &str) -> std::path::PathBuf {
    let safe: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' }).collect();
    let stem = safe.trim_matches('.');
    let head = stem.split('.').next().unwrap_or(stem);
    let reserved = matches!(
        head.to_ascii_lowercase().as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    );
    let base = if stem.is_empty() || reserved { "plugin" } else { stem };
    // A hash tag keeps distinct IDs separate on case-insensitive filesystems (macOS, Windows).
    let hash = blake3::hash(id.as_bytes());
    let hex = hash.to_hex();
    let tag = hex.as_str().get(..16).unwrap_or(hex.as_str());
    dir.join(format!("{base}-{tag}.wasm"))
}

#[cfg(not(target_arch = "wasm32"))]
fn remove_file_if_present(path: &std::path::Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(EngineError::Other(format!("{}: {e}", path.display()))),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn persist_plugin(id: &str, bytes: &[u8], stale_sources: [Option<&str>; 2]) -> Result<()> {
    // Hold the read lock across disk writes so `set_user_dir` waits for in-flight saves.
    let guard = USER_DIR.read().unwrap_or_else(|e| e.into_inner());
    let Some(dir) = guard.as_deref() else { return Ok(()) };
    std::fs::create_dir_all(dir).map_err(|e| EngineError::Other(format!("{}: {e}", dir.display())))?;
    let dest = stored_path(dir, id);
    photocraft_format::atomic_write(&dest, bytes).map_err(|e| EngineError::Other(format!("{}: {e}", dest.display())))?;
    // If a file with another name was manually placed in our managed folder for the same id,
    // remove the stale copy so startup does not reload it alongside the replacement.
    // This includes the file the module was installed from, so no alias outlives its removal.
    for src in stale_sources.into_iter().flatten().map(std::path::Path::new) {
        if src != dest && src.parent() == Some(dir) {
            remove_file_if_present(src)?;
        }
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn persist_plugin(_id: &str, _bytes: &[u8], _stale_sources: [Option<&str>; 2]) -> Result<()> {
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn unpersist_plugin(id: &str, source: Option<&str>) -> Result<()> {
    let guard = USER_DIR.read().unwrap_or_else(|e| e.into_inner());
    let Some(dir) = guard.as_deref() else { return Ok(()) };
    let stored = stored_path(dir, id);
    remove_file_if_present(&stored)?;
    if let Some(src) = source.map(std::path::Path::new)
        && src != stored
        && src.parent() == Some(dir)
    {
        remove_file_if_present(src)?;
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn unpersist_plugin(_id: &str, _source: Option<&str>) -> Result<()> {
    Ok(())
}

fn install(_s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plugin.install";
    let (plugin, bytes) = if let Some(data) = p.get("data") {
        let data = data.as_str().ok_or_else(|| bad(CMD, "`data` must be a base64 string"))?;
        if data.len() > MAX_DATA_CHARS {
            return Err(bad(CMD, "`data` is larger than the module limit"));
        }
        let bytes = b64_decode(data).ok_or_else(|| bad(CMD, "`data` is not valid base64"))?;
        let plugin = Plugin::load(&bytes, photocraft_plugins::Limits::default()).map_err(err)?;
        (plugin, bytes)
    } else if let Some(path) = p.get("path") {
        let path = path.as_str().filter(|s| !s.is_empty()).ok_or_else(|| bad(CMD, "`path` must be a file path"))?;
        load_path_bytes(path)?
    } else {
        return Err(bad(CMD, "give `path` (a .wasm file) or `data` (the module as base64)"));
    };
    let replace = p.get("replace").and_then(Value::as_bool).unwrap_or(true);
    if !replace {
        // The folder may still bring the plug-in this must not replace.
        await_plugin(plugin.id(), &crate::jobs::JobCtx::new())?;
    }
    let existing = registry::get(plugin.id());
    if !replace && existing.is_some() {
        return Err(bad(CMD, format!("a plug-in with id {:?} is already installed", plugin.id())));
    }
    persist_plugin(plugin.id(), &bytes, [existing.as_ref().and_then(|p| p.source()), plugin.source()])?;
    let mut load = folder_load();
    load.keep(plugin.id());
    Ok(describe(&registry::install(plugin)))
}

#[cfg(not(target_arch = "wasm32"))]
fn load_path_bytes(path: &str) -> Result<(Plugin, Vec<u8>)> {
    registry::load_file_bytes(std::path::Path::new(path), photocraft_plugins::Limits::default()).map_err(err)
}

#[cfg(target_arch = "wasm32")]
fn load_path_bytes(_: &str) -> Result<(Plugin, Vec<u8>)> {
    Err(EngineError::Other("installing from a path is not available on the web; pass the module as base64 `data`".into()))
}

/// The last load of a plug-in folder. Installing and removing hold its lock, so a load that ends late sees them.
struct FolderLoad {
    /// Empty before the first load and when the next preference application is to load again.
    folder: String,
    /// What happened (`null`: nothing to report).
    report: Value,
    /// The number of the load that is to report; every load takes the next one, so an older one finds itself outdated.
    generation: u64,
    /// Whether that load still runs.
    running: bool,
    /// Plug-ins installed or removed by command while it runs: the later choice, which the load leaves alone.
    kept: BTreeSet<String>,
}

static FOLDER: Mutex<FolderLoad> = Mutex::new(FolderLoad { folder: String::new(), report: Value::Null, generation: 0, running: false, kept: BTreeSet::new() });

fn folder_load() -> MutexGuard<'static, FolderLoad> {
    FOLDER.lock().unwrap_or_else(|e| e.into_inner())
}

/// Signalled when a load ends.
static FOLDER_ENDED: Condvar = Condvar::new();

/// Waits while the folder is still loading and plug-in `id` may yet come from it: what treats it as missing meanwhile
/// would leave a smart filter out of a result, or miss a plug-in it must not replace. A context made for the interface
/// thread ([`crate::jobs::JobCtx::for_interface_thread`]) gives up at its deadline and leaves the plug-in missing,
/// as the result only shows pixels; any other waits until the load ends or the job is cancelled.
#[cfg(not(target_arch = "wasm32"))]
fn await_plugin(id: &str, ctx: &crate::jobs::JobCtx) -> Result<()> {
    let mut load = folder_load();
    while load.running && !load.kept.contains(id) && registry::get(id).is_none() {
        ctx.check()?;
        let mut slice = std::time::Duration::from_millis(100);
        if let Some(deadline) = ctx.plugin_deadline() {
            match deadline.checked_duration_since(std::time::Instant::now()).filter(|left| !left.is_zero()) {
                Some(left) => slice = slice.min(left),
                None => break,
            }
        }
        load = FOLDER_ENDED.wait_timeout(load, slice).unwrap_or_else(|e| e.into_inner()).0;
    }
    Ok(())
}

/// The web build loads no folder in the background.
#[cfg(target_arch = "wasm32")]
fn await_plugin(_: &str, _: &crate::jobs::JobCtx) -> Result<()> {
    Ok(())
}

/// Whether plug-in `id` is not installed yet but the folder still loading may bring it: [`await_plugin`] would wait.
/// Asks nothing and never waits.
#[cfg(not(target_arch = "wasm32"))]
fn plugin_pending(id: &str) -> bool {
    let load = folder_load();
    load.running && !load.kept.contains(id) && registry::get(id).is_none()
}

#[cfg(target_arch = "wasm32")]
fn plugin_pending(_: &str) -> bool {
    false
}

impl FolderLoad {
    /// Begins a load of `folder`, outdating one still running, and returns its number.
    fn begin(&mut self, folder: &str) -> u64 {
        let generation = self.generation + 1;
        *self = Self { folder: folder.into(), report: json!({"folder": folder, "loading": true}), generation, running: true, kept: BTreeSet::new() };
        generation
    }

    /// Ends the running load with `report`.
    fn end(&mut self, report: Value) {
        self.report = report;
        self.running = false;
        self.kept.clear();
        FOLDER_ENDED.notify_all();
    }

    /// Notes that a command installed or removed `id`.
    fn keep(&mut self, id: &str) {
        if self.running {
            self.kept.insert(id.into());
        }
    }
}

/// Loads the Plug-ins preference folder (`*.wasm`) when it is enabled and has changed since the
/// last load. Called whenever preferences are applied (startup, `prefs.set`). Native only.
/// A folder on a server that is off is waited for briefly; its plug-ins appear once it answers.
pub(crate) fn sync_prefs(s: &Session) {
    let pi = &s.prefs().plug_ins;
    let folder = pi.additional_plugins_folder.trim();
    let mut load = folder_load();
    if !pi.use_additional_plugins_folder || folder.is_empty() {
        // A folder still loading is not wanted any more; plug-ins already installed stay.
        if load.running {
            load.folder.clear();
            load.end(Value::Null);
        }
        return;
    }
    if load.folder == folder {
        return;
    }
    let generation = load.begin(folder);
    drop(load);
    load_folder_briefly(folder.to_string(), generation);
}

/// Loads `folder` on a thread of its own and waits for it at most [`crate::silent_path::WAIT`].
#[cfg(not(target_arch = "wasm32"))]
fn load_folder_briefly(folder: String, generation: u64) {
    let (done, loaded) = std::sync::mpsc::channel::<()>();
    let worker_folder = folder.clone();
    let thread = std::thread::Builder::new().name("pc-plugin-folder".into()).spawn(move || {
        let _done = done;
        // A scan the setting has moved away from stops at its next module.
        let wanted = || {
            let load = folder_load();
            load.running && load.generation == generation
        };
        finish(&worker_folder, generation, read(&worker_folder, &wanted));
    });
    match thread {
        Ok(_) => {
            let _ = loaded.recv_timeout(crate::silent_path::WAIT);
        }
        Err(e) => {
            // No worker will replace the "loading" report. Keep the reason, and file it under no folder (the setting is
            // never empty here), so the next preference application loads the folder again.
            let report = json!({"folder": folder, "error": format!("could not start loading the folder: {e}")});
            let mut load = folder_load();
            if load.running && load.generation == generation {
                load.folder.clear();
                load.end(report);
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn load_folder_briefly(folder: String, generation: u64) {
    finish(&folder, generation, read(&folder, &|| true));
}

/// Installs what load number `generation` of `folder` read and keeps its report, unless the folder was given up or a
/// later load was started meanwhile. Plug-ins a command installed or removed meanwhile are left as they are.
fn finish(folder: &str, generation: u64, loaded: std::result::Result<Loaded, String>) {
    let mut load = folder_load();
    if load.running && load.generation == generation {
        let report = report_of(folder, loaded, &load.kept);
        load.end(report);
    }
}

/// What reading a folder gave, not yet installed.
#[cfg(not(target_arch = "wasm32"))]
type Loaded = registry::FolderModules;

#[cfg(not(target_arch = "wasm32"))]
fn read(folder: &str, wanted: &dyn Fn() -> bool) -> std::result::Result<Loaded, String> {
    registry::read_folder(std::path::Path::new(folder), wanted).map_err(|e| e.to_string())
}

/// Installs `loaded` without the plug-ins in `kept` and describes the result.
#[cfg(not(target_arch = "wasm32"))]
fn install_report(folder: &str, mut loaded: Loaded, kept: &BTreeSet<String>) -> Value {
    loaded.plugins.retain(|p| !kept.contains(p.id()));
    let r = loaded.install();
    json!({"folder": folder, "loaded": r.loaded, "failed": r.failed.iter().map(|(f, e)| json!({"file": f, "error": e})).collect::<Vec<_>>()})
}

#[cfg(target_arch = "wasm32")]
type Loaded = std::convert::Infallible;

#[cfg(target_arch = "wasm32")]
fn read(_: &str, _: &dyn Fn() -> bool) -> std::result::Result<Loaded, String> {
    Err("plug-in folders are not available on the web".into())
}

#[cfg(target_arch = "wasm32")]
fn install_report(_: &str, loaded: Loaded, _: &BTreeSet<String>) -> Value {
    match loaded {}
}

fn report_of(folder: &str, loaded: std::result::Result<Loaded, String>, kept: &BTreeSet<String>) -> Value {
    match loaded {
        Ok(loaded) => install_report(folder, loaded, kept),
        Err(e) => json!({"folder": folder, "error": e}),
    }
}

fn reload(s: &mut Session, p: &Value) -> Result<Value> {
    let folder = match p.get("path") {
        Some(v) => v.as_str().filter(|f| !f.trim().is_empty()).ok_or_else(|| bad("plugin.reload", "`path` must be a folder"))?.trim().to_string(),
        None => s.prefs().plug_ins.additional_plugins_folder.trim().to_string(),
    };
    if folder.is_empty() {
        return Err(bad("plugin.reload", "no folder: pass `path` or set Preferences › Plug-ins › Additional Plug-ins Folder"));
    }
    let loaded = read(&folder, &|| true).map_err(EngineError::Other)?;
    // Under the lock, and as a new load: one still running for the preference folder must not install over this one.
    let mut load = folder_load();
    load.begin(&folder);
    let report = install_report(&folder, loaded, &BTreeSet::new());
    load.end(report.clone());
    Ok(report)
}

/// The plug-in command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "plugin.list",
            label: "List Plug-ins",
            menu: &[],
            shortcut: None,
            params: "{}",
            enabled: always,
            run: |_, _| {
                let folder = folder_load().report.clone();
                Ok(json!({"plugins": registry::list().iter().map(|p| describe(p)).collect::<Vec<_>>(), "folder": folder}))
            },
            journal: false,
        },
        CommandSpec {
            id: "plugin.install",
            label: "Install Plug-in…",
            menu: &["Filter", "Plug-ins"],
            shortcut: None,
            params: r##"{"path":text,"data":json,"replace":bool=true} (path: a .wasm file, native only; data: the module as base64)"##,
            enabled: always,
            run: install,
            journal: false,
        },
        CommandSpec {
            id: "plugin.remove",
            label: "Remove Plug-in",
            menu: &[],
            shortcut: None,
            params: r##"{"id":text}"##,
            enabled: always,
            run: |_, p| {
                let id = p.get("id").and_then(Value::as_str).ok_or_else(|| bad("plugin.remove", "missing `id`"))?;
                await_plugin(id, &crate::jobs::JobCtx::new())?;
                let Some(existing) = registry::get(id) else {
                    return Err(err(photocraft_plugins::Error::NotFound(id.into())));
                };
                unpersist_plugin(id, existing.source())?;
                let mut load = folder_load();
                load.keep(id);
                registry::remove(id);
                Ok(json!({"removed": id}))
            },
            journal: false,
        },
        CommandSpec {
            id: "plugin.reload",
            label: "Reload Plug-ins",
            menu: &[],
            shortcut: None,
            params: r##"{"path":text} (a folder of .wasm plug-ins; default: the Plug-ins preference folder)"##,
            enabled: always,
            run: reload,
            journal: false,
        },
        CommandSpec {
            id: RUN,
            label: "Run Plug-in",
            menu: &[],
            shortcut: None,
            params: r##"{"id":text,"params":json} (plug-in parameters under "params" or at the top level; see plugin.list)"##,
            enabled: crate::filters::has_filterable_layer,
            run,
            journal: true,
        },
    ]
}

#[cfg(test)]
#[path = "plugin_cmds/tests.rs"]
mod tests;
