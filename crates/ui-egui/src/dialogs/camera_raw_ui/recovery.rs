//! What an open RAW Develop review has not saved, kept for the next start.
//!
//! While the open-time dialog is open, the settings, ratings, labels and delete marks that differ from what the photos
//! opened with are written to the app's private folder ([`crate::Services::raw_review_recovery`]), at most once a
//! second. Done, Open and Cancel remove that record: the user has acted on the changes. A crash or a quit leaves it.
//!
//! The next start asks once whether to reopen those photos. Reopen opens them as File › Open does and puts the recorded
//! changes back into the dialog as unsaved changes; Discard removes the record; Not Now keeps it for the next start.
//! Nothing here writes a sidecar or moves a file: only Done and Open do, once the user chooses them. A photo whose file
//! or saved settings changed since the record was made gets nothing back, and the user is told. A delete mark goes back
//! only on the very file that was marked ([`FileId`]): a copy in its place, however alike, gets the rest without it.
//!
//! A path is not a photo. When another photo is recorded at the path of one still waiting for the answer, both records
//! are kept ([`merged`]), and Reopen gives the file that is there its own; the other stays on offer.
//!
//! The record is a file like any other: it may be cut short or damaged. One that can't be read is renamed where it
//! is, never removed or written over, and a notice names the file; the review that is open is then recorded as usual.
//! Settings read from a record are held to the limits a sidecar's are ([`photocraft_io::camera_raw_xmp::conform`]).

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use serde::{Deserialize, Serialize};

use super::filmstrip::{marks_differ, same_path, tile_marks};
use super::{CameraRaw, PhotocraftApp, RawOpen, Target, hosted};
use photocraft_io::camera_raw_xmp::Marks;
use web_time::Instant;

/// The open review's record.
const LIVE: &str = "review.json";
/// The record of earlier runs, waiting for the user's answer.
const OFFERED: &str = "offered.json";
/// A record longer than this is not read.
const MAX_BYTES: u64 = 64 << 20;
/// The record is written at most this often.
const EVERY: Duration = Duration::from_secs(1);
const VERSION: u32 = 1;
/// How many records that could not be read are kept set aside under names of their own.
const ASIDE_NAMES: u32 = 1000;

/// Which file a photo was, whatever it is called and holds: a copy with the same bytes and modification time is another.
///
/// On Windows the volume and the file's number on it, which NTFS gives to no other file; on FAT and exFAT, where it is
/// the place of the name in its folder, a file put there after the first was removed can have it too. On Unix the change
/// time as well, since an inode's number is used again: a file renamed or given other permissions is then not known.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileId {
    volume: u64,
    index: u64,
    /// Seconds and nanoseconds.
    changed: Option<(i64, i64)>,
}

impl FileId {
    /// `None` where the system or the volume doesn't say.
    fn of(file: &photocraft_io::FileIdentity) -> Option<Self> {
        #[cfg(windows)]
        return file.windows_file_id.map(|(volume, index)| Self { volume, index, changed: None });
        #[cfg(unix)]
        return Some(Self { volume: file.dev, index: file.ino, changed: Some((file.ctime_secs, file.ctime_nanos)) });
        #[cfg(not(any(windows, unix)))]
        {
            let _ = file;
            None
        }
    }
}

/// One photo's unsaved changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Photo {
    pub(super) path: String,
    pub(super) name: String,
    /// The photo file's length and modification time (seconds and nanoseconds) when it joined the dialog.
    pub(super) len: u64,
    pub(super) modified: (u64, u32),
    /// What the photo file held then. A record without it gives nothing back.
    #[serde(default)]
    pub(super) content: Option<photocraft_io::ContentDigest>,
    /// Which file it was. A record without it gives no delete mark back.
    #[serde(default)]
    pub(super) file_id: Option<FileId>,
    /// What its sidecar held then, or what the dialog wrote to it since; `None` when there was none.
    #[serde(default)]
    pub(super) sidecar: Option<photocraft_io::ContentDigest>,
    /// The edited settings with the settings they were made from; `None` when the settings are as the photo opened, or as
    /// the dialog saved them since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) settings: Option<Edited>,
    /// The rating and label the photo opened with, and the ones the dialog showed.
    pub(super) read_rating: u8,
    pub(super) read_label: Option<String>,
    pub(super) rating: u8,
    pub(super) label: Option<String>,
    /// Marked for deletion.
    pub(super) delete: bool,
    /// Another record has the same path and content: this one goes back only to the file `file_id` names.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) only_that_file: bool,
}

impl Photo {
    /// Whether both records are known to be of one photo. The content alone doesn't say so: a copy has the same.
    fn same_photo(&self, other: &Photo) -> bool {
        self.content.is_some() && self.content == other.content && self.file_id.is_some() && self.file_id == other.file_id
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Edited {
    pub(super) from: CameraRaw,
    pub(super) to: CameraRaw,
}

#[derive(Deserialize)]
struct Record {
    version: u32,
    photos: Vec<Photo>,
}

#[derive(Serialize)]
struct RecordRef<'a> {
    version: u32,
    photos: &'a [Photo],
}

/// The app's side of the record.
#[derive(Default)]
pub(crate) struct Recovery {
    /// An earlier run's record has been taken in, as is done once.
    adopted: bool,
    /// The record can't be kept in this run: an earlier one could neither be read nor set aside, and is not written
    /// over.
    blocked: bool,
    /// The question has been asked in this run.
    asked: bool,
    /// What earlier runs left unsaved and the user has not settled.
    pub(super) offered: Vec<Photo>,
    /// The user chose Reopen: an offered photo that joins the dialog gets its changes back.
    restoring: bool,
    /// The offered records that were put back and are not yet in a newer record or acted on.
    applied: Vec<Photo>,
    /// The open review's record as last written; `None` while there is no such file.
    written: Option<Vec<Photo>>,
    /// When the record was last compared.
    at: Option<Instant>,
    /// A failed write has been reported, and no record was written since.
    failed: bool,
}

/// The prompt's tag.
struct Offer;

fn read(path: &Path) -> Result<Vec<Photo>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    };
    if meta.len() > MAX_BYTES {
        return Err("the record is too large".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let record: Record = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if record.version != VERSION {
        return Err(format!("record version {} is not known", record.version));
    }
    let mut photos = record.photos;
    // The settings are put back into the dialog: they pass the limits a sidecar's settings pass when it is loaded.
    for photo in &mut photos {
        if let Some(edited) = &mut photo.settings {
            for settings in [&mut edited.from, &mut edited.to] {
                photocraft_io::camera_raw_xmp::conform(settings).map_err(|error| format!("{}: {error}", photo.name))?;
            }
        }
    }
    Ok(photos)
}

/// Renames the record at `path` to the first free `<name>.unreadable-<n>.json` beside it, and says which. No file is
/// replaced: a name that is taken is passed over.
fn set_aside(path: &Path) -> Result<PathBuf, String> {
    let stem = path.file_stem().and_then(|stem| stem.to_str()).ok_or("the record has no name")?;
    for n in 1..=ASIDE_NAMES {
        let aside = path.with_file_name(format!("{stem}.unreadable-{n}.json"));
        match photocraft_format::rename_noreplace(path, &aside) {
            Ok(()) => return Ok(aside),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("no free name to set it aside under".into())
}

/// The record `file` of `dir`. One that can't be read is set aside ([`set_aside`]) and reads as no record, with a
/// notice for the user in `said`; `Err` when it could not be set aside either, and so is still where it was.
fn read_or_set_aside(dir: &Path, file: &str, said: &mut Vec<String>) -> Result<Vec<Photo>, String> {
    let path = dir.join(file);
    let error = match read(&path) {
        Ok(photos) => return Ok(photos),
        Err(error) => error,
    };
    match set_aside(&path) {
        Ok(aside) => {
            log::warn!("{}: the unsaved RAW Develop changes of an earlier run could not be read ({error}); set aside as {}", path.display(), aside.display());
            said.push(crate::i18n::fmt(
                tl!("The unsaved RAW Develop changes of an earlier run could not be read, and were set aside as {file}: {error}"),
                &[("file", &aside.to_string_lossy()), ("error", &error)],
            ));
            Ok(Vec::new())
        }
        Err(not_moved) => {
            log::warn!("{}: the unreadable record could not be set aside: {not_moved}", path.display());
            Err(error)
        }
    }
}

/// Writes `photos` at `path`, or removes the file when there are none.
fn write(path: &Path, photos: &[Photo]) -> Result<(), String> {
    if photos.is_empty() {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec(&RecordRef { version: VERSION, photos }).map_err(|e| e.to_string())?;
    photocraft_format::atomic_write(path, &bytes).map_err(|e| e.to_string())
}

/// The records of an earlier review with those of a `later` one. The later record of a photo is the one kept; two records
/// of one path that are not known to be the same photo's are both kept, and with the same content each goes back only to
/// the file it names. A later record that names none can still go back to what holds its content.
fn merged(mut offered: Vec<Photo>, mut later: Vec<Photo>) -> Vec<Photo> {
    for new in &mut later {
        // The same record again: an earlier start was cut off between writing this one and removing the review's.
        offered
            .retain(|old| !(same_path(&old.path, &new.path) && (old.same_photo(new) || *old == Photo { only_that_file: old.only_that_file, ..new.clone() })));
        for old in offered.iter_mut().filter(|old| same_path(&old.path, &new.path) && old.content == new.content) {
            old.only_that_file = true;
            new.only_that_file = new.file_id.is_some();
        }
    }
    offered.extend(later);
    offered
}

/// The private folder, once what an earlier run left there has joined the offered record: the open review's record is
/// then free to be written. A record of an earlier run that can't be read is set aside first, so it is in nobody's
/// way and nothing of it is lost. `None` where nothing is kept, or when such a record could not be set aside.
fn folder(app: &mut PhotocraftApp) -> Option<PathBuf> {
    let dir = app.services.raw_review_recovery.clone()?;
    if app.raw_recovery.blocked {
        return None;
    }
    if app.raw_recovery.adopted {
        return Some(dir);
    }
    app.raw_recovery.adopted = true;
    let mut said = Vec::new();
    let adopted = (|| {
        let mut offered = read_or_set_aside(&dir, OFFERED, &mut said)?;
        let left = read_or_set_aside(&dir, LIVE, &mut said)?;
        if !left.is_empty() {
            offered = merged(offered, left);
            write(&dir.join(OFFERED), &offered)?;
            write(&dir.join(LIVE), &[])?;
        }
        Ok::<_, String>(offered)
    })();
    for message in said {
        crate::notices::error(app, message);
    }
    match adopted {
        Ok(offered) => {
            app.raw_recovery.offered = offered;
            Some(dir)
        }
        Err(error) => {
            log::warn!("{}: the unsaved RAW Develop changes of an earlier run could not be read: {error}", dir.display());
            app.raw_recovery.blocked = true;
            let message = crate::i18n::fmt(
                tl!("The unsaved RAW Develop changes of an earlier run could not be read, and are left as they are: {error}"),
                &[("error", &error)],
            );
            crate::notices::error(app, message);
            None
        }
    }
}

/// One photo's unsaved changes: `raw` with its tile and, where it has been edited, its settings now and the settings
/// they started from. `None` when nothing differs from what it opened with or has saved since, or when it has no file
/// that can be told from another.
fn photo(
    app: &PhotocraftApp,
    raw: &RawOpen,
    item: Option<&craft::imaging::ui::raw_develop::RawFilmItem>,
    settings: Option<(&CameraRaw, &CameraRaw)>,
) -> Option<Photo> {
    let path = raw.path.as_deref()?;
    let file = raw.file.as_ref()?;
    let modified = file.modified.duration_since(UNIX_EPOCH).ok()?;
    let marks = item.map_or_else(|| raw.marks.clone(), |item| tile_marks(&raw.marks, item));
    let delete = item.map_or(raw.trash, |item| item.delete);
    // What a Done that kept the dialog open has saved is no unsaved change, and later ones are measured from it.
    let saved = raw.sidecar_saved.as_deref();
    let settings = settings.filter(|&(to, from)| to != saved.or(raw.initial_auto.as_deref()).unwrap_or(from)).map(|(to, from)| {
        // The next start reads them from the sidecar.
        let from = saved.map_or_else(|| from.clone(), |saved| super::sidecar::seen_sidecar(app, raw).map_or_else(|| saved.clone(), |(held, ..)| held));
        Edited { from, to: to.clone() }
    });
    if settings.is_none() && !delete && !marks_differ(&marks, &raw.read_marks) {
        return None;
    }
    Some(Photo {
        path: path.to_owned(),
        name: raw.name.clone(),
        len: file.len,
        modified: (modified.as_secs(), modified.subsec_nanos()),
        content: raw.content,
        file_id: FileId::of(file),
        sidecar: raw.sidecar_seen.as_deref().map(|bytes| photocraft_io::content_digest(bytes)),
        settings,
        read_rating: raw.read_marks.rating,
        read_label: raw.read_marks.label.clone(),
        rating: marks.rating,
        label: marks.label,
        delete,
        only_that_file: false,
    })
}

/// The unsaved changes of the open-time dialog's photos; `None` while that dialog is not open.
pub(super) fn snapshot(app: &PhotocraftApp) -> Option<Vec<Photo>> {
    let session = app.raw.as_ref().filter(|session| session.target == Target::OpenRaw)?;
    let workspace = hosted(app)?.workspace();
    let items = workspace.items();
    let shown = session.raw_open.as_ref();
    let shown_settings = Some((workspace.session(), &session.original));
    let mut photos = Vec::new();
    let mut shown_has_tile = false;
    // Each tile is a raw of the shelf, in order (`filmstrip::sync_marks`).
    for (at, (held, item)) in app.raw_shelf.iter().zip(items).enumerate() {
        let found = match shown.filter(|shown| shown.document == held.raw.document) {
            Some(shown) => {
                shown_has_tile = true;
                photo(app, shown, Some(item), shown_settings)
            }
            None => photo(app, &held.raw, Some(item), held.kept.as_ref().map(|(kept, from)| (workspace.item_settings(at).unwrap_or(kept), from))),
        };
        photos.extend(found);
    }
    if let Some(shown) = shown.filter(|_| !shown_has_tile) {
        photos.extend(photo(app, shown, items.get(app.raw_shelf.len()), shown_settings));
    }
    Some(photos)
}

/// Keeps the open review's unsaved changes in the private folder, and removes them once the review has closed. Called
/// every pass; the record is compared at most once a second and written when it differs.
pub(super) fn sync(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if app.services.raw_review_recovery.is_none() {
        return;
    }
    let open = app.raw.as_ref().is_some_and(|session| session.target == Target::OpenRaw);
    if open && let Some(left) = app.raw_recovery.at.and_then(|at| EVERY.checked_sub(at.elapsed())) {
        // An edit made now is written when the second is over, also if nothing else draws a frame.
        ctx.request_repaint_after(left);
        return;
    }
    if open || app.raw_recovery.written.is_some() || !app.raw_recovery.applied.is_empty() {
        save(app);
    }
}

/// [`sync`] now, whenever the record was last written.
pub(super) fn save(app: &mut PhotocraftApp) {
    let Some(dir) = folder(app) else { return };
    let photos = snapshot(app);
    app.raw_recovery.at = photos.is_some().then(Instant::now);
    let now = photos.filter(|photos| !photos.is_empty());
    if now != app.raw_recovery.written {
        match write(&dir.join(LIVE), now.as_deref().unwrap_or_default()) {
            Ok(()) => {
                // A record was written again: the next failure is another one, and is said. Removing one shows nothing.
                if now.is_some() {
                    app.raw_recovery.failed = false;
                }
                app.raw_recovery.written = now;
            }
            Err(error) => {
                log::warn!("{}: the unsaved RAW Develop changes could not be kept: {error}", dir.display());
                if !app.raw_recovery.failed {
                    app.raw_recovery.failed = true;
                    let message = crate::i18n::fmt(tl!("The unsaved RAW Develop changes could not be kept for the next start: {error}"), &[("error", &error)]);
                    crate::notices::error(app, message);
                }
                return;
            }
        }
    }
    settle_applied(app, &dir);
}

/// Takes out of the offered record what was put back on photos and are now in the open review's record, or
/// are no longer waiting for the dialog (Done, Open or Cancel acted on them).
fn settle_applied(app: &mut PhotocraftApp, dir: &Path) {
    if app.raw_recovery.applied.is_empty() {
        return;
    }
    let shown = app.raw.as_ref().and_then(|session| session.raw_open.as_ref()).and_then(|raw| raw.path.clone());
    let waiting: Vec<&str> = app.raw_shelf.iter().filter_map(|held| held.raw.path.as_deref()).chain(shown.as_deref()).collect();
    let written = app.raw_recovery.written.as_deref().unwrap_or_default();
    let settled: Vec<Photo> = app
        .raw_recovery
        .applied
        .iter()
        .filter(|given| written.iter().any(|photo| same_path(&photo.path, &given.path)) || !waiting.iter().any(|at| same_path(at, &given.path)))
        .cloned()
        .collect();
    if settled.is_empty() {
        return;
    }
    let mut offered = app.raw_recovery.offered.clone();
    offered.retain(|photo| !settled.contains(photo));
    match write(&dir.join(OFFERED), &offered) {
        Ok(()) => {
            app.raw_recovery.offered = offered;
            app.raw_recovery.applied.retain(|given| !settled.contains(given));
        }
        // Still offered at the next start: nothing is lost.
        Err(error) => log::warn!("{}: the record of unsaved RAW Develop changes could not be updated: {error}", dir.display()),
    }
}

/// At the start of the app: asks once whether to reopen the photos an earlier run left with unsaved RAW Develop changes.
/// Never for a control or MCP request, and not while RAW Develop or another question is open: it is asked after.
pub(crate) fn offer(app: &mut PhotocraftApp) {
    if app.raw_recovery.asked || app.automation_input || app.session.authorize.is_some() {
        return;
    }
    if folder(app).is_none() || app.raw_recovery.offered.is_empty() {
        app.raw_recovery.asked = true;
        return;
    }
    if app.raw.is_some() || !app.raw_shelf.is_empty() {
        return;
    }
    let count = app.raw_recovery.offered.len();
    let message = if count == 1 {
        tl!("RAW Develop closed with unsaved changes to 1 photo. Reopen it with those changes? Nothing is saved until you choose Done or Open.").to_owned()
    } else {
        crate::i18n::fmt(
            tl!("RAW Develop closed with unsaved changes to {count} photos. Reopen them with those changes? Nothing is saved until you choose Done or Open."),
            &[("count", &count.to_string())],
        )
    };
    let prompt = StandardPrompt::custom(message)
        .title(tl!("RAW Develop").to_owned())
        .button(PromptChoice::Proceed, tl!("Reopen").to_owned())
        .button(PromptChoice::Alternate, tl!("Discard").to_owned())
        .button(PromptChoice::Cancel, tl!("Not Now").to_owned())
        .tag(Offer);
    if crate::dialogs::alerts::open_prompt(app, prompt).is_ok() {
        app.raw_recovery.asked = true;
    }
}

/// The `PROMPTS` entry of [`offer`]'s question. `false` when the answer is another family's.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if answer.take_tag::<Offer>().is_none() {
        return false;
    }
    match answer.choice {
        PromptChoice::Proceed => reopen(app),
        PromptChoice::Alternate => discard(app),
        // Not Now, and Escape: the record waits for the next start.
        _ => {}
    }
    true
}

/// Reopen: opens the offered photos as File › Open does. Each gets its changes back as it joins the dialog
/// ([`joined`]). A photo that is not found keeps its record.
pub(super) fn reopen(app: &mut PhotocraftApp) {
    app.raw_recovery.restoring = true;
    let (found, missing): (Vec<&Photo>, Vec<&Photo>) = app.raw_recovery.offered.iter().partition(|photo| Path::new(&photo.path).is_file());
    // Two records can have one path.
    let distinct = |photos: Vec<&Photo>| {
        let mut paths: Vec<String> = Vec::new();
        for photo in photos {
            if !paths.iter().any(|path| same_path(path, &photo.path)) {
                paths.push(photo.path.clone());
            }
        }
        paths
    };
    let (paths, missing) = (distinct(found), distinct(missing));
    let mut lines: Vec<String> = missing.iter().take(10).cloned().collect();
    if missing.len() > lines.len() {
        lines.push("…".to_owned());
    }
    if !lines.is_empty() {
        let title = tl!("Photos with unsaved RAW Develop changes were not found. Their changes are kept and offered again at the next start").to_owned();
        crate::notices::post(app, title, lines, crate::notices::Tone::Bad, None);
    }
    app.open_paths(&paths);
}

/// Discard: removes what earlier runs left unsaved.
pub(super) fn discard(app: &mut PhotocraftApp) {
    let Some(dir) = folder(app) else { return };
    match write(&dir.join(OFFERED), &[]) {
        Ok(()) => {
            app.raw_recovery.offered.clear();
            app.raw_recovery.applied.clear();
            app.raw_recovery.restoring = false;
        }
        Err(error) => {
            let message = crate::i18n::fmt(tl!("The unsaved RAW Develop changes could not be discarded: {error}"), &[("error", &error)]);
            crate::notices::error(app, message);
        }
    }
}

/// The waiting raw `index` has just joined the dialog's queue: after Reopen, it gets back the changes the offered record
/// holds for it, as unsaved changes. Of several records with its path it gets the one of its own file, else the latest that
/// fits. When its file or what its changes started from is no longer as recorded, it gets nothing. What was not put back
/// stays on offer and a notice says so. A notice also says when it got them without its delete mark.
pub(super) fn joined(app: &mut PhotocraftApp, index: usize) {
    if !app.raw_recovery.restoring {
        return;
    }
    let Some(raw) = app.raw_shelf.get(index).map(|held| &held.raw) else { return };
    let Some(path) = raw.path.clone() else { return };
    if app.raw_recovery.applied.iter().any(|applied| same_path(&applied.path, &path)) {
        return;
    }
    let (file, content) = (raw.file.as_ref().and_then(FileId::of), raw.content);
    let mut photos: Vec<Photo> = app.raw_recovery.offered.iter().rev().filter(|photo| same_path(&photo.path, &path)).cloned().collect();
    let Some(name) = photos.first().map(|photo| photo.name.clone()) else { return };
    let others = photos.len() > 1;
    // Its own record is the only one it can get, also when that no longer fits.
    if let Some(own) = photos.iter().position(|photo| file.is_some() && photo.file_id == file && photo.content == content) {
        photos = vec![photos.swap_remove(own)];
    }
    let mut given = Given::Nothing;
    for photo in photos {
        given = give_back(app, index, &photo);
        if given != Given::Nothing {
            app.raw_recovery.applied.push(photo);
            // Its record is taken out of the offered one as soon as the dialog's own holds it.
            app.raw_recovery.at = None;
            break;
        }
    }
    let mut say = |message: &str| crate::notices::error(app, crate::i18n::fmt(message, &[("name", &name)]));
    match given {
        Given::All => {}
        Given::NoDeleteMark => {
            say(tl!("{name} could not be confirmed to be the file that was marked for deletion: its delete mark was not put back. Mark it again to delete it"));
        }
        Given::Nothing => say(tl!("{name} or its saved settings changed since RAW Develop closed: its unsaved changes were not put back")),
    }
    if others && given != Given::Nothing {
        say(tl!("{name}: unsaved changes recorded for another file in the same place were not put back. They are kept and offered again at the next start"));
    }
}

/// What [`give_back`] put on a raw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Given {
    All,
    /// All but the delete mark, which is another file's or may be.
    NoDeleteMark,
    Nothing,
}

/// Puts `photo`'s changes on the waiting raw `index`; [`Given::Nothing`], with nothing changed, unless the raw is the file the
/// record was made for and starts from the settings, rating and label the changes were made from. With a changed rating
/// or label, or a delete mark, among them its sidecar must also hold what it held then. "The file" is what it holds: a
/// copy of the photo has the same settings, but only the file that was marked is moved to the trash.
fn give_back(app: &mut PhotocraftApp, index: usize, photo: &Photo) -> Given {
    let Some(held) = app.raw_shelf.get(index) else { return Given::Nothing };
    let raw = &held.raw;
    let same_file = raw.file.as_ref().is_some_and(|file| {
        file.len == photo.len && file.modified.duration_since(UNIX_EPOCH).is_ok_and(|at| (at.as_secs(), at.subsec_nanos()) == photo.modified)
    }) && raw.content.is_some()
        && raw.content == photo.content;
    let read = Marks { rating: photo.read_rating, label: photo.read_label.clone() };
    if !same_file || raw.sidecar_unread.is_some() || raw.read_marks != read {
        return Given::Nothing;
    }
    let marked_file = photo.file_id.is_some() && raw.file.as_ref().and_then(FileId::of) == photo.file_id;
    if photo.only_that_file && !marked_file {
        return Given::Nothing;
    }
    // Edits alone are checked against the settings they were made from. Marks have none, with an edit beside them or
    // not: they are given back only to the sidecar they were made over.
    let marks = photo.delete || super::filmstrip::marks_differ(&Marks { rating: photo.rating, label: photo.label.clone() }, &read);
    if (marks || photo.settings.is_none()) && raw.sidecar_seen.as_deref().map(|bytes| photocraft_io::content_digest(bytes)) != photo.sidecar {
        return Given::Nothing;
    }
    if let Some(edited) = &photo.settings
        && !super::filmstrip::give_settings(app, index, edited.to.clone(), &edited.from)
    {
        return Given::Nothing;
    }
    let Some(held) = app.raw_shelf.get_mut(index) else { return Given::Nothing };
    held.raw.marks = Marks { rating: photo.rating.min(5), label: photo.label.clone() };
    held.raw.trash = photo.delete && marked_file;
    if photo.delete && !marked_file { Given::NoDeleteMark } else { Given::All }
}

#[cfg(test)]
mod tests;
