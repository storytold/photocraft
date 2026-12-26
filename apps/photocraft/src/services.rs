//! Native platform services: filesystem, codecs, clipboard, crash recovery, the settings store and
//! the file panels.

use photocraft_doc::Document;
use photocraft_format::RecoveryStore;
use photocraft_ui_egui::{Recoverable, Services};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use clipboard_reads::{Answer, Request};
use craft::platform::clipboard::{Clipboard, ClipboardError, ClipboardLimits, SVG, SystemClipboard};

// Built everywhere so it is tested everywhere; only Linux and the BSDs read through its worker.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
mod clipboard_reads;
#[cfg(test)]
mod recovery_tests;
mod type_clipboard;
#[cfg(any(target_os = "windows", test))]
mod windows_dib;

/// Runs `future` to completion on this thread, sleeping until it is woken.
pub(crate) fn block_on<T>(future: impl Future<Output = T>) -> T {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::task::Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let std::task::Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
        // Spurious wake-ups just poll again.
        std::thread::park();
    }
}

/// Per-user settings directory: `PHOTOCRAFT_CONFIG_DIR`, else `<exe dir>/PhotoCraftData` in
/// portable mode, else the platform convention. Everything the app persists lives under it
/// except, on Windows and Linux, crash-recovery autosaves; see [`crate::app_dirs`].
pub fn config_dir() -> Option<PathBuf> {
    crate::app_dirs::config_dir()
}

/// The preferences store in [`config_dir`] (in memory when there is none), importing the older
/// `preferences.json` on the first run (`photocraft_engine::prefs::store_options`).
pub fn settings_store() -> (craft::settings::SettingsStore<photocraft_engine::prefs::SavedPrefs>, craft::settings::LoadReport) {
    craft::settings::SettingsStore::open_with(photocraft_engine::prefs::store_options(config_dir().as_deref()))
}

/// The preferences [`settings_store`] would load, read without opening it: the launch reads
/// before the window opens.
pub fn saved_prefs() -> photocraft_engine::prefs::SavedPrefs {
    photocraft_engine::prefs::read_saved(config_dir().as_deref())
}

fn gpu_memo_file() -> Option<PathBuf> {
    config_dir().map(|d| d.join("gpu-compositor.json"))
}

fn load_gpu_memo_text() -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(gpu_memo_file()?).ok()?;
    let cap = photocraft_ui_egui::gpu_memo::MAX_GPU_MEMO_BYTES;
    let mut bytes = Vec::new();
    file.take((cap + 1) as u64).read_to_end(&mut bytes).ok()?;
    if bytes.len() > cap {
        log::info!("ignoring oversized GPU compositor memo");
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn shader_compiler_identity() -> String {
    #[cfg(target_os = "windows")]
    {
        let exe = std::env::current_exe().ok();
        let exe_dir = exe.as_deref().and_then(Path::parent);
        match crate::gpu_startup::dx12_compiler(std::env::var("WGPU_DX12_COMPILER").ok().as_deref(), exe_dir) {
            eframe::wgpu::Dx12Compiler::Fxc => "fxc".into(),
            eframe::wgpu::Dx12Compiler::DynamicDxc { dxc_path } => format!("dxc:{dxc_path}"),
            eframe::wgpu::Dx12Compiler::StaticDxc => "static-dxc".into(),
            eframe::wgpu::Dx12Compiler::Auto => "auto".into(),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        String::new()
    }
}

/// The brush preset store (one file per preset group plus tip bitmaps; see
/// `photocraft_engine::preset_store`).
pub fn presets_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("Presets"))
}

/// Crash-recovery autosaves: under the settings directory, except where that is synced with the
/// settings: the Windows roaming profile and the Linux config folder (see
/// [`crate::app_dirs::resolve_recovery`]).
fn recovery_dir() -> Option<PathBuf> {
    crate::app_dirs::recovery_dir()
}

/// Write `bytes` crash-safely (temp file beside the target, fsync, rename, directory fsync; see
/// [`photocraft_format::atomic`]). Save, Save As, overwriting exports and preferences use this so
/// a failed or interrupted write never destroys the old file.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    photocraft_format::atomic_write(path, bytes).map_err(|e| e.to_string())
}

/// [`write_atomic`] for an encoded save, reporting the fraction written (a background save's
/// progress, #3389). A PSD/PSB is serialized straight into the temporary file, so the whole file
/// is never held in memory next to its model (#6607).
fn write_encoded_atomic(path: &Path, encoded: &photocraft_io::Encoded, progress: &dyn Fn(f32)) -> Result<(), String> {
    match encoded {
        photocraft_io::Encoded::Bytes(bytes) => photocraft_format::atomic_write_progress(path, bytes, progress),
        photocraft_io::Encoded::Psd(_) => {
            // Only the progress bar's scale: a model whose length can't be worked out fails the
            // write the same way, through the atomic write's "not changed" error.
            let len = encoded.encoded_len().unwrap_or(0);
            photocraft_format::atomic_write_stream_progress(path, len, progress, &mut |w| encoded.write_to(w))
        }
    }
    .map_err(|e| e.to_string())
}

/// Whether `a` and `b` reach the same file: the same device and inode on Unix, the same final path
/// on Windows (where it holds the name's letter case as stored). False when either can't be read.
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }
}

/// Whether `a` and `b` name one entry in one folder: `same_file` finds they reach the same file
/// in the same folder, and the folder doesn't list both names. Another spelling of a name on a
/// file system that ignores letter case is the same entry; a hard link is another entry, which a
/// save replaces while the first name keeps the old file. False when the folder can't be read.
fn same_entry(a: &Path, b: &Path, same_file: impl Fn(&Path, &Path) -> bool) -> bool {
    let folder = |p: &Path| p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
    if !same_file(a, b) || !same_file(&folder(a), &folder(b)) {
        return false;
    }
    let (Some(x), Some(y)) = (a.file_name(), b.file_name()) else { return false };
    if x == y {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(folder(a)) else { return false };
    let listed: Vec<_> = entries.filter_map(|e| e.ok().map(|e| e.file_name())).collect();
    !(listed.iter().any(|n| n == x) && listed.iter().any(|n| n == y))
}

fn export_options(settings: &photocraft_ui_egui::ExportSettings) -> photocraft_io::ExportOptions {
    settings.io_options()
}

/// The share of a save's progress bar that encoding fills; writing the file fills the rest. A
/// 24 MP, 5-layer PSD (572 MB) takes about 3 s to encode and 0.5 s or more to write and flush.
const ENCODE_SHARE: f32 = 0.85;

/// A save on a worker thread (`Services::save_file` and `Services::automation_save`, #2017):
/// encode, then write through `write` (a PSD/PSB is serialized as it is written). Cancelling
/// while encoding leaves the target untouched; once writing starts the save can't be cancelled. The encoder's progress fills the first
/// [`ENCODE_SHARE`] of the job's progress, so the status bar and tab read "Saving NN%" (#3389).
fn save_through(
    doc: &Document,
    path: &str,
    settings: &photocraft_ui_egui::ExportSettings,
    ctl: &photocraft_ui_egui::jobs_ui::SaveCtl,
    write: impl Fn(&str, &photocraft_io::Encoded, &dyn Fn(f32)) -> photocraft_engine::Result<()>,
) -> photocraft_engine::Result<Vec<String>> {
    use photocraft_engine::EngineError;
    ctl.progress(0.0, "Encoding");
    let opts = export_options(settings);
    let cancelled = || ctl.check().is_err();
    let progress = |f: f32| ctl.progress(f * ENCODE_SHARE, "");
    let interrupt = photocraft_raster::Interrupt::new(&cancelled, &progress);
    let r = crate::crash_guard::guard("Save", || Ok(photocraft_io::encode_with(doc, path, &opts, &interrupt))).map_err(EngineError::Other)?;
    let r = r.map_err(|error| match error {
        photocraft_io::IoError::Unsupported(_) | photocraft_io::IoError::UnknownFormat(_) => {
            photocraft_automation::AutomationError::from(error).into_engine_error()
        }
        _ => EngineError::Other(error.to_string()),
    })?;
    ctl.commit().map_err(EngineError::Other)?;
    ctl.progress(ENCODE_SHARE, "Writing");
    // The last bit is the flush and rename after the last chunk: 100% only once they're done.
    write(path, &r.encoded, &|f| ctl.progress(ENCODE_SHARE + (0.99 - ENCODE_SHARE) * f, ""))?;
    ctl.progress(1.0, "");
    Ok(r.warnings)
}

fn save_file(
    doc: &Document,
    path: &str,
    settings: &photocraft_ui_egui::ExportSettings,
    ctl: &photocraft_ui_egui::jobs_ui::SaveCtl,
) -> Result<Vec<String>, String> {
    save_through(doc, path, settings, ctl, |p, encoded, progress| {
        write_encoded_atomic(Path::new(p), encoded, progress).map_err(photocraft_engine::EngineError::Other)
    })
    .map_err(|error| error.to_string())
}

type SharedRecovery = Rc<RefCell<Option<RecoveryStore>>>;

/// Run `f` on the recovery store (`Err` without a config directory). The service closures never
/// call each other, so the store is never borrowed twice.
fn with_store<R>(store: &SharedRecovery, f: impl FnOnce(&mut RecoveryStore) -> R) -> Result<R, String> {
    let mut slot = store.try_borrow_mut().map_err(|_| "crash recovery is busy".to_string())?;
    Ok(f(slot.as_mut().ok_or("no config directory")?))
}

/// Crash recovery: background incremental .pcraft autosaves into `dir` (`None`: no config
/// directory, so autosaves fail and nothing is recovered). Recovered documents keep their entries
/// until a newer autosave replaces them or they're saved or closed (see [`RecoveryStore`]).
fn recovery_services(dir: Option<PathBuf>) -> Services {
    let recover_dir = dir.clone();
    let store: SharedRecovery = Rc::new(RefCell::new(dir.map(RecoveryStore::new)));
    let (s1, s2, s4, s5) = (store.clone(), store.clone(), store.clone(), store.clone());
    Services {
        autosave: Some(Box::new(move |doc: &Arc<Document>, revision: u64, path: Option<&str>| {
            with_store(&s1, |s| s.autosave_checked(doc, revision, path.map(str::to_string)))?
        })),
        autosave_results: Some(Box::new(move || with_store(&s4, |s| s.take_completed()).unwrap_or_default())),
        flush_autosaves: Some(Box::new(move || with_store(&s5, RecoveryStore::flush).unwrap_or_default())),
        discard_autosave: Some(Box::new(move |id: u64| {
            let _ = with_store(&s2, |s| s.discard(id));
        })),
        recover: Some(Box::new(move || {
            let Some(dir) = recover_dir.as_ref() else { return Vec::new() };
            photocraft_format::list_recovery(dir)
                .into_iter()
                .map(|e| Recoverable {
                    key: e.info.key.clone(),
                    name: e.info.document_name.clone(),
                    path: e.info.original_path.clone(),
                    load: Box::new(move || photocraft_format::recover(&e).map_err(|e| e.to_string())),
                })
                .collect()
        })),
        adopt_autosave: Some(Box::new(move |id: u64, key: &str| {
            let _ = with_store(&store, |s| s.adopt(id, key));
        })),
        ..Default::default()
    }
}

/// The OS clipboard read and write run under the crash guard, like Open and Export (#7582): a
/// panic in arboard, or in decoding a copied file, becomes the paste's (or copy's) error and the
/// app keeps its documents.
fn guarded_clipboard_get(mut read: impl FnMut() -> Result<Option<(u32, u32, Vec<u8>)>, String> + 'static) -> photocraft_ui_egui::ClipboardGetFn {
    Box::new(move || crate::crash_guard::guard("Paste", &mut read))
}

/// SVG reads use the same recovery boundary as raster clipboard reads.
fn guarded_clipboard_svg(mut read: impl FnMut() -> Result<Option<Vec<u8>>, String> + 'static) -> photocraft_ui_egui::ClipboardGetSvgFn {
    Box::new(move || crate::crash_guard::guard("Paste", &mut read))
}

fn guarded_clipboard_text(mut read: impl FnMut() -> Result<Option<String>, String>) -> impl FnMut() -> Result<Option<String>, String> {
    move || crate::crash_guard::guard("Paste", &mut read)
}

fn guarded_clipboard_set(mut write: impl FnMut(u32, u32, &[u8]) -> Result<(), String> + 'static) -> photocraft_ui_egui::ClipboardSetFn {
    Box::new(move |w: u32, h: u32, px: &[u8]| crate::crash_guard::guard("Copy", || write(w, h, px)))
}

/// Prepare a portable raster rendition of this copy, at its source pixel scale.
fn prepare_raster_offer(width: u32, height: u32, pixels: &[u8], dpi: f32) -> Option<(Vec<u8>, Vec<u8>)> {
    use craft::objects::{Limits, bundle, model::Generator, single_image};
    // Large copies still go through the existing native bitmap path. Bound the additional
    // compression, duplication and bundle work before invoking either encoder.
    const PORTABLE_BYTES: usize = 64 << 20;
    if pixels.len() > PORTABLE_BYTES || !(1.0..=30_000.0).contains(&dpi) {
        return None;
    }
    let png = photocraft_codecs::encode_png_rgba8(width, height, pixels, &Default::default()).ok()?;
    let ppm = (f64::from(dpi) / 0.0254).round() as u32;
    let png = photocraft_codecs::raw_metadata::with_png_pixels_per_meter(&png, (ppm, ppm), PORTABLE_BYTES).ok()?;
    let payload = single_image::payload(
        Generator { app: "PhotoCraft".into(), version: env!("CARGO_PKG_VERSION").into() },
        "Clipboard Image".into(),
        png.clone(),
        [width, height],
        craft::geom::Affine::scale(72.0 / f64::from(dpi)),
    );
    let wire = bundle::encode(&payload, &Limits::DEFAULT).ok()?;
    (wire.len() as u64 <= ClipboardLimits::DEFAULT.app_bytes).then_some((png, wire))
}

/// The pixels to paste when the clipboard holds copied files rather than an image (Copy in
/// Files, Finder or Explorer puts paths on the clipboard, #338): the first file that decodes,
/// upright, as RGBA8. Files that aren't images are skipped after reading only their header.
///
/// When no file decodes, a file named like an image that couldn't be opened or read is the
/// paste's error rather than a quiet "nothing to paste" (#17999): in a Flatpak, a file outside
/// the folders the sandbox shares (such as one on a second drive) can't be opened at all.
fn image_from_files(paths: &[PathBuf]) -> Result<Option<(u32, u32, Vec<u8>)>, String> {
    image_from_files_within(paths, MAX_CLIPBOARD_IMAGE_BYTES)
}

/// [`image_from_files`], reading no file larger than `max` bytes. The copied files are anyone's:
/// only a regular file is opened (a FIFO would block the open, on the UI thread on Windows and
/// macOS), and a file over `max` is the paste's error rather than read whole (#25471).
fn image_from_files_within(paths: &[PathBuf], max: u64) -> Result<Option<(u32, u32, Vec<u8>)>, String> {
    use std::io::Read;
    let mut unreadable: Option<(PathBuf, std::io::Error)> = None;
    for path in paths {
        // text/uri-list lines end in CRLF (RFC 2483, and GTK writes them so), but arboard splits
        // on LF only, so a path copied in GNOME Files arrives with a trailing '\r'.
        let path = path.to_str().map_or_else(|| path.clone(), |s| PathBuf::from(s.trim_end_matches('\r')));
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let named_like_image = photocraft_codecs::from_extension(ext).is_some();
        // A folder named like an image opens but fails to read (EISDIR): it isn't an image, so
        // it is skipped like other non-images. A path that can't be looked up isn't a folder.
        let mut note = |error: std::io::Error| {
            if named_like_image && unreadable.is_none() && !path.is_dir() {
                unreadable = Some((path.clone(), error));
            }
        };
        // Opened once, without waiting (a FIFO opens at once instead of blocking until a
        // writer comes), and judged on that handle, so nothing swapped in after the check is
        // read: what the path leads to (links are followed, so a copied shortcut to a picture
        // pastes it) must be a regular file of a bounded size (#25471).
        let policy = |why: String| std::io::Error::new(std::io::ErrorKind::InvalidData, why);
        let too_large = || policy(format!("it is larger than {} MB", max >> 20));
        let mut file = match open_without_waiting(&path) {
            Ok(file) => file,
            Err(error) => {
                note(error);
                continue;
            }
        };
        match file.metadata() {
            Ok(meta) if meta.is_dir() => continue,
            Ok(meta) if !meta.is_file() => {
                note(policy("it is not a regular file".into()));
                continue;
            }
            Ok(meta) if meta.len() > max => {
                note(too_large());
                continue;
            }
            Ok(_) => {}
            Err(error) => {
                note(error);
                continue;
            }
        }
        let mut head = Vec::with_capacity(256);
        if let Err(error) = (&file).take(256).read_to_end(&mut head) {
            note(error);
            continue;
        }
        // TGA has no magic number and is only guessed from the header, so trust the extension
        // too before reading what may be a large non-image file.
        match photocraft_codecs::detect(&head) {
            None => continue,
            Some(photocraft_codecs::Format::Tga) if photocraft_codecs::from_extension(ext) != Some(photocraft_codecs::Format::Tga) => continue,
            Some(_) => {}
        }
        // Bounded again as it is read: the file may have grown since it was measured.
        let mut bytes = Vec::new();
        match std::io::Seek::rewind(&mut file).and_then(|()| (&file).take(max + 1).read_to_end(&mut bytes)) {
            Ok(_) if bytes.len() as u64 > max => {
                note(too_large());
                continue;
            }
            Ok(_) => {}
            Err(error) => {
                note(error);
                continue;
            }
        }
        if let Ok(img) = photocraft_codecs::decode(&bytes) {
            return Ok(Some((img.width(), img.height(), img.to_rgba8())));
        }
    }
    match unreadable {
        Some((path, error)) => Err(unreadable_file_message(&path, &error, std::env::var("FLATPAK_ID").ok().as_deref())),
        None => Ok(None),
    }
}

/// Open a copied file for reading without waiting: on Unix with `O_NONBLOCK`, so a FIFO opens at
/// once (and is then refused as not a regular file) instead of blocking until a writer comes.
/// Links are followed. A regular file reads the same either way.
fn open_without_waiting(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    }
    options.open(path)
}

/// The paste's error for a copied image file that couldn't be read. Inside a Flatpak
/// (`flatpak_id` is `FLATPAK_ID`), a file outside the shared folders reads as missing, so the
/// message says how to reach it: File › Open goes through the file-chooser portal, and an
/// override shares the file's folder for good.
fn unreadable_file_message(path: &std::path::Path, error: &std::io::Error, flatpak_id: Option<&str>) -> String {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
    let message = format!("Can't read {name}: {error}");
    // A file refused for what it is (not a regular file, too large) isn't a matter of access:
    // sharing its folder with the Flatpak wouldn't change that.
    if error.kind() == std::io::ErrorKind::InvalidData {
        return message;
    }
    let Some(app_id) = flatpak_id.filter(|id| !id.is_empty()) else { return message };
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(path);
    format!(
        "{message}. PhotoCraft runs as a Flatpak and can only read files in folders it has access to: open the file with File › Open, or share its folder with `flatpak override --user --filesystem={} {app_id}`, then restart PhotoCraft and paste again.",
        shell_literal(&flatpak_filesystem_path(&folder.display().to_string()))
    )
}

/// `path` as the PATH part of Flatpak's `--filesystem=PATH[:MODE]`: its parser ends the path at
/// an unescaped `:` (a folder named `photos:ro` would share `photos` read-only) and takes a
/// backslash as an escape, so both get a backslash.
fn flatpak_filesystem_path(path: &str) -> String {
    path.replace('\\', r"\\").replace(':', r"\:")
}

/// `text` as one literal POSIX shell word: single-quoted, so `$`, backquotes and spaces stay as
/// they are, with each `'` closed, escaped and reopened.
fn shell_literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[cfg(windows)]
mod corel_clipboard;

/// Whether the X11 clipboard advertises `text/uri-list`, or `None` when arboard uses Wayland,
/// with no owner, or when the owner doesn't answer `TARGETS`. Asking an image-only owner for the file list can
/// start an INCR transfer that arboard abandons, leaving the owner waiting and the following
/// image read unable to start (#10231), so the caller skips that request unless the target list
/// says files may be there.
///
/// x11rb's X11 reply waits are blocking, so the probe runs on its own thread; the paste waits
/// at most 250 ms for an answer and leaves a stuck X server to that thread.
#[cfg(target_os = "linux")]
fn x11_clipboard_has_uri_list() -> Option<bool> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_millis(250);
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("x11-clipboard-targets".into())
        .spawn(move || {
            let _ = sender.send(x11_clipboard_has_uri_list_blocking(deadline));
        })
        .ok()?;
    let result = receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok().flatten();
    log::debug!("X11 clipboard target probe: text/uri-list = {result:?}");
    result
}

/// The target list reply mapping: only a complete 32-bit atom list says what the clipboard
/// offers. A truncated list or a reply of another type leaves the answer unknown.
#[cfg(target_os = "linux")]
fn x11_target_list_offers_uri_list(reply_type: u32, format: u8, bytes_after: u32, atoms: impl IntoIterator<Item = u32>, uri_list: u32) -> Option<bool> {
    if bytes_after != 0 || reply_type != u32::from(x11rb::protocol::xproto::AtomEnum::ATOM) || format != 32 {
        return None;
    }
    Some(atoms.into_iter().any(|atom| atom == uri_list))
}

#[cfg(target_os = "linux")]
fn x11_clipboard_has_uri_list_blocking(deadline: std::time::Instant) -> Option<bool> {
    use std::time::{Duration, Instant};
    use x11rb::connection::Connection as _;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, WindowClass};

    // arboard tries its Wayland backend only when this same check succeeds, and falls back to
    // X11 when it doesn't, so the X11 target check still applies in that fallback case.
    if std::env::var_os("WAYLAND_DISPLAY").is_some() && wl_clipboard_rs::utils::is_primary_selection_supported().is_ok() {
        return None;
    }
    let (conn, screen_num) = x11rb::connect(None).ok()?;
    let screen = conn.setup().roots.get(screen_num)?;
    let intern = |name: &[u8]| conn.intern_atom(false, name).ok()?.reply().ok().map(|r| r.atom);
    let clipboard = intern(b"CLIPBOARD")?;
    let targets = intern(b"TARGETS")?;
    let uri_list = intern(b"text/uri-list")?;
    let property = intern(b"PHOTOCRAFT_CLIPBOARD_TARGETS")?;
    if conn.get_selection_owner(clipboard).ok()?.reply().ok()?.owner == x11rb::NONE {
        return None;
    }
    let window = conn.generate_id().ok()?;
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        window,
        screen.root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )
    .ok()?;
    conn.convert_selection(window, clipboard, targets, property, x11rb::CURRENT_TIME).ok()?;
    conn.flush().ok()?;
    // The paste is waiting on this, so give a slow owner a moment and fall back to the old
    // file-list-first read rather than delaying it for long.
    while Instant::now() < deadline {
        let Some(event) = conn.poll_for_event().ok()? else {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        };
        let Event::SelectionNotify(event) = event else { continue };
        if event.requestor != window || event.selection != clipboard || event.target != targets {
            continue;
        }
        if event.property == x11rb::NONE {
            return None;
        }
        let reply = conn.get_property(true, window, event.property, AtomEnum::ATOM, 0, 1024).ok()?.reply().ok()?;
        let (reply_type, format, bytes_after) = (reply.type_, reply.format, reply.bytes_after);
        let atoms = reply.value32()?;
        return x11_target_list_offers_uri_list(reply_type, format, bytes_after, atoms, uri_list);
    }
    None
}

/// Whether asking for a file list is worth a request. `None` means the target list couldn't be
/// read (Wayland, no owner, or a slow X11 owner), where the old file-list-first read stays.
fn should_read_file_list(offers_uri_list: Option<bool>) -> bool {
    offers_uri_list != Some(false)
}

/// The copied files as [`clipboard_image`] takes them, asking the OS only when the advertised
/// targets allow it.
#[cfg(test)]
fn read_file_list(offers_uri_list: Option<bool>, read: impl FnOnce() -> Result<Vec<PathBuf>, arboard::Error>) -> Result<Option<Vec<PathBuf>>, String> {
    if should_read_file_list(offers_uri_list) { clipboard_read(read()) } else { Ok(None) }
}

/// Largest clipboard image payload read (1 GiB, a 16K × 16K RGBA BMP), on Wayland and from a
/// copied file, so no real screenshot is turned away, while a broken or hostile source can't make
/// us allocate without end.
const MAX_CLIPBOARD_IMAGE_BYTES: u64 = 4 * 16384 * 16384;

/// The clipboard image arboard can't read on Wayland (#2546): arboard 3.6 asks for `image/png`
/// only, so a screenshot tool or clipboard manager that offers just `image/jpeg`, `image/bmp` or
/// `image/webp` pasted nothing. Reads the other `image/*` types through the same data-control
/// protocol arboard uses, and decodes them with our own codecs. `None` off Wayland.
#[cfg(target_os = "linux")]
fn wayland_clipboard_image() -> Option<(u32, u32, Vec<u8>)> {
    use std::io::Read;
    use wl_clipboard_rs::paste::{ClipboardType, MimeType, Seat, get_contents, get_mime_types_ordered};
    let offers = get_mime_types_ordered(ClipboardType::Regular, Seat::Unspecified).ok()?;
    image_from_offers(&offers, |mime| {
        let (pipe, _) = get_contents(ClipboardType::Regular, Seat::Unspecified, MimeType::Specific(mime)).ok()?;
        let mut bytes = Vec::new();
        pipe.take(MAX_CLIPBOARD_IMAGE_BYTES + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 <= MAX_CLIPBOARD_IMAGE_BYTES).then_some(bytes)
    })
}

/// The first clipboard offer, in the source's order, that `fetch` returns as a decodable image,
/// upright as RGBA8. SVG and text offers are left for their own readers.
#[cfg(any(target_os = "linux", test))]
fn image_from_offers(offers: &[String], mut fetch: impl FnMut(&str) -> Option<Vec<u8>>) -> Option<(u32, u32, Vec<u8>)> {
    offers.iter().filter(|mime| mime.starts_with("image/") && !mime.eq_ignore_ascii_case(SVG)).find_map(|mime| {
        let bytes = fetch(mime)?;
        // TGA has no magic number (see `image_from_files`), so trust it only when the type says so.
        if photocraft_codecs::detect(&bytes)? == photocraft_codecs::Format::Tga && !mime.contains("tga") {
            return None;
        }
        let img = photocraft_codecs::decode(&bytes).ok()?;
        Some((img.width(), img.height(), img.to_rgba8()))
    })
}

/// Largest SVG markup a paste reads from clipboard text (128 MiB, the size an `.svgz` may inflate
/// to).
const MAX_CLIPBOARD_SVG_BYTES: u64 = photocraft_io::svg::MAX_INFLATED_BYTES;
const MAX_VECTOR_CLIPBOARD_SVG_BYTES: u64 = 16 << 20;
const SVG_CLIPBOARD_TOO_LARGE: &str = "SVG clipboard data exceeds the 16 MiB limit";

/// Rasterize clipboard SVG within the SVG import's size and pixel limits.
fn image_from_svg_text(text: &str) -> Option<(u32, u32, Vec<u8>)> {
    if text.len() as u64 > MAX_CLIPBOARD_SVG_BYTES || !text.trim_start_matches('\u{feff}').trim_start().starts_with('<') {
        return None;
    }
    crate::crash_guard::guard("Paste", || photocraft_io::svg::rasterize_rgba8(text.as_bytes()).map_err(|e| e.to_string())).ok()
}

/// What a paste reads from the OS clipboard, in this order: the first copied file that is an
/// image (Finder also puts the file's icon on the clipboard as an image, which would otherwise
/// paste instead of the file), the clipboard's image, then a drawing copied as SVG markup. Each
/// read runs only when the ones before it found nothing. A read that fails, such as one of a busy
/// clipboard or of a copied image file the app can't open, returns its error, and the reads after
/// it don't run.
fn clipboard_image<C>(
    clipboard: &mut C,
    files: impl FnOnce(&mut C) -> Result<Option<Vec<PathBuf>>, String>,
    image: impl FnOnce(&mut C) -> Result<Option<(u32, u32, Vec<u8>)>, String>,
    svg_image: impl FnOnce(&mut C) -> Result<Option<(u32, u32, Vec<u8>)>, String>,
) -> Result<Option<(u32, u32, Vec<u8>)>, String> {
    if let Some(paths) = files(clipboard)?
        && let Some(img) = image_from_files(&paths)?
    {
        return Ok(Some(img));
    }
    if let Some(img) = image(clipboard)? {
        return Ok(Some(img));
    }
    svg_image(clipboard)
}

/// arboard's X11 backend reports this when the clipboard owner answers a request for a format
/// it doesn't offer with the type of the content it does hold. xclip, and the Qt owners behind
/// flameshot, do this for image clipboards (#10231), so the read means "format not offered"
/// rather than a failure: the next format is tried.
const X11_WRONG_PROPERTY_TYPE: &str = "incorrect type received from clipboard";

/// Whether `error` only says the clipboard has nothing in the format that was asked for.
fn no_clipboard_content(error: &arboard::Error) -> bool {
    match error {
        arboard::Error::ContentNotAvailable => true,
        arboard::Error::Unknown { description } => description == X11_WRONG_PROPERTY_TYPE,
        _ => false,
    }
}

/// One OS clipboard read as [`clipboard_image`] takes it: no content in the format asked for is
/// `None`, and any other failure, such as a busy clipboard or a broken pipe on Wayland, is the
/// read's error.
fn clipboard_read<T>(read: Result<T, arboard::Error>) -> Result<Option<T>, String> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(error) if no_clipboard_content(&error) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(target_os = "windows")]
fn packed_windows_bitmap() -> Option<(u32, u32, Vec<u8>)> {
    use clipboard_win::{Clipboard, formats::CF_DIBV5, raw};
    use windows_dib::{HEADER_BYTES, PackedBgra};

    if !clipboard_win::is_format_avail(CF_DIBV5) {
        return None;
    }
    let clipboard = Clipboard::new().ok()?;
    let length = raw::size(CF_DIBV5)?.get();
    let mut header = [0; HEADER_BYTES];
    if raw::get(CF_DIBV5, &mut header).ok()? != HEADER_BYTES {
        return None;
    }
    let layout = PackedBgra::from_header(&header, length)?;
    let logical_len = layout.byte_len();
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(logical_len).ok()?;
    bytes.resize(logical_len, 0);
    if raw::get(CF_DIBV5, &mut bytes).ok()? != logical_len {
        return None;
    }
    drop(clipboard);
    layout.decode(bytes)
}

/// Clipboard text as [`clipboard_image`] takes it: like [`clipboard_read`], except that text that
/// isn't UTF-8 is `None`, like other text that isn't SVG markup.
fn clipboard_text(read: Result<String, arboard::Error>) -> Result<Option<String>, String> {
    match read {
        Err(arboard::Error::ConversionFailure) => Ok(None),
        read => clipboard_read(read),
    }
}

/// Keep SVG source for Paste As without accepting an unbounded clipboard string as a new copy.
fn svg_clipboard_source(text: Option<String>) -> Result<Option<Vec<u8>>, String> {
    text.map(String::into_bytes).map_or(Ok(None), checked_clipboard_svg)
}

fn checked_clipboard_svg(bytes: Vec<u8>) -> Result<Option<Vec<u8>>, String> {
    if !photocraft_io::svg::is_svg(&bytes) {
        return Ok(None);
    }
    bounded_clipboard_svg(bytes).map(Some)
}

fn bounded_clipboard_svg(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    if bytes.len() as u64 > MAX_VECTOR_CLIPBOARD_SVG_BYTES {
        return Err(SVG_CLIPBOARD_TOO_LARGE.into());
    }
    Ok(bytes)
}

fn read_native_svg(clipboard: &mut Clipboard) -> Result<Option<Vec<u8>>, String> {
    clipboard.read(&[SVG]).map(|flavor| flavor.map(|flavor| flavor.data)).map_err(|error| match error {
        ClipboardError::TooLarge { .. } => SVG_CLIPBOARD_TOO_LARGE.into(),
        error => error.to_string(),
    })
}

fn with_svg_fallback<T>(native: Result<Option<T>, String>, fallback: impl FnOnce() -> Result<Option<T>, String>) -> Result<Option<T>, String> {
    if matches!(native, Ok(Some(_))) {
        return native;
    }
    match (native, fallback()) {
        (_, found @ Ok(Some(_))) => found,
        (error @ Err(_), _) => error,
        (_, fallback) => fallback,
    }
}

/// Prefer the system SVG flavor and try SVG text if it is unavailable or rejected.
fn clipboard_svg(native: Result<Option<Vec<u8>>, String>, read_text: impl FnOnce() -> Result<Option<String>, String>) -> Result<Option<Vec<u8>>, String> {
    let native = native.and_then(|bytes| {
        let svg = bytes.map_or(Ok(None), checked_clipboard_svg)?;
        if let Some(bytes) = svg.as_deref() {
            photocraft_io::svg::check_svg_xml(bytes).map_err(|error| error.to_string())?;
        }
        Ok(svg)
    });
    with_svg_fallback(native, || svg_clipboard_source(read_text()?))
}

fn clipboard_svg_image(
    native: Result<Option<Vec<u8>>, String>,
    read_text: impl FnOnce() -> Result<Option<String>, String>,
) -> Result<Option<(u32, u32, Vec<u8>)>, String> {
    let native = native.and_then(|bytes| {
        let bytes = bytes.map(bounded_clipboard_svg).transpose()?;
        bytes
            .as_deref()
            .map(|bytes| crate::crash_guard::guard("Paste", || photocraft_io::svg::rasterize_rgba8(bytes).map_err(|error| error.to_string())))
            .transpose()
    });
    with_svg_fallback(native, || Ok(read_text()?.as_deref().and_then(image_from_svg_text)))
}

thread_local! {
    static NATIVE_SVG_CLIPBOARD: RefCell<Option<Clipboard>> = const { RefCell::new(None) };
}

fn native_svg_answer(request: Request, open: impl FnOnce() -> SystemClipboard) -> Answer {
    NATIVE_SVG_CLIPBOARD.with(|clipboard| {
        let mut clipboard = clipboard.borrow_mut();
        let clipboard = clipboard.get_or_insert_with(|| {
            let mut limits = ClipboardLimits::DEFAULT;
            limits.text_bytes = MAX_VECTOR_CLIPBOARD_SVG_BYTES;
            Clipboard::new(open()).limits(limits)
        });
        match request {
            Request::Svg => Answer::Svg(read_native_svg(clipboard)),
            Request::HasSvg => Answer::HasSvg(Ok(clipboard.has(&[SVG]))),
            _ => Answer::failed(request, "the clipboard answered another read".into()),
        }
    })
}

/// `request` read through `cb`, as a paste takes it ([`clipboard_read`], [`clipboard_text`]). A
/// bitmap arboard can't read on Linux is looked for in the clipboard's other image types
/// ([`wayland_clipboard_image`]) before the read fails.
fn clipboard_answer(cb: &mut arboard::Clipboard, request: Request) -> Answer {
    match request {
        Request::Files => Answer::Files(clipboard_read(cb.get().file_list())),
        Request::Image => {
            #[cfg(windows)]
            if let Some(image) = corel_clipboard::read_image() {
                return Answer::Image(Ok(Some(image)));
            }
            let read = match cb.get_image() {
                Ok(img) => Ok(Some((img.width as u32, img.height as u32, img.bytes.into_owned()))),
                Err(error) => {
                    #[cfg(target_os = "windows")]
                    if matches!(error, arboard::Error::ConversionFailure)
                        && let Some(image) = packed_windows_bitmap()
                    {
                        return Answer::Image(Ok(Some(image)));
                    }
                    #[cfg(target_os = "linux")]
                    if let Some(image) = wayland_clipboard_image() {
                        return Answer::Image(Ok(Some(image)));
                    }
                    clipboard_read::<(u32, u32, Vec<u8>)>(Err(error))
                }
            };
            // Windows apps that copy pixels with transparency often leave only CF_DIB / CF_DIBV5,
            // which arboard can't read or reads without the alpha (#2629).
            #[cfg(target_os = "windows")]
            let read = prefer_image_with_transparency(read, image_from_windows_cf_dib);
            Answer::Image(read)
        }
        Request::Text => Answer::Text(clipboard_text(cb.get_text())),
        Request::Svg | Request::HasSvg => Answer::failed(request, "the clipboard answered another read".into()),
    }
}

/// How long after an unanswered read was sent dropping the reads waits for it to end. On X11 the
/// last arboard handle dropped hands what the app copied to a clipboard manager, and a text read
/// tries six formats and waits up to 4 s for each, so the wait is 25 s. On the compositor's
/// data-control protocol, where a read may never end and nothing is handed over, there is no wait.
/// On the BSDs, where PhotoCraft can't tell which of the two arboard opened, the wait is 25 s. The
/// reads' worker runs this after it opens its handle, since asking the compositor talks to it.
#[cfg(all(unix, not(target_os = "macos")))]
fn clipboard_reads_finish() -> std::time::Duration {
    // arboard 3.7 opens data-control where `WAYLAND_DISPLAY` is set and wl-clipboard-rs finds the
    // protocol, and X11 otherwise.
    #[cfg(target_os = "linux")]
    let data_control = std::env::var_os("WAYLAND_DISPLAY").is_some() && wl_clipboard_rs::utils::is_primary_selection_supported().is_ok();
    #[cfg(not(target_os = "linux"))]
    let data_control = false;
    if data_control { std::time::Duration::ZERO } else { CLIPBOARD_HANDOVER_WAIT }
}

/// The wait [`clipboard_reads_finish`] gives on X11, and the one dropping the reads uses until
/// their worker has opened its handle.
#[cfg(all(unix, not(target_os = "macos")))]
const CLIPBOARD_HANDOVER_WAIT: std::time::Duration = std::time::Duration::from_secs(25);

/// The reads' worker's `load`: it opens an arboard handle of its own at its first read, on the
/// worker ([`clipboard_reads::opened_on_worker`]), records in `unopened` whether that failed, and
/// sets `finish` once the handle is open.
#[cfg(all(unix, not(target_os = "macos")))]
fn clipboard_reader(unopened: Arc<std::sync::atomic::AtomicBool>, finish: clipboard_reads::Finish) -> impl FnMut(Request) -> Answer + Send + 'static {
    let open = move || {
        let opened = arboard::Clipboard::new();
        unopened.store(opened.is_err(), std::sync::atomic::Ordering::SeqCst);
        let reader = opened.map_err(|error| error.to_string())?;
        finish.set(clipboard_reads_finish());
        Ok(reader)
    };
    let read = |reader: &mut arboard::Clipboard, request| clipboard_answer(reader, request);
    let mut load = clipboard_reads::opened_on_worker(open, read, Answer::failed);
    move |request| match crate::crash_guard::guard("Paste", || Ok(load(request))) {
        Ok(answer) => answer,
        Err(why) => Answer::failed(request, why),
    }
}

/// The clipboard handles, opened on first use. Linux and the BSDs read arboard on a worker.
/// Text and file lists wait at most 2 s, and bitmaps wait at most 10 s.
/// Windows, Linux, and the BSDs read native SVG on a separate worker with a 2 s deadline.
/// A native SVG read that times out is retired within the worker limit.
#[derive(Default)]
struct OsClipboard {
    /// Dropped before `cb`, and waits for its worker's handle to go, on X11 up to 25 s after an
    /// unanswered read was sent: there the last handle dropped hands what the app copied to the
    /// clipboard manager.
    #[cfg(all(unix, not(target_os = "macos")))]
    reads: Option<clipboard_reads::Loads<Request, Answer>>,
    /// A native SVG transfer leaves the text and bitmap reads available.
    #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
    svg_reads: Option<clipboard_reads::Loads<Request, Answer>>,
    #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
    svg_retired: Vec<clipboard_reads::Loads<Request, Answer>>,
    #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
    forget_svg: bool,
    #[cfg(target_os = "linux")]
    window: Option<Arc<winit::window::Window>>,
    /// Workers taken out of use by a copy while their read was unanswered, kept until they end:
    /// also dropped before `cb`, with the same wait.
    #[cfg(all(unix, not(target_os = "macos")))]
    retired: Vec<clipboard_reads::Loads<Request, Answer>>,
    /// Set when a copy found `retired` full and left `reads` with its read unanswered: the next
    /// read tries again to take `reads` out of use.
    #[cfg(all(unix, not(target_os = "macos")))]
    forget: bool,
    /// Set by the current reads' worker when its handle failed to open: no clipboard backend works.
    /// Each worker gets its own flag, unset when it starts.
    #[cfg(all(unix, not(target_os = "macos")))]
    unopened: Arc<std::sync::atomic::AtomicBool>,
    /// Writes, and on Windows and macOS reads.
    cb: Option<arboard::Clipboard>,
}

impl OsClipboard {
    fn write_raster_bitmap(&mut self, width: u32, height: u32, pixels: &[u8]) -> Result<(), String> {
        self.writer()
            .map_err(|e| e.to_string())?
            .set_image(arboard::ImageData { width: width as usize, height: height as usize, bytes: std::borrow::Cow::Borrowed(pixels) })
            .map_err(|e| e.to_string())?;
        self.forget_after_write();
        Ok(())
    }

    fn forget_after_write(&mut self) {
        // A read of what the clipboard held before has no bearing on this copy.
        #[cfg(all(unix, not(target_os = "macos")))]
        self.forget_unanswered();
        #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
        self.forget_unanswered_svg();
    }

    fn read_native_svg(&mut self, request: Request) -> Answer {
        #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
        {
            if self.forget_svg {
                self.forget_unanswered_svg();
            }
            if self.svg_reads.is_none() {
                #[cfg(target_os = "linux")]
                let window = self.window.clone();
                let load = move |request| {
                    native_svg_answer(request, || {
                        let clipboard = SystemClipboard::new();
                        #[cfg(target_os = "linux")]
                        let clipboard = clipboard.with_wayland_display(window.clone());
                        clipboard
                    })
                };
                self.svg_reads = clipboard_reads::Loads::spawn("clipboard-svg", std::time::Duration::ZERO, load);
            }
            let Some(reader) = self.svg_reads.as_mut() else { return Answer::failed(request, "the clipboard's reader didn't start".into()) };
            let answer = clipboard_reads::read_on(reader, request, clipboard_reads::wait_for(request));
            self.finish_svg_read(&answer);
            answer
        }
        #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
        native_svg_answer(request, SystemClipboard::new)
    }

    #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
    fn finish_svg_read(&mut self, answer: &Answer) {
        if let Answer::Svg(Err(why)) | Answer::HasSvg(Err(why)) = answer {
            if why == clipboard_reads::GONE {
                self.svg_reads = None;
            } else if clipboard_reads::owner_has_not_answered(why) {
                self.forget_unanswered_svg();
            }
        }
    }

    /// The write handle, opened when it isn't yet.
    fn writer(&mut self) -> Result<&mut arboard::Clipboard, arboard::Error> {
        match &mut self.cb {
            Some(cb) => Ok(cb),
            slot => Ok(slot.insert(arboard::Clipboard::new()?)),
        }
    }

    /// Takes the reads out of use when their read is unanswered, after a copy in PhotoCraft
    /// ([`clipboard_reads::forget_unanswered`]).
    #[cfg(all(unix, not(target_os = "macos")))]
    fn forget_unanswered(&mut self) {
        self.forget = !clipboard_reads::forget_unanswered(&mut self.reads, &mut self.retired);
    }

    #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
    fn forget_unanswered_svg(&mut self) {
        self.forget_svg = !clipboard_reads::forget_unanswered(&mut self.svg_reads, &mut self.svg_retired);
    }

    /// Whether the reads' worker last failed to open its handle.
    #[cfg(all(unix, not(target_os = "macos")))]
    fn unopened(&self) -> bool {
        self.unopened.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Starts the reads' worker, whose load `reader` builds from an open-failure flag of the
    /// worker's own, unset at the start, and the worker's [`clipboard_reads::Finish`]. That flag
    /// becomes the one [`Self::unopened`] reads, so neither an earlier worker's failure nor a
    /// retired worker that opens late changes what this one reports. `reads` stays empty when the
    /// worker's thread didn't start.
    #[cfg(all(unix, not(target_os = "macos")))]
    fn start_reads<L: FnMut(Request) -> Answer + Send + 'static>(
        &mut self,
        reader: impl FnOnce(Arc<std::sync::atomic::AtomicBool>, clipboard_reads::Finish) -> L,
    ) {
        let finish = clipboard_reads::Finish::from(CLIPBOARD_HANDOVER_WAIT);
        let unopened = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let load = reader(unopened.clone(), finish.clone());
        if let Some(reads) = clipboard_reads::Loads::spawn("clipboard-read", finish, load) {
            self.unopened = unopened;
            self.reads = Some(reads);
        }
    }

    /// `request` read as [`clipboard_answer`] reads it. On Linux and the BSDs this opens no
    /// handle on the calling thread.
    fn read(&mut self, request: Request) -> Answer {
        if matches!(request, Request::Svg | Request::HasSvg) {
            return self.read_native_svg(request);
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            if self.forget {
                self.forget_unanswered();
            }
            if self.reads.is_none() {
                self.start_reads(clipboard_reader);
            }
            let Some(reads) = self.reads.as_mut() else { return Answer::failed(request, "the clipboard's reader didn't start".into()) };
            let answer = clipboard_reads::read_on(reads, request, clipboard_reads::wait_for(request));
            if matches!(&answer, Answer::Files(Err(why)) | Answer::Image(Err(why)) | Answer::Text(Err(why)) if why == clipboard_reads::GONE) {
                // A reader that stopped is started again on the next read.
                self.reads = None;
            }
            answer
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        match self.writer() {
            Ok(cb) => clipboard_answer(cb, request),
            Err(error) => Answer::failed(request, error.to_string()),
        }
    }
}

fn native_clipboard_pixels(os: &mut OsClipboard, read_files: bool, unreadable: &Cell<bool>) -> Result<Option<(u32, u32, Vec<u8>)>, String> {
    let mut tried_svg = false;
    let pixels = clipboard_image(
        os,
        |os| if read_files { os.read(Request::Files).files() } else { Ok(None) },
        |os| {
            let bitmap = os.read(Request::Image).image();
            if bitmap.is_err() {
                tried_svg = true;
                if os.read(Request::HasSvg).has_svg()
                    && let Ok(Some(svg)) = clipboard_svg_image(os.read(Request::Svg).svg(), || Ok(None))
                {
                    return Ok(Some(svg));
                }
            }
            bitmap
        },
        |os| clipboard_svg_image(os.read(Request::Svg).svg(), || os.read(Request::Text).text()),
    );
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let unopened = os.unopened();
        if !tried_svg && pixels.as_ref().is_err_and(|error| unopened || clipboard_reads::owner_has_not_answered(error)) && os.read(Request::HasSvg).has_svg() {
            let svg = clipboard_svg_image(os.read(Request::Svg).svg(), || Ok(None));
            if svg.as_ref().is_ok_and(Option::is_some) || (unopened && svg.is_err()) {
                unreadable.set(false);
                return svg;
            }
        }
        unreadable.set(unopened && !pixels.as_ref().is_ok_and(Option::is_some));
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let _ = (tried_svg, unreadable);
    pixels
}

fn native_clipboard_has_image(os: &mut OsClipboard, read_files: bool) -> bool {
    os.read(Request::HasSvg).has_svg()
        || (read_files && os.read(Request::Files).files().ok().flatten().is_some_and(|paths| !paths.is_empty()))
        || os.read(Request::Text).text().ok().flatten().is_some_and(|text| photocraft_io::svg::is_svg(text.as_bytes()))
}

#[cfg(any(target_os = "windows", test))]
const DIB_FILE_HEADER: usize = 14;
#[cfg(any(target_os = "windows", test))]
const DIB_INFO_HEADER_SIZE: usize = 40;
#[cfg(any(target_os = "windows", test))]
const BI_RGB: u32 = 0;
#[cfg(any(target_os = "windows", test))]
const BI_BITFIELDS: u32 = 3;

/// Where the parts of a CF_DIB / CF_DIBV5 payload sit.
#[cfg(any(target_os = "windows", test))]
struct DibLayout {
    header_size: usize,
    bit_count: u16,
    compression: u32,
    /// Bytes of BI_BITFIELDS masks stored after a plain BITMAPINFOHEADER.
    external_masks: usize,
    color_table_bytes: usize,
    row_bytes: usize,
    stride: usize,
    pixel_offset: usize,
    pixel_end: usize,
}

/// The largest CF_DIB payload read from the clipboard.
#[cfg(any(target_os = "windows", test))]
const MAX_DIB_BYTES: usize = 256 * 1024 * 1024;

/// The header of `dib` checked and bounded: 16, 24 or 32 bits, BI_RGB or BI_BITFIELDS, pixel
/// data inside the payload. `None` for anything else.
#[cfg(any(target_os = "windows", test))]
fn dib_layout(dib: &[u8]) -> Option<DibLayout> {
    if dib.len() < DIB_INFO_HEADER_SIZE || dib.len() > MAX_DIB_BYTES {
        return None;
    }
    let read_u16 = |offset: usize| -> Option<u16> { Some(u16::from_le_bytes(dib.get(offset..offset.checked_add(2)?)?.try_into().ok()?)) };
    let read_u32 = |offset: usize| -> Option<u32> { Some(u32::from_le_bytes(dib.get(offset..offset.checked_add(4)?)?.try_into().ok()?)) };
    let header_size = usize::try_from(read_u32(0)?).ok()?;
    let width = i32::from_le_bytes(dib.get(4..8)?.try_into().ok()?);
    let height = i32::from_le_bytes(dib.get(8..12)?.try_into().ok()?);
    let planes = read_u16(12)?;
    let bit_count = read_u16(14)?;
    let compression = read_u32(16)?;
    if !matches!(header_size, 40 | 52 | 56 | 108 | 124)
        || header_size > dib.len()
        || width <= 0
        || height == 0
        || planes != 1
        || !matches!(bit_count, 16 | 24 | 32)
        || !matches!(compression, BI_RGB | BI_BITFIELDS)
        || (compression == BI_BITFIELDS && !matches!(bit_count, 16 | 32))
    {
        return None;
    }
    let rows = height.unsigned_abs();
    let row_bytes = usize::try_from(width).ok()?.checked_mul(usize::from(bit_count / 8))?;
    let stride = row_bytes.checked_add(3)? & !3;
    let pixel_bytes = stride.checked_mul(usize::try_from(rows).ok()?)?;
    let external_masks = if compression == BI_BITFIELDS && header_size == DIB_INFO_HEADER_SIZE { 12 } else { 0 };
    let color_table_bytes = usize::try_from(read_u32(32)?).ok()?.checked_mul(4)?;
    let pixel_offset = header_size.checked_add(external_masks)?.checked_add(color_table_bytes)?;
    let pixel_end = pixel_offset.checked_add(pixel_bytes)?;
    (pixel_end <= dib.len()).then_some(DibLayout {
        header_size,
        bit_count,
        compression,
        external_masks,
        color_table_bytes,
        row_bytes,
        stride,
        pixel_offset,
        pixel_end,
    })
}

/// Whether a plain 32-bit BI_RGB payload uses its reserved high byte as alpha: only when the
/// bytes hold some alpha above zero and some below full.
#[cfg(any(target_os = "windows", test))]
fn dib_reserved_byte_is_alpha(dib: &[u8], layout: &DibLayout) -> Option<bool> {
    let pixels = dib.get(layout.pixel_offset..layout.pixel_end)?;
    let (mut saw_nonzero, mut saw_transparent) = (false, false);
    for row in pixels.chunks_exact(layout.stride) {
        for pixel in row.get(..layout.row_bytes)?.as_chunks::<4>().0 {
            let alpha = pixel[3];
            saw_nonzero |= alpha > 0;
            saw_transparent |= alpha < 255;
        }
    }
    Some(saw_nonzero && saw_transparent)
}

/// Decode a Windows CF_DIB or CF_DIBV5 clipboard image. DIB has no BMP file header, so add one
/// before passing the bytes through our bounded image decoder. BITMAPV4/V5 headers carry masks
/// inline; BITMAPINFOHEADER BI_BITFIELDS masks and optional color tables follow the header.
/// Some 32-bit BI_RGB producers use the reserved high byte for alpha, so promote it only when
/// the bytes contain non-trivial alpha.
#[cfg(any(target_os = "windows", test))]
fn image_from_cf_dib(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    const V3_HEADER_SIZE: usize = 56;
    let layout = dib_layout(dib)?;
    let DibLayout { header_size, bit_count, compression, external_masks, color_table_bytes, .. } = layout;
    let read_u32 = |offset: usize| -> Option<u32> { Some(u32::from_le_bytes(dib.get(offset..offset.checked_add(4)?)?.try_into().ok()?)) };

    // V4 and V5 headers both hold the masks inline, the alpha mask at offset 52.
    let has_v5_alpha = matches!(header_size, 108 | 124) && bit_count == 32 && read_u32(52)? != 0;
    let plain_32_bit = bit_count == 32 && compression == BI_RGB && header_size == DIB_INFO_HEADER_SIZE;
    let has_alpha = has_v5_alpha || (plain_32_bit && dib_reserved_byte_is_alpha(dib, &layout)?);

    // CF_DIBV5 can set an explicit alpha mask while still declaring BI_RGB. Normalize that
    // combination for the BMP decoder and supply the conventional RGB masks when they are absent.
    let v5_rgb_masks_missing = matches!(header_size, 108 | 124) && read_u32(40)? == 0 && read_u32(44)? == 0 && read_u32(48)? == 0;
    let promoted_header = plain_32_bit && has_alpha;
    let bitmap_header_size = if promoted_header { V3_HEADER_SIZE } else { header_size };
    let promoted_mask_bytes = if promoted_header { 16 } else { 0 };
    let bmp_size = DIB_FILE_HEADER.checked_add(dib.len())?.checked_add(promoted_mask_bytes)?;
    let file_size = u32::try_from(bmp_size).ok()?;
    let bmp_pixel_offset = u32::try_from(DIB_FILE_HEADER.checked_add(bitmap_header_size)?.checked_add(external_masks)?.checked_add(color_table_bytes)?).ok()?;

    let mut bmp = Vec::with_capacity(bmp_size);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&bmp_pixel_offset.to_le_bytes());
    bmp.extend_from_slice(dib.get(..header_size)?);
    if promoted_header {
        bmp.get_mut(DIB_FILE_HEADER..DIB_FILE_HEADER + 4)?.copy_from_slice(&56u32.to_le_bytes());
        bmp.get_mut(DIB_FILE_HEADER + 16..DIB_FILE_HEADER + 20)?.copy_from_slice(&BI_BITFIELDS.to_le_bytes());
        for mask in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000] {
            bmp.extend_from_slice(&mask.to_le_bytes());
        }
    } else if has_v5_alpha {
        bmp.get_mut(DIB_FILE_HEADER + 16..DIB_FILE_HEADER + 20)?.copy_from_slice(&BI_BITFIELDS.to_le_bytes());
        if v5_rgb_masks_missing {
            for (at, mask) in [(40, 0x00ff_0000u32), (44, 0x0000_ff00), (48, 0x0000_00ff)] {
                bmp.get_mut(DIB_FILE_HEADER + at..DIB_FILE_HEADER + at + 4)?.copy_from_slice(&mask.to_le_bytes());
            }
        }
    }
    bmp.extend_from_slice(dib.get(header_size..)?);

    let image = photocraft_codecs::decode(&bmp).ok()?;
    Some((image.width(), image.height(), image.to_rgba8()))
}

/// The clipboard image of an image read that may have lost transparency: `dib` runs only when
/// the primary read found no image or an opaque one, and its image wins when it has transparency
/// the primary lacks, or when the primary found nothing. A primary read that failed and a DIB
/// read that found nothing stay the primary's error.
#[cfg(any(target_os = "windows", test))]
fn prefer_image_with_transparency(
    primary: Result<Option<(u32, u32, Vec<u8>)>, String>,
    dib: impl FnOnce() -> Option<(u32, u32, Vec<u8>)>,
) -> Result<Option<(u32, u32, Vec<u8>)>, String> {
    let has_alpha = |image: &(u32, u32, Vec<u8>)| image.2.as_chunks::<4>().0.iter().any(|pixel| pixel[3] < 255);
    if let Ok(Some(image)) = &primary
        && has_alpha(image)
    {
        return primary;
    }
    match (primary, dib()) {
        (_, Some(fallback)) if has_alpha(&fallback) => Ok(Some(fallback)),
        (Ok(Some(image)), _) => Ok(Some(image)),
        (primary, None) => primary,
        (_, Some(fallback)) => Ok(Some(fallback)),
    }
}

#[cfg(target_os = "windows")]
fn image_from_windows_cf_dib() -> Option<(u32, u32, Vec<u8>)> {
    let _clipboard = clipboard_win::Clipboard::new().ok()?;
    for format in [clipboard_win::formats::CF_DIBV5, clipboard_win::formats::CF_DIB] {
        if !clipboard_win::raw::is_format_avail(format) {
            continue;
        }
        // `get_vec` reserves and copies the whole allocation: refuse an oversized one before it is copied.
        if clipboard_win::raw::size(format).is_none_or(|size| size.get() > MAX_DIB_BYTES) {
            continue;
        }
        let mut dib = Vec::new();
        if clipboard_win::raw::get_vec(format, &mut dib).is_ok()
            && let Some(image) = image_from_cf_dib(&dib)
        {
            return Some(image);
        }
    }
    None
}

/// The shell command that starts this install under XWayland, where winit delivers file drops
/// (winit 0.30 has none on Wayland, #386). A Flatpak gets the X11 socket only without the Wayland
/// one, an AppImage relaunches by its own path, and anything else is `photocraft` on the PATH.
/// `None` outside Flatpak when there is no X server (`DISPLAY` unset) to run on.
#[cfg(any(target_os = "linux", test))]
pub fn xwayland_command(flatpak_id: Option<&str>, appimage: Option<&str>, x_display: bool) -> Option<String> {
    if let Some(id) = flatpak_id.filter(|id| !id.is_empty()) {
        return Some(format!("flatpak run --nosocket=wayland --socket=x11 {}", shell_word(id)));
    }
    let exe = appimage.filter(|path| !path.is_empty()).map_or_else(|| "photocraft".to_string(), shell_word);
    x_display.then(|| format!("WAYLAND_DISPLAY= {exe}"))
}

/// `s` as one POSIX shell word: bare when every character is safe there, else single-quoted.
#[cfg(any(target_os = "linux", test))]
fn shell_word(s: &str) -> String {
    if s.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-+:,@".contains(&b)) { s.to_string() } else { format!("'{}'", s.replace('\'', r"'\''")) }
}

/// What control and MCP requests may read, write and run, through `workspace` (`None`: no
/// automation, as without `--control` or an agent connection).
pub fn automation(workspace: Option<photocraft_automation::AuthorizedWorkspace>) -> photocraft_ui_egui::AutomationServices {
    let read = workspace.clone().map(|workspace| {
        Box::new(move |path: &str| {
            let (bytes, save_path) = workspace.read_with_save_path(path).map_err(photocraft_automation::AutomationError::into_engine_error)?;
            let name = Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path).to_string();
            Ok(photocraft_ui_egui::AutomationReadResult { name, bytes, save_path })
        }) as photocraft_ui_egui::AutomationReadFn
    });
    let write = workspace.clone().map(|workspace| {
        Box::new(move |path: &str, bytes: &[u8]| workspace.write(path, bytes).map_err(photocraft_automation::AutomationError::into_engine_error))
            as photocraft_ui_egui::AutomationWriteFn
    });
    let open_pcraft = workspace.clone().map(|workspace| {
        Box::new(move |path: &str| {
            let name = Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path).to_string();
            let opened = crate::crash_guard::guard("Open", || Ok(workspace.open_pcraft(path)))
                .map_err(photocraft_engine::EngineError::Other)?
                .map_err(photocraft_automation::AutomationError::into_engine_error)?;
            Ok(opened.map(|doc| (name, doc)))
        }) as photocraft_ui_egui::AutomationOpenPcraftFn
    });
    let locate = workspace.clone().map(|workspace| {
        Box::new(move |path: &str| workspace.location(path).map(|location| location.to_string_lossy().into_owned())) as photocraft_ui_egui::AutomationLocateFn
    });
    let write_location = workspace.clone().map(|workspace| {
        // Not lossy: a location that isn't UTF-8 would name another file, so the document records no file then.
        Box::new(move |path: &str| workspace.write_location(path).and_then(|location| location.to_str().map(str::to_owned)))
            as photocraft_ui_egui::AutomationLocateFn
    });
    let replaces_file = workspace
        .clone()
        .map(|workspace| Box::new(move |path: &str, source: &str| workspace.replaces_file(path, Path::new(source))) as photocraft_ui_egui::SameFileFn);
    let save = workspace.clone().map(|workspace| {
        std::sync::Arc::new(move |doc: &Document, path: &str, settings: &photocraft_ui_egui::ExportSettings, ctl: &photocraft_ui_egui::jobs_ui::SaveCtl| {
            save_through(doc, path, settings, ctl, |p, encoded, _| {
                workspace.write_stream(p, &mut |w| encoded.write_to(w)).map_err(photocraft_automation::AutomationError::into_engine_error)
            })
        }) as photocraft_ui_egui::AutomationSaveFn
    });
    let step: photocraft_ui_egui::AutomationAuthorizeFn = photocraft_automation::workspace::authorize_desktop_engine_step;
    let authorize = workspace.is_some().then_some(step);
    let command = workspace.map(|_| {
        Box::new(|id: &str, params: &serde_json::Value| photocraft_automation::workspace::authorize_desktop_engine_step(id, params))
            as photocraft_ui_egui::AutomationCommandFn
    });
    photocraft_ui_egui::AutomationServices { read, write, open_pcraft, locate, write_location, replaces_file, save, command, authorize }
}

/// What agent requests may read, write and run with the agent settings' folders
/// (`Services::agent_automation`): the automation policy always, and without folders no file
/// access. A folder that can't be opened, or isn't an absolute path, is left out (that direction
/// fails closed) and named, as at launch.
pub fn agent_automation(settings: &craft::automation::agents::AgentSettings) -> (photocraft_ui_egui::AutomationServices, Option<String>) {
    let no_flags = photocraft_automation::args::AutomationArgs { automation_read_root: Vec::new(), automation_write_root: None };
    match crate::automation_workspace(&no_flags, settings) {
        Ok((workspace, warning)) => (automation(Some(workspace)), warning.map(|w| format!("Agents can connect, but without file access there: {w}"))),
        Err(e) => (automation(Some(photocraft_automation::AuthorizedWorkspace::default())), Some(format!("Agents can connect, but without file access: {e}"))),
    }
}

/// The in-app agent's tools (Window › Agent, `Services::agent_tools`): PhotoCraft's MCP tool set on
/// a thread of its own, through the agent link to this window, with the agent folders the link applies
/// (the person's own, else this launch's default agent folder).
pub fn agent_tools() -> photocraft_ui_egui::AgentToolsService {
    photocraft_ui_egui::AgentToolsService {
        serve: Box::new(|bridge, settings| {
            let Some(dir) = config_dir() else {
                log::warn!("the agent's tools need PhotoCraft's settings folder, and there is none");
                return;
            };
            let folders = settings.folders_with(crate::agent_default_folder().as_deref());
            let (read, write): (Vec<_>, Vec<_>) = (folders.read.into_iter().collect(), folders.write.into_iter().collect());
            let roots = craft::agent::Roots::new(&read, &write).unwrap_or_else(|e| {
                log::warn!("the agent gets no file access: {e}");
                craft::agent::Roots::default()
            });
            photocraft_automation::in_app::serve(bridge, roots, dir);
        }),
        instructions: photocraft_automation::in_app::INSTRUCTIONS,
    }
}

fn import_native(name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions) -> photocraft_engine::Result<(Document, Vec<String>)> {
    crate::crash_guard::guard("Open", || Ok(photocraft_io::import_with_options(name, bytes, opts)))
        .map_err(photocraft_engine::EngineError::Other)?
        .map(|result| (result.document, result.warnings))
        .map_err(|error| photocraft_automation::AutomationError::from(error).into_engine_error())
}

/// Every native service. `wake` requests a repaint from any thread; the file panels answer through it.
/// `settings` is the opened [`settings_store`].
pub fn native(
    automation: Option<photocraft_automation::AuthorizedWorkspace>,
    wake: craft::dialogs::Wake,
    settings: (craft::settings::SettingsStore<photocraft_engine::prefs::SavedPrefs>, craft::settings::LoadReport),
    #[cfg(target_os = "linux")] window: Option<Arc<winit::window::Window>>,
) -> Services {
    let (files, file_panels) = craft::dialogs::service::FileService::new(wake);
    let clip = Rc::new(RefCell::new(OsClipboard {
        #[cfg(target_os = "linux")]
        window,
        ..Default::default()
    }));
    #[cfg(target_os = "linux")]
    let (mut writer, mut starting_writer) = {
        let window = clip.borrow().window.clone();
        let (send, receive) = std::sync::mpsc::channel();
        let started = std::thread::Builder::new().name("photocraft-clipboard-writer".into()).spawn(move || {
            let _ = send.send(Clipboard::new(SystemClipboard::new().with_wayland_display(window)));
        });
        (None, started.ok().map(|_| receive))
    };
    #[cfg(not(target_os = "linux"))]
    let mut writer = Some(Clipboard::new(SystemClipboard::new()));
    let raster_offer = {
        let clip = clip.clone();
        photocraft_ui_egui::ClipboardRasterOffer {
            prepare: prepare_raster_offer,
            publish: Box::new(move |width, height, pixels, png, objects| {
                use craft::platform::clipboard::{CRAFT_OBJECTS, ClipboardImage, Flavor, PNG};
                let mut os = clip.try_borrow_mut().map_err(|_| "clipboard is busy".to_string())?;
                #[cfg(target_os = "linux")]
                if let Some(starting) = &starting_writer {
                    match starting.try_recv() {
                        Ok(ready) => {
                            writer = Some(ready);
                            starting_writer = None;
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => starting_writer = None,
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    }
                }
                if let Some(clipboard) = &mut writer {
                    let image = ClipboardImage { width, height, rgba: pixels.to_vec() };
                    // The caller's PNG precedes its pixels, so platforms with a single PNG
                    // type retain its density. The pixels also supply native TIFF and DIB.
                    let offer = [CRAFT_OBJECTS.flavor(objects), Flavor::new(PNG, png), Flavor::rgba8(&image)];
                    let _written = clipboard.write(&offer).map_err(|e| e.to_string())?;
                    os.forget_after_write();
                    Ok(())
                } else {
                    // The native writer has made no ownership request while it starts.
                    os.write_raster_bitmap(width, height, pixels)
                }
            }),
        }
    };
    let clip_unreadable: Rc<Cell<bool>> = Rc::default();
    let automation = self::automation(automation);
    // Off in the preferences, the launch leaves the haptic mouse alone.
    let haptic_feedback = settings.0.get().prefs.enhanced_controls.haptic_feedback;
    Services {
        import: Some(Box::new(|name, bytes, opts| import_native(name, bytes, opts).map_err(|error| error.to_string()))),
        export: Some(Box::new(|doc: &Document, path: &str, settings: &photocraft_ui_egui::ExportSettings| {
            let opts = export_options(settings);
            crate::crash_guard::guard("Export", || photocraft_io::export(doc, path, &opts).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string()))
        })),
        save_file: Some(Arc::new(save_file)),
        files: Some(Arc::new(files)),
        file_panels: Some(file_panels),
        settings: Some(settings),
        write: Some(Box::new(|path: &str, bytes: &[u8]| write_atomic(Path::new(path), bytes))),
        write_new: Some(Box::new(|path, bytes| photocraft_format::write_export_noreplace(Path::new(path), bytes).map_err(|e| format!("{path}: {e}")))),
        write_entry: Some(Box::new(|path, bytes| photocraft_format::atomic_write_no_follow(Path::new(path), bytes).map_err(|e| format!("{path}: {e}")))),
        trash: Some(Box::new(|path: &str| craft::platform::trash::move_to_trash(Path::new(path)))),
        file_stamp: Some(Box::new(|path: &str| {
            // Follows a symlink, as Save writes through it to the file it points at.
            let meta = std::fs::metadata(path).ok()?;
            Some(photocraft_ui_egui::FileStamp { len: meta.len(), modified: meta.modified().ok() })
        })),
        same_file: Some(Box::new(|a: &str, b: &str| same_entry(Path::new(a), Path::new(b), same_file))),
        automation_read: automation.read,
        automation_import: Some(import_native),
        automation_write: automation.write,
        automation_open_pcraft: automation.open_pcraft,
        automation_locate: automation.locate,
        automation_write_location: automation.write_location,
        automation_replaces_file: automation.replaces_file,
        automation_save: automation.save,
        automation_command: automation.command,
        automation_authorize: automation.authorize,
        inbox: None,
        open_url: Some(Box::new(|url: &str| open::that(url).map_err(|e| e.to_string()))),
        beep: Some(platform_beep),
        haptics: Some(craft_haptics::Haptics::start_enabled(haptic_feedback)),
        clipboard_set_image: Some({
            let clip = clip.clone();
            guarded_clipboard_set(move |w: u32, h: u32, px: &[u8]| {
                let mut os = clip.try_borrow_mut().map_err(|_| "clipboard is busy".to_string())?;
                os.write_raster_bitmap(w, h, px)
            })
        }),
        clipboard_raster_offer: Some(raster_offer),
        open_external_svg: Some(Box::new(crate::external_svg::open)),
        clipboard_get_image: Some({
            let clip = clip.clone();
            let unreadable = clip_unreadable.clone();
            guarded_clipboard_get(move || {
                let mut os = clip.try_borrow_mut().map_err(|_| "clipboard is busy".to_string())?;
                // arboard opens only when some backend works. In a Flatpak on Wayland none
                // does (#5031): the sandbox hides the data-control protocol from it, and
                // `--socket=fallback-x11` gives no X server while a compositor runs.
                #[cfg(not(all(unix, not(target_os = "macos"))))]
                if os.cb.is_none() {
                    let opened = os.writer().map(|_| ());
                    unreadable.set(opened.is_err());
                    opened.map_err(|e| e.to_string())?;
                }
                #[cfg(target_os = "linux")]
                let file_list = x11_clipboard_has_uri_list();
                #[cfg(not(target_os = "linux"))]
                let file_list = None;
                native_clipboard_pixels(&mut os, should_read_file_list(file_list), &unreadable)
            })
        }),
        clipboard_get_svg: Some({
            let clip = clip.clone();
            guarded_clipboard_svg(move || {
                let mut os = clip.try_borrow_mut().map_err(|_| "clipboard is busy".to_string())?;
                clipboard_svg(os.read(Request::Svg).svg(), || os.read(Request::Text).text())
            })
        }),
        type_clipboard: Some(Box::new(type_clipboard::Native::new())),
        clipboard_get_text: Some({
            let clip = clip.clone();
            Box::new(guarded_clipboard_text(move || {
                let mut os = clip.try_borrow_mut().map_err(|_| "clipboard is busy".to_string())?;
                os.read(Request::Text).text()
            }))
        }),
        clipboard_unreadable: Some(Box::new(move || clip_unreadable.get())),
        // Menu enablement probes (#18253). The menu reads them when the window gains focus or the app copies, not
        // every frame (`menus::state::clipboard_kinds`). Text decides type-edit Paste; the image hint names the
        // content the image getter pastes although the clipboard holds text too: copied files and SVG source.
        clipboard_has_text: Some({
            let clip = clip.clone();
            Box::new(move || {
                (|| {
                    let mut os = clip.try_borrow_mut().ok()?;
                    os.read(Request::Text).text().ok().flatten().filter(|t| !t.is_empty())
                })()
                .is_some()
            })
        }),
        clipboard_has_image: Some({
            let clip = clip.clone();
            Box::new(move || {
                (|| {
                    let mut os = clip.try_borrow_mut().ok()?;
                    #[cfg(target_os = "linux")]
                    let file_list = x11_clipboard_has_uri_list();
                    #[cfg(not(target_os = "linux"))]
                    let file_list = None;
                    Some(native_clipboard_has_image(&mut os, should_read_file_list(file_list)))
                })()
                .unwrap_or(false)
            })
        }),
        photoshop_shortcuts: Some(Box::new(|| crate::photoshop_settings::live_keyboard_shortcuts(&|k| std::env::var_os(k)))),
        load_gpu_memo: Some(Box::new(load_gpu_memo_text)),
        save_gpu_memo: Some(Box::new(|text: &str| {
            if text.len() > photocraft_ui_egui::gpu_memo::MAX_GPU_MEMO_BYTES {
                return Err("GPU compositor memo exceeds 64 KiB".into());
            }
            write_atomic(&gpu_memo_file().ok_or("no config directory")?, text.as_bytes())
        })),
        shader_compiler: Some(shader_compiler_identity()),
        append_text: Some(Box::new(|path: &str, text: &str| {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| e.to_string())?;
            f.write_all(text.as_bytes()).map_err(|e| e.to_string())
        })),
        // Set by main once the Apple-event handlers are connected (macOS).
        os_events: None,
        // Set by main, which starts loading the store before the window opens.
        preset_store: None,
        is_wayland: false,
        ..recovery_services(recovery_dir())
    }
}

/// Preferences ▸ General ▸ Beep When Done: the platform's default information beep.
fn platform_beep() {
    #[cfg(target_os = "windows")]
    {
        let _ = winsafe::MessageBeep(winsafe::co::MBP::OK);
    }
    // The user's alert sound, at the alert volume set in System Settings ▸ Sound. The terminal
    // bell below is silent for an app started from the Finder or the Dock.
    #[cfg(target_os = "macos")]
    objc2_app_kit::NSBeep();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        // No beep API among the other platforms' dependencies: write the terminal bell (audible
        // when launched from a terminal).
        use std::io::Write as _;
        let _ = std::io::stdout().write_all(b"\x07").and_then(|()| std::io::stdout().flush());
    }
}

#[cfg(test)]
mod tests;
