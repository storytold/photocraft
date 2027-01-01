//! The open-time dialog's filmstrip: raws opened together wait side by side in one RAW Develop
//! dialog. Each keeps its own settings and demosaic choice when another is shown; an edit made
//! with several raws selected reaches each of them (the workspace reports them as
//! `RawDevelopEvent::Item`). Open develops the selected raws and closes the others, Cancel closes
//! every one. The framework's `RawFilmstrip` draws the tiles and keeps the selection; this module
//! holds the raws and their thumbnails.

use super::open::{Target, commit_open_raw, open_raw_with, return_on_failure};
use super::sidecar::read_configured_sidecar;
use super::{
    CameraRaw, FrameworkDemosaic, PhotocraftApp, ProxyBase, ProxyJob, RawOpen, Rect, Value, from_framework, hosted, image, json, to_framework,
    workspace_demosaic,
};
use craft::imaging::ui::raw_develop::{RawFilmItem, RawFilmMeta, RawLabel};
use photocraft_engine::color_cmds::ColorExt;
use std::sync::mpsc::{Receiver, TryRecvError};

/// Long side of a filmstrip thumbnail, in pixels.
const THUMB_SIDE: usize = 240;

/// A raw waiting in the open-time dialog: opened (developed with the defaults) and reviewed
/// before Open keeps it.
pub struct HeldRaw {
    pub raw: RawOpen,
    /// Its settings and the settings it started from (its sidecar's, or the defaults) once it
    /// has been shown and left for another (`None`: not edited yet).
    pub(super) kept: Option<(CameraRaw, CameraRaw)>,
    /// Unsupported-setting notice captured when a never-shown filmstrip item was edited via
    /// [`take_item`], kept until the item is shown or committed (Open / Save Images).
    pub(super) pending_notice: Option<String>,
    /// The last unsupported-setting notice shown for this item, independent of `kept`.
    pub(super) reported_notice: Option<String>,
    /// The filmstrip thumbnail until it is first handed to the workspace, then its texture.
    pub(super) thumb: Option<egui::ColorImage>,
    /// The default develop at thumbnail size (straight RGBA, width, height): an edit synced to the
    /// raw redraws its thumbnail from it.
    thumb_px: Option<std::sync::Arc<ThumbPixels>>,
    /// The raw-stage preview of this raw's file, read when an edit synced to it first redraws its thumbnail (outer
    /// `None`: not read yet; inner `None`: the file changed since its import, can't be read or does not decode). A
    /// queued raw holds no decode, and the sensor data is not kept for this, only what the preview needs.
    pub(super) thumb_stage: Option<Option<std::sync::Arc<photocraft_io::raw::RawStage>>>,
    /// The thumbnail shows a synced edit without `thumb_stage`, which was not read yet: it is redrawn once it is.
    thumb_due: bool,
    /// The worker reading `thumb_stage`.
    stage_read: Option<Receiver<Option<std::sync::Arc<photocraft_io::raw::RawStage>>>>,
    /// The file at the raw's path as its import read it, taken from the handle the import decoded (`None`: it read
    /// bytes, or the file changed while it was read, so no file is known to match the imported pixels): `thumb_stage`
    /// is read only from that file, not from one saved over it since, so the stage and the thumbnail's pixels come
    /// from the same file.
    pub(super) file: Option<photocraft_io::FileIdentity>,
    // PLAN: the framework tile takes a `SizedTexture`, which does not own its texture: the handle stays here so the texture lives as long as the raw is held.
    tex: Option<egui::TextureHandle>,
}

/// A raw's default develop at thumbnail size: straight RGBA, `w`×`h`.
struct ThumbPixels {
    px: Vec<[f32; 4]>,
    w: usize,
    h: usize,
}

impl HeldRaw {
    pub(super) fn new(app: &PhotocraftApp, raw: RawOpen) -> Self {
        let px = super::open::document_index(app, raw.document).and_then(|i| thumbnail_pixels(app, i));
        let thumb = px.as_ref().and_then(|t| thumb_image(app, raw.document, &t.px, t.w, t.h));
        let thumb_px = px.map(std::sync::Arc::new);
        HeldRaw {
            raw,
            kept: None,
            pending_notice: None,
            reported_notice: None,
            thumb,
            thumb_px,
            thumb_stage: None,
            thumb_due: false,
            stage_read: None,
            file: None,
            tex: None,
        }
    }
}

/// `px` (`w`×`h`) as document `document` shows it.
fn thumb_image(app: &PhotocraftApp, document: photocraft_doc::DocId, px: &[[f32; 4]], w: usize, h: usize) -> Option<egui::ColorImage> {
    let doc = &app.session.documents().get(super::open::document_index(app, document)?)?.doc;
    let display = app.session.color().canvas_display(doc).ok()?;
    Some(image(px, w, h, &display))
}

/// The pixels of a filmstrip thumbnail of document `index` (a just-developed raw: its first pixel
/// layer), straight RGBA, with their width and height.
fn thumbnail_pixels(app: &PhotocraftApp, index: usize) -> Option<ThumbPixels> {
    let doc = &app.session.documents().get(index)?.doc;
    let surf = doc.layers.iter().find_map(|l| l.surface())?;
    let area = doc.bounds();
    let (w, h) = (area.width() as usize, area.height() as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let k = w.max(h).div_ceil(THUMB_SIDE).max(1);
    let (tw, th) = (w.div_ceil(k), h.div_ceil(k));
    let mut acc = vec![[0.0f32; 5]; tw * th];
    let mut row = vec![[0.0f32; 4]; w];
    for y in (0..h).step_by(k.div_ceil(2).max(1)) {
        surf.read_rgba_into(Rect::new(area.x0, area.y0 + y as i32, area.x1, area.y0 + y as i32 + 1), &mut row);
        for (x, q) in row.iter().enumerate().step_by(k.div_ceil(2).max(1)) {
            let a = &mut acc[(y / k) * tw + x / k];
            for c in 0..4 {
                a[c] += q[c];
            }
            a[4] += 1.0;
        }
    }
    let px: Vec<[f32; 4]> = acc.iter().map(|a| if a[4] > 0.0 { [a[0] / a[4], a[1] / a[4], a[2] / a[4], a[3] / a[4]] } else { [0.0; 4] }).collect();
    Some(ThumbPixels { px, w: tw, h: th })
}

/// `px` (`w`×`h`) box-averaged down to at most [`THUMB_SIDE`] pixels on its long side.
fn shrink(px: &[[f32; 4]], w: usize, h: usize) -> (Vec<[f32; 4]>, usize, usize) {
    let k = w.max(h).div_ceil(THUMB_SIDE).max(1);
    let (tw, th) = (w.div_ceil(k), h.div_ceil(k));
    let mut acc = vec![[0.0f32; 5]; tw * th];
    for (i, q) in px.iter().enumerate().take(w * h) {
        if let Some(a) = acc.get_mut((i / w / k) * tw + (i % w) / k) {
            for c in 0..4 {
                a[c] += q[c];
            }
            a[4] += 1.0;
        }
    }
    (acc.iter().map(|a| if a[4] > 0.0 { [a[0] / a[4], a[1] / a[4], a[2] / a[4], a[3] / a[4]] } else { [0.0; 4] }).collect(), tw, th)
}

/// The camera's name for the dialog's filter: the model alone where it already starts with the maker's brand
/// ("NIKON CORPORATION" and "NIKON D850"), else maker and model.
fn camera_name(make: Option<&str>, model: Option<&str>) -> String {
    let mut words = make.unwrap_or_default().split_whitespace();
    // The brand is the maker's first word, but Kodak's cameras write "EASTMAN KODAK COMPANY".
    let brand = match (words.next(), words.next()) {
        (Some(first), Some(second)) if first.eq_ignore_ascii_case("EASTMAN") && second.eq_ignore_ascii_case("KODAK") => Some(second),
        (first, _) => first,
    };
    if let (Some(brand), Some(model)) = (brand, model) {
        let mut rest = model.chars().flat_map(char::to_lowercase);
        let starts = brand.chars().flat_map(char::to_lowercase).all(|c| rest.next() == Some(c));
        // A whole word only: "Leica" is not the start of "LeicaFoo".
        if starts && !rest.next().is_some_and(char::is_alphanumeric) {
            return model.to_owned();
        }
    }
    [make, model].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// The filmstrip tile of `raw`: its name, its sidecar's rating and label, its deletion mark, and
/// what its EXIF and its size tell the dialog's sort and filter (left out where the file has none).
pub(super) fn film_item(app: &PhotocraftApp, raw: &RawOpen) -> RawFilmItem {
    let mut item = RawFilmItem::new(raw.name.clone());
    item.rating = raw.marks.rating.min(5);
    item.label = raw.marks.label.as_deref().and_then(RawLabel::from_xmp);
    item.delete = raw.trash;
    let Some(doc) = super::open::document_index(app, raw.document).and_then(|i| app.session.documents().get(i)).map(|st| &st.doc) else {
        return item;
    };
    let exif = doc.metadata.exif.as_deref().map(|e| photocraft_algo::exif::read(e)).unwrap_or_default();
    let positive = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0);
    let text = |v: Option<String>| v.map(|v| v.trim().chars().take(200).collect::<String>()).filter(|v| !v.is_empty());
    let camera = camera_name(exif.make.as_deref(), exif.model.as_deref());
    let area = doc.bounds();
    let mut meta = RawFilmMeta::default();
    // EXIF writes `2024:02:17 12:40:19`; the dialog sorts ISO 8601 text and filters by its day.
    meta.captured = exif
        .date_taken
        .as_deref()
        .and_then(|d| chrono::NaiveDateTime::parse_from_str(d.trim(), "%Y:%m:%d %H:%M:%S").ok())
        .map(|d| d.format("%Y-%m-%dT%H:%M:%S").to_string());
    meta.camera = text(Some(camera));
    meta.lens = text(exif.lens.clone());
    meta.aperture = positive(exif.f_number);
    meta.focal_length = positive(exif.focal_length);
    meta.shutter = positive(exif.exposure_time);
    meta.iso = positive(exif.iso);
    meta.pixels = (area.width() > 0 && area.height() > 0).then(|| [area.width(), area.height()]);
    item.meta = meta;
    item
}

/// Copies the dialog's ratings, labels and deletion marks onto the raws they belong to: each
/// tile is a raw of the shelf, in order, and a shown raw that isn't on the shelf is the tile after
/// them. Open and Done write what this copied.
pub(super) fn sync_marks(app: &mut PhotocraftApp) {
    let Some(items) = hosted(app).map(|shown| shown.workspace().items().to_vec()) else { return };
    let mark = |raw: &mut RawOpen, item: &RawFilmItem| {
        raw.marks.rating = item.rating.min(5);
        // A label the tile has no colour for shows as none there: it stays until another one is chosen.
        if raw.marks.label.as_deref().and_then(RawLabel::from_xmp) != item.label {
            raw.marks.label = item.label.map(|label| label.xmp_name().to_owned());
        }
        raw.trash = item.delete;
    };
    for (held, item) in app.raw_shelf.iter_mut().zip(&items) {
        mark(&mut held.raw, item);
    }
    let shelf = &app.raw_shelf;
    if let Some(shown) = app.raw.as_mut().and_then(|s| s.raw_open.as_mut()) {
        let index = shelf.iter().position(|h| h.raw.document == shown.document).unwrap_or(shelf.len());
        if let Some(item) = items.get(index) {
            mark(shown, item);
        }
    }
}

/// Hands each held raw's thumbnail to the workspace's tile, with whether the raw is edited.
pub(super) fn sync_pictures(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let current = app.raw.as_ref().and_then(|s| s.raw_open.as_ref()).map(|r| r.document);
    let Some(shown) = hosted(app) else { return };
    let current_edited = !shown.workspace().session().is_identity();
    // The shelf is a field beside the dialog host, so both are borrowed at once.
    let shelf = &mut app.raw_shelf;
    let Some(workspace) = app.framework.dialogs.get_mut::<super::Hosted>() else { return };
    for (i, held) in shelf.iter_mut().enumerate() {
        if let Some(img) = held.thumb.take() {
            held.tex = Some(ctx.load_texture(format!("camera-raw-thumb-{}", held.raw.document.0), img, egui::TextureOptions::LINEAR));
        }
        let Some(tex) = &held.tex else { continue };
        let edited = if Some(held.raw.document) == current { current_edited } else { held.kept.as_ref().is_some_and(|(p, _)| !p.is_identity()) };
        workspace.workspace_mut().set_item_picture(i, egui::load::SizedTexture::from_handle(tex), edited);
    }
}

/// Shows raw `i` of the filmstrip, with the settings it was left with (its sidecar's, the
/// Camera Raw Defaults' Auto, or the defaults the first time).
pub(super) fn open_held(app: &mut PhotocraftApp, ctx: &egui::Context, i: usize) -> Result<(), String> {
    let held = app.raw_shelf.get(i).ok_or("no raw file at that place in the filmstrip")?;
    let (raw, kept) = (held.raw.clone(), held.kept.clone());
    let pending_notice = held.pending_notice.clone().filter(|notice| Some(notice) != held.reported_notice.as_ref());
    let document = raw.document;
    open_raw_with(app, ctx, raw, kept)?;
    if !app.session.prefs().raw_defaults.ignore_xmp_sidecars
        && let Some(notice) = pending_notice
    {
        if let Some(held) = app.raw_shelf.iter_mut().find(|h| h.raw.document == document) {
            held.pending_notice = None;
            held.reported_notice = Some(notice.clone());
        }
        app.ui.status = notice;
        app.ui.status_error = false;
    }
    Ok(())
}

/// Shows raw `to` of the filmstrip; the one being left keeps its settings, and its thumbnail
/// shows them.
pub(super) fn show_raw(app: &mut PhotocraftApp, ctx: &egui::Context, to: usize) -> Result<(), String> {
    let Some(session) = app.raw.as_ref() else { return Ok(()) };
    let current = session.raw_open.as_ref().map(|r| r.document);
    if session.target != Target::OpenRaw || app.raw_shelf.get(to).is_none_or(|h| Some(h.raw.document) == current) {
        return Ok(());
    }
    keep_settings(app);
    sync_pictures(app, ctx);
    // On success this shows the raw in the workspace. On failure the workspace stays on the raw being left, and
    // the other keeps its place in the filmstrip.
    let active = app.session.active_index();
    let used = app.session.use_order();
    let shown = open_held(app, ctx, to);
    if shown.is_err()
        && let Some(i) = active
    {
        app.session.set_active(i);
        app.session.restore_use_order(used);
    }
    shown
}

/// Stores the workspace's settings (and demosaic choice) on its filmstrip raw, and refreshes the
/// raw's thumbnail from the preview.
pub(super) fn keep_settings(app: &mut PhotocraftApp) {
    let Some(workspace) = hosted(app) else { return };
    let settings = workspace.workspace().session().clone();
    let Some(demosaic) = workspace_demosaic(workspace) else { return };
    keep(app, &settings, demosaic, true);
}

/// Stores `settings` and `demosaic` on the held raw of the shown one; with `thumbnail`, refreshes its thumbnail from the
/// develop of those settings.
pub(super) fn keep(app: &mut PhotocraftApp, settings: &CameraRaw, demosaic: photocraft_io::raw::Demosaic, thumbnail: bool) {
    let Some(session) = app.raw.as_ref() else { return };
    let Some(raw) = &session.raw_open else { return };
    let (document, original, source) = (raw.document, session.original.clone(), session.source.clone());
    let Some(held) = app.raw_shelf.iter_mut().find(|h| h.raw.document == document) else { return };
    held.kept = Some((settings.clone(), original));
    held.raw.demosaic = demosaic;
    held.raw.initial_auto = raw.initial_auto.clone();
    held.raw.crop = raw.crop;
    held.raw.original_from_sidecar = raw.original_from_sidecar;
    if !thumbnail {
        return;
    }
    // The preview may not have caught up with the last edit: the thumbnail shows what was kept.
    let developed = source.developed().filter(|d| &d.settings == settings).map(|d| d.processed.clone()).unwrap_or_else(|| source.proxy_job(settings).run().px);
    if !developed.is_empty() {
        let (px, w, h) = shrink(&developed, source.pw, source.ph);
        held.thumb = Some(image(&px, w, h, &source.display));
        held.tex = None;
        held.thumb_due = false;
    }
}

/// The workspace changed filmstrip raw `index` with an edit made while it was selected beside the
/// shown one (or with that edit's undo or redo): the raw keeps `settings` and `demosaic`, and its
/// thumbnail shows them when `thumbnail` says so.
pub(super) fn take_item(app: &mut PhotocraftApp, index: usize, settings: CameraRaw, demosaic: Option<FrameworkDemosaic>, thumbnail: bool) {
    let Some(held) = app.raw_shelf.get(index) else { return };
    // A raw no edit reached yet starts from its sidecar: the crop that comes with it stays the raw's, as Open and
    // Done read the raw's kept settings from now on and no longer load the sidecar.
    let (original, crop, initial_auto, from_sidecar, pending_notice) = match &held.kept {
        Some((_, original)) => (original.clone(), held.raw.crop, held.raw.initial_auto.clone(), held.raw.original_from_sidecar, held.pending_notice.clone()),
        None => {
            let mut raw = held.raw.clone();
            // Under Ignore a new read finds no sidecar: the start is the one the tile was loaded with.
            if let Some(came) = tile_sidecar_start(app, index) {
                (came, raw.crop, raw.initial_auto, true, None)
            } else {
                let (_, original, notice) = first_settings_with_notice(app, &mut raw);
                (original.unwrap_or_default(), raw.crop, raw.initial_auto, raw.original_from_sidecar, notice)
            }
        }
    };
    let document = held.raw.document;
    // Exposure and white balance act before the camera's tone curve in the preview and in Open: so in the thumbnail.
    // A raw never decoded shows the RGB develop until a worker has read its stage (`read_thumb_stages`).
    let stage = held.thumb_stage.clone().or_else(|| held.raw.decoded.as_ref().map(|d| Some(std::sync::Arc::new(d.raw_stage()))));
    let thumb = held.thumb_px.clone().filter(|_| thumbnail).and_then(|base| synced_thumb(app, document, &base, stage.clone().flatten(), &settings));
    let Some(held) = app.raw_shelf.get_mut(index) else { return };
    held.kept = Some((settings, original));
    held.pending_notice = pending_notice;
    held.raw.crop = crop;
    held.raw.initial_auto = initial_auto;
    held.raw.original_from_sidecar = from_sidecar;
    if let Some(demosaic) = demosaic {
        held.raw.demosaic = from_framework(demosaic);
    }
    if thumbnail {
        held.thumb_due = stage.is_none() && held.thumb_px.is_some();
        held.thumb_stage = stage;
    }
    if let Some(thumb) = thumb {
        held.thumb = Some(thumb);
        held.tex = None;
    }
}

/// Reads the raw stages the synced thumbnails wait for and redraws each thumbnail as its stage arrives. Reading one
/// takes a read and a decode of the whole file, so the desktop app (background jobs on) does it on a worker, one raw at
/// a time to hold one file's sensor data; elsewhere (tests, the web) one raw is read in each pass.
pub(super) fn read_thumb_stages(app: &mut PhotocraftApp, ctx: &egui::Context) {
    for held in &mut app.raw_shelf {
        let Some(read) = &held.stage_read else { continue };
        match read.try_recv() {
            Ok(stage) => held.thumb_stage = Some(stage),
            Err(TryRecvError::Disconnected) => held.thumb_stage = Some(None),
            Err(TryRecvError::Empty) => continue,
        }
        held.stage_read = None;
    }
    start_stage_read(app, ctx);
    for index in 0..app.raw_shelf.len() {
        let Some(held) = app.raw_shelf.get(index).filter(|held| held.thumb_due) else { continue };
        let Some(stage) = held.thumb_stage.clone() else { continue };
        // Without a stage the RGB develop it shows stays.
        let thumb = match (stage, &held.thumb_px, &held.kept) {
            (Some(stage), Some(base), Some((settings, _))) => synced_thumb(app, held.raw.document, base, Some(stage), settings),
            _ => None,
        };
        let Some(held) = app.raw_shelf.get_mut(index) else { continue };
        held.thumb_due = false;
        if let Some(thumb) = thumb {
            held.thumb = Some(thumb);
            held.tex = None;
            ctx.request_repaint();
        }
    }
}

/// Starts reading the next stage a thumbnail waits for, unless one is being read.
fn start_stage_read(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if app.raw_shelf.iter().any(|held| held.stage_read.is_some()) {
        return;
    }
    let background = app.background_jobs && cfg!(not(target_arch = "wasm32"));
    let Some(held) = app.raw_shelf.iter_mut().find(|held| held.thumb_due && held.thumb_stage.is_none()) else { return };
    let (bytes, path, file) = (held.raw.bytes.clone(), held.raw.path.clone(), held.file.clone());
    let read = move || read_stage(bytes.as_deref().map(Vec::as_slice), path.as_deref(), file.as_ref());
    if !background {
        held.thumb_stage = Some(read());
        // The next raw waiting is read in the next pass.
        ctx.request_repaint();
        return;
    }
    let (send, receive) = std::sync::mpsc::channel();
    let repaint = ctx.clone();
    let spawned = std::thread::Builder::new().name("camera-raw-thumb".into()).spawn(move || {
        // The raw may have left the filmstrip meanwhile: nobody takes the stage then.
        let _ = send.send(read());
        repaint.request_repaint();
    });
    match spawned {
        Ok(_) => held.stage_read = Some(receive),
        Err(error) => {
            log::warn!("{}: its thumbnail has no tone curve, no worker started: {error}", held.raw.name);
            held.thumb_stage = Some(None);
        }
    }
}

/// The raw-stage preview of a raw opened from `bytes`, else from the file at `path` while it is still `file`. The decode
/// (the open's kept one, which stays kept for its dialog, else one made now and dropped again) gives the small stage.
fn read_stage(bytes: Option<&[u8]>, path: Option<&str>, file: Option<&photocraft_io::FileIdentity>) -> Option<std::sync::Arc<photocraft_io::raw::RawStage>> {
    let bytes = match bytes {
        Some(bytes) => std::borrow::Cow::Borrowed(bytes),
        #[cfg(not(target_arch = "wasm32"))]
        None => std::borrow::Cow::Owned(super::open::read_unchanged_raw_file(path?, file?)?),
        #[cfg(target_arch = "wasm32")]
        None => {
            let _ = (path, file);
            return None;
        }
    };
    let stage = photocraft_io::raw::kept_raw_stage(&bytes).or_else(|| photocraft_io::raw::RawDecode::new(&bytes).ok().map(|decode| decode.raw_stage()))?;
    Some(std::sync::Arc::new(stage))
}

/// While Ignore is on, the sidecar settings tile `index` was loaded with, when it was loaded from one (its settings
/// differ from the defaults it was given). Ignore reads no sidecar now, so the tile is where they are still known.
pub(super) fn tile_sidecar_start(app: &PhotocraftApp, index: usize) -> Option<CameraRaw> {
    if !app.session.prefs().raw_defaults.ignore_xmp_sidecars {
        return None;
    }
    let tile = hosted(app)?.workspace().filmstrip().get(index)?;
    let came = tile.settings.as_ref()?;
    (tile.defaults.as_ref() != Some(came)).then(|| came.clone())
}

/// Takes each other filmstrip raw's settings and demosaic from the workspace where they differ
/// from the ones the raw keeps: what an edit changed is in the workspace at once, its report comes
/// with the next pass.
pub(super) fn take_workspace_items(app: &mut PhotocraftApp) {
    let Some(workspace) = hosted(app).map(|h| h.workspace()) else { return };
    let current = app.raw.as_ref().and_then(|s| s.raw_open.as_ref()).map(|r| r.document);
    let changed: Vec<(usize, CameraRaw, Option<FrameworkDemosaic>)> = app
        .raw_shelf
        .iter()
        .enumerate()
        .filter(|(_, held)| Some(held.raw.document) != current)
        .filter_map(|(at, held)| {
            let settings = workspace.item_settings(at)?;
            let demosaic = workspace.filmstrip().get(at).and_then(|tile| tile.demosaic);
            // A raw no edit reached still has the settings it came with.
            let came = workspace.filmstrip().get(at).and_then(|tile| tile.settings.as_ref());
            let kept = held.kept.as_ref().map(|(kept, _)| kept).or(came);
            let same = kept == Some(settings) && demosaic.is_none_or(|d| from_framework(d) == held.raw.demosaic);
            (!same).then(|| (at, settings.clone(), demosaic))
        })
        .collect();
    // The raws open or close now: no thumbnail to redraw.
    for (at, settings, demosaic) in changed {
        take_item(app, at, settings, demosaic, false);
    }
}

/// The thumbnail of `document` developed with `settings` from its default develop at thumbnail
/// size: the RGB develop, as the filter's preview runs it, with the raw-stage settings (Exposure, white balance,
/// Shadows ...) applied under the camera's tone curve `stage` as the dialog's preview does.
fn synced_thumb(
    app: &PhotocraftApp,
    document: photocraft_doc::DocId,
    base: &ThumbPixels,
    stage: Option<std::sync::Arc<photocraft_io::raw::RawStage>>,
    settings: &CameraRaw,
) -> Option<egui::ColorImage> {
    let doc = &app.session.documents().get(super::open::document_index(app, document)?)?.doc;
    let encoding_gamma = photocraft_engine::lens_cmds::encoding_gamma(doc);
    let full_w = (doc.bounds().width().max(1)) as usize;
    let float = doc.layers.iter().find_map(|l| l.surface()).is_some_and(|s| s.format().sample == photocraft_color::SampleType::F32);
    let ThumbPixels { px, w, h } = base;
    let job = ProxyJob {
        base: ProxyBase {
            proxy: std::sync::Arc::new(px.clone()),
            selection: None,
            raw_curve: stage,
            float,
            size: (*w, *h),
            full_w,
            gpu: None,
            source_key: crate::camera_raw_gpu::source_key(),
            inputs: photocraft_algo::camera_raw::DevelopInputs { seed: 0, pixel_scale: (*w as f32 / full_w as f32).min(1.0), encoding_gamma },
            retoned: std::sync::Arc::default(),
            toned: std::sync::Arc::default(),
        },
        params: settings.clone(),
    };
    let developed = job.run().px;
    if developed.is_empty() {
        return None;
    }
    thumb_image(app, document, &developed, *w, *h)
}

/// `item`, the filmstrip tile of `held`, with the settings and demosaic it opens with, so an edit
/// made with it selected starts from them, and the defaults Reset to Default gives it.
pub(super) fn with_settings(app: &PhotocraftApp, held: &HeldRaw, item: RawFilmItem) -> RawFilmItem {
    let (settings, defaults) = match &held.kept {
        Some((settings, _)) => (settings.clone(), default_settings(app, &held.raw)),
        None => match first_settings(app, &mut held.raw.clone()) {
            // Without a sidecar the first settings are the defaults: no second Auto.
            (settings, None) => (settings.clone(), settings),
            (settings, Some(_)) => (settings, default_settings(app, &held.raw)),
        },
    };
    item.settings(settings).defaults(defaults).demosaic(to_framework(held.raw.demosaic))
}

/// The settings Open develops a never-shown filmstrip raw with, and what they started from:
/// its sidecar's or the selected opening default.
pub(super) fn first_settings(app: &PhotocraftApp, raw: &mut RawOpen) -> (CameraRaw, Option<CameraRaw>) {
    let (settings, original, _) = first_settings_with_notice(app, raw);
    (settings, original)
}

/// [`first_settings`], also returning a notice naming any unsupported stored/sidecar settings.
pub(super) fn first_settings_with_notice(app: &PhotocraftApp, raw: &mut RawOpen) -> (CameraRaw, Option<CameraRaw>, Option<String>) {
    if let Some((loaded, report, file)) = read_configured_sidecar(app, raw.document, raw.path.as_deref(), &raw.name) {
        raw.crop = report.crop;
        raw.original_from_sidecar = true;
        let notice = super::sidecar::unsupported_settings_notice(&file, &report.ignored);
        return (loaded.clone(), Some(loaded), notice);
    }
    raw.crop = None;
    let (settings, auto_tone) = super::open::opening_adjustments(app, raw.document);
    if auto_tone {
        let auto = auto_settings(app, raw);
        raw.initial_auto = auto.clone().map(std::sync::Arc::new);
        (auto.unwrap_or(settings), None, None)
    } else {
        raw.initial_auto = None;
        let initial = (!settings.is_identity()).then(|| settings.clone());
        (settings, initial, None)
    }
}

/// The opening default Reset to Default gives this raw, independent of its sidecar.
pub(super) fn default_settings(app: &PhotocraftApp, raw: &RawOpen) -> CameraRaw {
    let (settings, auto_tone) = super::open::opening_adjustments(app, raw.document);
    if auto_tone { auto_settings(app, raw).unwrap_or(settings) } else { settings }
}

fn auto_settings(app: &PhotocraftApp, raw: &RawOpen) -> Option<CameraRaw> {
    let st = app.session.documents().get(super::open::document_index(app, raw.document)?)?;
    let surf = st.doc.layers.iter().find_map(|l| l.surface())?;
    let (area, w, h) = super::convert::preview_area(st.doc.bounds(), surf).ok()?;
    let (proxy, ..) = super::convert::box_proxy(surf, area, w, h);
    let mut p = CameraRaw::default();
    // From the proxy the dialog would use, so showing a raw doesn't change what Auto gives it.
    photocraft_algo::camera_raw::auto_tone(&proxy, &mut p);
    Some(p)
}

/// Open with raws in the filmstrip: the shown one as the dialog has it, then every other selected
/// raw with its own settings. `selected` holds the selected filmstrip places and how many tiles the
/// filmstrip has; a raw queued after the dialog opened has no tile and opens as well. The raws not
/// selected close, as Cancel closes them, once a raw has opened; when none opens, every raw stays at
/// its place in the filmstrip, so the dialog's tiles still name them. One reply for one raw, `{"opened": [...]}` for several. A
/// raw leaves the filmstrip once it has opened or its background develop has started: one that
/// fails stays or comes back there with its settings, so the dialog returns for it (or Cancel still
/// closes it).
pub(super) fn open_all(app: &mut PhotocraftApp, params: &CameraRaw, raw: &RawOpen, original: &CameraRaw, selected: (&[usize], usize)) -> Result<Value, String> {
    // A raw keeps its place in the shelf while the dialog shows; raws queued since come after the tiles.
    let (places, tiles) = selected;
    let dropped: Vec<photocraft_doc::DocId> = app
        .raw_shelf
        .iter()
        .enumerate()
        .filter(|(at, h)| *at < tiles && !places.contains(at) && h.raw.document != raw.document)
        .map(|(_, h)| h.raw.document)
        .collect();
    let others: Vec<photocraft_doc::DocId> = app.raw_shelf.iter().map(|h| h.raw.document).filter(|id| *id != raw.document && !dropped.contains(id)).collect();
    let first = open_entry(app, raw.clone(), Some((params.clone(), original.clone())), None, None).map(|(v, params)| {
        // Only a shown raw that opened gives Apply Previous Settings its settings.
        super::open::remember_on_success(app, &params, &v);
        v
    });
    if first.is_ok() {
        app.raw_shelf.retain(|h| h.raw.document != raw.document);
    }
    if others.is_empty() {
        let first = first.map(|v| tag_document(app, v));
        if first.is_ok() {
            close_raws(app, &dropped);
        }
        return first.map(|tagged| untag_document(app, tagged));
    }
    let mut opened = Vec::new();
    let mut failed = Vec::new();
    match first {
        Ok(v) => opened.push(tag_document(app, v)),
        Err(e) => failed.push(format!("{}: {e}", raw.name)),
    }
    for id in others {
        let Some(held) = app.raw_shelf.iter().find(|h| h.raw.document == id) else { continue };
        let name = held.raw.name.clone();
        match open_entry(app, held.raw.clone(), held.kept.clone(), held.pending_notice.clone(), held.reported_notice.clone()) {
            Ok((v, _)) => {
                opened.push(tag_document(app, v));
                app.raw_shelf.retain(|h| h.raw.document != id);
            }
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    if !failed.is_empty() {
        let e = failed.join("; ");
        // Nothing opened: the dialog stays with every raw, its tiles still at their places in the shelf.
        if opened.is_empty() {
            return Err(e);
        }
        crate::notices::error(app, e);
    }
    close_raws(app, &dropped);
    let opened: Vec<Value> = opened.into_iter().map(|tagged| untag_document(app, tagged)).collect();
    Ok(json!({"opened": opened}))
}

/// Opens one filmstrip raw with the settings it was left with, else its first ones. Returns the reply and the
/// settings it opened with.
fn open_entry(
    app: &mut PhotocraftApp,
    mut raw: RawOpen,
    kept: Option<(CameraRaw, CameraRaw)>,
    pending_notice: Option<String>,
    reported_notice: Option<String>,
) -> Result<(Value, CameraRaw), String> {
    let (params, original, notice) = match kept {
        Some(kept) => {
            let (params, original) = resume_settings(app, &mut raw, kept)?;
            let notice = if app.session.prefs().raw_defaults.ignore_xmp_sidecars { None } else { pending_notice };
            (params, Some(original), notice)
        }
        None => {
            let (params, original, notice) = first_settings_with_notice(app, &mut raw);
            (params, original, notice)
        }
    };
    let reply = commit_open_raw(app, &params, &raw, original.as_ref())?;
    if let Some(notice) = notice.filter(|notice| Some(notice) != reported_notice.as_ref()) {
        crate::notices::post(app, notice, Vec::new(), craft::theme::variant::Tone::Warn, None);
    }
    return_on_failure(app, &reply, original.as_ref().unwrap_or(&CameraRaw::default()));
    Ok((reply, params))
}

/// Under Ignore, move edits from a sidecar baseline onto the defaults for this raw.
pub(super) fn resume_settings(app: &PhotocraftApp, raw: &mut RawOpen, kept: (CameraRaw, CameraRaw)) -> Result<(CameraRaw, CameraRaw), String> {
    if !raw.original_from_sidecar || !app.session.prefs().raw_defaults.ignore_xmp_sidecars {
        return Ok(kept);
    }
    let baseline = default_settings(app, raw);
    let value = |settings: &CameraRaw| serde_json::to_value(settings).map_err(|e| e.to_string());
    let mut settings = value(&baseline)?;
    carry_edits(&mut settings, &value(&kept.1)?, &value(&kept.0)?);
    let settings = serde_json::from_value(settings).map_err(|e| e.to_string())?;
    raw.original_from_sidecar = false;
    raw.crop = None;
    Ok((settings, baseline))
}

/// Keep individual control edits, including channels within an HSL array or grading wheel.
/// A curve whose length differs from the default is carried as one value.
fn carry_edits(default: &mut Value, original: &Value, edited: &Value) {
    if original == edited {
        return;
    }
    match (default, original, edited) {
        (Value::Object(base), Value::Object(original), Value::Object(edited)) => {
            for (key, base) in base {
                if let (Some(original), Some(edited)) = (original.get(key), edited.get(key)) {
                    carry_edits(base, original, edited);
                }
            }
        }
        (Value::Array(base), Value::Array(original), Value::Array(edited)) if base.len() == original.len() && base.len() == edited.len() => {
            for ((base, original), edited) in base.iter_mut().zip(original).zip(edited) {
                carry_edits(base, original, edited);
            }
        }
        (base, _, edited) => base.clone_from(edited),
    }
}

/// An open's reply with the identity of the document its `document` index names now: closing the raws not selected
/// afterwards moves the tabs, so the index is read again from it ([`untag_document`]).
fn tag_document(app: &PhotocraftApp, reply: Value) -> (Value, Option<photocraft_doc::DocId>) {
    let id = reply.get("document").and_then(Value::as_u64).and_then(|index| app.session.documents().get(index as usize)).map(|st| st.doc.id);
    (reply, id)
}

/// The reply of [`tag_document`] with its document's index as it is now.
fn untag_document(app: &PhotocraftApp, (mut reply, id): (Value, Option<photocraft_doc::DocId>)) -> Value {
    if let Some(index) = id.and_then(|id| super::open::document_index(app, id)) {
        reply["document"] = json!(index);
    }
    reply
}

/// Takes the raws `ids` off the filmstrip and closes them, as Cancel does: the ones Open was not asked to open.
fn close_raws(app: &mut PhotocraftApp, ids: &[photocraft_doc::DocId]) {
    if ids.is_empty() {
        return;
    }
    app.raw_shelf.retain(|h| !ids.contains(&h.raw.document));
    for id in ids {
        if let Some(index) = super::open::document_index(app, *id) {
            app.session.close(index);
        }
    }
    app.sync_views();
}

/// Done: saves settings and marks to sidecars and moves explicitly marked raws to the trash.
pub(super) fn done(app: &mut PhotocraftApp, settings: &CameraRaw, raw: &RawOpen, original: &CameraRaw) -> Value {
    use super::sidecar::{Stored, store_sidecar};
    let others = app.raw_shelf.iter().filter(|held| held.raw.document != raw.document);
    let shown_edited = has_done_edits(raw, Some((settings, original)));
    let held_edited = |held: &HeldRaw| has_done_edits(&held.raw, held.kept.as_ref().map(|(current, original)| (current, original)));
    let ignore = app.session.prefs().raw_defaults.ignore_xmp_sidecars;
    if ignore && (shown_edited || others.clone().any(held_edited)) {
        app.ui.status = tl!("RAW Defaults is set to ignore sidecars. Choose Open to apply your edits.").to_string();
        app.ui.status_error = true;
        return json!({"done": false, "saved": []});
    }
    let mut raws = vec![(raw.clone(), settings.clone(), shown_edited)];
    for held in others {
        let mut held_raw = held.raw.clone();
        let p = match &held.kept {
            Some((p, _)) => p.clone(),
            None => first_settings(app, &mut held_raw).0,
        };
        raws.push((held_raw, p, held_edited(held)));
    }
    // A raw marked for deletion keeps no sidecar unless the trash operation fails.
    let mut skipped_edits = false;
    let stored: Vec<Stored> = if ignore {
        Vec::new()
    } else {
        raws.iter()
            .filter(|(raw, _, _)| !raw.trash)
            .map(|(raw, p, edited)| {
                let result = store_sidecar(app, raw, p);
                skipped_edits |= *edited && result == Stored::Skipped;
                result
            })
            .collect()
    };
    let saved: Vec<&String> = stored.iter().filter_map(|s| if let Stored::Written(name) = s { Some(name) } else { None }).collect();
    // Keep the whole filmstrip if a write failed or an edited raw could not write a sidecar.
    if skipped_edits || stored.contains(&Stored::Failed) {
        app.ui.status = tl!("Some settings could not be saved; the raws stay open").to_string();
        app.ui.status_error = true;
        return json!({"done": false, "saved": saved});
    }
    app.ui.status = if !saved.is_empty() {
        crate::i18n::fmt(tl!("Saved RAW Develop settings to {file}"), &[("file", &saved.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "))])
    } else if stored.iter().all(|s| *s == Stored::Defaults) {
        tl!("Nothing to save: these raws are at their default settings").to_string()
    } else {
        tl!("No settings saved: these raws can't keep a sidecar here").to_string()
    };
    app.ui.status_error = saved.is_empty() && stored.contains(&Stored::Skipped);
    let mut saved: Vec<String> = saved.into_iter().cloned().collect();
    app.raw_shelf.clear();
    let marked: Vec<RawOpen> = raws.iter().filter(|(raw, _, _)| raw.trash).map(|(raw, _, _)| raw.clone()).collect();
    let (trashed, kept) = trash_marked(app, &marked);
    // A raw that stays where it is keeps its settings and marks in its sidecar, so its edits outlive the dialog. When
    // even that write fails (in a notice), its document stays open.
    let mut stay_open = Vec::new();
    for (raw, p, _) in raws.iter().filter(|(raw, _, _)| kept.iter().any(|k| k.document == raw.document)) {
        let raw = RawOpen { trash: false, ..raw.clone() };
        match super::sidecar::store_sidecar(app, &raw, p) {
            Stored::Written(name) => saved.push(name),
            Stored::Failed => stay_open.push(raw.document),
            Stored::Defaults | Stored::Skipped => {}
        }
    }
    for (raw, _, _) in raws.iter().filter(|(raw, _, _)| !stay_open.contains(&raw.document)) {
        if let Some(index) = super::open::document_index(app, raw.document) {
            app.session.close(index);
        }
    }
    app.sync_views();
    if !trashed.is_empty() {
        let moved = crate::i18n::fmt(tl!("Moved {files} to the trash"), &[("files", &trashed.join(", "))]);
        app.ui.status = if stored.is_empty() { moved } else { format!("{}; {moved}", app.ui.status) };
    }
    let not_trashed: Vec<&String> = kept.iter().map(|raw| &raw.name).collect();
    json!({"done": true, "saved": saved, "trashed": trashed, "notTrashed": not_trashed})
}

/// Moves the files of `raws`, marked for deletion, to the system's trash, where the user can put
/// them back. Never for an automation request (it has no authority over the user's files), and
/// never deleted for good: a raw without a file, a system without a trash or a move that fails
/// keeps the file, in a notice. The names moved, and the raws kept.
fn trash_marked(app: &mut PhotocraftApp, raws: &[RawOpen]) -> (Vec<String>, Vec<RawOpen>) {
    let (mut moved, mut kept) = (Vec::new(), Vec::new());
    for raw in raws {
        if app.automation_input || app.session.authorize.is_some() {
            log::info!("{}: not moved to the trash for an automation request", raw.name);
            kept.push(raw.clone());
            continue;
        }
        let result = match (raw.path.as_deref(), app.services.trash.as_mut()) {
            (Some(path), Some(trash)) => trash(path),
            (None, _) => Err(tl!("it was not opened from a file").to_string()),
            (_, None) => Err(tl!("this system has no trash").to_string()),
        };
        match result {
            Ok(()) => moved.push(raw.name.clone()),
            Err(error) => {
                let message = crate::i18n::fmt(tl!("Kept {name}: it could not be moved to the trash ({error})"), &[("name", &raw.name), ("error", &error)]);
                crate::notices::error(app, message);
                kept.push(raw.clone());
            }
        }
    }
    (moved, kept)
}

fn has_done_edits(raw: &RawOpen, settings: Option<(&CameraRaw, &CameraRaw)>) -> bool {
    settings.is_some_and(|(current, original)| current != raw.initial_auto.as_deref().unwrap_or(original)) || raw.demosaic != raw.developed_with
}

#[cfg(test)]
#[path = "camera_name_tests.rs"]
mod camera_name_tests;
