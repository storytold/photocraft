//! Open with photos marked for deletion: their files go to the trash once every raw it opens has opened, also the ones
//! that develop in the background. If one fails, no file is moved, and a file opened again meanwhile stays.

use super::filmstrip::{first_settings, trash_marked};
use super::sidecar::{edited, read_sidecar, sidecar_path, write_sidecar};
use super::{CameraRaw, PhotocraftApp, RawOpen, hosted};
use crate::file_open::names_same_file;
use photocraft_io::FileIdentity;

/// A raw marked for deletion in a dialog that Open closed.
pub(crate) struct Marked {
    raw: RawOpen,
    /// Its settings and the ones they started from: its sidecar keeps them if the file stays.
    settings: CameraRaw,
    loaded: Option<CameraRaw>,
    /// The sidecar as it was at Open, or why it could not be read: one changed since then holds a newer edit.
    sidecar: Result<Option<FileIdentity>, String>,
    /// A raw opened with it failed: the file stays.
    keep: bool,
    /// The photo could not be reached to write its sidecar: the settings wait here until it is opened again.
    lost: bool,
    again: Again,
}

/// Whether the file of a [`Marked`] raw was opened again. Then it stays, unless it is marked once more.
#[derive(Clone, Copy, PartialEq)]
enum Again {
    No,
    /// Its open began, and may have ended without a document.
    Opening,
    Opened(photocraft_doc::DocId),
}

/// The raws marked for deletion in the dialog: the `shown` one, with its `settings`, and those of the filmstrip.
pub(super) fn marked(app: &PhotocraftApp, shown: &RawOpen, settings: &CameraRaw, original: &CameraRaw) -> Vec<Marked> {
    // The file's bytes and its decode are not needed any more.
    let light = |raw: RawOpen| RawOpen { bytes: None, decoded: None, ..raw };
    let mark =
        |raw: RawOpen, settings, loaded| Marked { sidecar: sidecar_now(&raw), raw: light(raw), settings, loaded, keep: false, lost: false, again: Again::No };
    let shown_mark = shown.trash.then(|| mark(shown.clone(), settings.clone(), Some(original.clone())));
    let held = app.raw_shelf.iter().filter(|held| held.raw.trash && held.raw.document != shown.document).map(|held| {
        let mut raw = held.raw.clone();
        let (settings, loaded) = match &held.kept {
            Some((settings, original)) => (settings.clone(), Some(original.clone())),
            None => first_settings(app, &mut raw),
        };
        mark(raw, settings, loaded)
    });
    shown_mark.into_iter().chain(held).collect()
}

/// Leaves `marked` to [`settle`], as Open begins. A control or MCP request has no authority over the user's files: the
/// names of the files it leaves where they are.
pub(super) fn queue(app: &mut PhotocraftApp, marked: Vec<Marked>) -> Vec<String> {
    if app.automation_input || app.session.authorize.is_some() {
        return marked.into_iter().map(|marked| marked.raw.name).collect();
    }
    app.raw_trash.extend(marked);
    Vec::new()
}

/// A raw could not be opened: every file still to be moved stays.
pub(super) fn open_failed(app: &mut PhotocraftApp) {
    app.raw_trash.iter_mut().for_each(|marked| marked.keep = true);
}

/// The file at `path` is being opened, or was opened as `document`.
pub(crate) fn opened_again(app: &mut PhotocraftApp, path: &str, document: Option<photocraft_doc::DocId>) {
    let name = |path: &str| std::path::Path::new(path).file_name().map(|name| name.to_string_lossy().to_lowercase());
    for marked in &mut app.raw_trash {
        // The drive of a photo out of reach is asked only when its name is opened: a dead one answers after seconds.
        let near = |at: &str| !marked.lost || name(at) == name(path);
        if marked.raw.path.as_deref().is_some_and(|at| near(at) && names_same_file(at, path)) {
            marked.again = document.map_or(Again::Opening, Again::Opened);
        }
    }
}

/// The file at `path` when it holds `bytes`, for an open that was given the bytes and not the file they came from.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn file_with(path: &str, bytes: &[u8]) -> Option<FileIdentity> {
    let path = std::path::Path::new(path);
    let file = FileIdentity::of_path(path).ok()?;
    let same = photocraft_format::read_file_limited(path, bytes.len() as u64).is_ok_and(|now| now == bytes);
    (same && FileIdentity::of_path(path).is_ok_and(|now| now == file)).then_some(file)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn file_with(_: &str, _: &[u8]) -> Option<FileIdentity> {
    None
}

/// What is at the path of a raw now. Only [`Self::Same`] has the raw's own sidecar beside it.
pub(super) enum AtPath {
    /// The file it was opened from. Also for a raw without a path, and where the system has no file identity to compare.
    Same,
    /// Another file, or one not known to be the same.
    Another,
    /// The file can't be reached now, for this reason.
    Unknown(String),
}

pub(super) fn at_path(raw: &RawOpen) -> AtPath {
    raw.path.as_deref().map_or(AtPath::Same, |path| judge(raw.file.as_ref(), FileIdentity::of_path(path.as_ref())))
}

pub(super) fn judge(opened: Option<&FileIdentity>, now: std::io::Result<FileIdentity>) -> AtPath {
    match (opened, now) {
        (Some(opened), Ok(now)) if *opened == now => AtPath::Same,
        (_, Ok(_)) => AtPath::Another,
        (None, Err(error)) if error.kind() == std::io::ErrorKind::Unsupported => AtPath::Same,
        (_, Err(error)) => AtPath::Unknown(error.to_string()),
    }
}

/// The sidecar of `raw`, `None` when there is none. One that can't be read, or whose photo can't, is not a missing one.
fn sidecar_now(raw: &RawOpen) -> Result<Option<FileIdentity>, String> {
    use std::io::ErrorKind::{NotFound, Unsupported};
    let Some(path) = raw.path.as_deref() else { return Ok(None) };
    match (FileIdentity::of_path(sidecar_path(path).as_ref()), at_path(raw)) {
        (Ok(sidecar), _) => Ok(Some(sidecar)),
        (Err(error), AtPath::Same | AtPath::Another) if matches!(error.kind(), NotFound | Unsupported) => Ok(None),
        (Err(error), _) => Err(error.to_string()),
    }
}

/// Whether something else changed the sidecar of `marked` since Open: its newer edit stays, and a notice tells of the
/// older one. Not while sidecars are ignored: nothing reads or writes it then. An error when it can't be read now.
fn newer_sidecar(app: &mut PhotocraftApp, marked: &Marked) -> Result<bool, String> {
    if app.session.prefs().raw_defaults.ignore_xmp_sidecars {
        return Ok(false);
    }
    let now = sidecar_now(&marked.raw)?;
    let newer =
        marked.sidecar.as_ref().map_or_else(|_| now.is_some() != marked.raw.original_from_sidecar || !holds_first_settings(marked), |then| now != *then);
    if newer && edited(&marked.raw, &marked.settings, marked.loaded.as_ref()) {
        let name = sidecar_path(marked.raw.path.as_deref().unwrap_or(&marked.raw.name));
        notice(app, tl!("Kept {name}: it was changed after Open"), &crate::file_open::display_name(&name));
    }
    Ok(newer)
}

/// Whether the sidecar of `marked`, if it has one, holds the settings and marks the raw started from.
fn holds_first_settings(marked: &Marked) -> bool {
    let raw = &marked.raw;
    !raw.original_from_sidecar
        || raw
            .path
            .as_deref()
            .and_then(read_sidecar)
            .is_some_and(|(settings, report, _)| Some(&settings) == marked.loaded.as_ref() && report.marks == raw.read_marks)
}

/// A raw still to be moved that was opened again is back with its mark and the settings, rating and label it had, which
/// its sidecar now keeps, unless that holds a newer edit. Another photo opened from its path keeps its own.
pub(super) fn take_back(app: &mut PhotocraftApp) {
    // An automation request can't write the settings to the sidecar: the next pass does.
    if app.raw_trash.is_empty() || app.automation_input || app.session.authorize.is_some() {
        return;
    }
    for place in 0..app.raw_shelf.len() {
        let Some(document) = app.raw_shelf.get(place).filter(|held| held.kept.is_none()).map(|held| held.raw.document) else { continue };
        let (mut again, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut app.raw_trash).into_iter().partition(|marked| marked.again == Again::Opened(document));
        app.raw_trash = waiting;
        let Some(marked) = again.pop() else { continue };
        if marked.raw.file.is_none() || app.raw_shelf.get(place).is_none_or(|held| held.raw.file != marked.raw.file) {
            notice(app, tl!("Kept {name}: it is not the file that was marked"), &marked.raw.name);
            continue;
        }
        if let Some(held) = app.raw_shelf.get_mut(place) {
            held.raw.trash = true;
        }
        // Out of reach again, or its sidecar is: the dialog keeps the edit, and nothing is written.
        let newer = match at_path(&marked.raw) {
            AtPath::Same => newer_sidecar(app, &marked).ok(),
            AtPath::Another | AtPath::Unknown(_) => None,
        };
        if newer == Some(true) {
            continue;
        }
        let Marked { raw, settings, loaded, .. } = marked;
        let written = newer.is_some() && write_sidecar(app, &raw, &settings, loaded.as_ref());
        let Some(held) = app.raw_shelf.get_mut(place) else { continue };
        held.raw.crop = raw.crop;
        held.raw.demosaic = raw.demosaic;
        held.raw.marks = raw.marks.clone();
        // What the sidecar holds now is what the raw starts from, so an edit taken back is written too.
        if written {
            held.raw.read_marks = raw.marks;
            held.raw.initial_auto = None;
            held.raw.original_from_sidecar = true;
            held.kept = Some((settings.clone(), settings));
        } else {
            held.raw.read_marks = raw.read_marks;
            held.raw.initial_auto = raw.initial_auto;
            held.raw.original_from_sidecar = raw.original_from_sidecar;
            held.kept = Some((settings, loaded.unwrap_or_default()));
        }
    }
}

#[cfg(test)]
impl Marked {
    pub(super) fn is_of(&self, path: &str) -> bool {
        self.raw.path.as_deref() == Some(path)
    }
}

/// Whether a raw of the filmstrip still waits for [`take_back`], which an automation request leaves to the next pass.
pub(super) fn to_take_back(app: &PhotocraftApp) -> bool {
    app.raw_shelf.iter().any(|held| held.kept.is_none() && app.raw_trash.iter().any(|marked| marked.again == Again::Opened(held.raw.document)))
}

/// Takes the mark off the raws that joined behind the dialog: they have no tile, so nobody sees that Open or Done would
/// move their files.
pub(super) fn keep_unseen(app: &mut PhotocraftApp) {
    let Some(tiles) = hosted(app).map(|shown| shown.workspace().items().len()) else { return };
    let shown = app.raw.as_ref().and_then(|session| session.raw_open.as_ref()).map(|raw| raw.document);
    let unseen = app.raw_shelf.iter_mut().skip(tiles).filter(|held| held.raw.trash && Some(held.raw.document) != shown);
    let names: Vec<String> = unseen
        .map(|held| {
            held.raw.trash = false;
            held.raw.name.clone()
        })
        .collect();
    for name in &names {
        notice(app, tl!("Kept {name}: RAW Develop did not show it"), name);
    }
}

fn notice(app: &mut PhotocraftApp, template: &str, name: &str) {
    crate::notices::error(app, crate::i18n::fmt(template, &[("name", name)]));
}

/// Whether the file of `marked` is still being opened again, also by an open that began before it was marked, or waits
/// for that.
fn opening_again(app: &PhotocraftApp, marked: &Marked) -> bool {
    let Some(path) = marked.raw.path.as_deref().filter(|_| !matches!(marked.again, Again::Opened(_))) else { return false };
    let opens = app.jobs.opens.iter().filter_map(|open| open.path.as_deref().or(open.error_source.as_deref()));
    let queued = app.jobs.pending_opens.iter().map(|open| open.path.as_str());
    let behind_a_prompt = app.held_opens.iter().filter_map(|held| held.path.as_deref());
    opens.chain(queued).chain(behind_a_prompt).any(|open| names_same_file(open, path))
}

/// The photo of `marked` or its sidecar can't be reached, for the reason `error`: its settings, when they were to be
/// saved, wait until it is opened again ([`take_back`]). Its file is not moved any more.
fn wait_for_photo(app: &mut PhotocraftApp, marked: Marked, error: &str) {
    let defaults = &app.session.prefs().raw_defaults;
    if defaults.ignore_xmp_sidecars || !defaults.write_xmp_sidecars || !edited(&marked.raw, &marked.settings, marked.loaded.as_ref()) {
        return;
    }
    let template = tl!("Settings of {name} not saved: the photo or its sidecar could not be read ({error}). Open it again to get them back");
    crate::notices::error(app, crate::i18n::fmt(template, &[("name", &marked.raw.name), ("error", error)]));
    app.raw_trash.push(Marked { lost: true, again: Again::No, ..marked });
}

/// Moves the marked files once no raw is opening any more. One that stays keeps its settings in its sidecar, unless
/// another file took its place, the sidecar holds a newer edit or its open failed: that raw is back in the filmstrip,
/// marked as it was. The settings of one that can't be reached wait for it.
pub(super) fn settle(app: &mut PhotocraftApp) {
    // At once, also while others develop: the settings of a raw that is back can change from now on.
    let shelf = &app.raw_shelf;
    app.raw_trash.retain(|marked| !shelf.iter().any(|held| held.raw.document == marked.raw.document));
    if app.raw_trash.is_empty() || !app.raw_redevelop.is_empty() || app.automation_input || app.session.authorize.is_some() {
        return;
    }
    let waiting = std::mem::take(&mut app.raw_trash);
    let (opening, waiting): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|marked| {
        let unread = marked.lost && !matches!(marked.again, Again::Opened(_));
        unread || opening_again(app, marked)
    });
    app.raw_trash = opening;
    let (stay, go): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|marked| marked.keep || marked.again != Again::No);
    for marked in &stay {
        let kept = if marked.keep { tl!("Kept {name}: a photo opened with it could not be opened") } else { tl!("Kept {name}: it was opened again") };
        notice(app, kept, &marked.raw.name);
    }
    let raws: Vec<RawOpen> = go.iter().map(|marked| marked.raw.clone()).collect();
    let (moved, kept) = trash_marked(app, &raws);
    let refused = go.into_iter().filter(|marked| kept.iter().any(|raw| raw.document == marked.raw.document));
    // Judged before the first one is written: a file marked twice has one sidecar.
    let mut to_write = Vec::new();
    for marked in stay.into_iter().chain(refused) {
        match at_path(&marked.raw) {
            AtPath::Same => match newer_sidecar(app, &marked) {
                Ok(false) => to_write.push(marked),
                Ok(true) => {}
                Err(error) => wait_for_photo(app, marked, &error),
            },
            AtPath::Another => {}
            AtPath::Unknown(error) => wait_for_photo(app, marked, &error),
        }
    }
    for marked in to_write {
        write_sidecar(app, &marked.raw, &marked.settings, marked.loaded.as_ref());
    }
    if !moved.is_empty() {
        app.ui.status = crate::i18n::fmt(tl!("Moved {files} to the trash"), &[("files", &moved.join(", "))]);
        app.ui.status_error = false;
    }
}
