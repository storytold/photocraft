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
use craft::imaging::ui::raw_develop::RawFilmItem;
use photocraft_engine::color_cmds::ColorExt;

/// Long side of a filmstrip thumbnail, in pixels.
const THUMB_SIDE: usize = 240;

/// A raw waiting in the open-time dialog: opened (developed with the defaults) and reviewed
/// before Open keeps it.
pub struct HeldRaw {
    pub raw: RawOpen,
    /// Its settings and the settings it started from (its sidecar's, or the defaults) once it
    /// has been shown and left for another (`None`: not edited yet).
    pub(super) kept: Option<(CameraRaw, CameraRaw)>,
    /// The filmstrip thumbnail until it is first handed to the workspace, then its texture.
    pub(super) thumb: Option<egui::ColorImage>,
    /// The default develop at thumbnail size (straight RGBA, width, height): an edit synced to the
    /// raw redraws its thumbnail from it.
    thumb_px: Option<std::sync::Arc<ThumbPixels>>,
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
        HeldRaw { raw, kept: None, thumb, thumb_px: px.map(std::sync::Arc::new), tex: None }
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
    open_raw_with(app, ctx, raw, kept)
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
    let shown = open_held(app, ctx, to);
    if shown.is_err()
        && let Some(i) = active
    {
        app.session.set_active(i);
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
    if !thumbnail {
        return;
    }
    // The preview may not have caught up with the last edit: the thumbnail shows what was kept.
    let developed = source.developed().filter(|d| &d.settings == settings).map(|d| d.processed.clone()).unwrap_or_else(|| source.proxy_job(settings).run().px);
    if !developed.is_empty() {
        let (px, w, h) = shrink(&developed, source.pw, source.ph);
        held.thumb = Some(image(&px, w, h, &source.display));
        held.tex = None;
    }
}

/// The workspace changed filmstrip raw `index` with an edit made while it was selected beside the
/// shown one (or with that edit's undo or redo): the raw keeps `settings` and `demosaic`, and its
/// thumbnail shows them when `thumbnail` says so.
pub(super) fn take_item(app: &mut PhotocraftApp, index: usize, settings: CameraRaw, demosaic: Option<FrameworkDemosaic>, thumbnail: bool) {
    let Some(held) = app.raw_shelf.get(index) else { return };
    // A raw no edit reached yet starts from its sidecar: the crop that comes with it stays the raw's, as Open and
    // Done read the raw's kept settings from now on and no longer load the sidecar.
    let (original, crop) = match &held.kept {
        Some((_, original)) => (original.clone(), held.raw.crop),
        None => {
            let mut raw = held.raw.clone();
            let original = first_settings(app, &mut raw).1.unwrap_or_default();
            (original, raw.crop)
        }
    };
    let document = held.raw.document;
    let thumb = held.thumb_px.clone().filter(|_| thumbnail).and_then(|base| synced_thumb(app, document, &base, &settings));
    let Some(held) = app.raw_shelf.get_mut(index) else { return };
    held.kept = Some((settings, original));
    held.raw.crop = crop;
    if let Some(demosaic) = demosaic {
        held.raw.demosaic = from_framework(demosaic);
    }
    if let Some(thumb) = thumb {
        held.thumb = Some(thumb);
        held.tex = None;
    }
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
/// size: the RGB develop, as the filter's preview runs it.
fn synced_thumb(app: &PhotocraftApp, document: photocraft_doc::DocId, base: &ThumbPixels, settings: &CameraRaw) -> Option<egui::ColorImage> {
    let doc = &app.session.documents().get(super::open::document_index(app, document)?)?.doc;
    let encoding_gamma = photocraft_engine::lens_cmds::encoding_gamma(doc);
    let full_w = (doc.bounds().width().max(1)) as usize;
    let float = doc.layers.iter().find_map(|l| l.surface()).is_some_and(|s| s.format().sample == photocraft_color::SampleType::F32);
    let ThumbPixels { px, w, h } = base;
    let job = ProxyJob {
        base: ProxyBase {
            proxy: std::sync::Arc::new(px.clone()),
            selection: None,
            raw_curve: None,
            float,
            size: (*w, *h),
            full_w,
            gpu: None,
            source_key: crate::camera_raw_gpu::source_key(),
            inputs: photocraft_algo::camera_raw::DevelopInputs { seed: 0, pixel_scale: (*w as f32 / full_w as f32).min(1.0), encoding_gamma },
            retoned: std::sync::Arc::default(),
        },
        params: settings.clone(),
    };
    let developed = job.run().px;
    if developed.is_empty() {
        return None;
    }
    thumb_image(app, document, &developed, *w, *h)
}

/// The filmstrip tile of `held` for the workspace, with the settings and demosaic it opens with,
/// so an edit made with it selected starts from them, and the defaults Reset to Default gives it.
pub(super) fn film_item(app: &PhotocraftApp, held: &HeldRaw) -> RawFilmItem {
    let (settings, defaults) = match &held.kept {
        Some((settings, _)) => (settings.clone(), default_settings(app, &held.raw)),
        None => match first_settings(app, &mut held.raw.clone()) {
            // Without a sidecar the first settings are the defaults: no second Auto.
            (settings, None) => (settings.clone(), settings),
            (settings, Some(_)) => (settings, default_settings(app, &held.raw)),
        },
    };
    RawFilmItem::new(held.raw.name.clone()).settings(settings).defaults(defaults).demosaic(to_framework(held.raw.demosaic))
}

/// The settings Open develops a never-shown filmstrip raw with, and what they started from:
/// its sidecar's, else the Camera Raw Defaults' Auto when that is on, else the defaults.
pub(super) fn first_settings(app: &PhotocraftApp, raw: &mut RawOpen) -> (CameraRaw, Option<CameraRaw>) {
    if let Some((loaded, report, _)) = raw.path.as_deref().and_then(|path| read_configured_sidecar(app, path)) {
        raw.crop = report.crop;
        return (loaded.clone(), Some(loaded));
    }
    (default_settings(app, raw), None)
}

/// The settings Reset to Default gives `raw`: the Camera Raw Defaults' Auto when that is on, else
/// the defaults. Its sidecar is not read.
pub(super) fn default_settings(app: &PhotocraftApp, raw: &RawOpen) -> CameraRaw {
    let mut p = CameraRaw::default();
    // From the proxy the dialog would use, so showing a raw doesn't change what Auto gives it.
    if app.session.prefs().raw_defaults.apply_auto_tone
        && let Some(st) = super::open::document_index(app, raw.document).and_then(|i| app.session.documents().get(i))
        && let Some(surf) = st.doc.layers.iter().find_map(|l| l.surface())
        && let Ok((area, w, h)) = super::convert::preview_area(st.doc.bounds(), surf)
    {
        let (proxy, ..) = super::convert::box_proxy(surf, area, w, h);
        photocraft_algo::camera_raw::auto_tone(&proxy, &mut p);
    }
    p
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
    let first = commit_open_raw(app, params, raw, Some(original));
    if let Ok(v) = &first {
        return_on_failure(app, v, original);
        // Only a shown raw that opened gives Apply Previous Settings its settings.
        super::open::remember_on_success(app, params, v);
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
        let (mut held_raw, kept) = (held.raw.clone(), held.kept.clone());
        let (p, loaded) = match kept {
            Some((p, original)) => (p, Some(original)),
            None => first_settings(app, &mut held_raw),
        };
        match commit_open_raw(app, &p, &held_raw, loaded.as_ref()) {
            Ok(v) => {
                return_on_failure(app, &v, loaded.as_ref().unwrap_or(&CameraRaw::default()));
                opened.push(tag_document(app, v));
                app.raw_shelf.retain(|h| h.raw.document != id);
            }
            Err(e) => failed.push(format!("{}: {e}", held_raw.name)),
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

/// Done: saves each raw's settings to its sidecar, as Camera Raw's Done does, and opens none of
/// them (they close again). `settings` are the shown raw's.
pub(super) fn done(app: &mut PhotocraftApp, settings: &CameraRaw) -> Value {
    use super::sidecar::Stored;
    let Some(raw) = app.raw.as_ref().and_then(|s| s.raw_open.clone()) else { return Value::Null };
    let mut raws = vec![(raw.clone(), settings.clone())];
    for held in app.raw_shelf.iter().filter(|h| h.raw.document != raw.document) {
        let mut held_raw = held.raw.clone();
        let p = match &held.kept {
            Some((p, _)) => p.clone(),
            None => first_settings(app, &mut held_raw).0,
        };
        raws.push((held_raw, p));
    }
    let stored: Vec<Stored> = raws.iter().map(|(raw, p)| super::sidecar::store_sidecar(app, raw, p)).collect();
    let saved: Vec<&String> = stored.iter().filter_map(|s| if let Stored::Written(name) = s { Some(name) } else { None }).collect();
    // A failed write (already in a notice) keeps the dialog and every raw open, so no edit is lost.
    if stored.contains(&Stored::Failed) {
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
    let saved = json!(saved);
    app.raw_shelf.clear();
    for (raw, _) in &raws {
        if let Some(index) = super::open::document_index(app, raw.document) {
            app.session.close(index);
        }
    }
    app.sync_views();
    json!({"done": true, "saved": saved})
}
