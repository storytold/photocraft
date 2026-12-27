//! What an open RAW Develop review has not saved, kept for the next start.
//!
//! While the open-time dialog is open, the settings, ratings, labels and delete marks that differ from what the photos
//! opened with are written to the app's private folder ([`crate::Services::raw_review_recovery`]), at most once a
//! second. Done, Open and Cancel remove that record: the user has acted on the changes. What a Done or an Open could not
//! save stays on record while the dialog is closed, until it is back with it ([`returning`]). A crash or a quit leaves it.
//!
//! The next start asks once whether to reopen those photos. Reopen opens them as File › Open does, in the dialog also
//! where raws open without it ([`needs_dialog`]), and puts the recorded changes back there as unsaved changes; Discard
//! removes the record; Not Now keeps it for the next start.
//! Nothing here writes a sidecar or moves a file: only Done and Open do, once the user chooses them. An open without the
//! dialog writes no sidecar beside a photo with changes on record ([`on_record`]). A photo whose file
//! or saved settings changed since the record was made gets nothing back, and the user is told. A delete mark goes back
//! only on the very file that was marked ([`FileId`]): a copy in its place, however alike, gets the rest without it.
//!
//! A path is not a photo. When another photo is recorded at the path of one still waiting for the answer, both records
//! are kept ([`merged`]), and Reopen gives the file that is there its own; the other stays on offer.
//!
//! A photo recorded again while its earlier record waits keeps what the user did in both reviews: each value the later one
//! changed is the later one's, and every other change of the earlier one stays ([`laid_over`]). Where the photo's saved
//! settings changed in between, the two start from different settings and wait side by side, each for its own; when
//! they then changed the same value, the earlier record is kept as `offered.replaced-<n>.json` and a notice names it, at
//! each start until the user has answered the question of one.
//!
//! A record that could not be read again is never written ([`within_limits`]). Where the record of an earlier review and
//! the offered one are too long for one file, the review's waits as `review.waiting-<n>.json`, and joins the offered one
//! at a start after that was answered ([`take_in`]).
//!
//! What Reopen puts back becomes the open review's, and is recorded as that before it is put back ([`claim`]): the review's
//! record names the offered records it takes the place of. From then on it says alone what is left of them, so a change the
//! user takes back stays taken back, whether or not the offered record can be updated. When the review's record can't be
//! written, nothing is put back.
//!
//! What was put back is as old as the record it came from, and older than the reviews that waited meanwhile: with one
//! waiting, it goes back to the offered record, and only what the user changed after Reopen joins last ([`put_back_first`]).
//! A value the user only took back is no change, so one that waits for the same setting is offered.
//!
//! The record is a file like any other: it may be cut short or damaged. One that can't be read is renamed where it
//! is, never removed or written over, and a notice names the file; the review that is open is then recorded as usual.
//! Settings read from a record are held to the limits a sidecar's are ([`photocraft_io::camera_raw_xmp::conform`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use serde::{Deserialize, Serialize};

use super::filmstrip::{HeldRaw, holds_changes, marks_differ, same_path, tile_marks};
use super::{CameraRaw, PhotocraftApp, RawOpen, Target, hosted};
use photocraft_io::camera_raw_xmp::Marks;
use web_time::Instant;

/// The open review's record.
const LIVE: &str = "review.json";
/// The record of earlier runs, waiting for the user's answer.
const OFFERED: &str = "offered.json";
/// The photos of a record take at most this much of its file: a longer record is neither written nor read.
const MAX_PHOTOS: usize = 64 << 20;
/// A record's file is at most this long, with the records it names. Naming a photo's record takes less than the record, so
/// all that is offered can also become the open review's ([`claim`]).
const MAX_BYTES: usize = 2 * MAX_PHOTOS;
/// The record is written at most this often.
const EVERY: Duration = Duration::from_secs(1);
const VERSION: u32 = 1;
/// What the names of the records that wait to join the offered one start with; a number and `.json` follow.
const WAITING: &str = "review.waiting-";
/// How many records that could not be read, or were replaced, are kept set aside under names of their own.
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
    /// The settings the dialog opened it with, where nobody had chosen them (Auto, of the Camera Raw Defaults): only what
    /// differs from them is the user's. `None` when they are the ones `settings` started from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) opened: Option<CameraRaw>,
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
    /// In a review's record, for a photo Reopen gave its changes back: the values the user changed after that, by their
    /// names in [`values`] or as [`RATING`], [`LABEL`] and [`DELETE`]. Its other changes are as they were put back. `None`
    /// when nothing was. The file has it as [`Record::changed_since`].
    #[serde(skip)]
    pub(super) since: Option<BTreeSet<String>>,
}

const RATING: &str = "rating";
const LABEL: &str = "label";
const DELETE: &str = "delete";

impl Photo {
    /// Whether both records are known to be of one photo. The content alone doesn't say so: a copy has the same.
    fn same_photo(&self, other: &Photo) -> bool {
        self.content.is_some() && self.content == other.content && self.file_id.is_some() && self.file_id == other.file_id
    }

    /// Tells this record from any other. `None` when it can't be written, and so was never read.
    fn digest(&self) -> Option<photocraft_io::ContentDigest> {
        serde_json::to_vec(self).ok().map(|bytes| photocraft_io::content_digest(&bytes))
    }

    /// The rating, when it was changed.
    fn new_rating(&self) -> Option<u8> {
        (self.rating != self.read_rating).then_some(self.rating)
    }

    /// The label, or none, when it was changed.
    fn new_label(&self) -> Option<&Option<String>> {
        (self.label != self.read_label).then_some(&self.label)
    }

    /// Whether a rating, a label or a delete mark is among its changes.
    fn marked(&self) -> bool {
        self.delete || self.new_rating().is_some() || self.new_label().is_some()
    }

    /// The settings that were changed, each with its value now. `None` when they can't be told.
    fn new_settings(&self) -> Option<BTreeMap<String, serde_json::Value>> {
        let Some(edited) = &self.settings else { return Some(BTreeMap::new()) };
        let was = values(self.opened.as_ref().unwrap_or(&edited.from))?;
        let mut now = values(&edited.to)?;
        now.retain(|name, value| was.get(name) != Some(value));
        Some(now)
    }

    /// The values that differ from those `given` put back, those taken back among them. `None` when they can't be told.
    fn changed_since(&self, given: &Photo) -> Option<BTreeSet<String>> {
        let mut since = BTreeSet::new();
        if (&self.settings, &self.opened) != (&given.settings, &given.opened) {
            let (now, was) = (self.new_settings()?, given.new_settings()?);
            since.extend(now.keys().chain(was.keys()).filter(|name| now.get(*name) != was.get(*name)).cloned());
        }
        let marks = [(RATING, self.rating != given.rating), (LABEL, self.label != given.label), (DELETE, self.delete != given.delete)];
        since.extend(marks.into_iter().filter(|(_, changed)| *changed).map(|(name, _)| name.to_owned()));
        Some(since)
    }

    /// This record with only the changes whose names `keep` accepts. `None` when it can't be made.
    fn only(&self, keep: impl Fn(&str) -> bool) -> Option<Photo> {
        let mut part = Photo { since: None, ..self.clone() };
        if let Some(edited) = &self.settings {
            let changed = self.new_settings()?;
            if changed.keys().any(|name| keep(name)) {
                let was = values(self.opened.as_ref().unwrap_or(&edited.from))?;
                let mut to = serde_json::to_value(&edited.to).ok()?;
                for name in changed.keys().filter(|name| !keep(name)) {
                    *to.pointer_mut(name)? = was.get(name)?.clone();
                }
                part.settings = Some(Edited { from: edited.from.clone(), to: serde_json::from_value(to).ok()? });
            } else {
                (part.settings, part.opened) = (None, None);
            }
        }
        if !keep(RATING) {
            part.rating = self.read_rating;
        }
        if !keep(LABEL) {
            part.label.clone_from(&self.read_label);
        }
        part.delete &= keep(DELETE);
        Some(part)
    }

    /// Of the changes, those that are as Reopen put them back. `None` when there are none.
    fn put_back(&self) -> Option<Photo> {
        let since = self.since.as_ref()?;
        self.only(|name| !since.contains(name)).filter(Photo::changes)
    }

    /// Whether it has any change.
    fn changes(&self) -> bool {
        self.settings.is_some() || self.marked()
    }

    /// Whether this record and a `later` one of the photo were made over the same settings, rating and label, so that the
    /// changes of both go back where those of the later one do ([`give_back`]).
    fn starts_as(&self, later: &Photo) -> bool {
        let same_sidecar = self.sidecar == later.sidecar;
        (self.len, self.modified, self.read_rating, &self.read_label) == (later.len, later.modified, later.read_rating, &later.read_label)
            && match (&self.settings, &later.settings) {
                (Some(edited), Some(again)) => edited.from == again.from && (same_sidecar || !self.marked()),
                _ => same_sidecar,
            }
    }

    /// Whether this record and a `later` one give one setting, the rating or the label two values.
    fn clashes(&self, later: &Photo) -> bool {
        let (Some(older), Some(newer)) = (self.new_settings(), later.new_settings()) else { return true };
        older.iter().any(|(name, value)| newer.get(name).is_some_and(|again| again != value))
            || self.new_rating().zip(later.new_rating()).is_some_and(|(a, b)| a != b)
            || self.new_label().zip(later.new_label()).is_some_and(|(a, b)| a != b)
    }
}

/// Each value of `settings` under its place in them: a slider, one band of a mixer, one part of a colour wheel. A point
/// curve is one value, and so are the three splits of the parametric curve, which are in order.
fn values(settings: &CameraRaw) -> Option<BTreeMap<String, serde_json::Value>> {
    use serde_json::Value;
    let Value::Object(fields) = serde_json::to_value(settings).ok()? else { return None };
    let mut values = BTreeMap::new();
    for (name, field) in fields {
        match field {
            Value::Array(bands) if name != "curveSplits" && !name.starts_with("pointCurve") => {
                values.extend(bands.into_iter().enumerate().map(|(at, band)| (format!("/{name}/{at}"), band)));
            }
            Value::Object(parts) => values.extend(parts.into_iter().map(|(part, value)| (format!("/{name}/{part}"), value))),
            field => {
                values.insert(format!("/{name}"), field);
            }
        }
    }
    Some(values)
}

/// The changes of two records of one photo that start alike: `newer`, with every change of `older` that it did not make
/// itself. `None` when the settings can't be put together.
fn laid_over(older: &Photo, newer: &Photo) -> Option<Photo> {
    let mut both = newer.clone();
    match (&older.settings, &mut both.settings) {
        (None, _) => {}
        (Some(edited), none @ None) => {
            *none = Some(edited.clone());
            both.opened = older.opened.clone();
        }
        (Some(_), Some(edited)) => {
            let changed = newer.new_settings()?;
            let mut to = serde_json::to_value(&edited.to).ok()?;
            for (name, value) in older.new_settings()? {
                if !changed.contains_key(&name) {
                    *to.pointer_mut(&name)? = value;
                }
            }
            edited.to = serde_json::from_value(to).ok()?;
        }
    }
    if newer.new_rating().is_none() {
        both.rating = older.rating;
    }
    if newer.new_label().is_none() {
        both.label = older.label.clone();
    }
    // Both name the same file, so a mark of either is that file's.
    both.delete |= older.delete;
    both.only_that_file |= older.only_that_file;
    // The marks go back over the sidecar they were made over.
    if !newer.marked() && older.marked() {
        both.sidecar = older.sidecar;
    }
    Some(both)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Edited {
    pub(super) from: CameraRaw,
    pub(super) to: CameraRaw,
}

/// A record as its file holds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Record {
    version: u32,
    photos: Vec<Photo>,
    /// In the open review's: the offered records it takes the place of ([`Photo::digest`]). What it doesn't have of them was
    /// taken back by the user, or saved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    put_back: Vec<photocraft_io::ContentDigest>,
    /// In the offered one: the records set aside that the user may not have been told of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    replaced: Vec<Replaced>,
    /// [`Photo::since`] of the photos that have it, by their places in `photos`. It is beside them since it doesn't count
    /// to [`MAX_PHOTOS`]: a record of that length can still be put back.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    changed_since: BTreeMap<usize, BTreeSet<String>>,
}

impl Record {
    fn of(photos: Vec<Photo>) -> Self {
        let changed_since = photos.iter().enumerate().filter_map(|(at, photo)| Some((at, photo.since.clone()?))).collect();
        Self { version: VERSION, photos, put_back: Vec::new(), replaced: Vec::new(), changed_since }
    }

    fn is_empty(&self) -> bool {
        self.photos.is_empty() && self.put_back.is_empty() && self.replaced.is_empty()
    }
}

/// An earlier record kept under a name of its own ([`keep_replaced`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Replaced {
    /// Its name in the private folder.
    file: String,
    /// The paths of its photos.
    photos: Vec<String>,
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
    /// The offered records that the review's record holds as they are, since the dialog doesn't show their photos yet: those
    /// of photos Reopen is opening, and those put back on photos that wait for the dialog.
    claimed: Vec<Photo>,
    /// The offered records that were put back and are not yet taken out of the offered one.
    applied: Vec<Photo>,
    /// Those of `applied` with nothing but a delete mark, which was not put back: they stay on offer until the user has
    /// changed the photo or acted on it.
    unmarked: Vec<Photo>,
    /// The records set aside that a notice has named and the user has not answered since.
    replaced: Vec<Replaced>,
    /// The open review's record as last written; `None` while there is no such file.
    written: Option<Record>,
    /// When the record was last compared.
    at: Option<Instant>,
    /// The dialog was not open then.
    closed: bool,
    /// A failed write has been reported, and no record was written since.
    failed: bool,
}

/// The prompt's tag.
struct Offer;

/// Whether a record of `photos` that takes `len` bytes may be written, and so is read again. Reading and writing both ask.
fn within_limits(len: usize, photos: &[Photo]) -> Result<(), String> {
    if len <= MAX_PHOTOS || (len <= MAX_BYTES && serde_json::to_vec(photos).map_err(|e| e.to_string())?.len() <= MAX_PHOTOS) {
        return Ok(());
    }
    Err("the record is too large".into())
}

fn read(path: &Path) -> Result<Record, String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Record::of(Vec::new())),
        Err(error) => return Err(error.to_string()),
    };
    if meta.len() > MAX_BYTES as u64 {
        return Err("the record is too large".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut record: Record = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if record.version != VERSION {
        return Err(format!("record version {} is not known", record.version));
    }
    within_limits(bytes.len(), &record.photos)?;
    for (at, since) in &record.changed_since {
        if let Some(photo) = record.photos.get_mut(*at) {
            photo.since = Some(since.clone());
        }
    }
    // The settings are put back into the dialog: they pass the limits a sidecar's settings pass when it is loaded.
    for photo in &mut record.photos {
        let edited = photo.settings.iter_mut().flat_map(|edited| [&mut edited.from, &mut edited.to]);
        for settings in edited.chain(&mut photo.opened) {
            photocraft_io::camera_raw_xmp::conform(settings).map_err(|error| format!("{}: {error}", photo.name))?;
        }
    }
    // One that Reopen put back and the dialog didn't show yet is there whole.
    if !record.put_back.is_empty() {
        for photo in record.photos.iter_mut().filter(|photo| photo.since.is_none()) {
            if photo.digest().is_some_and(|digest| record.put_back.contains(&digest)) {
                photo.since = Some(BTreeSet::new());
            }
        }
    }
    Ok(record)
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
fn read_or_set_aside(dir: &Path, file: &str, said: &mut Vec<(String, Vec<String>)>) -> Result<Record, String> {
    let path = dir.join(file);
    let error = match read(&path) {
        Ok(record) => return Ok(record),
        Err(error) => error,
    };
    match set_aside(&path) {
        Ok(aside) => {
            log::warn!("{}: the unsaved RAW Develop changes of an earlier run could not be read ({error}); set aside as {}", path.display(), aside.display());
            let message = crate::i18n::fmt(
                tl!("The unsaved RAW Develop changes of an earlier run could not be read, and were set aside as {file}: {error}"),
                &[("file", &aside.to_string_lossy()), ("error", &error)],
            );
            said.push((message, Vec::new()));
            Ok(Record::of(Vec::new()))
        }
        Err(not_moved) => {
            log::warn!("{}: the unreadable record could not be set aside: {not_moved}", path.display());
            Err(error)
        }
    }
}

/// Writes `record` at `path`, or removes the file when there is nothing in it. `Err`, with the file as it was, when the
/// record is too long to be read again.
fn write(path: &Path, record: &Record) -> Result<(), String> {
    if record.is_empty() {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    photocraft_format::atomic_write(path, &bytes_of(record)?).map_err(|e| e.to_string())
}

fn bytes_of(record: &Record) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(record).map_err(|e| e.to_string())?;
    within_limits(bytes.len(), &record.photos)?;
    Ok(bytes)
}

fn digests<'a>(photos: impl IntoIterator<Item = &'a Photo>) -> Vec<photocraft_io::ContentDigest> {
    photos.into_iter().filter_map(Photo::digest).collect()
}

/// Writes `photos` as a record of their own beside the offered one, under the first free `offered.replaced-<n>.json`, and
/// says which. No file is replaced; one that already holds just this, from a start that was cut off, is the one.
fn keep_replaced(dir: &Path, photos: Vec<Photo>) -> Result<Replaced, String> {
    let paths = photos.iter().map(|photo| photo.path.clone()).collect();
    let bytes = bytes_of(&Record::of(photos))?;
    for n in 1..=ASIDE_NAMES {
        let file = format!("offered.replaced-{n}.json");
        let aside = dir.join(&file);
        match photocraft_format::write_noreplace(&aside, &bytes) {
            Ok(()) => return Ok(Replaced { file, photos: paths }),
            Err(failure) if failure.published => {
                log::warn!("{}: {}", aside.display(), failure.error);
                return Ok(Replaced { file, photos: paths });
            }
            Err(failure) if failure.error.kind() == std::io::ErrorKind::AlreadyExists => {
                let same_length = std::fs::metadata(&aside).is_ok_and(|meta| meta.len() == bytes.len() as u64);
                if same_length && std::fs::read(&aside).is_ok_and(|held| held == bytes) {
                    return Ok(Replaced { file, photos: paths });
                }
            }
            Err(failure) => return Err(failure.error.to_string()),
        }
    }
    Err("no free name to set it aside under".into())
}

/// The records of an earlier review with those of a `later` one, and the earlier ones that can't be kept beside them.
///
/// Two records of one photo that start alike become one, with the changes of both ([`laid_over`]). Those that don't, since
/// the photo's saved settings changed in between, are both kept, unless they give one value two settings: the earlier
/// record is then the second result. Two records of one path that are not known to be the same photo's are both kept, and
/// with the same content each goes back only to the file it names. A later record that names none can still go back to
/// what holds its content.
///
/// Where a later record has a value that Reopen put back ([`Photo::since`]), it may be the older one: an earlier record
/// with another is also in the second result.
fn merged(mut offered: Vec<Photo>, mut later: Vec<Photo>) -> (Vec<Photo>, Vec<Photo>) {
    let mut replaced = Vec::new();
    for new in &mut later {
        let mut kept = Vec::with_capacity(offered.len());
        for mut old in offered {
            if !same_path(&old.path, &new.path) {
                kept.push(old);
                continue;
            }
            // The same record again: an earlier start was cut off between writing this one and removing the review's.
            let again = old == Photo { only_that_file: old.only_that_file, since: None, ..new.clone() };
            if again {
                continue;
            }
            if old.same_photo(new) {
                if old.starts_as(new)
                    && let Some(both) = laid_over(&old, new)
                {
                    if new.put_back().is_some_and(|given| old.clashes(&given)) {
                        replaced.push(old);
                    }
                    *new = Photo { since: None, ..both };
                    continue;
                }
                if old.clashes(new) {
                    replaced.push(old);
                    continue;
                }
            } else if old.content == new.content {
                old.only_that_file = true;
                new.only_that_file = new.file_id.is_some();
            }
            kept.push(old);
        }
        offered = kept;
        // It is on offer like any other now.
        new.since = None;
    }
    offered.extend(later);
    (offered, replaced)
}

/// The `offered` records with those of a `later` review as one record's photos ([`merged`]). The earlier ones that can't be
/// kept beside them are set aside and join `replaced`. `None`, with nothing set aside, when one record can't hold them.
fn joined_record(dir: &Path, offered: &[Photo], later: Vec<Photo>, replaced: &mut Vec<Replaced>) -> Option<Vec<Photo>> {
    let fits = |photos: &[Photo]| serde_json::to_vec(photos).is_ok_and(|bytes| bytes.len() <= MAX_PHOTOS);
    let (mut both, older) = merged(offered.to_vec(), later);
    if !fits(&both) {
        return None;
    }
    if !older.is_empty() {
        match keep_replaced(dir, older.clone()) {
            Ok(aside) => {
                replaced.retain(|known| known.file != aside.file);
                replaced.push(aside);
            }
            // They stay on offer, before the later ones: Reopen goes by the latest that fits.
            Err(error) => {
                log::warn!("{}: replaced records could not be set aside, and stay on offer: {error}", dir.display());
                both.splice(0..0, older);
                if !fits(&both) {
                    return None;
                }
            }
        }
    }
    Some(both)
}

/// The numbers of the records in `dir` that wait to join the offered one, the earliest first.
fn waiting_records(dir: &Path) -> Result<Vec<u32>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    };
    let mut numbers = Vec::new();
    for entry in entries {
        let name = entry.map_err(|e| e.to_string())?.file_name();
        let number = name.to_str().and_then(|name| name.strip_prefix(WAITING)?.strip_suffix(".json")?.parse().ok());
        // Not another spelling of the number.
        numbers.extend(number.filter(|n| name.to_str() == Some(waiting_name(*n).as_str())));
    }
    numbers.sort_unstable();
    Ok(numbers)
}

fn waiting_name(number: u32) -> String {
    format!("{WAITING}{number}.json")
}

/// Before the records that wait join the offered `photos`: what Reopen put back goes from the open review's record of the
/// last run back to them, in place of the records it was put back from. It is as old as they are, so what waits goes over
/// it. What the user changed after Reopen stays in the review's record, to join last. Where one record can't hold what
/// was put back, nothing is done; [`merged`] then keeps what the review's record would replace.
fn put_back_first(dir: &Path, photos: &mut Vec<Photo>, said: &mut Vec<(String, Vec<String>)>, replaced: &mut Vec<Replaced>) -> Result<(), String> {
    let left = read_or_set_aside(dir, LIVE, said)?;
    if left.put_back.is_empty() && left.photos.iter().all(|photo| photo.since.is_none()) {
        return Ok(());
    }
    let named = |photo: &Photo| photo.digest().is_some_and(|digest| left.put_back.contains(&digest));
    let (mut before, mut after) = (Vec::new(), Vec::new());
    for photo in &left.photos {
        let given = photo.put_back();
        after.extend(match &photo.since {
            Some(since) if given.is_some() => photo.only(|name| since.contains(name)).filter(Photo::changes),
            _ => Some(photo.clone()),
        });
        before.extend(given);
    }
    let others: Vec<Photo> = photos.iter().filter(|photo| !named(photo)).cloned().collect();
    let Some(joined) = joined_record(dir, &others, before, replaced) else { return Ok(()) };
    *photos = joined;
    // The offered record first: cut off between the two, the next start finds what was put back in both, and does it again.
    write(&dir.join(OFFERED), &Record { replaced: replaced.clone(), ..Record::of(photos.clone()) })?;
    write(&dir.join(LIVE), &Record::of(after))
}

/// The offered records, once those of the reviews since have joined them, in order: the ones that wait, then the open
/// review's of the last run, whose name is then free. From the first that is too long to join on, they wait for a later
/// start, since each record goes over the ones before it: their names are added to `waits`. What Reopen put back is older
/// than what waits ([`put_back_first`]). The records set aside that are to be mentioned are left in `replaced`. `Err` when
/// a file could be neither read nor moved, or not be written.
fn take_in(dir: &Path, said: &mut Vec<(String, Vec<String>)>, replaced: &mut Vec<Replaced>, waits: &mut Vec<String>) -> Result<Vec<Photo>, String> {
    let mut offered = read_or_set_aside(dir, OFFERED, said)?;
    *replaced = std::mem::take(&mut offered.replaced);
    // One the user has moved or deleted since needs no mention.
    replaced.retain(|aside| dir.join(&aside.file).is_file());
    let mut photos = offered.photos;
    let waiting = waiting_records(dir)?;
    let next = waiting.last().map_or(Some(1), |last| last.checked_add(1));
    if !waiting.is_empty() {
        put_back_first(dir, &mut photos, said, replaced)?;
    }
    for file in waiting.into_iter().map(waiting_name).chain([LIVE.to_owned()]) {
        let open_review = file == LIVE;
        if !open_review && !waits.is_empty() {
            waits.push(file);
            continue;
        }
        let left = read_or_set_aside(dir, &file, said)?;
        if left.is_empty() {
            continue;
        }
        let before = photos.len();
        photos.retain(|photo| !photo.digest().is_some_and(|digest| left.put_back.contains(&digest)));
        let settled = photos.len() < before;
        let joined = if waits.is_empty() || left.photos.is_empty() { joined_record(dir, &photos, left.photos, replaced) } else { None };
        let joins = joined.is_some();
        if let Some(joined) = joined {
            photos = joined;
        }
        if joins || settled {
            write(&dir.join(OFFERED), &Record { replaced: replaced.clone(), ..Record::of(photos.clone()) })?;
        }
        if joins {
            write(&dir.join(&file), &Record::of(Vec::new()))?;
        } else if open_review {
            let name = waiting_name(next.ok_or("no free name for the review's record")?);
            photocraft_format::rename_noreplace(&dir.join(LIVE), &dir.join(&name)).map_err(|e| e.to_string())?;
            waits.push(name);
        } else {
            waits.push(file);
        }
    }
    Ok(photos)
}

/// The first ten of `paths`, for a notice.
fn some_of(mut paths: Vec<String>) -> Vec<String> {
    if paths.len() > 10 {
        paths.truncate(10);
        paths.push("…".to_owned());
    }
    paths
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
    let mut replaced = Vec::new();
    let mut waits = Vec::new();
    let adopted = take_in(&dir, &mut said, &mut replaced, &mut waits);
    if !waits.is_empty() {
        let message = tl!(
            "More unsaved RAW Develop changes than can be offered at once: the later ones are kept, and offered at a later start once you have reopened or discarded the ones offered now"
        );
        said.push((message.to_owned(), some_of(waits.iter().map(|file| dir.join(file).to_string_lossy().into_owned()).collect())));
    }
    for aside in &replaced {
        let message = crate::i18n::fmt(
            tl!(
                "Photos with unsaved RAW Develop changes were saved with other settings and then edited again. Their earlier unsaved changes are kept in {file}, and are not offered again"
            ),
            &[("file", &dir.join(&aside.file).to_string_lossy())],
        );
        said.push((message, some_of(aside.photos.clone())));
    }
    app.raw_recovery.replaced = replaced;
    for (message, lines) in said {
        app.ui.status.clone_from(&message);
        app.ui.status_error = true;
        crate::notices::post(app, message, lines, crate::notices::Tone::Bad, None);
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
    let opened = settings.as_ref().filter(|_| saved.is_none()).and_then(|edited| raw.initial_auto.as_deref().filter(|auto| **auto != edited.from).cloned());
    if settings.is_none() && !delete && !marks_differ(&marks, &raw.read_marks) {
        return None;
    }
    let mut photo = Photo {
        path: path.to_owned(),
        name: raw.name.clone(),
        len: file.len,
        modified: (modified.as_secs(), modified.subsec_nanos()),
        content: raw.content,
        file_id: FileId::of(file),
        sidecar: raw.sidecar_seen.as_deref().map(|bytes| photocraft_io::content_digest(bytes)),
        settings,
        opened,
        read_rating: raw.read_marks.rating,
        read_label: raw.read_marks.label.clone(),
        rating: marks.rating,
        label: marks.label,
        delete,
        only_that_file: false,
        since: None,
    };
    photo.since = raw.put_back.as_deref().and_then(|given| photo.changed_since(given));
    Some(photo)
}

/// Whether the open-time dialog shows.
fn dialog_open(app: &PhotocraftApp) -> bool {
    app.raw.as_ref().is_some_and(|session| session.target == Target::OpenRaw)
}

/// Whether the open-time dialog has closed over photos that still have changes, and comes back with them once it can: a
/// Done moved others to the trash and could not save these, or an Open failed for them. Those that only wait for the
/// dialog since Reopen are not meant: the review's record holds them as they were ([`Recovery::claimed`]).
fn returning(app: &PhotocraftApp) -> bool {
    let claimed = |path: Option<&str>| path.is_some_and(|path| app.raw_recovery.claimed.iter().any(|photo| same_path(&photo.path, path)));
    !dialog_open(app) && app.raw_shelf.iter().any(|held| holds_changes(held) && !claimed(held.raw.path.as_deref()))
}

/// The unsaved changes of the open-time dialog's photos; `None` while that dialog is not open and none waits for it to be
/// back ([`returning`]).
pub(super) fn snapshot(app: &PhotocraftApp) -> Option<Vec<Photo>> {
    if returning(app) {
        let kept = |held: &HeldRaw| photo(app, &held.raw, None, held.kept.as_ref().map(|(kept, from)| (kept, from)));
        return Some(app.raw_shelf.iter().filter_map(kept).collect());
    }
    let session = app.raw.as_ref().filter(|_| dialog_open(app))?;
    let workspace = hosted(app)?.workspace();
    let items = workspace.items();
    let shown = session.raw_open.as_ref();
    let shown_settings = Some((workspace.session(), &session.original));
    let mut photos = Vec::new();
    let mut shown_has_tile = false;
    // Each tile is a raw of the shelf, in order (`filmstrip::sync_marks`). One that has just joined has none yet.
    for (at, held) in app.raw_shelf.iter().enumerate() {
        let item = items.get(at);
        let found = match shown.filter(|shown| shown.document == held.raw.document) {
            Some(shown) => {
                shown_has_tile = true;
                photo(app, shown, item, shown_settings)
            }
            None => photo(app, &held.raw, item, held.kept.as_ref().map(|(kept, from)| (workspace.item_settings(at).unwrap_or(kept), from))),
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
    let open = dialog_open(app) || returning(app);
    if (open || app.raw_recovery.closed)
        && let Some(left) = app.raw_recovery.at.and_then(|at| EVERY.checked_sub(at.elapsed()))
    {
        // An edit made now is written when the second is over, also if nothing else draws a frame. So is what could not be
        // written when the review closed.
        if open || !app.raw_recovery.applied.is_empty() {
            ctx.request_repaint_after(left);
        }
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
    let open = photos.is_some();
    let photos = photos.unwrap_or_default();
    let mut waiting: Vec<String> = app.raw_shelf.iter().filter_map(|held| held.raw.path.clone()).collect();
    waiting.extend(app.raw.as_ref().and_then(|session| session.raw_open.as_ref()).and_then(|raw| raw.path.clone()));
    let waits = |photo: &Photo| waiting.iter().any(|path| same_path(path, &photo.path));
    let recovery = &mut app.raw_recovery;
    recovery.closed = !open;
    // The dialog has them, or the user has acted on them there. Those Reopen has not opened stay claimed.
    let applied = &recovery.applied;
    recovery.claimed.retain(|photo| if waits(photo) { !open } else { !applied.contains(photo) });
    recovery.unmarked.retain(|photo| waits(photo) && !photos.iter().any(|now| same_path(&now.path, &photo.path)));
    if write_review(app, &dir, &photos) {
        let applied = app.raw_recovery.applied.iter().filter(|photo| open || !waits(photo));
        let settled = applied.filter(|photo| !app.raw_recovery.unmarked.contains(photo)).cloned().collect::<Vec<_>>();
        if !settled.is_empty() && settle(app, &dir, &settled) {
            // It no longer has to name them.
            write_review(app, &dir, &photos);
        }
    }
    let left = open || app.raw_recovery.written.is_some() || !app.raw_recovery.applied.is_empty();
    app.raw_recovery.at = left.then(Instant::now);
}

/// Brings the open review's record up to date: the unsaved changes of the dialog's `photos`, the offered records it
/// holds for photos that are not in the dialog yet, and which offered records it takes the place of. `false` when it
/// couldn't be written.
fn write_review(app: &mut PhotocraftApp, dir: &Path, photos: &[Photo]) -> bool {
    let recovery = &mut app.raw_recovery;
    let mut now = Record::of(recovery.claimed.iter().chain(photos).cloned().collect());
    let given = recovery.applied.iter().filter(|photo| !recovery.unmarked.contains(photo) && !recovery.claimed.contains(photo));
    now.put_back = digests(recovery.claimed.iter().chain(given));
    let kept = !now.photos.is_empty();
    let now = (!now.is_empty()).then_some(now);
    if now == recovery.written {
        return true;
    }
    match write(&dir.join(LIVE), now.as_ref().unwrap_or(&Record::of(Vec::new()))) {
        Ok(()) => {
            // Changes were recorded again: the next failure is another one, and is said. Removing them shows nothing.
            if kept {
                recovery.failed = false;
            }
            recovery.written = now;
            true
        }
        Err(error) => {
            log::warn!("{}: the unsaved RAW Develop changes could not be kept: {error}", dir.display());
            if !recovery.failed {
                recovery.failed = true;
                let message = crate::i18n::fmt(tl!("The unsaved RAW Develop changes could not be kept for the next start: {error}"), &[("error", &error)]);
                crate::notices::error(app, message);
            }
            false
        }
    }
}

/// Takes the `settled` records out of the offered one: they were put back, and the review's record says what is left of
/// them. `false` when it couldn't be written; the review's record then goes on naming them, so they are not offered again.
fn settle(app: &mut PhotocraftApp, dir: &Path, settled: &[Photo]) -> bool {
    let mut offered = app.raw_recovery.offered.clone();
    offered.retain(|photo| !settled.contains(photo));
    match write_offered(app, dir, &offered) {
        Ok(()) => {
            app.raw_recovery.offered = offered;
            app.raw_recovery.applied.retain(|given| !settled.contains(given));
            true
        }
        Err(error) => {
            log::warn!("{}: the record of unsaved RAW Develop changes could not be updated: {error}", dir.display());
            false
        }
    }
}

/// Writes the offered record with `photos`, and the records set aside that are still to be mentioned.
fn write_offered(app: &PhotocraftApp, dir: &Path, photos: &[Photo]) -> Result<(), String> {
    write(&dir.join(OFFERED), &Record { replaced: app.raw_recovery.replaced.clone(), ..Record::of(photos.to_vec()) })
}

/// Makes the offered records `photos` the open review's, before anything of them is put back: its record gets them as they
/// are and names them, in one write. From here on it says alone what is left of them. A crash before the dialog has them
/// leaves them there whole. `Err` when it couldn't be written: none of them may be put back then.
fn claim(app: &mut PhotocraftApp, photos: &[Photo]) -> Result<(), String> {
    let dir = folder(app).ok_or("the record is not kept")?;
    let new: Vec<Photo> = photos.iter().filter(|photo| !app.raw_recovery.claimed.contains(photo)).cloned().collect();
    if new.is_empty() {
        return Ok(());
    }
    let Record { mut photos, mut put_back, .. } = app.raw_recovery.written.clone().unwrap_or_else(|| Record::of(Vec::new()));
    let named = digests(&new);
    photos.retain(|photo| !new.contains(photo));
    photos.extend(new.iter().cloned());
    put_back.retain(|digest| !named.contains(digest));
    put_back.extend(named);
    let now = Record { put_back, ..Record::of(photos) };
    write(&dir.join(LIVE), &now)?;
    app.raw_recovery.written = Some(now);
    app.raw_recovery.claimed.extend(new);
    Ok(())
}

/// Says that the changes of the photos at `paths` were not put back, since [`claim`] failed with `error`.
fn not_claimed(app: &mut PhotocraftApp, paths: Vec<String>, error: &str) {
    log::warn!("unsaved RAW Develop changes were not put back, since that could not be recorded: {error}");
    let message = crate::i18n::fmt(
        tl!(
            "Unsaved RAW Develop changes could not be put back, since the record of them could not be written: {error}. They are kept and offered again at the next start"
        ),
        &[("error", error)],
    );
    crate::notices::post(app, message, some_of(paths), crate::notices::Tone::Bad, None);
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
    // One photo can have two records.
    let offered = &app.raw_recovery.offered;
    let count = offered
        .iter()
        .enumerate()
        .filter(|(at, photo)| !offered.iter().take(*at).any(|other| same_path(&other.path, &photo.path) && other.same_photo(photo)))
        .count();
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
    mentioned(app);
    match answer.choice {
        PromptChoice::Proceed => reopen(app),
        PromptChoice::Alternate => discard(app),
        // Not Now, and Escape: the record waits for the next start.
        _ => {}
    }
    true
}

/// The user has answered this start, so has seen the notices that name the records set aside: the next start doesn't
/// mention them. When that can't be written it does.
fn mentioned(app: &mut PhotocraftApp) {
    if app.raw_recovery.replaced.is_empty() {
        return;
    }
    let Some(dir) = folder(app) else { return };
    let replaced = std::mem::take(&mut app.raw_recovery.replaced);
    if let Err(error) = write_offered(app, &dir, &app.raw_recovery.offered) {
        log::warn!("{}: the record of unsaved RAW Develop changes could not be updated: {error}", dir.display());
        app.raw_recovery.replaced = replaced;
    }
}

/// Reopen: opens the offered photos as File › Open does. Each gets its changes back as it joins the dialog
/// ([`joined`]), when that could be recorded ([`claim`]). A photo that is not found keeps its record.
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
    let claims: Vec<Photo> = found.iter().map(|photo| (*photo).clone()).collect();
    let (paths, missing) = (distinct(found), distinct(missing));
    let lines = some_of(missing);
    if !lines.is_empty() {
        let title = tl!("Photos with unsaved RAW Develop changes were not found. Their changes are kept and offered again at the next start").to_owned();
        crate::notices::post(app, title, lines, crate::notices::Tone::Bad, None);
    }
    // All in one write, not one for each photo as it opens.
    if let Err(error) = claim(app, &claims) {
        app.raw_recovery.restoring = false;
        not_claimed(app, paths.clone(), &error);
    }
    app.open_paths(&paths);
}

/// Whether the photo at `path` opens in the dialog although raws open without it: after Reopen, one with changes that
/// have not gone back yet gets them only there ([`joined`]).
pub(super) fn needs_dialog(app: &PhotocraftApp, path: Option<&str>) -> bool {
    let recovery = &app.raw_recovery;
    let waits = |path: &str| recovery.offered.iter().any(|photo| same_path(&photo.path, path) && !recovery.applied.contains(photo));
    recovery.restoring && path.is_some_and(waits)
}

/// Whether unsaved changes are on record for the photo at `path`, those of an earlier run or the open review's: a sidecar
/// written beside it now, which the user has not asked for, could keep them from ever going back ([`give_back`]).
pub(super) fn on_record(app: &mut PhotocraftApp, path: Option<&str>) -> bool {
    // A photo can open before the question is asked.
    let Some(path) = path.filter(|_| folder(app).is_some()) else { return false };
    let recovery = &app.raw_recovery;
    let review = recovery.written.iter().flat_map(|record| &record.photos);
    recovery.offered.iter().chain(review).any(|photo| same_path(&photo.path, path))
}

/// Discard: removes what earlier runs left unsaved.
pub(super) fn discard(app: &mut PhotocraftApp) {
    let Some(dir) = folder(app) else { return };
    match write_offered(app, &dir, &[]) {
        Ok(()) => {
            app.raw_recovery.offered.clear();
            app.raw_recovery.claimed.clear();
            app.raw_recovery.unmarked.clear();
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
/// holds for it, as unsaved changes. Of several records with its path it gets the latest that fits, one of its own file if
/// there is any, together with the earlier ones of the same photo that fit too. When its file or what its changes started
/// from is no longer as recorded, it gets nothing. What was not put back stays on offer and a notice says so. A notice also
/// says when it got them without its delete mark.
pub(super) fn joined(app: &mut PhotocraftApp, index: usize) {
    if !app.raw_recovery.restoring {
        return;
    }
    let Some(raw) = app.raw_shelf.get(index).map(|held| &held.raw) else { return };
    let Some(path) = raw.path.clone() else { return };
    // The same file again beside the raw that got them.
    let shown = app.raw.as_ref().and_then(|session| session.raw_open.as_ref());
    let others = app.raw_shelf.iter().enumerate().filter(|(at, _)| *at != index).map(|(_, held)| &held.raw);
    let twice = others.chain(shown).any(|other| other.path.as_deref().is_some_and(|other| same_path(other, &path)));
    if twice && app.raw_recovery.applied.iter().any(|applied| same_path(&applied.path, &path)) {
        return;
    }
    let (file, content) = (raw.file.as_ref().and_then(FileId::of), raw.content);
    // What it was given before it closed, the user has acted on, also while the offered record couldn't be updated.
    let applied = &app.raw_recovery.applied;
    let mut photos: Vec<Photo> = app.raw_recovery.offered.iter().filter(|photo| same_path(&photo.path, &path) && !applied.contains(photo)).cloned().collect();
    let Some(name) = photos.first().map(|photo| photo.name.clone()) else { return };
    // Reopen has done it for the photos it found.
    if let Err(error) = claim(app, &photos) {
        not_claimed(app, vec![path], &error);
        return;
    }
    // The latest first.
    photos.reverse();
    // Its own records are the only ones it can get, also when they no longer fit.
    let own = |photo: &Photo| file.is_some() && photo.file_id == file && photo.content == content;
    let others = if photos.iter().any(own) { photos.extract_if(.., |photo| !own(photo)).count() } else { 0 };
    let mut given = Given::Nothing;
    // What was put back: the records, and their changes together.
    let mut taken: Vec<Photo> = Vec::new();
    let mut whole: Option<Photo> = None;
    let (mut unfit, mut elsewhere) = (0, others);
    for photo in photos {
        // With the changes of a record go only those of its own photo, and none of a value it has already.
        let both = match &whole {
            None => Some(photo.clone()),
            Some(newer) if !photo.same_photo(newer) => {
                elsewhere += 1;
                continue;
            }
            Some(newer) => (!photo.clashes(newer)).then(|| laid_over(&photo, newer)).flatten(),
        };
        let gives = if both.is_some() { give_back(app, index, &photo) } else { Given::Nothing };
        if gives == Given::Nothing {
            unfit += 1;
            continue;
        }
        given = gives;
        whole = both;
        taken.push(photo);
    }
    // Each of several was put back alone, and fits.
    if taken.len() > 1
        && let Some(whole) = &whole
    {
        given = give_back(app, index, whole);
    }
    // Its changes are told from what was put back.
    if let Some(held) = app.raw_shelf.get_mut(index) {
        held.raw.put_back = whole.map(|whole| std::sync::Arc::new(Photo { delete: whole.delete && given == Given::All, ..whole }));
    }
    // Without its delete mark such a record gives nothing back.
    let only_a_mark =
        given == Given::NoDeleteMark && taken.iter().all(|photo| photo.settings.is_none() && photo.new_rating().is_none() && photo.new_label().is_none());
    // What was put back stays in the review's record as it is until the dialog has it; the rest is only on offer again.
    let recovery = &mut app.raw_recovery;
    recovery.claimed.retain(|photo| !same_path(&photo.path, &path) || (!only_a_mark && taken.contains(photo)));
    if only_a_mark {
        recovery.unmarked.extend(taken.iter().cloned());
    }
    recovery.applied.extend(taken);
    recovery.at = None;
    let mut say = |message: &str| crate::notices::error(app, crate::i18n::fmt(message, &[("name", &name)]));
    match given {
        Given::All => {}
        Given::NoDeleteMark => {
            say(tl!("{name} could not be confirmed to be the file that was marked for deletion: its delete mark was not put back. Mark it again to delete it"));
        }
        Given::Nothing => say(tl!("{name} or its saved settings changed since RAW Develop closed: its unsaved changes were not put back")),
    }
    if given == Given::Nothing {
        return;
    }
    if unfit > 0 {
        say(tl!(
            "Some unsaved changes to {name} were made over other saved settings than it has now, and were not put back. They are kept and offered again at the next start"
        ));
    }
    if elsewhere > 0 {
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
