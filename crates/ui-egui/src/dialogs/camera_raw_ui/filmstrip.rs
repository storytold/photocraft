//! The open-time dialog's filmstrip: raws opened together wait side by side in one RAW Develop
//! dialog. Each keeps its own settings and demosaic choice when another is shown; an edit made
//! with several raws selected reaches each of them (the workspace reports them as
//! `RawDevelopEvent::Item`). Open saves every changed raw, develops the selected ones and closes
//! the others, Cancel closes every one it has a tile for. The framework's `RawFilmstrip` draws the tiles and keeps the selection; this module
//! holds the raws and their thumbnails.

use super::open::{Target, commit_open_raw, open_raw_with, return_on_failure};
use super::sidecar::seen_sidecar;
use super::{
    CameraRaw, FrameworkDemosaic, PhotocraftApp, ProxyBase, ProxyJob, RawOpen, Rect, Value, from_framework, hosted, image, json, to_framework,
    workspace_demosaic,
};
use craft::imaging::ui::raw_develop::{RawDevelopCommands, RawDevelopWorkspace, RawFilmItem, RawFilmMeta, RawLabel};
#[cfg(not(target_arch = "wasm32"))]
use craft::ui::dialog::DialogId;
use craft::ui::dialog::{FullWindowWorkspace as _, dialog_id};
use craft::ui::runtime::commands::{CommandSet as _, FirePhase, Fired};
use photocraft_engine::color_cmds::ColorExt;
use photocraft_io::camera_raw_xmp::REJECTED;

/// Long side of a filmstrip thumbnail, in pixels.
const THUMB_SIDE: usize = 240;

/// A raw waiting in the open-time dialog: opened (developed with the defaults) and reviewed
/// before Open keeps it.
/// Its document keeps the developed pixels only while it is among the few the dialog holds developed
/// (`super::resident`); the thumbnail here is made before they go.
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
#[derive(PartialEq)]
pub(super) struct ThumbPixels {
    px: Vec<[f32; 4]>,
    w: usize,
    h: usize,
}

impl HeldRaw {
    pub(super) fn new(app: &PhotocraftApp, raw: RawOpen) -> Self {
        // A raw whose develop was let go has no pixels to read: the thumbnail made from them was kept.
        let px = super::resident::thumbnail(app, raw.document)
            .unwrap_or_else(|| super::open::document_index(app, raw.document).and_then(|i| thumbnail_pixels(app, i)).map(std::sync::Arc::new));
        let thumb = px.as_ref().and_then(|t| thumb_image(app, raw.document, &t.px, t.w, t.h));
        HeldRaw { raw, kept: None, thumb, thumb_px: px, tex: None }
    }

    /// Its default develop at thumbnail size, when it had pixels to make one from.
    pub(super) fn thumbnail(&self) -> Option<std::sync::Arc<ThumbPixels>> {
        self.thumb_px.clone()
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
pub(super) fn thumbnail_pixels(app: &PhotocraftApp, index: usize) -> Option<ThumbPixels> {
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

/// The filmstrip tile of `raw`: its name, its sidecar's rating (or reject) and label, its deletion mark, and
/// what its EXIF and its size tell the dialog's sort and filter (left out where the file has none).
pub(super) fn film_item(app: &PhotocraftApp, raw: &RawOpen) -> RawFilmItem {
    let mut item = RawFilmItem::new(raw.name.clone());
    item.rating = raw.marks.rating.clamp(0, 5).unsigned_abs();
    item.rejected = raw.marks.rating == REJECTED;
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
        raw.marks = tile_marks(&raw.marks, item);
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
            // The tile shows the filmstrip raw's marks, also where Ignore cleared the shown copy's: a change is one
            // from what the tile came with.
            if let Some(held) = shelf.get(index) {
                shown.read_marks = held.raw.read_marks.clone();
            }
        }
    }
}

/// Leaves each tile with stars or a reject, whichever the user gave last: `xmp:Rating` is one value for both, but the
/// workspace keeps them apart. `rated` is what a rating command gave and to which tiles: taking the stars off a rejected
/// photo changes nothing on its tile that would show it.
pub(super) fn settle_ratings(app: &mut PhotocraftApp, ctx: &egui::Context, rated: Option<(&[usize], u8)>) {
    let Some(session) = app.raw.as_ref().filter(|session| session.target == Target::OpenRaw) else { return };
    let Some(items) = hosted(app).map(|shown| shown.workspace().items()) else { return };
    let ratings: Vec<(u8, bool)> = items
        .iter()
        .enumerate()
        .map(|(i, item)| match (rated, session.ratings.get(i)) {
            _ if !item.rejected => (item.rating, false),
            (Some((tiles, stars)), _) if tiles.contains(&i) => (stars, false),
            (_, Some(&(stars, true))) if item.rating != stars => (item.rating, false),
            _ => (0, true),
        })
        .collect();
    if items.iter().zip(&ratings).any(|(item, to)| (item.rating, item.rejected) != *to) {
        let photos: Vec<Value> = items
            .iter()
            .zip(&ratings)
            .map(|(item, (stars, rejected))| json!({"rating": stars, "label": item.label, "rejected": rejected, "markedForDeletion": item.delete}))
            .collect();
        if let Err(error) = app.framework.dialogs.set_json_field(ctx, dialog_id(RawDevelopWorkspace::KEY), "photos", Value::Array(photos)) {
            log::warn!("the photos' ratings could not be settled: {error}");
            return;
        }
        ctx.request_repaint();
    }
    if let Some(session) = app.raw.as_mut() {
        session.ratings = ratings;
    }
}

/// The tiles a rating acts on: the selected ones, in the grid view only those its filter shows.
fn rating_targets(app: &PhotocraftApp) -> Vec<usize> {
    let Some(shown) = hosted(app) else { return Vec::new() };
    let mut targets = shown.workspace().selected();
    let fields = shown.workspace().json_fields(&**shown.source()).unwrap_or(Value::Null);
    if shown.workspace().items().len() > 1
        && fields["browse"]["grid"] == json!(true)
        && let Some(order) = fields["shownOrder"].as_array()
    {
        targets.retain(|tile| order.contains(&json!(tile)));
    }
    targets
}

/// Acts on the rating commands among `commands`, the ones the workspace ran in the last pass (a key or a menu row).
pub(crate) fn ratings_delivered(app: &mut PhotocraftApp, ctx: &egui::Context, commands: &[Fired]) {
    let mut marks = commands.iter().rev().filter(|fired| fired.phase == FirePhase::Press).filter_map(|fired| RawDevelopCommands::from_ref(&fired.command));
    let last = marks.find(|command| *command == RawDevelopCommands::Reject || RawDevelopCommands::RATINGS.contains(command));
    let stars = last.and_then(|last| RawDevelopCommands::RATINGS.iter().position(|command| *command == last)).and_then(|n| u8::try_from(n).ok());
    if let Some(stars) = stars {
        let tiles = rating_targets(app);
        settle_ratings(app, ctx, Some((&tiles, stars)));
    }
}

/// Sets `field` of dialog `id` for the automation surface. In RAW Develop a `rating` takes a reject away and
/// `rejected` takes the stars away, as they do for a user; a photo of `photos` given both is rejected.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn set_field(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, field: &str, value: Value) -> Result<(), String> {
    let stars = value.as_u64().filter(|_| field == "rating").and_then(|stars| u8::try_from(stars).ok());
    app.framework.dialogs.set_json_field(ctx, id, field, value)?;
    if id != dialog_id(RawDevelopWorkspace::KEY) {
        return Ok(());
    }
    if field == "photos"
        && let Some(session) = app.raw.as_mut()
    {
        session.ratings.clear();
    }
    let tiles = if stars.is_some() { rating_targets(app) } else { Vec::new() };
    settle_ratings(app, ctx, stars.map(|stars| (tiles.as_slice(), stars)));
    Ok(())
}

/// The rating and label tile `item` gives a raw that has `marks`. A rejected tile has no stars ([`settle_ratings`]).
pub(super) fn tile_marks(marks: &photocraft_io::camera_raw_xmp::Marks, item: &RawFilmItem) -> photocraft_io::camera_raw_xmp::Marks {
    let mut marks = marks.clone();
    marks.rating = if item.rejected { REJECTED } else { item.rating.min(5).cast_signed() };
    // A label the tile has no colour for shows as none there: it stays until another one is chosen.
    if marks.label.as_deref().and_then(RawLabel::from_xmp) != item.label {
        marks.label = item.label.map(|label| label.xmp_name().to_owned());
    }
    marks
}

/// Gives the waiting raw `index` the edited `settings`, as an edit made in the dialog leaves them, when they were made
/// from `from` and the raw still starts from that. `false`, with nothing changed, when it starts from something else.
pub(super) fn give_settings(app: &mut PhotocraftApp, index: usize, settings: CameraRaw, from: &CameraRaw) -> bool {
    let Some(held) = app.raw_shelf.get(index) else { return false };
    let mut raw = held.raw.clone();
    let original = first_settings(app, &mut raw).1.unwrap_or_default();
    if &original != from {
        return false;
    }
    let thumb = held.thumb_px.clone().and_then(|base| synced_thumb(app, raw.document, &base, &settings));
    let Some(held) = app.raw_shelf.get_mut(index) else { return false };
    held.kept = Some((settings, original));
    held.raw.crop = raw.crop;
    held.raw.initial_auto = raw.initial_auto;
    held.raw.original_from_sidecar = raw.original_from_sidecar;
    if let Some(thumb) = thumb {
        held.thumb = Some(thumb);
        held.tex = None;
    }
    true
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
    let document = raw.document;
    let shown = open_raw_with(app, ctx, raw, kept);
    if shown.is_ok() {
        super::resident::shown(app, document);
    }
    super::resident::trim(app);
    shown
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
    }
}

/// The workspace changed filmstrip raw `index` with an edit made while it was selected beside the
/// shown one (or with that edit's undo or redo): the raw keeps `settings` and `demosaic`, and its
/// thumbnail shows them when `thumbnail` says so.
pub(super) fn take_item(app: &mut PhotocraftApp, index: usize, settings: CameraRaw, demosaic: Option<FrameworkDemosaic>, thumbnail: bool) {
    let Some(held) = app.raw_shelf.get(index) else { return };
    // A raw no edit reached yet starts from its sidecar: the crop that comes with it stays the raw's, as Open and
    // Done read the raw's kept settings from now on and no longer load the sidecar.
    let (original, crop, initial_auto, from_sidecar) = match &held.kept {
        Some((_, original)) => (original.clone(), held.raw.crop, held.raw.initial_auto.clone(), held.raw.original_from_sidecar),
        None => {
            let mut raw = held.raw.clone();
            // Under Ignore a new read finds no sidecar: the start is the one the tile was loaded with.
            if let Some(came) = tile_sidecar_start(app, index) {
                (came, raw.crop, raw.initial_auto, true)
            } else {
                let original = first_settings(app, &mut raw).1.unwrap_or_default();
                (original, raw.crop, raw.initial_auto, raw.original_from_sidecar)
            }
        }
    };
    let document = held.raw.document;
    let thumb = held.thumb_px.clone().filter(|_| thumbnail).and_then(|base| synced_thumb(app, document, &base, &settings));
    let Some(held) = app.raw_shelf.get_mut(index) else { return };
    held.kept = Some((settings, original));
    held.raw.crop = crop;
    held.raw.initial_auto = initial_auto;
    held.raw.original_from_sidecar = from_sidecar;
    if let Some(demosaic) = demosaic {
        held.raw.demosaic = from_framework(demosaic);
    }
    if let Some(thumb) = thumb {
        held.thumb = Some(thumb);
        held.tex = None;
    }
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
/// its sidecar's, else the Camera Raw Defaults' Auto when that is on, else the defaults.
pub(super) fn first_settings(app: &PhotocraftApp, raw: &mut RawOpen) -> (CameraRaw, Option<CameraRaw>) {
    if let Some((loaded, report, _)) = seen_sidecar(app, raw) {
        raw.crop = report.crop;
        raw.original_from_sidecar = true;
        return (loaded.clone(), Some(loaded));
    }
    let auto = default_auto_settings(app, raw);
    raw.initial_auto = auto.clone().map(std::sync::Arc::new);
    (auto.unwrap_or_default(), None)
}

/// The settings Reset to Default gives `raw`: the Camera Raw Defaults' Auto when that is on, else
/// the defaults. Its sidecar is not read.
pub(super) fn default_settings(app: &PhotocraftApp, raw: &RawOpen) -> CameraRaw {
    default_auto_settings(app, raw).unwrap_or_default()
}

fn default_auto_settings(app: &PhotocraftApp, raw: &RawOpen) -> Option<CameraRaw> {
    if !app.session.prefs().raw_defaults.apply_auto_tone {
        return None;
    }
    // A raw whose develop was let go was asked while it had its pixels.
    if let Some(auto) = super::resident::auto(app, raw.document) {
        return auto;
    }
    auto_settings(&app.session.documents().get(super::open::document_index(app, raw.document)?)?.doc)
}

/// What Auto gives the raw developed into `doc`.
pub(super) fn auto_settings(doc: &photocraft_doc::Document) -> Option<CameraRaw> {
    let surf = doc.layers.iter().find_map(|l| l.surface())?;
    let (area, w, h) = super::convert::preview_area(doc.bounds(), surf).ok()?;
    let (proxy, ..) = super::convert::box_proxy(surf, area, w, h);
    let mut p = CameraRaw::default();
    // From the proxy the dialog would use, so showing a raw doesn't change what Auto gives it.
    photocraft_algo::camera_raw::auto_tone(&proxy, &mut p);
    Some(p)
}

/// A raw as Open saves and develops it.
struct Entry {
    raw: RawOpen,
    params: CameraRaw,
    /// What the settings started from; `None` for a raw never shown that has no sidecar.
    original: Option<CameraRaw>,
}

impl Entry {
    /// `raw` with the settings it was left with, else its first ones.
    fn new(app: &PhotocraftApp, mut raw: RawOpen, kept: Option<(CameraRaw, CameraRaw)>) -> Result<Self, String> {
        let (params, original) = match kept {
            Some(kept) => {
                let (params, original) = resume_settings(app, &mut raw, kept)?;
                (params, Some(original))
            }
            None => first_settings(app, &mut raw),
        };
        Ok(Entry { raw, params, original })
    }
}

/// What an Open still owes once it has wholly succeeded, after its background develops: the raws not selected are
/// closed and the files marked for deletion go to the trash. Until then nothing is moved.
#[derive(Default)]
pub(crate) struct AfterOpen {
    unselected: Vec<HeldRaw>,
    pub(super) marked: Vec<RawOpen>,
    failed: bool,
    /// An Open succeeded in part or in whole and has not been settled. There is at most one: Done and Open are refused
    /// while a develop runs. Marks kept from an earlier one are never moved by a develop that lands without one.
    pub(super) unsettled: bool,
    /// After a failed Open `marked` holds the photos that opened and are still marked, and this the raws of each Open's
    /// dialog. A mark belongs to the Open it opened from, for good: it is listed only in a dialog that holds one of
    /// those raws, so a raw that joins a later retry never takes it over.
    reviews: Vec<Vec<photocraft_doc::DocId>>,
    /// An automation request asked for the Open: it never moves files.
    automation: bool,
    /// The marked photos an automation request opened. It saved nothing of them, so their files are never moved: the
    /// mark stays listed after a failed Open, and the Done or Open that closes the list keeps the file and says why.
    unsaved: Vec<photocraft_doc::DocId>,
}

impl AfterOpen {
    /// The raws of the Open that the marked photo `mark` opened from.
    fn review_of(&self, mark: photocraft_doc::DocId) -> &[photocraft_doc::DocId] {
        self.reviews.iter().rev().find(|review| review.contains(&mark)).map_or(&[], Vec::as_slice)
    }
}

/// Refuses a Done or Open while any raw develop is still running: until the last one has ended it is not known that
/// all of the earlier Open succeeded, and nothing may be saved, moved or cleared before that.
fn still_developing(app: &mut PhotocraftApp) -> Result<(), String> {
    if app.raw_redevelop.is_empty() {
        return Ok(());
    }
    app.ui.status = tl!("Photos are still developing. Wait for them to finish, then choose Done or Open again.").to_string();
    app.ui.status_error = true;
    Err(app.ui.status.clone())
}

/// Why a delete mark is taken off without its file being moved: no dialog is left that could show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dropped {
    /// An Open failed in part, and the dialog that would list the photo does not return.
    OpenFailed,
    /// A control or MCP request closed the dialog that showed the mark. Such a request never moves files.
    Automation,
    /// The photo could not be shown in the dialog at all.
    NotShown,
}

/// Takes the delete marks off `marks`, with their files kept: a mark that can't be shown, where it could be taken off,
/// is never acted on. Never for a mark a dialog still shows or will list. The notice says `why`. Each file is set
/// aside, to be told about when it is shown again ([`tell_of_mark`]).
pub(super) fn report_dropped_marks(app: &mut PhotocraftApp, marks: Vec<RawOpen>, why: Dropped) {
    if marks.is_empty() {
        return;
    }
    let names = marks.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ");
    let template = match why {
        Dropped::OpenFailed => tl!("Kept {files}: not everything opened, so the delete mark was removed. Mark it again to delete it"),
        Dropped::Automation => tl!("Kept {files}: a control request never moves files, so the delete mark was removed. Mark it again to delete it"),
        Dropped::NotShown => tl!("Kept {files}: it could not be shown in RAW Develop, so the delete mark was removed. Mark it again to delete it"),
    };
    let message = crate::i18n::fmt(template, &[("files", &names)]);
    crate::notices::error(app, message);
    for mark in &marks {
        set_aside(app, mark);
    }
}

/// The photo `document` opened, but its document is not what was asked for: its delete mark goes, with a notice, so that
/// neither this Open nor a later Done or Open moves its original.
pub(super) fn drop_incomplete(app: &mut PhotocraftApp, document: photocraft_doc::DocId) {
    let (incomplete, others) = std::mem::take(&mut app.raw_after_open.marked).into_iter().partition(|m| m.document == document);
    app.raw_after_open.marked = others;
    report_dropped_marks(app, incomplete, Dropped::OpenFailed);
}

fn set_aside(app: &mut PhotocraftApp, mark: &RawOpen) {
    if let Some(path) = &mark.path {
        // One entry a file. Only a physical match replaces a known file's entry; two unidentified ones go by the path.
        let mine = mark.file.as_ref();
        app.raw_set_aside.retain(|(other, other_file)| {
            let theirs = other_file.as_ref();
            !(one_file(mine, theirs) || (!one_file(mine, mine) && !one_file(theirs, theirs) && same_path(path, other)))
        });
        app.raw_set_aside.push((path.clone(), mark.file.clone()));
    }
}

/// Whether two paths are spelled alike (Windows paths ignore case).
pub(super) fn same_path(a: &str, b: &str) -> bool {
    let fold = |p: &str| if cfg!(windows) { p.replace('/', "\\").to_lowercase() } else { p.to_string() };
    fold(a) == fold(b)
}

/// Whether both identities are known to be of one file. `one_file(f, f)` tells whether `f` identifies a file at all:
/// on Windows an identity can lack the file's number.
fn one_file(a: Option<&super::sidecar::FileMark>, b: Option<&super::sidecar::FileMark>) -> bool {
    a.zip(b).and_then(|(a, b)| super::sidecar::same_physical(a, b)) == Some(true)
}

/// Whether two paths, each with the identity of its file, may name the same file. Where both identities
/// are known they alone decide, so a file put at another's path is not that file; else the paths do.
fn same_file(a: &str, a_file: Option<&super::sidecar::FileMark>, b: &str, b_file: Option<&super::sidecar::FileMark>) -> bool {
    a_file.zip(b_file).and_then(|(a, b)| super::sidecar::same_physical(a, b)).unwrap_or_else(|| same_path(a, b))
}

/// Whether moving the file at `a` might move what `b` is opening. Only ever blocks a move: the path is the same, the
/// file is, or it can't be established that it is not.
fn may_be_file(a: &str, a_file: Option<&super::sidecar::FileMark>, b: &str) -> bool {
    same_path(a, b) || a_file.zip(super::sidecar::identity_at(b).as_ref()).and_then(|(a, b)| super::sidecar::same_physical(a, b)).unwrap_or(true)
}

/// Tells the user, as `document` shows a file again, that its delete mark was not applied. The mark does not come back:
/// one that a running Open still owes is taken off it, so that only a new mark of the user's moves the file. `captured`
/// is the identity read as the file was opened. Only a physical match says the mark was this file's and uses up a known
/// file's mark; where only the path matches and either identity is unknown, the notice says just that.
pub(super) fn tell_of_mark(
    app: &mut PhotocraftApp,
    document: photocraft_doc::DocId,
    name: &str,
    path: Option<&str>,
    captured: Option<&super::sidecar::FileMark>,
) {
    let Some(path) = path else { return };
    let file = captured.cloned().or_else(|| super::sidecar::identity_at(path));
    let same = |other: &str, other_file: Option<&super::sidecar::FileMark>| same_file(path, file.as_ref(), other, other_file);
    let owed = |m: &RawOpen| m.document != document && m.path.as_deref().is_some_and(|p| same(p, m.file.as_ref()));
    let positive = |f: Option<&super::sidecar::FileMark>| one_file(file.as_ref(), f);
    // A known file's mark that this open can't be matched to.
    let unsure = |f: Option<&super::sidecar::FileMark>| !positive(f) && one_file(f, f);
    let aside = app.raw_set_aside.iter().filter(|(p, f)| same(p, f.as_ref())).map(|(_, f)| f.as_ref());
    let pending = app.raw_after_open.marked.iter().filter(|m| owed(m)).map(|m| m.file.as_ref());
    let matched: Vec<bool> = aside.chain(pending).map(positive).collect();
    app.raw_set_aside.retain(|(p, f)| !same(p, f.as_ref()) || unsure(f.as_ref()));
    let after = &app.raw_after_open;
    let held = after.unselected.iter().map(|h| &h.raw).filter(|raw| raw.trash);
    let kept: Vec<RawOpen> = after.marked.iter().chain(held).filter(|m| owed(m) && unsure(m.file.as_ref())).cloned().collect();
    app.raw_after_open.marked.retain(|m| !owed(m));
    for held in app.raw_after_open.unselected.iter_mut().filter(|h| owed(&h.raw)) {
        held.raw.trash = false;
    }
    for mark in &kept {
        set_aside(app, mark);
    }
    let template = if matched.contains(&true) {
        tl!("{name} had a delete mark that was not applied. Mark it again to delete it")
    } else if !matched.is_empty() {
        tl!("{name}: it is not known whether an earlier delete mark was for this file. The file is not marked")
    } else {
        return;
    };
    crate::notices::error(app, crate::i18n::fmt(template, &[("name", name)]));
}

/// The photos that opened before another open failed and are still marked: listed in the dialog that returned for the
/// rest, where their marks can be taken off.
pub(super) fn carried(app: &PhotocraftApp) -> Vec<&RawOpen> {
    carried_among(app, &dialog_raws(app))
}

/// The raws the open-time dialog holds: those of its tiles' places in the shelf, and the one it shows. A raw that
/// joined the shelf after the dialog opened has no tile and is not one of them. Empty without that dialog.
pub(super) fn dialog_raws(app: &PhotocraftApp) -> Vec<photocraft_doc::DocId> {
    let Some(session) = app.raw.as_ref().filter(|s| s.target == Target::OpenRaw) else { return Vec::new() };
    app.raw_shelf.iter().take(session.tiles).map(|h| &h.raw).chain(session.raw_open.as_ref()).map(|r| r.document).collect()
}

/// [`carried`] for a dialog holding the raws `ids`.
fn carried_among<'a>(app: &'a PhotocraftApp, ids: &[photocraft_doc::DocId]) -> Vec<&'a RawOpen> {
    let returned = |m: &RawOpen| app.raw_after_open.review_of(m.document).iter().any(|id| ids.contains(id));
    // A photo whose develop still runs has not opened yet.
    let opened = |m: &&RawOpen| returned(m) && !app.raw_redevelop.iter().any(|r| r.raw.document == m.document);
    app.raw_after_open.marked.iter().filter(opened).collect()
}

/// Takes the delete mark off a listed photo; its file stays.
pub(super) fn unmark_carried(app: &mut PhotocraftApp, document: photocraft_doc::DocId) {
    app.raw_after_open.marked.retain(|m| m.document != document);
}

/// [`unmark_carried`] for the control request `{"keepOpened": name}` or `{"keepOpened": docId}`. A name that several
/// listed photos have is refused: it takes the `docId` of `openedStillMarkedPhotos`.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn keep_opened(app: &mut PhotocraftApp, name: &serde_json::Value, request: &Value) -> Result<(), String> {
    if request.as_object().is_none_or(|fields| fields.len() != 1) {
        return Err("keepOpened goes alone".into());
    }
    let (wanted_name, wanted_id) = (name.as_str(), name.as_u64());
    if wanted_name.is_none() && wanted_id.is_none() {
        return Err("keepOpened must be a file name or a docId".into());
    }
    let mut found = carried(app).into_iter().filter(|m| wanted_name == Some(m.name.as_str()) || wanted_id == Some(m.document.0)).map(|m| m.document);
    let document = found.next().ok_or("no opened photo of that name or docId is marked")?;
    if found.next().is_some() {
        return Err("several marked photos have that name; send the docId from openedStillMarkedPhotos".into());
    }
    unmark_carried(app, document);
    Ok(())
}

/// The list of [`carried`] photos, above the dialog. Its tiles are gone, and a tile would develop the photo again.
pub(crate) fn show_carried(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let listed = carried(app);
    // Photos of the same name are told apart by their paths.
    let label = |m: &RawOpen| match m.path.as_deref() {
        Some(path) if listed.iter().filter(|other| other.name == m.name).count() > 1 => path.to_string(),
        _ => m.name.clone(),
    };
    let photos: Vec<(photocraft_doc::DocId, String)> = listed.iter().map(|m| (m.document, label(m))).collect();
    if photos.is_empty() {
        return;
    }
    let mut unmarked = None;
    egui::Window::new(tl!("Opened, still marked for deletion"))
        .id(egui::Id::unique("raw-carried-marks"))
        .order(egui::Order::Tooltip)
        .anchor(egui::Align2::LEFT_TOP, egui::vec2(8.0, 48.0))
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                for (document, label) in &photos {
                    let mut marked = true;
                    let response = ui.checkbox(&mut marked, label);
                    // Where the box is, for a test to click it.
                    #[cfg(test)]
                    ui.ctx().data_mut(|data| data.insert_temp(egui::Id::unique(("raw-carried", label)), response.rect));
                    if response.changed() && !marked {
                        unmarked = Some(*document);
                    }
                }
            });
        });
    if let Some(document) = unmarked {
        unmark_carried(app, document);
        ctx.request_repaint();
    }
}

/// Drops, with a notice, each pending mark for whose review `stays` is false. Not while a develop runs.
fn drop_marks_unless(app: &mut PhotocraftApp, stays: impl Fn(&[photocraft_doc::DocId]) -> bool) {
    if !app.raw_redevelop.is_empty() {
        return;
    }
    let after = &mut app.raw_after_open;
    let (kept, dropped): (Vec<RawOpen>, Vec<RawOpen>) = std::mem::take(&mut after.marked).into_iter().partition(|m| stays(after.review_of(m.document)));
    after.marked = kept;
    report_dropped_marks(app, dropped, Dropped::OpenFailed);
}

/// Cancel moves nothing: the marks its dialog, holding the raws `ids`, lists go with it. No others are touched.
pub(super) fn forget_marks(app: &mut PhotocraftApp, ids: &[photocraft_doc::DocId]) {
    let listed: Vec<photocraft_doc::DocId> = carried_among(app, ids).iter().map(|m| m.document).collect();
    app.raw_after_open.marked.retain(|m| !listed.contains(&m.document));
}

/// Whether a raw of a failed Open's review still waits in `shelf`, so that its dialog returns.
fn review_waits(shelf: &[HeldRaw], review: &[photocraft_doc::DocId]) -> bool {
    shelf.iter().any(|h| review.contains(&h.raw.document))
}

/// Drops the marks a failed Open left, with a notice, when no dialog can return to list them.
pub(super) fn drop_marks(app: &mut PhotocraftApp) {
    let waiting: Vec<photocraft_doc::DocId> = app.raw_shelf.iter().map(|h| h.raw.document).collect();
    drop_marks_unless(app, |review| waiting.iter().any(|id| review.contains(id)));
}

/// Saves every changed raw of the session, before Open opens or closes anything. A failed write of a change refuses the
/// Open, as does an unresolved earlier write of a raw that opens, or a change that no sidecar can keep: an edit, rating
/// or label of a raw with a file (Ignore XMP Sidecars, an edited DNG), or of a raw not selected. When the Open would
/// move a file to the trash, an edit of any raw that can't be kept refuses it too. Otherwise an automation request,
/// which writes no sidecar, may take its edits of selected raws to their documents.
fn save_session(app: &mut PhotocraftApp, selected: &[Entry], unselected: &[photocraft_doc::DocId]) -> Result<(), String> {
    use super::sidecar::{Stored, may_develop, store_sidecar, write_sidecar};
    let (mut refused, mut undeveloped): (Vec<String>, Vec<String>) = Default::default();
    let automation = app.automation_input || app.session.authorize.is_some();
    let trashes = !automation
        && (!carried(app).is_empty()
            || selected.iter().any(|entry| entry.raw.trash)
            || app.raw_shelf.iter().any(|held| held.raw.trash && unselected.contains(&held.raw.document)));
    let mut store = |app: &mut PhotocraftApp, entry: &Entry, opens: bool| {
        let Entry { raw, params, original } = entry;
        let as_released = if opens { super::resident::as_released(app, raw) } else { Ok(()) };
        if let Err(error) = &as_released {
            crate::notices::error(app, error.clone());
        }
        if opens && (as_released.is_err() || may_develop(app, raw).is_err()) {
            refused.push(raw.name.clone());
            return;
        }
        let edited = has_done_edits(raw, original.as_ref().map(|original| (params, original)));
        let marked = marks_changed(raw);
        // Put back to what it opened with after an earlier attempt wrote another value.
        let reverted = raw.unconfirmed.is_some() || raw.sidecar_saved.as_deref().is_some_and(|saved| saved != params);
        if !(marked || edited || reverted) {
            // Nothing of the user's to write, but it isn't opened while an earlier write is unresolved.
            if opens && write_sidecar(app, raw, params, Some(params)).is_err() {
                refused.push(raw.name.clone());
            } else if opens && original.as_ref() != Some(params) && app.session.prefs().raw_defaults.write_xmp_sidecars {
                // The settings it starts with (Auto's) are kept in a new sidecar when sidecars are written on open.
                // Nothing of the user's is lost when that fails, which a notice reports.
                let _ = store_sidecar(app, raw, params, original.as_ref());
            }
            return;
        }
        let result = store_sidecar(app, raw, params, original.as_ref());
        // An automation request moves nothing: a marked raw stays in the dialog with what it has.
        let stays = raw.trash && automation;
        // The demosaic choice needs no sidecar where the raw opens: Open develops with it.
        let to_keep = reverted || if opens { settings_edited(raw, original.as_ref().map(|original| (params, original))) } else { edited };
        let lost = !stays && ((marked && (raw.path.is_some() || !opens)) || (to_keep && (!opens || (!automation && raw.path.is_some()))));
        // While files would move, nothing changed may go unsaved.
        let before_trash = trashes && (to_keep || (marked && !raw.trash));
        // A demosaic choice can't be kept in a sidecar: only the document an Open develops has it, and a photo is not
        // moved with one.
        let demosaic_lost = !automation && (raw.trash || !opens) && raw.demosaic != raw.developed_with;
        if result == Stored::Failed || (result == Stored::Skipped && (lost || before_trash)) {
            refused.push(raw.name.clone());
        } else if demosaic_lost {
            undeveloped.push(raw.name.clone());
        }
    };
    for entry in selected {
        store(app, entry, true);
    }
    for id in unselected {
        let Some(held) = app.raw_shelf.iter().find(|h| h.raw.document == *id) else { continue };
        // A raw no edit reached has only its rating and label to save.
        if held.kept.is_none() && held.raw.sidecar_saved.is_none() && held.raw.unconfirmed.is_none() && !marks_changed(&held.raw) {
            continue;
        }
        let entry = Entry::new(app, held.raw.clone(), held.kept.clone())?;
        store(app, &entry, false);
    }
    if !(refused.is_empty() && undeveloped.is_empty()) {
        app.ui.status = unsaved_message(&refused, &undeveloped);
        app.ui.status_error = true;
        return Err(app.ui.status.clone());
    }
    Ok(())
}

/// The refusal of a Done or Open, naming the raws (the first few of each) and the reason: `unsaved` are those whose
/// changes could not be saved, `undeveloped` those whose demosaic choice would be lost.
fn unsaved_message(unsaved: &[String], undeveloped: &[String]) -> String {
    let listed = |names: &[String]| {
        let mut listed = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        if names.len() > 3 {
            listed.push_str(", …");
        }
        listed
    };
    let mut reasons = Vec::new();
    if !unsaved.is_empty() {
        reasons.push(format!("{}: {}", tl!("Some settings could not be saved; the raws stay open"), listed(unsaved)));
    }
    if !undeveloped.is_empty() {
        // Why a Done or Open is refused over a demosaic choice.
        let message = tl!(
            "The demosaic method chosen for {names} can't be saved: only Open applies it, to the photos it opens that are not marked for deletion. Open them unmarked, or set the method back"
        );
        reasons.push(crate::i18n::fmt(message, &[("names", &listed(undeveloped))]));
    }
    reasons.join("; ")
}

/// Open with raws in the filmstrip: every changed raw is saved, selected or not, then the shown one as the dialog has
/// it and every other selected raw with its own settings are opened. `selected` holds the selected filmstrip places and
/// how many tiles the filmstrip has; a raw queued after the dialog opened has no tile and waits for the next dialog.
/// Once every selected open has succeeded, background develops included, the raws not selected close and the files
/// marked for deletion go to the trash ([`settle_open`]). When none opens, every raw stays at its place in the
/// filmstrip, so the dialog's tiles still name them. One reply for one raw, `{"opened": [...]}` for several. A raw
/// leaves the filmstrip once it has opened or its background develop has started: one that fails stays or comes back
/// there with its settings, so the dialog returns for it (or Cancel still closes it).
pub(super) fn open_all(app: &mut PhotocraftApp, params: &CameraRaw, raw: &RawOpen, original: &CameraRaw, selected: (&[usize], usize)) -> Result<Value, String> {
    // A raw keeps its place in the shelf while the dialog shows; raws queued since come after the tiles.
    still_developing(app)?;
    let (places, tiles) = selected;
    let (mut chosen, mut dropped) = (vec![Entry::new(app, raw.clone(), Some((params.clone(), original.clone())))?], Vec::new());
    let tiled: Vec<(usize, photocraft_doc::DocId)> =
        app.raw_shelf.iter().take(tiles).enumerate().filter(|(_, h)| h.raw.document != raw.document).map(|(at, h)| (at, h.raw.document)).collect();
    for (at, id) in tiled {
        if !places.contains(&at) {
            dropped.push(id);
        } else if let Some(held) = app.raw_shelf.iter().find(|h| h.raw.document == id) {
            chosen.push(Entry::new(app, held.raw.clone(), held.kept.clone())?);
        }
    }
    let held: Vec<photocraft_doc::DocId> = chosen.iter().map(|entry| entry.raw.document).chain(dropped.iter().copied()).collect();
    drop_marks(app);
    save_session(app, &chosen, &dropped)?;
    app.raw_after_open.reviews.push(held);
    let automation = app.automation_input || app.session.authorize.is_some();
    let single = chosen.len() == 1;
    let mut opened = Vec::new();
    let mut failed = Vec::new();
    let mut marked = Vec::new();
    let mut unconverted = false;
    for entry in chosen {
        let (id, name) = (entry.raw.document, entry.raw.name.clone());
        match open_entry(app, &entry) {
            Ok(v) => {
                // Only a shown raw that opened gives Apply Previous Settings its settings.
                if id == raw.document {
                    super::open::remember_on_success(app, &entry.params, &v);
                }
                let incomplete = super::open::conversion_failed(&v);
                unconverted |= incomplete;
                opened.push(tag_document(app, v));
                app.raw_shelf.retain(|h| h.raw.document != id);
                if entry.raw.trash && incomplete {
                    // Its original is the only complete one: no later Done or Open moves it on this mark either.
                    report_dropped_marks(app, vec![entry.raw], Dropped::OpenFailed);
                } else if entry.raw.trash {
                    marked.push(entry.raw);
                }
            }
            Err(e) => failed.push(if single { e } else { format!("{name}: {e}") }),
        }
    }
    if opened.is_empty() {
        // Nothing opened: the dialog stays with every raw, its tiles still at their places in the shelf.
        return Err(failed.join("; "));
    }
    // No develop ran before these opens (`still_developing`), so each one now running is this Open's.
    for develop in &mut app.raw_redevelop {
        develop.of_open = true;
    }
    app.raw_after_open.automation = automation;
    app.raw_after_open.unsettled = true;
    if automation {
        app.raw_after_open.unsaved.extend(marked.iter().map(|m| m.document));
    }
    if failed.is_empty() {
        for held in std::mem::take(&mut app.raw_shelf) {
            if dropped.contains(&held.raw.document) {
                if held.raw.trash {
                    marked.push(held.raw.clone());
                }
                app.raw_after_open.unselected.push(held);
            } else {
                app.raw_shelf.push(held);
            }
        }
    } else {
        crate::notices::error(app, failed.join("; "));
    }
    app.raw_after_open.marked.append(&mut marked);
    settle_open(app, !failed.is_empty() || unconverted);
    let mut opened: Vec<Value> = opened.into_iter().map(|tagged| untag_document(app, tagged)).collect();
    match opened.pop() {
        Some(reply) if single => Ok(reply),
        last => {
            opened.extend(last);
            Ok(json!({"opened": opened}))
        }
    }
}

/// Finishes what Open owes once no develop is running; `failed` says one of its develops, or of its opens, did not
/// succeed. Marks of an earlier Open that this one's dialog did not list are left as they are, whatever the outcome.
/// After a failure every raw not selected returns to the filmstrip and nothing is moved. A raw in the filmstrip keeps its mark,
/// which shows there; a marked one that opened stays pending, listed in the returning dialog ([`show_carried`]), and is
/// moved by the Done or Open that closes it; one that an automation request opened stays listed too, but its file is
/// never moved, as the request saved nothing of it. Only without a returning dialog is the mark dropped, with a notice.
/// After an automation Open that succeeded, the marks no tile shows any more are dropped with a notice.
pub(super) fn settle_open(app: &mut PhotocraftApp, failed: bool) {
    app.raw_after_open.failed |= failed;
    // A develop that lands without an unsettled Open (or a failure) must not move the marks an earlier one kept.
    if !app.raw_redevelop.is_empty() || !(app.raw_after_open.unsettled || app.raw_after_open.failed) {
        return;
    }
    let mut after = std::mem::take(&mut app.raw_after_open);
    let (unselected, marked) = (std::mem::take(&mut after.unselected), std::mem::take(&mut after.marked));
    let (failed, automation) = (after.failed, after.automation);
    let unsaved = std::mem::take(&mut after.unsaved);
    // Only this Open's marks, and those its dialog listed, take its outcome. A mark whose raws all wait elsewhere stays.
    let current = after.reviews.last().cloned().unwrap_or_default();
    let (mut marked, mut waiting): (Vec<RawOpen>, Vec<RawOpen>) =
        marked.into_iter().partition(|m| after.review_of(m.document).iter().any(|id| current.contains(id)));
    if failed {
        app.raw_shelf.extend(unselected);
        // A raw back in the filmstrip carries its own mark.
        marked.retain(|m| !app.raw_shelf.iter().any(|h| h.raw.document == m.document));
        // A failed Open clears no mark that the returning dialog can list, whoever asked for the Open.
        let (kept, dropped): (Vec<RawOpen>, Vec<RawOpen>) = marked.into_iter().partition(|m| review_waits(&app.raw_shelf, after.review_of(m.document)));
        report_dropped_marks(app, dropped, Dropped::OpenFailed);
        waiting.extend(kept);
        if !waiting.is_empty() {
            app.raw_after_open.reviews = after.reviews;
            app.raw_after_open.marked = waiting;
        }
    } else {
        if !waiting.is_empty() {
            app.raw_after_open.reviews = after.reviews;
            app.raw_after_open.marked = waiting;
        }
        if automation {
            // One left out of the Open stays in RAW Develop with its mark; the others have no tile to show it.
            let gone = marked.iter().filter(|m| !unselected.iter().any(|h| h.raw.document == m.document));
            report_dropped_marks(app, gone.cloned().collect(), Dropped::Automation);
        }
        app.raw_after_open.unsaved.clone_from(&unsaved);
        let (moved, kept, errors) = if automation { (Vec::new(), marked, Vec::new()) } else { trash_marked(app, &marked) };
        let moved = (!moved.is_empty()).then(|| crate::i18n::fmt(tl!("Moved {files} to the trash"), &[("files", &moved.join(", "))]));
        // A file that stayed is reported, whatever else moved.
        if moved.is_some() || !errors.is_empty() {
            app.ui.status_error = !errors.is_empty();
            app.ui.status = moved.into_iter().chain(errors).collect::<Vec<_>>().join("; ");
        }
        let mut close = Vec::new();
        for held in unselected {
            // One that could not be moved stays in RAW Develop with its mark.
            if kept.iter().any(|k| k.document == held.raw.document) {
                app.raw_shelf.push(held);
            } else {
                close.push(held.raw.document);
            }
        }
        // A document changed while the develops ran is left open.
        close.retain(|id| app.session.documents().iter().any(|st| st.doc.id == *id && !st.is_dirty()));
        close_raws(app, &close);
    }
    // Kept for the marks that are still listed.
    let after = &mut app.raw_after_open;
    after.unsaved = unsaved.into_iter().filter(|id| after.marked.iter().any(|m| m.document == *id)).collect();
    app.sync_views();
}

/// Opens one raw. [`save_session`] has saved it, so the open writes no sidecar.
fn open_entry(app: &mut PhotocraftApp, entry: &Entry) -> Result<Value, String> {
    // A background re-develop that fails hands this copy back to the filmstrip.
    let mut raw = entry.raw.clone();
    super::sidecar::refresh_saved(app, &mut raw);
    let reply = commit_open_raw(app, &entry.params, &raw)?;
    return_on_failure(app, &reply, entry.original.as_ref().unwrap_or(&CameraRaw::default()));
    Ok(reply)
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

/// Done: saves settings and marks to sidecars and moves explicitly marked raws to the trash. A raw
/// whose edits, rating or label can't be saved stays in RAW Develop. One that joined the shelf after the dialog opened
/// has no tile: it is left for the next dialog.
pub(super) fn done(app: &mut PhotocraftApp, settings: &CameraRaw, raw: &RawOpen, original: &CameraRaw, selected: &[usize]) -> Value {
    use super::sidecar::{Stored, store_sidecar};
    let tiles = hosted(app).map_or(usize::MAX, |shown| shown.workspace().filmstrip().len());
    if still_developing(app).is_err() {
        return json!({"done": false, "saved": []});
    }
    drop_marks(app);
    let others = app.raw_shelf.iter().take(tiles).filter(|held| held.raw.document != raw.document);
    let shown_edited = has_done_edits(raw, Some((settings, original)));
    let held_edited = |held: &HeldRaw| has_done_edits(&held.raw, held.kept.as_ref().map(|(current, original)| (current, original)));
    let ignore = app.session.prefs().raw_defaults.ignore_xmp_sidecars;
    if ignore && (shown_edited || others.clone().any(held_edited)) {
        // Open is only advised when it can accept these edits: none of a raw file (its change could not be saved) or of a
        // raw not selected, no changed rating or label, and nothing it would move. A demosaic choice needs no sidecar.
        let automation = app.automation_input || app.session.authorize.is_some();
        let blocks = |raw: &RawOpen, settings: Option<(&CameraRaw, &CameraRaw)>| {
            raw.trash || marks_changed(raw) || (settings_edited(raw, settings) && !automation && raw.path.is_some())
        };
        let held_blocks = |held: &HeldRaw| blocks(&held.raw, held.kept.as_ref().map(|(current, original)| (current, original)));
        let left_out = app.raw_shelf.iter().take(tiles).enumerate().any(|(at, h)| h.raw.document != raw.document && !selected.contains(&at) && held_edited(h));
        let refused = !carried(app).is_empty() || blocks(raw, Some((settings, original))) || others.clone().any(held_blocks);
        app.ui.status = if refused {
            tl!("RAW Defaults is set to ignore sidecars, so these edits can't be saved. Undo them or choose Cancel.")
        } else if left_out {
            tl!("RAW Defaults is set to ignore sidecars. Select every edited raw, then choose Open to apply your edits.")
        } else {
            tl!("RAW Defaults is set to ignore sidecars. Choose Open to apply your edits.")
        }
        .to_string();
        app.ui.status_error = true;
        return json!({"done": false, "saved": []});
    }
    // A mark can't be saved or applied by Open here either, on a raw marked for deletion or not.
    if ignore && (marks_changed(raw) || others.clone().any(|held| marks_changed(&held.raw))) {
        app.ui.status = tl!("RAW Defaults is set to ignore sidecars, so rating and label changes can't be saved. Undo them or choose Cancel.").to_string();
        app.ui.status_error = true;
        return json!({"done": false, "saved": []});
    }
    // Each raw with its settings, whether it was edited, and the settings the edit started from.
    let mut raws = vec![(raw.clone(), settings.clone(), shown_edited, original.clone())];
    for held in others {
        let mut held_raw = held.raw.clone();
        let p = match &held.kept {
            Some((p, _)) => p.clone(),
            None => first_settings(app, &mut held_raw).0,
        };
        let opened = held.kept.as_ref().map_or_else(|| p.clone(), |(_, original)| original.clone());
        raws.push((held_raw, p, held_edited(held), opened));
    }
    let automation = app.automation_input || app.session.authorize.is_some();
    // A changed raw marked for deletion, rating and label included, is saved before it is moved, as the others are.
    let changed =
        |raw: &RawOpen, p: &CameraRaw, edited: bool| edited || raw.unconfirmed.is_some() || raw.sidecar_saved.as_deref().is_some_and(|saved| saved != p);
    let to_store = |raw: &RawOpen, p: &CameraRaw, edited: bool| !raw.trash || changed(raw, p, edited) || marks_changed(raw);
    let (mut unkept, mut undeveloped): (Vec<String>, Vec<String>) = Default::default();
    let mut stored: Vec<Stored> = if ignore {
        Vec::new()
    } else {
        raws.iter()
            .filter(|(raw, p, edited, _)| to_store(raw, p, *edited))
            .map(|(raw, p, edited, opened)| {
                let result = store_sidecar(app, raw, p, Some(opened));
                let lost = changed(raw, p, *edited) || marks_changed(raw);
                let demosaic_lost = !automation && raw.demosaic != raw.developed_with;
                if result == Stored::Failed || (result == Stored::Skipped && lost) {
                    unkept.push(raw.name.clone());
                } else if demosaic_lost {
                    undeveloped.push(raw.name.clone());
                }
                result
            })
            .collect()
    };
    let saved: Vec<&String> = stored.iter().filter_map(|s| if let Stored::Written(name) = s { Some(name) } else { None }).collect();
    // Keep the whole filmstrip if a write failed or an edited raw could not write a sidecar.
    if !(unkept.is_empty() && undeveloped.is_empty()) {
        app.ui.status = unsaved_message(&unkept, &undeveloped);
        app.ui.status_error = true;
        return json!({"done": false, "saved": saved});
    }
    let mut saved: Vec<String> = saved.into_iter().cloned().collect();
    let mut marked: Vec<RawOpen> = raws.iter().filter(|(raw, ..)| raw.trash).map(|(raw, ..)| raw.clone()).collect();
    // The photos an earlier, partly failed Open left marked: their documents are the editor's now and stay open.
    let earlier: Vec<RawOpen> = carried(app).into_iter().cloned().collect();
    app.raw_after_open.marked.retain(|m| !earlier.iter().any(|e| e.document == m.document));
    marked.extend(earlier.iter().cloned());
    let (trashed, kept, refused) = trash_marked(app, &marked);
    let moved = (!trashed.is_empty()).then(|| crate::i18n::fmt(tl!("Moved {files} to the trash"), &[("files", &trashed.join(", "))]));
    // A raw that stays where it is keeps its settings and marks in its sidecar, so its edits outlive the dialog.
    let mut unsaved = false;
    for (raw, p, edited, opened) in raws.iter().filter(|(raw, p, edited, _)| !to_store(raw, p, *edited) && kept.iter().any(|k| k.document == raw.document)) {
        // What is at its path is another photograph now: this one's settings are not written beside it.
        let another = another_file_there(raw);
        let raw = RawOpen { trash: false, ..raw.clone() };
        let result = if another { Stored::Skipped } else { store_sidecar(app, &raw, p, Some(opened)) };
        match &result {
            Stored::Written(name) => saved.push(name.clone()),
            Stored::Failed => unsaved = true,
            Stored::Skipped => unsaved |= *edited || marks_changed(&raw),
            Stored::Defaults | Stored::Unchanged => {}
        }
        stored.push(result);
    }
    if unsaved {
        app.ui.status = tl!("Some settings could not be saved; the raws stay open").to_string();
        app.ui.status_error = true;
        if let Some(moved) = moved {
            app.ui.status = format!("{}; {moved}", app.ui.status);
        }
        // A raw already in the trash must not be offered to it again.
        let stayed = |m: &RawOpen| kept.iter().any(|k| k.document == m.document);
        app.raw_after_open.marked.extend(earlier.iter().filter(|m| stayed(m)).cloned());
        let gone: Vec<photocraft_doc::DocId> =
            marked.iter().filter(|m| !stayed(m) && raws.iter().any(|(raw, ..)| raw.document == m.document)).map(|m| m.document).collect();
        if !gone.is_empty() {
            reopen_without(app, raw, settings, original, &gone);
        }
        return json!({"done": false, "saved": saved, "trashed": trashed});
    }
    app.ui.status = if !saved.is_empty() {
        crate::i18n::fmt(tl!("Saved RAW Develop settings to {file}"), &[("file", &saved.join(", "))])
    } else if stored.contains(&Stored::Unchanged) {
        tl!("RAW Develop settings are already saved").to_string()
    } else if stored.iter().all(|s| *s == Stored::Defaults) {
        tl!("Nothing to save: these raws are at their default settings").to_string()
    } else {
        tl!("No settings saved: these raws can't keep a sidecar here").to_string()
    };
    app.ui.status_error = saved.is_empty() && !stored.contains(&Stored::Unchanged) && stored.contains(&Stored::Skipped);
    app.raw_shelf.retain(|held| !raws.iter().any(|(raw, ..)| raw.document == held.raw.document));
    for (raw, ..) in &raws {
        if let Some(index) = super::open::document_index(app, raw.document) {
            app.session.close(index);
        }
    }
    app.sync_views();
    if let Some(moved) = moved {
        app.ui.status = if stored.is_empty() { moved } else { format!("{}; {moved}", app.ui.status) };
    }
    // Why a file stayed is said with what was saved.
    if !refused.is_empty() {
        app.ui.status = std::iter::once(std::mem::take(&mut app.ui.status)).chain(refused).collect::<Vec<_>>().join("; ");
        app.ui.status_error = true;
    }
    let not_trashed: Vec<&String> = kept.iter().map(|raw| &raw.name).collect();
    // The marks on the tiles this request closed go with the earlier ones.
    if automation {
        report_dropped_marks(app, kept.clone(), Dropped::Automation);
    }
    let after = &mut app.raw_after_open;
    after.unsaved.retain(|id| after.marked.iter().any(|m| m.document == *id));
    json!({"done": true, "saved": saved, "trashed": trashed, "notTrashed": not_trashed})
}

/// Closes the raws `gone`, then closes the dialog: the next pass shows it again with the others, as it does for newly
/// opened raws. The `shown` raw keeps its `settings`; one never shown stays as it was, so it opens as it would have.
fn reopen_without(app: &mut PhotocraftApp, shown: &RawOpen, settings: &CameraRaw, original: &CameraRaw, gone: &[photocraft_doc::DocId]) {
    if !app.raw_shelf.iter().any(|h| h.raw.document == shown.document) {
        let mut held = HeldRaw::new(app, shown.clone());
        held.kept = Some((settings.clone(), original.clone()));
        app.raw_shelf.push(held);
    }
    close_raws(app, gone);
    // The next raw shown takes the status line for its sidecar: `open_raw_with` gives it back.
    let status = app.ui.status.clone();
    app.raw_done_status = Some(status.clone());
    crate::notices::error(app, status);
    let ctx = app.ctx().clone();
    super::dismiss(app, &ctx);
}

/// Moves the files of `raws`, marked for deletion, to the system's trash, where the user can put
/// them back. Never for an automation request (it has no authority over the user's files), and
/// never deleted for good: a raw without a file, a system without a trash or a move that fails
/// keeps the file, in a notice. So does a link, a file that is not verified to be the one the dialog opened, and a
/// photo an automation request opened without saving its changes.
///
/// A raw's own sidecar goes to the trash with it, as in Camera Raw, also when sidecars are ignored: `IMG.CR2.xmp`, and
/// `IMG.xmp` unless another raw file of that name is in the folder, whose sidecar it may be. Which those are is looked
/// up for every raw before anything moves, so a sidecar two marked raws share stays. Right before a sidecar follows its
/// raw it is looked at again: one that is another file, holds something else or may be another photo's now stays. A
/// sidecar that does not follow its raw is in a notice. The names moved, the raws kept and the notices.
fn trash_marked(app: &mut PhotocraftApp, raws: &[RawOpen]) -> (Vec<String>, Vec<RawOpen>, Vec<String>) {
    let (mut moved, mut kept, mut errors) = (Vec::new(), Vec::new(), Vec::new());
    let automation = app.automation_input || app.session.authorize.is_some();
    // Not while an interrupted sidecar write is unresolved. Before the sidecars are looked at: it can put one back.
    let settled: Vec<Result<(), String>> =
        raws.iter().map(|raw| raw.path.as_deref().filter(|_| !automation).map_or(Ok(()), |path| super::sidecar::settle(app, path))).collect();
    let own: Vec<Result<Vec<super::sidecar::OwnSidecar>, String>> =
        raws.iter().map(|raw| raw.path.as_deref().filter(|_| !automation).map_or(Ok(Vec::new()), super::sidecar::own_sidecars)).collect();
    for ((raw, own), settled) in raws.iter().zip(own).zip(settled) {
        if automation {
            log::info!("{}: not moved to the trash for an automation request", raw.name);
            kept.push(raw.clone());
            continue;
        }
        let again = |other: Option<&str>| raw.path.as_deref().zip(other).is_some_and(|(path, other)| may_be_file(path, raw.file.as_ref(), other));
        // The same file opened again waits in RAW Develop under another document: it goes when that review says so.
        let reopened =
            app.raw_shelf.iter().map(|h| &h.raw).any(|other| {
                !raws.iter().any(|m| m.document == other.document) && (again(other.path.as_deref()) || other.file == raw.file && raw.file.is_some())
            });
        // Nor one whose new open has not reached the filmstrip yet: the user is told of the mark when it does.
        let loading = app.jobs.opens.iter().any(|o| again(o.path.as_deref())) || app.jobs.pending_opens.iter().any(|o| again(Some(&o.path)));
        if loading {
            set_aside(app, raw);
        }
        let reopened = reopened || loading;
        let unsaved = app.raw_after_open.unsaved.contains(&raw.document);
        let result = settled.and_then(|()| match (raw.path.as_deref(), app.services.trash.as_mut()) {
            (Some(_), _) if reopened => Err(tl!("it, or a file that may be it, has been opened again").to_string()),
            (Some(_), _) if unsaved => Err(tl!("a control request opened it without saving its changes").to_string()),
            (Some(_), _) if raw.file.is_none() => Err(tl!("it could not be identified when it was opened").to_string()),
            (Some(_), _) if file_replaced(raw) => Err(tl!("the file has changed since it was opened").to_string()),
            (Some(_), Some(_)) if own.is_err() => {
                Err(crate::i18n::fmt(tl!("its sidecar could not be looked for: {error}"), &[("error", own.as_ref().err().map_or("", String::as_str))]))
            }
            (Some(path), Some(trash)) => trash(path),
            (None, _) => Err(tl!("it was not opened from a file").to_string()),
            (_, None) => Err(tl!("this system has no trash").to_string()),
        });
        match result {
            Ok(()) => {
                moved.push(raw.name.clone());
                for sidecar in own.unwrap_or_default() {
                    let Some((path, trash)) = raw.path.as_deref().zip(app.services.trash.as_mut()) else { break };
                    if let Err(error) = super::sidecar::follows(path, &sidecar).and_then(|()| trash(&sidecar.path)) {
                        let file = crate::file_open::display_name(&sidecar.path);
                        let template = tl!("Moved {name} to the trash, but its sidecar {file} stayed ({error})");
                        let message = crate::i18n::fmt(template, &[("name", &raw.name), ("file", &file), ("error", &error)]);
                        crate::notices::error(app, message.clone());
                        errors.push(message);
                    }
                }
            }
            Err(error) => {
                let message = crate::i18n::fmt(tl!("Kept {name}: it could not be moved to the trash ({error})"), &[("name", &raw.name), ("error", &error)]);
                crate::notices::error(app, message.clone());
                errors.push(message);
                kept.push(raw.clone());
            }
        }
    }
    (moved, kept, errors)
}

/// Whether the file at `raw`'s path is no longer the one it was opened from, or no longer holds what it held then. One
/// that could not be identified then is not known to be another. Asked right before the move, which goes by the path:
/// a file put there after this check would be moved.
fn file_replaced(raw: &RawOpen) -> bool {
    raw.file.is_some() && raw.path.as_deref().is_some_and(|path| super::sidecar::file_mark(path) != raw.file || another_file_there(raw))
}

/// Whether settings saved beside `raw`'s path could be written beside another photograph than the one it opened, marked
/// for deletion or not. A link counts as the file it leads to. A file that got a second name or other permissions since
/// is not moved to the trash unchecked, but it is still the photo its settings belong to while it holds the same. Only
/// a file that is known to be that photo is taken for it: not one that can't be read, not a missing one, and none where
/// it is not known which file was opened.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn another_file_there(raw: &RawOpen) -> bool {
    let Some(path) = raw.path.as_deref().map(std::path::Path::new) else { return false };
    let there = match raw.file.clone().zip(raw.content) {
        Some((identity, content)) => photocraft_io::OpenedFile { identity, content }.is_at(path),
        None => Ok(false),
    };
    !there.unwrap_or(false)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn another_file_there(_: &RawOpen) -> bool {
    false
}

/// Whether the rating or label differs from what the raw opened with, clearing included. Labels are
/// compared as the filmstrip shows them, so one it has no swatch for does not count as a change.
fn marks_changed(raw: &RawOpen) -> bool {
    marks_differ(&raw.marks, &raw.read_marks)
}

/// [`marks_changed`] of any two ratings and labels.
pub(super) fn marks_differ(a: &photocraft_io::camera_raw_xmp::Marks, b: &photocraft_io::camera_raw_xmp::Marks) -> bool {
    let shown = |marks: &photocraft_io::camera_raw_xmp::Marks| (marks.rating.clamp(REJECTED, 5), marks.label.as_deref().and_then(RawLabel::from_xmp));
    shown(a) != shown(b)
}

/// Whether `held` has something of the user's that only its place in the filmstrip keeps: an edit, a changed rating or
/// label, a delete mark, or a sidecar write that is not settled.
pub(super) fn holds_changes(held: &HeldRaw) -> bool {
    let edited = has_done_edits(&held.raw, held.kept.as_ref().map(|(current, original)| (current, original)));
    edited || held.raw.trash || marks_changed(&held.raw) || held.raw.sidecar_saved.is_some() || held.raw.unconfirmed.is_some()
}

fn has_done_edits(raw: &RawOpen, settings: Option<(&CameraRaw, &CameraRaw)>) -> bool {
    settings_edited(raw, settings) || raw.demosaic != raw.developed_with
}

/// Whether the settings, which a sidecar keeps, differ from the ones the raw started with.
fn settings_edited(raw: &RawOpen, settings: Option<(&CameraRaw, &CameraRaw)>) -> bool {
    settings.is_some_and(|(current, original)| current != raw.initial_auto.as_deref().unwrap_or(original))
}

#[cfg(test)]
#[path = "camera_name_tests.rs"]
mod camera_name_tests;
