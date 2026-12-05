use std::io::{Read, Seek, SeekFrom};

use super::{Deserialize, DocId, Path, PathBuf, Serialize, SystemTime, UNIX_EPOCH, Value};

/// One writer per session folder. The OS holds an exclusive lock on the file and releases it
/// when this handle drops or the process exits/crashes; the file itself may remain.
#[derive(Debug)]
pub(super) struct SessionLock {
    file: std::fs::File,
}

impl SessionLock {
    pub(super) fn acquire(folder: &Path) -> Result<Self, String> {
        let path = folder.join(".timelapse.lock");
        let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path).map_err(|e| e.to_string())?;
        match file.try_lock() {
            Ok(()) => Ok(Self { file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(tl!("Another PhotoCraft window is already using this timelapse session.").to_string()),
            Err(std::fs::TryLockError::Error(e)) => Err(e.to_string()),
        }
    }
}

impl Drop for SessionLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// `session.json`, a stable per-document schema. Unknown fields are kept.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SessionFile {
    #[serde(default)]
    pub(super) session_id: String,
    /// Document path that owns this session, so two extensions at the same stem don't share frames.
    #[serde(default)]
    pub(super) doc_path: Option<String>,
    #[serde(default)]
    pub(super) created_at: String,
    #[serde(default)]
    pub(super) frame_count: u32,
    /// Stored frame size, fixed at the first capture so a canvas resize can't mix sizes.
    #[serde(default)]
    pub(super) frame_width: u32,
    #[serde(default)]
    pub(super) frame_height: u32,
    #[serde(default = "default_interval")]
    pub(super) interval_seconds: u32,
    #[serde(default = "default_tag")]
    pub(super) reference_tag: String,
    #[serde(default = "default_resolution")]
    pub(super) export_resolution: String,
    #[serde(default = "default_target_seconds")]
    pub(super) target_seconds: f32,
    #[serde(default = "default_playback_fps")]
    pub(super) playback_fps: u32,
    #[serde(default = "default_length_mode")]
    pub(super) length_mode: String,
    #[serde(default = "default_hold_seconds")]
    pub(super) hold_seconds: f32,
    #[serde(default = "default_preview_seconds")]
    pub(super) preview_seconds: f32,
    #[serde(default = "default_quality")]
    pub(super) quality: String,
    #[serde(default)]
    pub(super) auto_clean: bool,
    #[serde(default)]
    pub(super) auto_start: bool,
    #[serde(default)]
    pub(super) open_after_export: bool,
    #[serde(default = "default_output_mode")]
    pub(super) output_mode: String,
    #[serde(flatten)]
    pub(super) other: serde_json::Map<String, Value>,
}

/// 0 = one frame per committed revision (every stroke). >0 = quiet-period debounce in seconds.
pub(super) fn default_interval() -> u32 {
    0
}

pub(super) fn default_tag() -> String {
    "REF_".into()
}

/// Resolution caps the video's short side, never upscales, and keeps the artboard's own ratio.
pub(super) fn default_resolution() -> String {
    "original".into()
}

pub(super) fn default_target_seconds() -> f32 {
    30.0
}

pub(super) fn default_playback_fps() -> u32 {
    24
}

/// Playing the captured frames at the playback FPS is the simple mode; a target length is an
/// explicit speed-up, never a stretch. Natural is therefore the default.
pub(super) fn default_length_mode() -> String {
    "natural".into()
}

/// Holding the finished piece for a couple of seconds at the end is the common finish.
pub(super) fn default_hold_seconds() -> f32 {
    2.0
}

/// Opening on the finished image gives viewers context before the process plays.
pub(super) fn default_preview_seconds() -> f32 {
    1.0
}

pub(super) fn default_quality() -> String {
    "standard".into()
}

/// The full clip at playback FPS is the default output: it preserves every captured frame at a
/// constant rate and can be edited later. Sped or both clips are opt-in in the workbench.
pub(super) fn default_output_mode() -> String {
    "full".into()
}

impl SessionFile {
    pub(super) fn fresh() -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Self {
            session_id: format!("{}_{:06x}", now.as_millis(), now.subsec_nanos() & 0xff_ffff),
            doc_path: None,
            created_at: format!("{}", now.as_secs()),
            frame_count: 0,
            frame_width: 0,
            frame_height: 0,
            interval_seconds: default_interval(),
            reference_tag: default_tag(),
            export_resolution: default_resolution(),
            target_seconds: default_target_seconds(),
            playback_fps: default_playback_fps(),
            length_mode: default_length_mode(),
            hold_seconds: default_hold_seconds(),
            preview_seconds: default_preview_seconds(),
            quality: default_quality(),
            auto_clean: false,
            auto_start: false,
            open_after_export: false,
            output_mode: default_output_mode(),
            other: serde_json::Map::new(),
        }
    }
}

/// The document a session records and where its frames go.
pub(super) struct Attached {
    pub(super) doc: DocId,
    /// Saved path at attach time, so Save As moves the session to the new document's folder.
    pub(super) path: String,
    pub(super) name: String,
    pub(super) folder: PathBuf,
    pub(super) state: SessionFile,
    /// Bytes the session's frames take on disk.
    pub(super) bytes: u64,
    /// `attach` had to create `session.json` rather than load one.
    pub(super) fresh: bool,
}

/// A folder for documents whose stem collides with a different extension's session.
pub(super) fn alternate_folder(path: &Path) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "untitled".into());
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("doc");
    path.parent().unwrap_or_else(|| Path::new(".")).join(format!("{stem}_{ext}_timelapse"))
}

/// `<folder>/<stem>_timelapse` for a document saved at `path`, and the document's display name.
pub(super) fn session_folder(path: &Path) -> Option<(PathBuf, String)> {
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let parent = path.parent()?;
    Some((parent.join(format!("{stem}_timelapse")), path.file_name()?.to_string_lossy().into_owned()))
}

pub(super) fn frame_name(n: u32) -> String {
    format!("frame_{n:06}.jpg")
}

/// Remove only the recorder's own spool files (`<seq>.jpg` or `<seq>.jpg.part`). A spool folder
/// can contain unrelated files; they are not ours to delete.
pub(super) fn clear_spool(folder: &Path) {
    let spool = folder.join("spool");
    let Ok(entries) = std::fs::read_dir(&spool) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let stem = name.strip_suffix(".part").unwrap_or(name);
        let Some(stem) = stem.strip_suffix(".jpg") else { continue };
        if stem.parse::<u64>().is_ok() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The highest `frame_NNNNNN.jpg` number in `folder` (0 when there is none). A scan error is
/// returned instead of treating unreadable entries as missing frames.
pub(super) fn highest_frame(folder: &Path) -> Result<u32, String> {
    let mut highest = 0;
    for entry in std::fs::read_dir(folder).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if !kind.is_file() {
            continue;
        }
        let name = entry.file_name();
        // Only a finished canonical `frame_NNNNNN.jpg` counts; `.jpg.part` and noncanonical
        // names cannot make the sequence look longer than the files the exporter will read.
        if let Some(name) = name.to_str()
            && name.ends_with(".jpg")
            && let Some((n, false)) = frame_number(name)
        {
            highest = highest.max(n);
        }
    }
    Ok(highest)
}

/// The marker a cleanup writes once every target is staged. While it exists, leftover
/// `.deleting` files belong to a cleanup that finished and may be discarded; without it they
/// belong to an interrupted staging pass and are restored.
pub(super) fn cleanup_marker(folder: &Path) -> PathBuf {
    folder.join("cleanup.complete")
}

/// Move cleanup leftovers out of the active frame names so a later recording can never
/// mistake an earlier cleanup's staged frames for its own.
pub(super) fn quarantine_staged_frames(folder: &Path) -> Result<(), String> {
    let trash = folder.join("trash");
    let mut staged = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if !kind.is_file() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(original) = name.strip_suffix(".deleting") else { continue };
        if frame_number(original).is_none() {
            continue;
        }
        staged.push(entry.path());
    }
    if staged.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(&trash).map_err(|e| e.to_string())?;
    for path in staged {
        let name = path.file_name().ok_or_else(|| tl!("staged frame has no name").to_string())?;
        let mut dest = trash.join(name);
        let mut suffix = 1;
        // Never overwrite a file already in trash/: the two names can come from different
        // cleanups, and the old one may not have been deleted yet.
        while dest.exists() {
            dest = trash.join(format!("{}.{suffix}", name.to_string_lossy()));
            suffix += 1;
        }
        std::fs::rename(&path, &dest).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Whether `name` is a frame name `quarantine_staged_frames` writes, including its numeric
/// collision suffix. Unrelated files in `trash/` are not ours to delete.
fn is_staged_trash_name(name: &str) -> bool {
    // quarantine_staged_frames adds a numeric suffix when a name already exists in trash/.
    let base = match name.rsplit_once('.') {
        Some((prefix, suffix)) if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) => prefix,
        _ => name,
    };
    matches!(frame_number(base), Some((_, true)))
}

/// Delete the staged frames a previous cleanup moved into `trash/`. Returns how many files
/// still could not be removed; the next cleanup tries them again.
fn clean_trash(folder: &Path) -> Result<u32, String> {
    let trash = folder.join("trash");
    let entries = match std::fs::read_dir(&trash) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e.to_string()),
    };
    let mut failed = 0;
    for entry in entries {
        let Ok(entry) = entry else {
            failed += 1;
            continue;
        };
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_file() => {}
            Ok(_) => continue,
            Err(_) => {
                failed += 1;
                continue;
            }
        }
        let name = entry.file_name();
        if !name.to_str().is_some_and(is_staged_trash_name) {
            continue;
        }
        if let Err(e) = std::fs::remove_file(&path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            failed += 1;
        }
    }
    Ok(failed)
}

/// Recover a cleanup that was interrupted. Without `cleanup.complete`, every staged frame is
/// restored, whether staging stopped early or late, because the cleanup never committed to
/// deleting them. With the marker, deletion is best effort and leftovers are retried later.
pub(super) fn recover_staged_frames(folder: &Path) -> Result<(), String> {
    let complete = cleanup_marker(folder).is_file();
    let mut staged = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if !kind.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(original) = name.strip_suffix(".deleting")
            && original.ends_with(".jpg")
            && let Some((_, false)) = frame_number(original)
        {
            staged.push((folder.join(original), entry.path()));
        }
    }
    if complete {
        // The cleanup finished staging, so these are its leftovers, not an interrupted
        // sequence. Best effort: a failure must not block the intact new sequence, and the
        // file stays staged for the next cleanup to retry.
        for (_, deleting) in staged {
            if let Err(e) = std::fs::remove_file(&deleting)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("timelapse recovery could not remove {}: {e}", deleting.display());
            }
        }
    } else {
        // No marker means the cleanup never committed to deleting: restore every staged frame,
        // whether or not any live frames remain. This is the same rule for a partial and a
        // complete staging pass, and it never loses a frame the user did not finish deleting.
        for (original, deleting) in staged {
            if original.exists() {
                let _ = std::fs::remove_file(&deleting);
            } else {
                std::fs::rename(&deleting, &original).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

/// Whether `folder`'s session.json belongs to `path`.
pub(super) fn folder_owned_by(folder: &Path, path: &str) -> bool {
    std::fs::read_to_string(folder.join("session.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<SessionFile>(&text).ok())
        .and_then(|session| session.doc_path)
        .is_some_and(|owner| owner == path)
}

/// Whether `folder`'s session.json belongs to a different document than `path`.
pub(super) fn folder_owned_by_other(folder: &Path, path: &str) -> bool {
    std::fs::read_to_string(folder.join("session.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<SessionFile>(&text).ok())
        .and_then(|session| session.doc_path)
        .is_some_and(|owner| owner != path)
}

/// A folder for a document whose stem and extension folder are both taken: `<stem>_<ext>_<n>_timelapse`.
pub(super) fn suffixed_folder(path: &Path, n: u32) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "untitled".into());
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("doc");
    path.parent().unwrap_or_else(|| Path::new(".")).join(format!("{stem}_{ext}_{n}_timelapse"))
}

/// Whether `1..=highest` all have a `frame_NNNNNN.jpg` on disk.
pub(super) fn frames_contiguous(folder: &Path, highest: u32) -> bool {
    (1..=highest).all(|n| folder.join(frame_name(n)).is_file())
}

/// Bytes taken by the `frame_*.jpg` files in `folder`.
pub(super) fn frames_bytes(folder: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else { return 0 };
    let mut total: u64 = 0;
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.ends_with(".jpg")
            && matches!(frame_number(name), Some((_, false)))
            && let Ok(metadata) = entry.metadata()
        {
            total = total.saturating_add(metadata.len());
        }
    }
    total
}

/// The pixel size in a JPEG's start-of-frame marker, for sessions whose metadata lost it.
pub(super) fn jpeg_dimensions(path: &Path) -> Option<(u32, u32)> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut soi = [0u8; 2];
    file.read_exact(&mut soi).ok()?;
    if soi != [0xff, 0xd8] {
        return None;
    }
    loop {
        let mut byte = [0u8; 1];
        file.read_exact(&mut byte).ok()?;
        if byte[0] != 0xff {
            return None;
        }
        // Legal JPEG streams may pad a marker with any number of 0xFF fill bytes.
        while byte[0] == 0xff {
            file.read_exact(&mut byte).ok()?;
        }
        let marker = byte[0];
        match marker {
            // Entropy data starts at SOS; there is no size marker after it.
            0xd9 | 0xda => return None,
            // Standalone markers carry no length.
            0xd8 | 0x01 | 0xd0..=0xd7 => continue,
            _ => {}
        }
        let mut length = [0u8; 2];
        file.read_exact(&mut length).ok()?;
        let len = u16::from_be_bytes(length);
        if len < 2 {
            return None;
        }
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            if len < 7 {
                return None;
            }
            // Precision, height, width; the component table follows.
            let mut sof = [0u8; 5];
            file.read_exact(&mut sof).ok()?;
            let h = u16::from_be_bytes([sof[1], sof[2]]);
            let w = u16::from_be_bytes([sof[3], sof[4]]);
            return (w != 0 && h != 0).then_some((u32::from(w), u32::from(h)));
        }
        file.seek(SeekFrom::Current(i64::from(len) - 2)).ok()?;
    }
}

/// Replace `session.json` without ever leaving a half-written file after a crash.
pub(super) fn write_session(file: &Path, text: &str) -> Result<(), String> {
    photocraft_format::atomic_write(file, text.as_bytes()).map_err(|e| e.to_string())
}

/// Why a cleanup stopped. `RollbackFailed` means some frames stay staged and the attachment is
/// no longer writable; callers detach so the next attach can recover and re-check the sequence.
#[derive(Debug)]
pub(super) enum CleanError {
    Failed(String),
    RollbackFailed(String),
}

impl From<String> for CleanError {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

/// Deletes captured frames only. `session.json` stays: it carries the document's settings and is
/// rewritten by the caller with the frame count that matches the frames left on disk.
pub(super) fn clean_frames(folder: &Path, up_to: Option<u32>) -> Result<u32, CleanError> {
    // A finished cleanup's leftovers may be quarantined; an interrupted one must be recovered
    // before this pass stages anything, or its uncommitted frames would be moved to trash/.
    let marker = cleanup_marker(folder);
    if marker.is_file() {
        quarantine_staged_frames(folder)?;
    } else {
        recover_staged_frames(folder)?;
    }
    match std::fs::remove_file(&marker) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string().into()),
    }
    // Finish enumerating before staging anything: a directory error must not leave a half-staged
    // sequence behind. Stage every target before deleting any, so a rename failure can roll back.
    let mut targets = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if !kind.is_file() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some((n, already_staged)) = frame_number(&name) else { continue };
        let remove = already_staged || up_to.is_none_or(|max| n <= max);
        if remove {
            targets.push((entry.path(), already_staged));
        }
    }
    let mut staged = Vec::new();
    let mut leftovers = Vec::new();
    for (path, already_staged) in targets {
        if already_staged {
            leftovers.push(path);
            continue;
        }
        let staged_path = path.with_extension(format!("{}.deleting", path.extension().and_then(|e| e.to_str()).unwrap_or("jpg")));
        let _ = std::fs::remove_file(&staged_path);
        if let Err(e) = std::fs::rename(&path, &staged_path) {
            let mut rollback_failed = false;
            for (from, to) in staged.iter().rev() {
                if std::fs::rename(to, from).is_err() {
                    rollback_failed = true;
                }
            }
            return Err(if rollback_failed {
                CleanError::RollbackFailed(crate::i18n::fmt(tl!("{error}; rolling back the staged frames also failed"), &[("error", &e.to_string())]))
            } else {
                CleanError::Failed(e.to_string())
            });
        }
        staged.push((path, staged_path));
    }
    // From here on every original name is gone, so a crash during deletion must finish the
    // cleanup instead of restoring frames the user asked to delete.
    if let Err(e) = std::fs::write(&marker, b"") {
        let _ = std::fs::remove_file(&marker);
        let mut rollback_failed = false;
        for (from, to) in staged.iter().rev() {
            if std::fs::rename(to, from).is_err() {
                rollback_failed = true;
            }
        }
        return Err(if rollback_failed {
            CleanError::RollbackFailed(crate::i18n::fmt(tl!("{error}; rolling back the staged frames also failed"), &[("error", &e.to_string())]))
        } else {
            CleanError::Failed(e.to_string())
        });
    }
    // The original names are gone once every rename succeeded; a delete failure only leaves a
    // stray `.deleting` file, not a hole in the sequence. Later runs reclaim those files.
    let mut failed = 0;
    for (_, path) in &staged {
        if let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            failed += 1;
        }
    }
    for path in &leftovers {
        if let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            failed += 1;
        }
    }
    // Retry leftovers from earlier cleanups before this run's failed files move to trash/, so
    // a file that still cannot be deleted is counted once, not twice.
    match clean_trash(folder) {
        Ok(n) => failed += n,
        Err(e) => {
            log::warn!("timelapse cleanup could not scan trash: {e}");
            failed += 1;
        }
    }
    if failed > 0 {
        log::warn!("timelapse cleanup left {failed} staged frame file(s) for the next run");
    }
    if let Err(e) = quarantine_staged_frames(folder) {
        log::warn!("timelapse cleanup could not move staged frames aside: {e}");
    }
    Ok(failed)
}

/// `frame_NNNNNN.jpg`, its `.part` write, or a staged `.deleting` leftover: the number and whether
/// the file is already staged.
pub(super) fn frame_number(name: &str) -> Option<(u32, bool)> {
    let (digits, suffix) = name.strip_prefix("frame_")?.split_once(".jpg")?;
    let number = digits.parse().ok()?;
    // Only the canonical six-digit name is ours; `frame_2.jpg` must not shadow frame 2, and
    // frame 0 is never a live frame.
    if number == 0 || digits != format!("{number:06}") {
        return None;
    }
    let staged = suffix.contains("deleting");
    let known = suffix.is_empty() || matches!(suffix, ".part" | ".deleting" | ".part.deleting");
    known.then_some((number, staged))
}
