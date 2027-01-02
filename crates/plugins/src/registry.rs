//! The process-wide set of installed plug-ins.
//!
//! Plug-ins are installed per process (as in Photoshop), not per document: smart filters and
//! filter previews (which run on scratch sessions) must find the same plug-ins.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

#[cfg(not(target_arch = "wasm32"))]
use crate::Error;
use crate::{Limits, Plugin, Result};

static PLUGINS: RwLock<BTreeMap<String, Arc<Plugin>>> = RwLock::new(BTreeMap::new());
static REVISION: AtomicU64 = AtomicU64::new(0);

fn bump() {
    REVISION.fetch_add(1, Ordering::Relaxed);
}

/// Installs `plugin`, replacing one with the same id.
pub fn install(plugin: Plugin) -> Arc<Plugin> {
    let p = Arc::new(plugin);
    PLUGINS.write().unwrap_or_else(|e| e.into_inner()).insert(p.id().to_string(), p.clone());
    bump();
    p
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

/// Uninstalls `id`; false if it wasn't installed.
pub fn remove(id: &str) -> bool {
    let gone = PLUGINS.write().unwrap_or_else(|e| e.into_inner()).remove(id).is_some();
    if gone {
        bump();
    }
    gone
}

/// Changes whenever a plug-in is installed or removed (for caches such as menus).
pub fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

/// Opens `path` for reading without waiting on a FIFO or device that has no writer. Only
/// `load_file` calls it, and that is not built for wasm32.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn open_regular(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    // O_NONBLOCK: opening a writer-less FIFO read-only returns at once; the caller then sees it
    // is not a regular file. Regular files ignore the flag.
    std::fs::OpenOptions::new().read(true).custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32).open(path)
}

#[cfg(all(not(unix), not(target_arch = "wasm32")))]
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
    /// `(file, error)` for each `.wasm` that failed to load.
    pub failed: Vec<(String, String)>,
}

/// The modules [`read_folder`] loaded, not yet installed.
#[cfg(not(target_arch = "wasm32"))]
pub struct FolderModules {
    /// The plug-ins, in file-name order.
    pub plugins: Vec<Plugin>,
    /// `(file, error)` for each `.wasm` that failed to load.
    pub failed: Vec<(String, String)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl FolderModules {
    /// Installs the plug-ins, in order, and reports what happened.
    pub fn install(self) -> FolderReport {
        FolderReport { loaded: self.plugins.into_iter().map(|p| install(p).id().to_string()).collect(), failed: self.failed }
    }
}

/// Loads every `*.wasm` directly in `dir` (not recursive), in file-name order, without installing
/// them: the caller decides, with [`FolderModules::install`], whether the folder is still wanted.
/// A bad module is reported and skipped; the others still load. `wanted` is asked before each
/// module: once it says no, the rest are left unread.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_folder(dir: &std::path::Path, wanted: &dyn Fn() -> bool) -> Result<FolderModules> {
    let rd = std::fs::read_dir(dir).map_err(|e| Error::Io(format!("{}: {e}", dir.display())))?;
    let mut files: Vec<std::path::PathBuf> =
        rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wasm"))).collect();
    files.sort();
    files.truncate(1000);
    let mut modules = FolderModules { plugins: Vec::new(), failed: Vec::new() };
    for f in files {
        if !wanted() {
            break;
        }
        match load_file(&f, Limits::default()) {
            Ok(p) => modules.plugins.push(p),
            Err(e) => modules.failed.push((f.display().to_string(), e.to_string())),
        }
    }
    Ok(modules)
}

/// Installs every `*.wasm` directly in `dir` (not recursive), in file-name order. A bad module is
/// reported and skipped; the others still load.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_folder(dir: &std::path::Path) -> Result<FolderReport> {
    read_folder(dir, &|| true).map(FolderModules::install)
}
