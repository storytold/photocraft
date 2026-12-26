//! The process-wide set of installed plug-ins.
//!
//! Plug-ins are installed per process (as in Photoshop), not per document: smart filters and
//! filter previews (which run on scratch sessions) must find the same plug-ins.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use crate::Error;
use crate::{Limits, Plugin, Result};

static PLUGINS: RwLock<BTreeMap<String, Arc<Plugin>>> = RwLock::new(BTreeMap::new());
static REVISION: AtomicU64 = AtomicU64::new(0);

fn bump() {
    REVISION.fetch_add(1, Ordering::Relaxed);
}

/// Installs `plugin`, replacing one with the same id. Returns the new plug-in and the old one, if
/// any. The replacement and revision bump happen under one registry write lock.
pub fn install_replacing(plugin: Plugin) -> (Arc<Plugin>, Option<Arc<Plugin>>) {
    let p = Arc::new(plugin);
    let previous = {
        let mut guard = PLUGINS.write().unwrap_or_else(|e| e.into_inner());
        let previous = guard.insert(p.id().to_string(), p.clone());
        bump();
        previous
    };
    (p, previous)
}

/// Installs `plugin`, replacing one with the same id.
pub fn install(plugin: Plugin) -> Arc<Plugin> {
    install_replacing(plugin).0
}

/// Atomically installs `plugin` under the registry write lock. `before` sees the previous entry and
/// can reject the install or persist the module; `after` sees the new and previous entries and can
/// retire the old panel instance. Both callbacks run while the registry write lock is held, so
/// persistence, replacement and panel retirement are one observable operation.
///
/// Lock order is registry then panels. Neither callback may call registry functions that take the
/// registry lock, because it is already held.
pub fn try_install_under_lock<E>(
    plugin: Plugin,
    before: impl FnOnce(Option<&Arc<Plugin>>) -> std::result::Result<(), E>,
    after: impl FnOnce(&Arc<Plugin>, Option<&Arc<Plugin>>),
) -> std::result::Result<Arc<Plugin>, E> {
    let p = Arc::new(plugin);
    let mut guard = PLUGINS.write().unwrap_or_else(|e| e.into_inner());
    before(guard.get(p.id()))?;
    let previous = guard.insert(p.id().to_string(), p.clone());
    bump();
    after(&p, previous.as_ref());
    drop(guard);
    Ok(p)
}

/// Loads `bytes` with the default limits and installs the plug-in.
pub fn install_bytes(bytes: &[u8]) -> Result<Arc<Plugin>> {
    Ok(install(Plugin::load(bytes, Limits::default())?))
}

pub fn get(id: &str) -> Option<Arc<Plugin>> {
    PLUGINS.read().unwrap_or_else(|e| e.into_inner()).get(id).cloned()
}

/// Installed plug-ins, sorted by id.
pub fn list() -> Vec<Arc<Plugin>> {
    PLUGINS.read().unwrap_or_else(|e| e.into_inner()).values().cloned().collect()
}

/// Uninstalls `id`, returning the removed plug-in; `None` if it wasn't installed.
pub fn remove_replacing(id: &str) -> Option<Arc<Plugin>> {
    let mut guard = PLUGINS.write().unwrap_or_else(|e| e.into_inner());
    let removed = guard.remove(id);
    if removed.is_some() {
        bump();
    }
    removed
}

/// Uninstalls `id`; false if it wasn't installed.
pub fn remove(id: &str) -> bool {
    remove_replacing(id).is_some()
}

/// Atomically removes `id` under the registry write lock. `before` sees the installed plug-in and can
/// reject or unpersist it; `after` runs once the entry is gone. Returns whether an entry was present.
///
/// Lock order is registry then panels. Neither callback may call registry functions that take the
/// registry lock, because it is already held.
pub fn try_remove_under_lock<E>(
    id: &str,
    before: impl FnOnce(&Arc<Plugin>) -> std::result::Result<(), E>,
    after: impl FnOnce(&Arc<Plugin>),
) -> std::result::Result<bool, E> {
    let mut guard = PLUGINS.write().unwrap_or_else(|e| e.into_inner());
    let Some(removed) = guard.get(id).cloned() else {
        return Ok(false);
    };
    before(&removed)?;
    guard.remove(id);
    bump();
    after(&removed);
    drop(guard);
    Ok(true)
}

/// Changes whenever a plug-in is installed or removed (for caches such as menus).
pub fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

/// Opens `path` for reading without waiting on a FIFO or device that has no writer.
#[cfg(unix)]
fn open_regular(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    // O_NONBLOCK: opening a writer-less FIFO read-only returns at once; the caller then sees it
    // is not a regular file. Regular files ignore the flag.
    std::fs::OpenOptions::new().read(true).custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32).open(path)
}

#[cfg(not(unix))]
fn open_regular(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

/// Reads a `.wasm` file (refusing anything that isn't a regular file or exceeds the module limit)
/// and loads it, returning both the validated plug-in and the exact bytes read.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_file_bytes(path: &std::path::Path, limits: Limits) -> Result<(Plugin, Vec<u8>)> {
    use std::io::Read;
    // Open first, without blocking on a FIFO, and judge the file that was opened: a name checked
    // and then opened again can be swapped for a special file in between.
    let f = open_regular(path).map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
    let meta = f.metadata().map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
    if !meta.is_file() {
        return Err(Error::Io(format!("{} is not a file", path.display())));
    }
    if meta.len() > limits.max_module_bytes as u64 {
        return Err(Error::Module(format!("{} is {} bytes (limit {})", path.display(), meta.len(), limits.max_module_bytes)));
    }
    let mut bytes = Vec::new();
    f.take(limits.max_module_bytes as u64 + 1).read_to_end(&mut bytes).map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
    let plugin = Plugin::load(&bytes, limits)?.with_source(path.display().to_string());
    Ok((plugin, bytes))
}

/// Reads a `.wasm` file (refusing anything that isn't a regular file or exceeds the module limit)
/// and loads it.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_file(path: &std::path::Path, limits: Limits) -> Result<Plugin> {
    load_file_bytes(path, limits).map(|(plugin, _)| plugin)
}

/// What [`load_folder`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderReport {
    /// Ids of the plug-ins installed.
    pub loaded: Vec<String>,
    /// Ids whose module bytes changed and whose old panel instance was therefore retired.
    pub replaced: Vec<String>,
    /// `(file, error)` for each `.wasm` that failed to load.
    pub failed: Vec<(String, String)>,
}

/// Installs every `*.wasm` directly in `dir` (not recursive), in file-name order. A bad module is
/// reported and skipped; the others still load.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_folder(dir: &std::path::Path) -> Result<FolderReport> {
    load_folder_with(dir, |_| {})
}

/// Like [`load_folder`], and invokes `on_changed(id)` for every installed plug-in whose module
/// fingerprint differs from the previous entry (or is new). Each replacement and callback run while
/// the registry write lock is held, so retiring that plug-in's panel is atomic with its replacement.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_folder_with(dir: &std::path::Path, mut on_changed: impl FnMut(&str)) -> Result<FolderReport> {
    let rd = std::fs::read_dir(dir).map_err(|e| Error::Io(format!("{}: {e}", dir.display())))?;
    let mut files: Vec<std::path::PathBuf> =
        rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wasm"))).collect();
    files.sort();
    files.truncate(1000);
    let mut report = FolderReport::default();
    let mut loaded = Vec::new();
    for f in files {
        match load_file(&f, Limits::default()) {
            Ok(p) => loaded.push(p),
            Err(e) => report.failed.push((f.display().to_string(), e.to_string())),
        }
    }
    for plugin in loaded {
        let id = plugin.id().to_string();
        let next = Arc::new(plugin);
        let mut guard = PLUGINS.write().unwrap_or_else(|e| e.into_inner());
        let changed = guard.get(&id).is_none_or(|old| old.fingerprint() != next.fingerprint());
        guard.insert(id.clone(), next);
        bump();
        if changed {
            on_changed(&id);
            report.replaced.push(id.clone());
        }
        drop(guard);
        report.loaded.push(id);
    }
    Ok(report)
}

#[cfg(target_arch = "wasm32")]
pub fn load_folder_with(_dir: &std::path::Path, _on_changed: impl FnMut(&str)) -> Result<FolderReport> {
    Err(Error::Io("plug-in folders are not available on the web".into()))
}
