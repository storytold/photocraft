//! Which filmstrip raws hold their default develop.
//!
//! A raw joins the open-time dialog as a document developed with the defaults, 8 bytes a pixel. The dialog reads those
//! pixels for the raw it shows and for a raw Open keeps, and nothing else of a waiting raw but its thumbnail and what
//! Auto gives it. So only [`DEVELOPED`] raws keep their pixels: the shown one and the ones shown before it. Every
//! other raw that can be read again lets them go: its document stays, at its size and with its metadata, around an
//! empty layer, and its tile keeps the thumbnail made from them. Showing or opening it develops its file again as the
//! open did. The raw that joined last keeps its pixels until the next one joins or the dialog shows, so one more than
//! [`DEVELOPED`] can hold them while raws are still arriving.

use std::sync::Arc;

use photocraft_doc::{DocId, Document, LayerContent};
use photocraft_engine::color_cmds::ColorExt;

use super::filmstrip::{ThumbPixels, auto_settings, thumbnail_pixels};
use super::open::document_index;
use super::sidecar::FileMark;
use super::{CameraRaw, PhotocraftApp, RawOpen};

/// How many raws of the dialog keep their default develop in memory, the shown one among them.
pub(crate) const DEVELOPED: usize = 3;

/// The dialog's raws by where their default develop is.
#[derive(Default)]
pub(crate) struct Pixels {
    /// The raws shown so far, the latest last.
    shown: Vec<DocId>,
    /// The raws whose develop was let go, each with what was read from it first.
    released: Vec<(DocId, Released)>,
    /// The raws no dialog could open on, which wait at their places with what the user did to them: each with what
    /// was at its path then. One is tried again once that differs.
    stalled: Vec<(DocId, Option<FileMark>)>,
    /// The rendering intent and black point compensation of the Color Settings each raw joined with. A profile does not
    /// tell them, and pixels converted with others are not the ones the open made.
    conversions: Vec<(DocId, (&'static str, bool))>,
}

/// What a raw keeps of the develop it let go.
struct Released {
    thumbnail: Option<Arc<ThumbPixels>>,
    /// What Auto gives it: Auto reads the pixels.
    auto: Option<CameraRaw>,
}

impl Pixels {
    fn of(&self, document: DocId) -> Option<&Released> {
        self.released.iter().find(|(id, _)| *id == document).map(|(_, kept)| kept)
    }
}

/// Whether `document` is a raw of the dialog whose develop was let go: its layer is empty until [`restore`].
pub(super) fn released(app: &PhotocraftApp, document: DocId) -> bool {
    app.raw_pixels.of(document).is_some()
}

/// The thumbnail pixels a raw whose develop was let go kept; `None` for any other document.
pub(super) fn thumbnail(app: &PhotocraftApp, document: DocId) -> Option<Option<Arc<ThumbPixels>>> {
    app.raw_pixels.of(document).map(|kept| kept.thumbnail.clone())
}

/// What Auto gives a raw whose develop was let go; `None` for any other document.
pub(super) fn auto(app: &PhotocraftApp, document: DocId) -> Option<Option<CameraRaw>> {
    app.raw_pixels.of(document).map(|kept| kept.auto.clone())
}

/// How Color Settings convert a document now.
fn conversion(app: &PhotocraftApp) -> (&'static str, bool) {
    let settings = &app.session.color().settings;
    (settings.intent().id(), settings.bpc)
}

/// `document`, a raw just opened, joins the dialog.
pub(super) fn joined(app: &mut PhotocraftApp, document: DocId) {
    let conversion = conversion(app);
    app.raw_pixels.conversions.push((document, conversion));
}

/// The dialog shows `document` now: it is the last one to let its develop go.
pub(super) fn shown(app: &mut PhotocraftApp, document: DocId) {
    // The dialog is up: every raw is tried again when it is asked for.
    app.raw_pixels.stalled.clear();
    app.raw_pixels.shown.retain(|id| *id != document);
    app.raw_pixels.shown.push(document);
}

/// Whether `raw`'s file can be read again and told from another put at its path: its bytes are held, or the system
/// identified the file when it joined. A raw that was not identified keeps its develop.
fn readable(raw: &RawOpen) -> bool {
    raw.bytes.is_some() || (cfg!(not(target_arch = "wasm32")) && raw.path.is_some() && raw.file.is_some())
}

/// Leaves at most [`DEVELOPED`] of the dialog's raws their develop: the shown one, then the ones shown last, then the
/// first in the filmstrip (the dialog opens on the first). A raw that can't be read again keeps its develop and is not
/// counted.
pub(super) fn trim(app: &mut PhotocraftApp) {
    let open: Vec<DocId> = app.session.documents().iter().map(|st| st.doc.id).collect();
    app.raw_pixels.shown.retain(|id| open.contains(id));
    app.raw_pixels.released.retain(|(id, _)| open.contains(id));
    app.raw_pixels.stalled.retain(|(id, _)| open.contains(id));
    app.raw_pixels.conversions.retain(|(id, _)| open.contains(id));
    let showing = app.raw.as_ref().and_then(|session| session.raw_open.as_ref()).map(|raw| raw.document);
    let mut developed: Vec<(usize, usize, DocId)> = app
        .raw_shelf
        .iter()
        .enumerate()
        .filter(|(_, held)| Some(held.raw.document) != showing && readable(&held.raw) && !released(app, held.raw.document))
        .map(|(place, held)| {
            let age = app.raw_pixels.shown.iter().rev().position(|id| *id == held.raw.document).unwrap_or(usize::MAX);
            (age, place, held.raw.document)
        })
        .collect();
    developed.sort_unstable_by_key(|&(age, place, _)| (age, place));
    let keep = DEVELOPED.saturating_sub(usize::from(showing.is_some()));
    for (_, _, document) in developed.into_iter().skip(keep) {
        release(app, document);
    }
}

/// Lets the develop of `document` go, keeping its thumbnail and what Auto gives it. Only a document still as its open
/// made it is touched: one pixel layer, unmodified, no history, and no snapshot but of itself.
fn release(app: &mut PhotocraftApp, document: DocId) {
    let Some(index) = document_index(app, document) else { return };
    let Some(st) = app.session.documents().get(index) else { return };
    let [layer] = st.doc.layers.as_slice() else { return };
    let as_opened =
        !st.is_dirty() && st.history.past_len() == 0 && !st.history.can_redo() && st.snapshots().iter().all(|snap| Arc::ptr_eq(&snap.doc, st.doc()));
    if !as_opened || !matches!(&layer.content, LayerContent::Raster(pixels) if pixels.tile_count() > 0) {
        return;
    }
    let auto = auto_settings(&st.doc);
    let thumbnail = app
        .raw_shelf
        .iter()
        .find(|held| held.raw.document == document)
        .and_then(|held| held.thumbnail())
        .or_else(|| thumbnail_pixels(app, index).map(Arc::new));
    let mut empty = Document::clone(&st.doc);
    for layer in &mut empty.layers {
        if let Some(pixels) = layer.surface_mut() {
            *pixels = photocraft_raster::Surface::new(pixels.format());
        }
    }
    if replace(app, document, empty) {
        app.raw_pixels.released.push((document, Released { thumbnail, auto }));
    }
}

/// Makes `doc` the document `document` and each of its snapshots that was that document. Views draw it again; a clean
/// document stays clean, as nothing of the photograph changed.
fn replace(app: &mut PhotocraftApp, document: DocId, doc: Document) -> bool {
    let Some(st) = app.session.document_mut(document) else { return false };
    let (old, new) = (st.doc().clone(), Arc::new(doc));
    for snapshot in st.snapshots_mut().iter_mut().filter(|snapshot| Arc::ptr_eq(&snapshot.doc, &old)) {
        snapshot.doc = new.clone();
    }
    *st.doc_mut() = new;
    let clean = !st.is_dirty();
    st.revision = st.revision.saturating_add(1);
    st.record_unknown_damage();
    if clean {
        st.saved_revision = st.revision;
    }
    true
}

fn changed(name: &str) -> String {
    format!("{name}: the file has changed since it was opened")
}

/// Opens the file at `path`, never a link there, and nothing that is not a file: a pipe put there after the check is
/// refused by the opened handle, without waiting for it.
#[cfg(not(target_arch = "wasm32"))]
fn open_plain(name: &str, path: &str) -> Result<std::fs::File, String> {
    if !std::fs::symlink_metadata(path).map_err(|e| format!("{path}: {e}"))?.is_file() {
        return Err(changed(name));
    }
    let (file, _) = photocraft_format::read::open_regular_file(std::path::Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
    Ok(file)
}

/// Opens `raw`'s file at `path` when it is still the one that joined the dialog. The handle is asked, not the path, so
/// what is read from it is that file's; a link put at the path is not followed. Refused: another file there, the same
/// one rewritten, or a raw the system could not identify when it joined (nothing tells its file from another).
#[cfg(not(target_arch = "wasm32"))]
fn open_joined(name: &str, path: &str, joined: Option<&FileMark>) -> Result<std::fs::File, String> {
    let joined = joined.ok_or_else(|| format!("{name}: it could not be identified when it was opened"))?;
    let file = open_plain(name, path)?;
    if FileMark::of_handle(&file).ok().as_ref() != Some(joined) {
        return Err(changed(name));
    }
    Ok(file)
}

/// The bytes of the file that joined the dialog under `name` at `path`, as `joined` identifies it: read from one
/// handle that is that file before the read and still unchanged after it. They are what the open read (`content`): not
/// every system tells a rewrite with the modification time put back.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_joined(name: &str, path: &str, joined: Option<&FileMark>, content: Option<photocraft_io::ContentDigest>) -> Result<Vec<u8>, String> {
    let bytes = read_as(name, path, &open_joined(name, path, joined)?, joined)?;
    if content == Some(photocraft_io::content_digest(&bytes)) { Ok(bytes) } else { Err(changed(name)) }
}

/// The bytes of `file`, unless it was rewritten while it was read and is no longer `mark`: what was read may then be
/// neither photograph.
#[cfg(not(target_arch = "wasm32"))]
fn read_as(name: &str, path: &str, file: &std::fs::File, mark: Option<&FileMark>) -> Result<Vec<u8>, String> {
    let bytes = super::open::read_raw_handle(file).map_err(|e| format!("{path}: {e}"))?;
    if FileMark::of_handle(file).ok().as_ref() != mark { Err(changed(name)) } else { Ok(bytes) }
}

/// [`read_joined`], or the bytes of the joined file moved away and back, with its identity now: only its change time is
/// another, and it holds what the open read (`content`).
#[cfg(not(target_arch = "wasm32"))]
fn read_returned(
    name: &str,
    path: &str,
    joined: Option<&FileMark>,
    content: Option<photocraft_io::ContentDigest>,
) -> Result<(Vec<u8>, Option<FileMark>), String> {
    let file = open_plain(name, path)?;
    let now = FileMark::of_handle(&file).ok();
    if let (Some(before), Some(now)) = (joined, now)
        && before.only_change_time_differs(&now)
    {
        let bytes = read_as(name, path, &file, Some(&now))?;
        return if content == Some(photocraft_io::content_digest(&bytes)) { Ok((bytes, Some(now))) } else { Err(changed(name)) };
    }
    Ok((read_joined(name, path, joined, content)?, None))
}

/// Refuses a raw whose file at `path` is no longer the one that joined the dialog (another file there, or the same one
/// rewritten), or was never identified: its thumbnail, settings and sidecar are the opened photograph's, and must not
/// meet another's pixels.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn unchanged(raw: &RawOpen, path: &str) -> Result<(), String> {
    open_joined(&raw.name, path, raw.file.as_ref()).map(|_| ())
}

/// Refuses developing `raw` when it let its develop go and its document was changed while it waited (it is an open
/// document all the while): the develop would go over what was done to it.
pub(super) fn as_released(app: &PhotocraftApp, raw: &RawOpen) -> Result<(), String> {
    if !released(app, raw.document) {
        return Ok(());
    }
    let st = app.session.tracked(raw.document).ok_or("the raw document was closed")?;
    if st.is_dirty() || st.history.past_len() > 0 || st.history.can_redo() {
        return Err(format!("{}: its document was changed while it waited; close it and open the file again", raw.name));
    }
    Ok(())
}

/// Refuses writing beside `raw` when it let its develop go and its file is no longer the one that joined the dialog:
/// its settings, rating and label were given to the photograph that was there. A raw that holds its bytes is that
/// photograph still.
pub(super) fn same_file_beside(app: &PhotocraftApp, raw: &RawOpen) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    if released(app, raw.document)
        && raw.bytes.is_none()
        && let Some(path) = &raw.path
    {
        unchanged(raw, path)?;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, raw);
    Ok(())
}

/// What is at the path of filmstrip raw `at` now.
pub(super) fn at_path(app: &PhotocraftApp, at: usize) -> Option<FileMark> {
    app.raw_shelf.get(at).and_then(|held| held.raw.path.as_deref()).and_then(super::sidecar::file_mark)
}

/// Whether filmstrip raw `at` waits after no dialog could open on it ([`stall`]) and nothing changed at its path
/// since: it is not developed again for nothing on every pass.
pub(super) fn stalled(app: &PhotocraftApp, at: usize) -> bool {
    let Some(held) = app.raw_shelf.get(at) else { return false };
    let document = held.raw.document;
    document_index(app, document).is_some() && app.raw_pixels.stalled.iter().any(|(id, seen)| *id == document && *seen == at_path(app, at))
}

/// No dialog could open on filmstrip raw `at`, with `seen` at its path. When it let its develop go and holds
/// something of the user's (an edit, a rating, a label, a delete mark, an unsettled save), it keeps its place and
/// its document, and this says so: its file may come back. Any other raw is the caller's to drop.
pub(super) fn stall(app: &mut PhotocraftApp, at: usize, seen: Option<FileMark>) -> bool {
    let Some(held) = app.raw_shelf.get(at) else { return false };
    let document = held.raw.document;
    if !released(app, document) || !super::filmstrip::holds_changes(held) {
        return false;
    }
    app.raw_pixels.stalled.retain(|(id, _)| *id != document);
    app.raw_pixels.stalled.push((document, seen));
    true
}

/// Develops `raw` again as its open did, if its develop was let go: its document has its pixels back. The file is read
/// and developed here, on the caller's thread, and the Color Settings policy the open applied is applied again. A file
/// that is not the one that joined the dialog is refused, and so is a develop that does not come out as the document
/// is: another size, or another colour space or depth (the policy changed since), whose pixels would be read wrongly.
/// A file that was moved away and back is taken when it holds what the open read; `raw` and the dialog's
/// other copies then have its new identity.
pub(super) fn restore(app: &mut PhotocraftApp, raw: &mut RawOpen) -> Result<(), String> {
    if !released(app, raw.document) {
        return Ok(());
    }
    // Asked first: it costs no read.
    as_released(app, raw)?;
    let mut returned: Option<FileMark> = None;
    let bytes = match (&raw.bytes, &raw.path) {
        (Some(bytes), _) => bytes.clone(),
        #[cfg(not(target_arch = "wasm32"))]
        (None, Some(path)) => {
            let (bytes, mark) = read_returned(&raw.name, path, raw.file.as_ref(), raw.content)?;
            returned = mark;
            Arc::new(bytes)
        }
        _ => return Err(format!("{}: the raw file is not available to develop again", raw.name)),
    };
    let tuning = photocraft_io::raw::RawTuning { demosaic: raw.developed_with, ..Default::default() };
    let developed = match &raw.decoded {
        Some(decoded) => photocraft_io::raw::import_raw_tuned_from(&raw.name, &bytes, &tuning, decoded),
        None => photocraft_io::raw::import_raw_tuned(&raw.name, &bytes, &tuning),
    };
    let (mut developed, _) = developed.map_err(|e| format!("{}: {e}", raw.name))?;
    // The open put its develop through the Color Settings policy (`ColorExt::open_document`), which may have converted
    // the pixels to the working space: the document's profile describes pixels that went through it.
    let ignore_exif = app.session.prefs().file_handling.ignore_exif_profile_tag;
    let report = app.session.color().open_policy(&mut developed.document, ignore_exif);
    let settings_changed = || format!("{}: it can't be developed again as it was opened; Color Settings have changed since", raw.name);
    let opened_with = app.raw_pixels.conversions.iter().find(|(id, _)| *id == raw.document).map(|(_, conversion)| *conversion);
    if report["action"] == "converted" && opened_with.is_some_and(|opened_with| opened_with != conversion(app)) {
        return Err(settings_changed());
    }
    let st = app.session.tracked(raw.document).ok_or("the raw document was closed")?;
    let same_size = developed.document.size == st.doc.size;
    let same_colour =
        developed.document.mode == st.doc.mode && developed.document.depth == st.doc.depth && developed.document.icc_profile == st.doc.icc_profile;
    let held = st.doc.layers.iter().find_map(|layer| layer.surface()).map(|pixels| pixels.format());
    let pixels = developed.document.layers.into_iter().find_map(|layer| match layer.content {
        LayerContent::Raster(pixels) => Some(pixels),
        _ => None,
    });
    let Some(pixels) = pixels.filter(|_| same_size) else {
        return Err(format!("{}: the file is not the one that was opened", raw.name));
    };
    if !same_colour || held != Some(pixels.format()) {
        return Err(settings_changed());
    }
    let mut full = Document::clone(&st.doc);
    let Some(layer) = full.layers.iter_mut().find_map(|layer| layer.surface_mut()) else {
        return Err(format!("{}: the raw document has no layer to develop into", raw.name));
    };
    *layer = pixels;
    if replace(app, raw.document, full) {
        app.raw_pixels.released.retain(|(id, _)| *id != raw.document);
        if let Some(mark) = returned {
            super::sidecar::copies_of(app, raw.document, |kept| kept.file = Some(mark.clone()));
            raw.file = Some(mark);
        }
    }
    Ok(())
}

/// Closes `document` if its develop was let go: a raw the dialog gave up on has nothing to show as a document. One
/// changed since stays open with what was done to it.
pub(super) fn close_released(app: &mut PhotocraftApp, document: DocId) {
    if released(app, document)
        && app.session.tracked(document).is_some_and(|st| !st.is_dirty())
        && let Some(index) = document_index(app, document)
    {
        app.session.close(index);
        app.sync_views();
    }
    app.raw_pixels.released.retain(|(id, _)| *id != document);
}

/// How many of the dialog's raws (the filmstrip's and the shown one) hold developed pixels.
#[cfg(test)]
pub(super) fn developed(app: &PhotocraftApp) -> usize {
    let showing = app.raw.as_ref().and_then(|session| session.raw_open.as_ref()).map(|raw| raw.document);
    let mut raws: Vec<DocId> = app.raw_shelf.iter().map(|held| held.raw.document).chain(showing).collect();
    raws.sort_unstable_by_key(|id| id.0);
    raws.dedup();
    let holds =
        |id: &DocId| app.session.tracked(*id).is_some_and(|st| st.doc.layers.iter().filter_map(|layer| layer.surface()).any(|pixels| pixels.tile_count() > 0));
    raws.iter().filter(|id| holds(id)).count()
}
