use super::open::RawOpen;
use super::{CameraRaw, PhotocraftApp, Value, hosted_mut, json, settings};
use craft::imaging::ui::raw_develop::RawLabel;

/// The name a new sidecar gets: `IMG_0001.xmp` for `IMG_0001.CR2`, as Camera Raw names it.
pub fn sidecar_path(path: &str) -> String {
    match path.rsplit_once('.') {
        Some((stem, ext)) if !ext.contains(['/', '\\']) => format!("{stem}.xmp"),
        _ => format!("{path}.xmp"),
    }
}

/// A DNG carries its settings inside the file in Camera Raw; a sidecar already beside one is read
/// and updated, but none is created.
pub(super) fn is_dng(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("dng"))
}

/// The settings of the sidecar `raw` joined the dialog with: the settings, what the loader skipped, and the sidecar's
/// file name. `None` for one that doesn't parse, and while the user has sidecars ignored; Load Settings is a separate
/// file-picker action.
pub(super) fn seen_sidecar(app: &PhotocraftApp, raw: &RawOpen) -> Option<(CameraRaw, photocraft_io::camera_raw_xmp::LoadReport, String)> {
    if app.session.prefs().raw_defaults.ignore_xmp_sidecars {
        return None;
    }
    let (path, bytes) = (raw.path.as_deref()?, raw.sidecar_seen.as_deref()?);
    let mut params = CameraRaw::default();
    let report = photocraft_io::camera_raw_xmp::load(&mut params, bytes).ok()?;
    let file = find_sidecar(path).ok().flatten().unwrap_or_else(|| sidecar_path(path));
    Some((params, report, crate::file_open::display_name(&file)))
}

/// What tells the file at a path from another put there since (volume or device and the file's number there, among
/// the rest).
pub(super) type FileMark = photocraft_io::FileIdentity;

/// The identity of the regular file at `path`; a link is not followed. `None` when the system can't tell it from
/// another, and then it is never moved.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn file_mark(path: &str) -> Option<FileMark> {
    let path = std::path::Path::new(path);
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let identity = FileMark::of_path(path).ok()?;
    #[cfg(windows)]
    identity.windows_file_id?;
    Some(identity)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn file_mark(_: &str) -> Option<FileMark> {
    None
}

/// The identity of the file `path` leads to, links followed: what tells whether another name is for the same file.
pub(super) fn identity_at(path: &str) -> Option<FileMark> {
    #[cfg(not(target_arch = "wasm32"))]
    return FileMark::of_path(std::path::Path::new(path)).ok();
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        None
    }
}

/// Whether the two are one file on disk, whatever its length and times say: by the volume and the file's number there,
/// or the device and inode. `None` where the system gives no such number for both.
pub(super) fn same_physical(a: &FileMark, b: &FileMark) -> Option<bool> {
    #[cfg(windows)]
    return a.windows_file_id.zip(b.windows_file_id).map(|(a, b)| a == b);
    #[cfg(unix)]
    return Some((a.dev, a.ino) == (b.dev, b.ino));
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (a, b);
        None
    }
}

/// A sidecar that goes to the trash with its raw, as it was before anything moved.
pub(super) struct OwnSidecar {
    pub(super) path: String,
    /// Which file it was and what it held, or why it stays: it is not a plain file that the system can tell from another,
    /// or larger than a sidecar can be.
    was: Result<photocraft_io::OpenedFile, String>,
    /// The files beside the raw whose names differ from its own in letter case only.
    twins: std::sync::Arc<Vec<String>>,
}

/// The sidecars that are `path`'s alone and go to the trash with it, as Camera Raw moves them: `IMG.CR2.xmp`, and
/// `IMG.xmp` unless another raw file of that name is in the folder, whose sidecar it may be. Each with the file it is
/// and what it holds now, what the dialog has just saved included.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn own_sidecars(path: &str) -> Result<Vec<OwnSidecar>, String> {
    let owned = photocraft_io::xmp_sidecar::owned(path).map_err(|e| e.to_string())?;
    let twins = std::sync::Arc::new(photocraft_io::xmp_sidecar::twins(path).map_err(|e| e.to_string())?);
    // The window waits while they are read: no more is read than a sidecar may hold.
    let max = photocraft_io::camera_raw_xmp::MAX_XMP_BYTES as u64;
    let seen = |path: String| {
        let was = match file_mark(&path) {
            Some(mark) if mark.len > max => Err(tl!("not a readable file of a supported size")),
            Some(mark) => {
                photocraft_io::OpenedFile::at_most(std::path::Path::new(&path), max).filter(|was| was.identity == mark).ok_or(tl!("it is not a plain file"))
            }
            None => Err(tl!("it is not a plain file")),
        }
        .map_err(str::to_string);
        OwnSidecar { path, was, twins: twins.clone() }
    };
    Ok(owned.into_iter().map(seen).collect())
}

#[cfg(target_arch = "wasm32")]
pub(super) fn own_sidecars(_: &str) -> Result<Vec<OwnSidecar>, String> {
    Ok(Vec::new())
}

/// Whether `sidecar` can follow the raw that was just moved from `path`: it is the same plain file with the same content
/// as before, no file has the raw's name again, and no other raw file has come whose sidecar it may be. `Err` says why
/// not. Asked right before the move, which goes by the name: a sidecar replaced after this check would be moved.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn follows(path: &str, sidecar: &OwnSidecar) -> Result<(), String> {
    let was = sidecar.was.as_ref().map_err(String::clone)?;
    let left = photocraft_io::xmp_sidecar::left_behind(path, &sidecar.twins).map_err(|e| e.to_string())?;
    if !left.contains(&sidecar.path) {
        return Err(tl!("it may be another photo's now").to_string());
    }
    if file_mark(&sidecar.path).is_none() || !was.is_at(std::path::Path::new(&sidecar.path)).unwrap_or(false) {
        return Err(tl!("it changed while the photo was moved").to_string());
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
pub(super) fn follows(_: &str, sidecar: &OwnSidecar) -> Result<(), String> {
    Err(sidecar.was.as_ref().err().map_or("it can't be checked here", String::as_str).to_string())
}

/// A write that was started and could not be verified: what the file would hold, and what would then have been saved.
#[derive(Debug)]
pub(super) struct Unconfirmed {
    pub(super) bytes: Vec<u8>,
    pub(super) params: CameraRaw,
    pub(super) marks: photocraft_io::camera_raw_xmp::Marks,
    pub(super) seen: Seen,
}

/// What a sidecar gave a raw: its settings and what loading them reported.
pub(super) type Loaded = (CameraRaw, photocraft_io::camera_raw_xmp::LoadReport);

/// The sidecar beside `path` for a raw that is starting, read once: what it loads as (nothing under Ignore), its
/// bytes, which later changes are compared with, and why it could not be looked up or read, which is not the same as
/// having none. One read, so a change made in between can't separate the first two. An interrupted write of the
/// sidecar is settled first; where it can't be, both versions are kept and a notice says where they are.
pub(super) fn sidecar_snapshot(app: &mut PhotocraftApp, path: &str) -> (Option<Loaded>, Option<std::sync::Arc<Vec<u8>>>, Option<String>) {
    let ignore = app.session.prefs().raw_defaults.ignore_xmp_sidecars;
    if !ignore {
        recover(app, path);
    }
    let (seen, unread) = match read_beside(path) {
        Ok(seen) => (seen.map(std::sync::Arc::new), None),
        Err(error) => {
            log::warn!("{path}: the sidecar could not be read: {error}");
            (None, Some(error))
        }
    };
    let loaded = seen.as_deref().filter(|_| !ignore).and_then(|bytes| {
        let mut params = CameraRaw::default();
        match photocraft_io::camera_raw_xmp::load(&mut params, bytes) {
            Ok(report) => Some((params, report)),
            Err(e) => {
                log::warn!("{path}: sidecar ignored: {e}");
                None
            }
        }
    });
    (loaded, seen, unread)
}

/// The bytes of the sidecar beside `path`; `None` only when there is none.
#[cfg(not(target_arch = "wasm32"))]
fn read_beside(path: &str) -> Result<Option<Vec<u8>>, String> {
    let Some(sidecar) = find_sidecar(path)? else { return Ok(None) };
    let max = photocraft_io::camera_raw_xmp::MAX_XMP_BYTES as u64;
    photocraft_format::read_file_limited(std::path::Path::new(&sidecar), max).map(Some).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn read_beside(_: &str) -> Result<Option<Vec<u8>>, String> {
    Ok(None)
}

/// Whether `raw` may be developed, whether or not anything would be written: no interrupted write of its sidecar is
/// unresolved, and the sidecar was looked up and read, both when the raw joined and now. Otherwise a notice says why,
/// with where the recovery files are. A control or MCP request settles nothing: a write that is still recorded refuses
/// it. Sidecars that are ignored are not looked at.
pub(super) fn may_develop(app: &mut PhotocraftApp, raw: &RawOpen) -> Result<(), String> {
    let Some(path) = raw.path.as_deref().filter(|_| !app.session.prefs().raw_defaults.ignore_xmp_sidecars) else { return Ok(()) };
    let (message, error) = match settle(app, path) {
        Err(error) => (tl!("Could not write {name}: {error}"), error),
        Ok(()) if left_unsettled(app, raw) => (tl!("Could not read {name}: {error}"), tl!("an earlier save of it is not settled").to_string()),
        Ok(()) => match raw.sidecar_unread.clone().map_or_else(|| read_beside(path).map(drop), Err) {
            Err(error) => (tl!("Could not read {name}: {error}"), error),
            Ok(()) => return Ok(()),
        },
    };
    let name = crate::file_open::display_name(&sidecar_path(path));
    let message = crate::i18n::fmt(message, &[("name", &name), ("error", &error)]);
    crate::notices::error(app, message.clone());
    Err(message)
}

/// Whether a write of `raw`'s sidecar is still recorded, so the file may not be a whole version. Looks only; unreadable
/// records count.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn left_unsettled(app: &PhotocraftApp, raw: &RawOpen) -> bool {
    let (Some(path), Some(backups)) = (raw.path.as_deref(), app.services.sidecar_backups.as_deref()) else { return false };
    !app.session.prefs().raw_defaults.ignore_xmp_sidecars && photocraft_io::xmp_sidecar::pending_raw(path, backups).unwrap_or(true)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn left_unsettled(_: &PhotocraftApp, _: &RawOpen) -> bool {
    false
}

/// Settles an interrupted write of `path`'s sidecar as the raw is opened. One that can't be settled leaves the sidecar
/// and both versions as they are: a notice says so, once while it shows, with where the versions are kept.
fn recover(app: &mut PhotocraftApp, path: &str) {
    if let Err(error) = settle(app, path) {
        log::warn!("{path}: an interrupted sidecar write was not recovered: {error}");
        let name = crate::file_open::display_name(&sidecar_path(path));
        let message = crate::i18n::fmt(tl!("An interrupted save of {name} could not be settled: {error}"), &[("name", &name), ("error", &error)]);
        if !crate::notices::shown_titled(app, &message) {
            crate::notices::error(app, message);
        }
    }
}

/// The sidecar there is beside `path`, as it is now.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn sidecar_bytes(path: &str) -> Option<std::sync::Arc<Vec<u8>>> {
    let sidecar = photocraft_io::xmp_sidecar::find(path).ok().flatten()?;
    read_bounded(&sidecar).map(std::sync::Arc::new)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn sidecar_bytes(_: &str) -> Option<std::sync::Arc<Vec<u8>>> {
    None
}

/// Settles an interrupted write to `path`'s sidecar. An error when that can't be done: nothing is
/// then to be written, moved to the trash or reported as saved for this raw.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn settle(app: &PhotocraftApp, path: &str) -> Result<(), String> {
    if app.automation_input || app.session.authorize.is_some() {
        return Ok(());
    }
    match app.services.sidecar_backups.as_deref() {
        Some(backups) => photocraft_io::xmp_sidecar::recover_raw(path, backups).map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn settle(_: &PhotocraftApp, _: &str) -> Result<(), String> {
    Ok(())
}

/// At the start of the app: settles the sidecar saves an earlier run left cut off, whichever photos are opened later.
/// What can't be settled stays as it is, and one notice names each sidecar and says where its two versions are kept.
/// Once a run, and never for a control or MCP request, which settles nothing.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn settle_interrupted(app: &mut PhotocraftApp) {
    if app.raw_saves_checked || app.automation_input || app.session.authorize.is_some() || app.session.prefs().raw_defaults.ignore_xmp_sidecars {
        return;
    }
    app.raw_saves_checked = true;
    let Some(backups) = app.services.sidecar_backups.clone() else { return };
    let unsettled = match photocraft_io::xmp_sidecar::recover_all(&backups) {
        Ok(unsettled) => unsettled,
        Err(error) => {
            log::warn!("{}: the interrupted sidecar saves could not be listed: {error}", backups.display());
            let message = crate::i18n::fmt(tl!("The folder of interrupted sidecar saves could not be read: {error}"), &[("error", &error.to_string())]);
            crate::notices::error(app, message);
            return;
        }
    };
    if unsettled.is_empty() {
        return;
    }
    let mut lines = Vec::new();
    for left in &unsettled {
        let file = left.sidecar.clone().unwrap_or_else(|| left.backup.display().to_string());
        log::warn!("{file}: an interrupted sidecar write was not recovered: {}", left.error);
        if lines.len() < 10 {
            lines.push(format!("{file}: {}", left.error));
        }
    }
    if unsettled.len() > lines.len() {
        lines.push("…".to_string());
    }
    let title =
        tl!("Earlier saves of XMP sidecars were interrupted and could not be settled. The files are as they were left, and both versions of each are kept")
            .to_string();
    app.ui.status = title.clone();
    app.ui.status_error = true;
    crate::notices::post(app, title, lines, crate::notices::Tone::Bad, None);
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn settle_interrupted(_: &mut PhotocraftApp) {}

/// Keep the develop settings beside the raw file (Camera Raw Defaults › Write xmp sidecars):
/// written into the sidecar there is, or a new one when the settings aren't the defaults, so a
/// file reopens as it was developed. `loaded` are the settings the open started from: nothing
/// is written when neither they nor the rating or label changed. Never for a control or MCP
/// request (it has no authority to write beside the user's files). A sidecar that can't be written
/// is reported in a notice, and is an error when the user's changes would be lost with it.
pub(super) fn write_sidecar(app: &mut PhotocraftApp, raw: &RawOpen, params: &CameraRaw, loaded: Option<&CameraRaw>) -> Result<(), String> {
    let defaults = &app.session.prefs().raw_defaults;
    if defaults.ignore_xmp_sidecars || !defaults.write_xmp_sidecars {
        return Ok(());
    }
    // After an unverified write the file may not hold what was loaded, so that is settled by storing again.
    if raw.unconfirmed.is_none() && raw.sidecar_saved.as_deref().or(loaded) == Some(params) && changed_marks(raw) == (None, None) {
        // Nothing to write, but the raw isn't handed on while an earlier write is unresolved.
        let Some(path) = raw.path.as_deref() else { return Ok(()) };
        return settle(app, path).map_err(|error| {
            let name = crate::file_open::display_name(&sidecar_path(path));
            let message = crate::i18n::fmt(tl!("Could not write {name}: {error}"), &[("name", &name), ("error", &error)]);
            crate::notices::error(app, message.clone());
            message
        });
    }
    // Nothing of the user's is lost when only the settings a raw starts with can't be written.
    let untouched = loaded.is_none() && changed_marks(raw) == (None, None) && raw.initial_auto.as_deref().cloned().unwrap_or_default() == *params;
    match store_sidecar(app, raw, params, loaded) {
        Stored::Failed if !untouched => Err(tl!("Some settings could not be saved; the raws stay open").to_string()),
        _ => Ok(()),
    }
}

/// The rating and the label of `raw`, each when it differs from what it opened with. Labels are
/// compared as the filmstrip shows them, so one it has no swatch for is left in the file.
fn changed_marks(raw: &RawOpen) -> (Option<u8>, Option<Option<&str>>) {
    let (now, read) = (shown_marks(&raw.marks), shown_marks(&raw.read_marks));
    let rating = (now.rating != read.rating).then_some(raw.marks.rating);
    let label = (now.label != read.label).then_some(raw.marks.label.as_deref());
    (rating, label)
}

/// `marks` as the dialog's tile holds them (`filmstrip::film_item`): a label is one of its colours
/// or none.
fn shown_marks(marks: &photocraft_io::camera_raw_xmp::Marks) -> photocraft_io::camera_raw_xmp::Marks {
    let label = marks.label.as_deref().and_then(RawLabel::from_xmp).map(|label| label.xmp_name().to_owned());
    photocraft_io::camera_raw_xmp::Marks { rating: marks.rating.min(5), label }
}

/// What [`store_sidecar`] did.
#[derive(Debug, PartialEq)]
pub(super) enum Stored {
    /// Written: the sidecar's name.
    Written(String),
    /// The sidecar holds these already. No write was requested.
    Unchanged,
    /// Nothing to keep: default settings, no rating or label, and no sidecar to update.
    Defaults,
    /// This raw can't keep a sidecar here: an automation request, a DNG without one, a raw without
    /// a path, or no file writer.
    Skipped,
    /// The write failed (already reported in a notice).
    Failed,
}

/// Writes `params`, with `raw`'s rating and label, to `raw`'s sidecar for the explicit Done action,
/// even when automatic writing is off. Automation and Ignore remain hard stops. An existing sidecar
/// is edited in place (`opened` are the settings the edit started from); one is created only when
/// there is none.
pub(super) fn store_sidecar(app: &mut PhotocraftApp, raw: &RawOpen, params: &CameraRaw, opened: Option<&CameraRaw>) -> Stored {
    if app.automation_input || app.session.authorize.is_some() {
        log::info!("{}: sidecar not written for an automation request", raw.name);
        return Stored::Skipped;
    }
    if app.session.prefs().raw_defaults.ignore_xmp_sidecars {
        log::info!("{}: sidecar not written because sidecars are ignored", raw.name);
        return Stored::Skipped;
    }
    let Some(path) = raw.path.as_deref() else { return Stored::Skipped };
    // A raw that let its develop go, whose file is no longer the one that joined the dialog: what would be written is
    // the other photograph's now. Nothing is, and the caller keeps the raw where its changes are.
    if let Err(error) = super::resident::same_file_beside(app, raw) {
        crate::notices::error(app, error);
        return Stored::Skipped;
    }
    let failed = |app: &mut PhotocraftApp, name: &str, error: &str| {
        crate::notices::error(app, crate::i18n::fmt(tl!("Could not write {name}: {error}"), &[("name", name), ("error", error)]));
        Stored::Failed
    };
    // A photo whose file is another one now keeps its changes in the dialog, also where the sidecar needs no write for
    // them. Each write asks this again. Auto's settings are what a photo that got them started with.
    let started = raw.initial_auto.as_deref().or(opened);
    let changed = started != Some(params) || changed_marks(raw) != (None, None) || raw.sidecar_saved.as_deref().is_some_and(|saved| saved != params);
    if (raw.trash || raw.unconfirmed.is_some() || changed) && super::filmstrip::another_file_there(raw) {
        let _ = failed(app, &crate::file_open::display_name(&sidecar_path(path)), tl!("the file has changed since it was opened"));
        return Stored::Skipped;
    }
    if let Err(error) = settle(app, path) {
        return failed(app, &crate::file_open::display_name(&sidecar_path(path)), &error);
    }
    // An unverified earlier write counts from here if the file holds it: settling has just synced and recorded it.
    let mut raw = raw.clone();
    if let Some(earlier) = raw.unconfirmed.clone()
        && sidecar_bytes(path).is_some_and(|now| *now == earlier.bytes)
    {
        let wrote = RawOpen { marks: earlier.marks.clone(), ..raw.clone() };
        remember_saved(app, &wrote, &earlier.params, earlier.seen.clone());
        raw.sidecar_saved = Some(std::sync::Arc::new(earlier.params.clone()));
        raw.read_marks = earlier.marks.clone();
        raw.sidecar_seen = earlier.seen.clone();
    }
    let raw = &raw;
    // Settings the user didn't choose (Auto, or the first settings of a raw nothing was read for) never go into a
    // sidecar there is: only a new one gets them.
    let starting = raw.sidecar_saved.is_none() && raw.initial_auto.as_deref().map_or(opened.is_none(), |auto| auto == params);
    let opened = if starting { Some(params) } else { raw.sidecar_saved.as_deref().or(raw.initial_auto.as_deref()).or(opened) };
    // A sidecar that was there but not read is not written over: nothing tells what it held.
    if let Some(error) = &raw.sidecar_unread
        && (opened != Some(params) || changed_marks(raw) != (None, None))
    {
        return failed(app, &crate::file_open::display_name(&sidecar_path(path)), error);
    }
    match find_sidecar(path) {
        Err(error) => failed(app, &crate::file_open::display_name(&sidecar_path(path)), &error),
        Ok(Some(sidecar)) => {
            let name = crate::file_open::display_name(&sidecar);
            match update_sidecar(app, &sidecar, raw, params, opened) {
                Ok(Updated::Unchanged) => Stored::Unchanged,
                // Someone else gave the file the same values: going back from them is a change to write.
                Ok(Updated::Held(seen)) => {
                    remember_saved(app, raw, params, seen);
                    Stored::Unchanged
                }
                Ok(Updated::Written(seen)) => {
                    remember_saved(app, raw, params, seen);
                    Stored::Written(name)
                }
                // The file holds these although the save failed, so going back to an earlier value still has to be
                // written.
                Ok(Updated::Unrecorded(seen, error)) => {
                    remember_saved(app, raw, params, seen);
                    failed(app, &name, &error)
                }
                Ok(Updated::Unknown(unconfirmed, error)) => {
                    let unconfirmed: std::sync::Arc<Unconfirmed> = unconfirmed.into();
                    copies_of(app, raw.document, |kept| kept.unconfirmed = Some(unconfirmed.clone()));
                    failed(app, &name, &error)
                }
                Err(error) => failed(app, &name, &error),
            }
        }
        // Removed or renamed since the photo opened: no replacement is made.
        Ok(None) if raw.sidecar_seen.is_some() => {
            if opened == Some(params) && changed_marks(raw) == (None, None) {
                return Stored::Unchanged;
            }
            let name = crate::file_open::display_name(&sidecar_path(path));
            failed(app, &name, tl!("the sidecar was removed after the photo was opened"))
        }
        Ok(None) if is_dng(path) => Stored::Skipped,
        Ok(None) if nothing_to_keep(raw, params) => Stored::Defaults,
        Ok(None) => {
            let sidecar = sidecar_path(path);
            let name = crate::file_open::display_name(&sidecar);
            let bytes = photocraft_io::camera_raw_xmp::save_sidecar(params, raw.crop, &raw.marks).into_bytes();
            // Right before the write, whatever is written: Auto's settings of a photo nobody changed come here unasked.
            // A file put there after this still gets the sidecar, as the write goes by the name.
            if super::filmstrip::another_file_there(raw) {
                let _ = failed(app, &name, tl!("the file has changed since it was opened"));
                return Stored::Skipped;
            }
            // Without replacing: a sidecar that has appeared meanwhile stays as it is.
            let Some(write) = app.services.write_new.as_mut() else { return Stored::Skipped };
            match write(&sidecar, &bytes) {
                // A photo about to be moved must have its sidecar on disk.
                Ok(()) if cfg!(not(target_arch = "wasm32")) && raw.trash && sidecar_bytes(path).is_none_or(|now| *now != bytes) => {
                    failed(app, &name, tl!("the new sidecar could not be read back"))
                }
                Ok(()) => {
                    remember_saved(app, raw, params, Some(std::sync::Arc::new(bytes)));
                    Stored::Written(name)
                }
                Err(error) => {
                    // Published, though the save could not be completed: later changes count from what is there.
                    if sidecar_bytes(path).is_some_and(|now| *now == bytes) {
                        remember_saved(app, raw, params, Some(std::sync::Arc::new(bytes)));
                    }
                    failed(app, &name, &error)
                }
            }
        }
    }
}

/// Whether a new sidecar would hold nothing: the plain defaults with no rating or label. Where Auto is the start, the
/// plain defaults are the user's choice and are kept: without a sidecar the photo would open with Auto again.
fn nothing_to_keep(raw: &RawOpen, params: &CameraRaw) -> bool {
    params.is_identity() && raw.marks.is_empty() && raw.initial_auto.as_deref().is_none_or(|auto| auto == params)
}

/// The raw may stay in the dialog (another one failed): changes are now measured from this write.
fn remember_saved(app: &mut PhotocraftApp, raw: &RawOpen, params: &CameraRaw, seen: Seen) {
    copies_of(app, raw.document, |kept| {
        kept.sidecar_saved = Some(std::sync::Arc::new(params.clone()));
        kept.read_marks = raw.marks.clone();
        kept.sidecar_seen = seen.clone();
        kept.unconfirmed = None;
    });
}

/// `change` on every copy the dialog holds of the raw that is document `document`.
pub(super) fn copies_of(app: &mut PhotocraftApp, document: photocraft_doc::DocId, mut change: impl FnMut(&mut RawOpen)) {
    let shown = app.raw.as_mut().and_then(|session| session.raw_open.as_mut());
    for kept in app.raw_shelf.iter_mut().map(|held| &mut held.raw).chain(shown) {
        if kept.document == document {
            change(kept);
        }
    }
}

/// Gives `raw`, a copy taken before a write, what [`remember_saved`] has recorded since.
pub(super) fn refresh_saved(app: &PhotocraftApp, raw: &mut RawOpen) {
    let shown = app.raw.as_ref().and_then(|session| session.raw_open.as_ref());
    if let Some(kept) = app.raw_shelf.iter().map(|held| &held.raw).chain(shown).find(|kept| kept.document == raw.document) {
        raw.sidecar_saved = kept.sidecar_saved.clone();
        raw.sidecar_seen = kept.sidecar_seen.clone();
        raw.read_marks = kept.read_marks.clone();
        raw.unconfirmed = kept.unconfirmed.clone();
    }
}

/// What [`RawOpen::sidecar_seen`] holds.
type Seen = Option<std::sync::Arc<Vec<u8>>>;

/// What [`update_sidecar`] did. `Seen` is what later changes are compared with: the sidecar as seen at opening, with
/// these changes and none that others made since.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
enum Updated {
    Unchanged,
    /// The file holds the user's changes already.
    Held(Seen),
    Written(Seen),
    /// The file holds them, but the save could not be completed.
    Unrecorded(Seen, String),
    /// A write was started and could not be verified.
    Unknown(Box<Unconfirmed>, String),
}

#[cfg(not(target_arch = "wasm32"))]
fn find_sidecar(path: &str) -> Result<Option<String>, String> {
    photocraft_io::xmp_sidecar::find(path).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn find_sidecar(_: &str) -> Result<Option<String>, String> {
    Ok(None)
}

/// Merges the changes into the sidecar there is and rewrites it in place. `Err` when nothing was written.
#[cfg(not(target_arch = "wasm32"))]
fn update_sidecar(app: &PhotocraftApp, sidecar: &str, raw: &RawOpen, params: &CameraRaw, opened: Option<&CameraRaw>) -> Result<Updated, String> {
    use photocraft_io::xmp_sidecar::WriteState;
    let (rating, label) = changed_marks(raw);
    // Nothing the user changed: not even a sidecar that can't be read is a failure.
    if opened == Some(params) && rating.is_none() && label.is_none() {
        return Ok(Updated::Unchanged);
    }
    let old = read_bounded(sidecar).ok_or(tl!("not a readable file of a supported size"))?;
    let merge = |into: &[u8], seen: Option<&[u8]>| photocraft_io::camera_raw_xmp::merge_sidecar(into, seen, opened, params, rating, label);
    let new = merge(&old, raw.sidecar_seen.as_deref().map(Vec::as_slice))?;
    let seen = match &raw.sidecar_seen {
        Some(seen) if new == old => {
            let noted = photocraft_io::camera_raw_xmp::note_held(seen, opened, params, rating, label);
            Some(noted.map_or_else(|_| seen.clone(), std::sync::Arc::new))
        }
        // A snapshot that can't be merged into stays as it was, which at worst gives a conflict later.
        Some(seen) => Some(merge(seen, Some(seen)).map_or_else(|_| seen.clone(), std::sync::Arc::new)),
        // The sidecar appeared after the photo opened. Only these changes are known of it.
        None => {
            let settings = if opened == Some(params) { "" } else { r#" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:HasSettings="False""# };
            let nothing = format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about=""{settings}/></rdf:RDF></x:xmpmeta>"#
            );
            merge(nothing.as_bytes(), Some(nothing.as_bytes())).ok().map(std::sync::Arc::new)
        }
    };
    if new == old {
        return Ok(Updated::Held(seen));
    }
    let backups = app.services.sidecar_backups.as_deref().ok_or(tl!("there is no private folder for its backup"))?;
    // As for a new sidecar ([`store_sidecar`]): asked right before the write.
    if super::filmstrip::another_file_there(raw) {
        return Err(tl!("the file has changed since it was opened").to_string());
    }
    let outcome = photocraft_io::xmp_sidecar::update(std::path::Path::new(sidecar), &old, &new, backups);
    match outcome {
        Ok(()) => Ok(Updated::Written(seen)),
        Err(error) => match photocraft_io::xmp_sidecar::write_state(&error) {
            WriteState::Verified => Ok(Updated::Unrecorded(seen, error.to_string())),
            WriteState::Unknown => {
                let unconfirmed = Unconfirmed { bytes: new, params: params.clone(), marks: raw.marks.clone(), seen };
                Ok(Updated::Unknown(Box::new(unconfirmed), error.to_string()))
            }
            WriteState::Untouched => Err(error.to_string()),
        },
    }
}

#[cfg(target_arch = "wasm32")]
fn update_sidecar(_: &PhotocraftApp, _: &str, _: &RawOpen, _: &CameraRaw, _: Option<&CameraRaw>) -> Result<Updated, String> {
    Ok(Updated::Unchanged)
}

/// The bytes of the regular file at `path` when it holds at most
/// [`photocraft_io::camera_raw_xmp::MAX_XMP_BYTES`]; `None` for anything else (missing, a folder,
/// a pipe or device that might never end, larger). Never reads more than the cap plus one byte, and
/// never blocks opening a pipe.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_bounded(path: &str) -> Option<Vec<u8>> {
    // One nonblocking open judged by the opened handle (regular file, at most the cap): a name
    // checked and then opened again could be swapped for a pipe in between.
    photocraft_format::read_file_limited(std::path::Path::new(path), photocraft_io::camera_raw_xmp::MAX_XMP_BYTES as u64).ok()
}

/// Save Settings…: the dialog's settings as a Camera Raw `.xmp` settings file.
pub(super) fn save_settings(app: &mut PhotocraftApp) -> Result<Value, String> {
    let current = settings(app).ok_or(tl!("RAW Develop isn't open"))?;
    let bytes = photocraft_io::camera_raw_xmp::save(current).into_bytes();
    app.pick_save("RAW Develop Settings.xmp", move |app, path| {
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        Ok(json!({"path": path}))
    })
}

/// Load Settings…: applies a Camera Raw `.xmp` settings file's supported settings over the
/// dialog's; the status bar names how many were not supported.
pub(super) fn load_settings(app: &mut PhotocraftApp) -> Result<Value, String> {
    settings(app).ok_or(tl!("RAW Develop isn't open"))?;
    app.pick_file_bytes_filtered(&["xmp"], |app, name, bytes| {
        let file = crate::file_open::display_name(&name);
        let original = app.raw.as_ref().ok_or(tl!("RAW Develop isn't open"))?.original.clone();
        let ctx = app.ctx().clone();
        let workspace = hosted_mut(app).ok_or(tl!("RAW Develop isn't open"))?.workspace_mut();
        let mut next = workspace.session().clone();
        let mut report = photocraft_io::camera_raw_xmp::load(&mut next, &bytes).map_err(|e| format!("{file}: {e}"))?;
        // A crop only applies as a raw file opens; the filter has none, so it is not supported.
        if report.crop.take().is_some() {
            report.applied = report.applied.saturating_sub(1);
            report.ignored.extend(photocraft_io::camera_raw_xmp::CROP_KEYS.iter().take(4).map(|k| k.to_string()));
        }
        next.validate_changes(&original).map_err(|e| format!("{file}: {e}"))?;
        // One history step; nothing changes when the file holds the settings already.
        workspace.load(&ctx, next);
        app.ui.status_error = false;
        app.ui.status = if report.ignored.is_empty() {
            crate::i18n::fmt(tl!("Loaded RAW Develop settings from {file}"), &[("file", &file)])
        } else {
            let template = "Loaded RAW Develop settings from {file} ({n} not supported)";
            crate::i18n::fmt(tl!(template), &[("file", &file), ("n", &report.ignored.len().to_string())])
        };
        Ok(json!({"applied": report.applied, "ignored": report.ignored}))
    })
}

pub(super) fn report_file_error(app: &mut PhotocraftApp, r: Result<Value, String>) {
    if let Err(e) = r
        && e != crate::file_dialog::CANCELLED
    {
        app.ui.status_error = true;
        app.ui.status = e;
    }
}
