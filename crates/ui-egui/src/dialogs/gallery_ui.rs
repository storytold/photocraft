//! Filter › Filter Gallery…: the framework's Filter Gallery workspace on the app's dialog host.
//!
//! The workspace owns the layout, the effect-layer stack, its history and the zoom. This module
//! gives it what only the app knows: the filter catalog ([`PcCatalog`]), the preview and
//! thumbnail renderers ([`PcGallerySource`]) and what OK runs ([`take`]). The preview shows what
//! OK applies at the preview's zoom: the stack runs at full resolution on the visible part of
//! the layer (plus the filters' reach), and is then averaged down to the zoom (#2502). OK runs
//! `filter.filterGallery {effects:[...]}`, one history step (`layer.smartFilter.setParams` for a
//! smart filter on a smart object). Automation drives the open workspace through
//! `control::dialogs::workspace_ui`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use craft::behavior::{IconId, PixelSize};
use craft::host::{PickId, PickRequest, Picked};
use craft::imaging::ui::filter_gallery::{
    EffectLayer, FilterCatalog, FilterCategory, FilterGalleryEvent, FilterGalleryOpen, FilterGallerySession, FilterGallerySource, FilterGalleryWorkspace,
    GalleryFilter as CatalogFilter, GalleryThumb,
};
use craft::imaging::ui::wide_angle::PreviewDone;
use craft::ui::buttons::IconButton;
use craft::ui::canvas::{PixelRect, RasterSource};
use craft::ui::contract::{Entry, Props as _, Show as _, ShowContainer as _, Trigger};
use craft::ui::dialog::HostedWorkspace;
use craft::ui::dialog::{DialogId, DialogResult};
use craft::ui::display::{Elide, Text};
use craft::ui::layout_components::Row;
use craft::ui::menu::Menu;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind};
use craft::ui::primitives::textures::{Revision, ThumbRender, ThumbRequest, ThumbSource};
use craft::ui::runtime::access::{Politeness, PopupKind, announce};
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::runtime::pending::Job;
use craft::ui::style::TypeRole;
use egui::Color32;
use photocraft_algo::{FilterParams, GALLERY_CATEGORIES, GalleryFilter};
use photocraft_doc::{DocId, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const THUMB: [usize; 2] = [80, 56];
pub(crate) const KEY: &str = "filter.filterGallery";

/// A picture a job writes and the workspace reads as a [`RasterSource`]. Clones share one picture.
#[derive(Clone)]
pub(crate) struct SharedPicture(Arc<PictureInner>);

struct PictureInner {
    size: PixelSize,
    state: Mutex<PictureState>,
    revision: AtomicU64,
}

/// The pixels last written: `image` shows the document rectangle starting at `origin`, one texel per `factor` pixels.
struct PictureState {
    image: egui::ColorImage,
    factor: u32,
    origin: [i32; 2],
}

impl SharedPicture {
    /// An empty picture of the document's `size`.
    pub(crate) fn new(size: PixelSize) -> Self {
        let state = PictureState { image: egui::ColorImage::new([0, 0], Vec::new()), factor: 1, origin: [0, 0] };
        SharedPicture(Arc::new(PictureInner { size, state: Mutex::new(state), revision: AtomicU64::new(0) }))
    }

    /// Replaces the picture: `image` covers the document pixels from `origin`, `factor` pixels per texel.
    pub(crate) fn replace(&self, image: egui::ColorImage, factor: u32, origin: [i32; 2]) {
        if let Ok(mut state) = self.0.state.lock() {
            *state = PictureState { image, factor: factor.max(1), origin };
        }
        // Never a revision an earlier picture had: the display keeps its textures between sessions (#26181).
        self.0.revision.store(crate::dialogs::shared_picture::fresh_revision(), Ordering::Release);
    }
}

impl RasterSource for SharedPicture {
    fn size(&self) -> PixelSize {
        self.0.size
    }

    fn revision(&self) -> Revision {
        Revision::new(self.0.revision.load(Ordering::Acquire))
    }

    /// A new picture replaces everything, so the display reads it all.
    fn damage(&self, _since: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut egui::ColorImage) {
        let Ok(state) = self.0.state.lock() else { return };
        let [ow, oh] = out.size;
        let [iw, ih] = state.image.size;
        let (sf, factor) = (i64::from(state.factor), i64::from(factor.max(1)));
        for y in 0..oh {
            let sy = (i64::from(region.y0) + y as i64 * factor - i64::from(state.origin[1])).div_euclid(sf);
            for x in 0..ow {
                let sx = (i64::from(region.x0) + x as i64 * factor - i64::from(state.origin[0])).div_euclid(sf);
                let inside = sx >= 0 && sy >= 0 && (sx as usize) < iw && (sy as usize) < ih;
                out.pixels[y * ow + x] = if inside { state.image.pixels[sy as usize * iw + sx as usize] } else { Color32::TRANSPARENT };
            }
        }
    }
}

/// The hosted Filter Gallery dialog.
pub(crate) type Hosted = HostedWorkspace<FilterGalleryWorkspace>;

/// A setting with the name and the unit it shows, where they differ from what the parser makes of its key (#30060).
fn named(mut param: Param) -> Param {
    match param.key.as_str() {
        "lightDarkBalance" => param.label = Label::from(tl!("Light/Dark Balance")),
        "numberOfLevels" => param.label = Label::from(tl!("Number of Levels")),
        "scaling" => return param.unit(UnitKind::Percent),
        _ => {}
    }
    param
}

/// The texture file of a filter with a Texture list (#30066).
const TEXTURE_FILE: &str = photocraft_engine::gallery_cmds::TEXTURE_FILE;
/// The Texture list's value when the file was loaded: the row drops the file once another texture is picked in the list.
/// The window's own field, never sent to the command.
const TEXTURE_FOR: &str = "textureFor";
/// Where the Load Texture… entry leaves its request for [`take`] (the egui context's temporary data).
fn load_request_id() -> egui::Id {
    egui::Id::unique("filterGallery.loadTexture")
}

/// A text field of the form, also one automation set as a JSON string.
fn field_text<'a>(fields: &'a DialogFields, key: &str) -> &'a str {
    match fields.get(key) {
        Some(FieldValue::Text(text)) => text,
        Some(FieldValue::Json(Value::String(text))) => text,
        _ => "",
    }
}

/// The row beside the Texture list: a menu button with one entry, Load Texture…, which asks [`take`] to open the file
/// dialog, and the name of the loaded file. Picking another texture in the list drops the file.
fn texture_row() -> Param {
    Param::custom(TEXTURE_FILE, Label::Empty, |ui, fields, _cx| {
        let loaded_for = fields.get(TEXTURE_FOR).cloned();
        if !field_text(fields, TEXTURE_FILE).is_empty() && loaded_for.is_some() && fields.get("texture") != loaded_for.as_ref() {
            fields.set(TEXTURE_FILE, "");
            fields.remove(TEXTURE_FOR);
            announce(ui.ctx(), tl!("Texture file removed: the texture picked in the list is used").to_string(), Politeness::Polite);
        }
        let path = field_text(fields, TEXTURE_FILE).to_owned();
        Row::new()
            .show(ui, |ui, _| {
                let label = tl!("Load Texture").to_string();
                let button = IconButton::new(IconId::new("chevron_down")).label(label.clone()).popup(PopupKind::Menu).show(ui);
                let mut entry = Entry::new(0u8, tl!("Load Texture…").to_string());
                if cfg!(target_arch = "wasm32") {
                    entry = entry.disabled_reason(tl!("Loading a texture file needs the desktop app").to_string());
                }
                if Menu::new(label).opened_by(&button, Trigger::Press).pick(ui, &[entry]).picked.is_some() {
                    ui.ctx().data_mut(|data| data.insert_temp(load_request_id(), true));
                }
                if let Some(name) = Path::new(&path).file_name().map(|name| name.to_string_lossy().into_owned()).filter(|_| !path.is_empty()) {
                    Text::new(name).role(TypeRole::Caption).elide(Elide::Middle).tooltip(path.clone()).show(ui);
                }
            })
            .output
    })
    .companions([TEXTURE_FOR])
    .opens_with("")
    .on_set(set_texture_file)
}

/// Automation sets the texture file as text, as the file dialog's answer does, and ties it to the Texture list's value
/// the same way, so picking another texture in the list drops it.
fn set_texture_file(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    // As the command takes it: a path or nothing. Whether the file can be used is judged for automation requests
    // ([`check_texture_request`]), not here, so the workspace's own replays of the field are never refused.
    if key == TEXTURE_FILE && !matches!(value, Value::String(_) | Value::Null) {
        return Err(format!("`{TEXTURE_FILE}` must be the path of a PSD file"));
    }
    if key == TEXTURE_FILE {
        match (&value, fields.get("texture").cloned()) {
            (Value::String(text), Some(list)) if !text.is_empty() => fields.set(TEXTURE_FOR, list),
            _ => {
                fields.remove(TEXTURE_FOR);
            }
        }
    }
    match value {
        Value::String(text) => fields.set(key, text),
        Value::Null => {
            fields.remove(key);
        }
        other => fields.set(key, FieldValue::Json(other)),
    }
    Ok(())
}

/// The engine's gallery filters as the workspace's catalog.
pub(crate) struct PcCatalog;

impl FilterCatalog for PcCatalog {
    fn categories(&self) -> Vec<FilterCategory> {
        GALLERY_CATEGORIES
            .iter()
            .map(|cat| {
                let keys = GalleryFilter::ALL.iter().filter(|f| f.category() == *cat).map(|f| f.key().to_string()).collect();
                FilterCategory::new(*cat, tl!(*cat).to_string(), keys)
            })
            .collect()
    }

    fn filter(&self, key: &str) -> Option<CatalogFilter> {
        let f = GalleryFilter::from_key(key)?;
        let mut params: Vec<Param> = Param::parse_list(f.params_doc()).into_iter().filter(|p| p.key != TEXTURE_FILE).map(named).collect();
        // Load Texture… sits beside the Texture list (#30066).
        if photocraft_engine::gallery_cmds::has_texture_file(f)
            && let Some(at) = params.iter().position(|p| p.key == "texture")
        {
            let list = params.remove(at).beside_next();
            params.insert(at, list);
            params.insert(at + 1, texture_row());
        }
        // The registry notation leaves colour values as `json`, which the parser drops; the effect's own colour is a
        // swatch row (the foreground and background are the session's, set by `uses_colors`).
        if f.params_doc().contains("\"glowColor\":json") {
            params.push(Param::new("glowColor", tl!("Glow Color").to_string(), ParamKind::color(None)));
        }
        Some(CatalogFilter::new(f.key(), tl!(f.name()).to_string(), f.category(), params).uses_colors(f.uses_colours()))
    }
}

/// The layer under the effects for the live preview, and the separate browser sample.
pub(crate) struct PcGallerySource {
    src: Arc<Surface>,
    canvas: Rect,
    target: Value,
    foreground: [f32; 4],
    background: [f32; 4],
    /// Fixed artwork used by every filter in the browser.
    thumb_src: Surface,
    /// Keeps the shared thumbnail cache from reusing pictures from an earlier Gallery.
    thumb_revision: Revision,
    catalog: PcCatalog,
    preview: SharedPicture,
    /// The path the document keeps, which a stored relative `textureFile` is followed from, as its re-render does.
    document_path: Option<PathBuf>,
    /// Whether the automation policy refuses the stack's texture files ([`judge_previews`]): the preview then shows the
    /// list's built-in textures and reads no file.
    textures_refused: AtomicBool,
}

impl PcGallerySource {
    fn new(src: Surface, canvas: Rect, target: Value, colours: [[f32; 4]; 2], thumb_revision: Revision, document_path: Option<PathBuf>) -> Self {
        let preview = SharedPicture::new(PixelSize::new(canvas.width().max(1), canvas.height().max(1)));
        PcGallerySource {
            src: Arc::new(src),
            canvas,
            target,
            foreground: colours[0],
            background: colours[1],
            thumb_src: thumbnail_sample(),
            thumb_revision,
            catalog: PcCatalog,
            preview,
            document_path,
            textures_refused: AtomicBool::new(false),
        }
    }

    /// The command params for `effects`: what OK runs and what the preview renders.
    pub(crate) fn command_params(&self, effects: &[EffectLayer]) -> Value {
        let mut effects = serde_json::to_value(effects).unwrap_or(Value::Null);
        map_glow_colors(&mut effects, egui::ecolor::linear_from_gamma);
        // The window's own field stays in the window, and an empty texture file names none.
        // A file loaded for another Texture list value than the one picked now gives way to it, also when no frame drew
        // the row in between (an automation edit and OK in one request).
        for params in effects.as_array_mut().into_iter().flatten().filter_map(|e| e.get_mut("params")?.as_object_mut()) {
            let loaded_for = params.remove(TEXTURE_FOR);
            let replaced = loaded_for.is_some_and(|list| params.get("texture") != Some(&list));
            if replaced || params.get(TEXTURE_FILE).is_some_and(|file| file.as_str().is_none_or(str::is_empty)) {
                params.remove(TEXTURE_FILE);
            }
        }
        let p = json!({
            "effects": effects,
            "foreground": self.foreground,
            "background": self.background,
        });
        crate::distort_ui::with_filter_target(p, &self.target)
    }
}

/// Renders `vis` at 1/`k` into `picture` and returns the time it took; the render job's body.
fn paint_preview(src: &Surface, canvas: Rect, params: &Value, vis: Rect, k: u32, picture: &SharedPicture, ctl: &Interrupt) -> Result<Duration, String> {
    let t0 = crate::gpu_canvas::now_ms();
    let out = preview_pixels(src, canvas, params, vis, k, ctl).ok_or_else(|| "the Filter Gallery preview was cancelled".to_string())?;
    picture.replace(image(&out, reduced(vis.width(), k), reduced(vis.height(), k)), k, [vis.x0, vis.y0]);
    Ok(Duration::from_secs_f64(((crate::gpu_canvas::now_ms() - t0) / 1000.0).max(0.0)))
}

/// The factor the preview is averaged down by at `zoom` (screen px per document px): at least one
/// texture pixel per screen pixel; the display's linear filter does the rest.
pub(crate) fn preview_factor(zoom: f64) -> u32 {
    if zoom.is_finite() && zoom > 0.0 { (1.0 / zoom + 1e-3).floor().clamp(1.0, 4096.0) as u32 } else { 1 }
}

impl PcGallerySource {
    /// What the preview renders for `effects`: OK's params, with a stored relative texture path followed from the
    /// document's path, as the layer's re-render follows it. While the automation policy refuses the stack's texture
    /// files ([`judge_previews`]) they are left out, so the preview reads none and shows the built-in textures.
    pub(crate) fn preview_params(&self, effects: &[EffectLayer]) -> Value {
        let mut params = self.command_params(effects);
        let refused = self.textures_refused.load(Ordering::Acquire);
        for e in params.get_mut("effects").and_then(Value::as_array_mut).into_iter().flatten() {
            let slot = if e.get("params").is_some_and(Value::is_object) { &mut e["params"] } else { e };
            if refused {
                if let Some(settings) = slot.as_object_mut() {
                    settings.remove(TEXTURE_FILE);
                }
                continue;
            }
            if let Some(path) = slot.get(TEXTURE_FILE).and_then(Value::as_str)
                && let Ok(file) = photocraft_engine::gallery_cmds::texture_in(path, self.document_path.as_deref())
            {
                slot[TEXTURE_FILE] = json!(file);
            }
        }
        params
    }
}

impl FilterGallerySource for PcGallerySource {
    fn catalog(&self) -> &dyn FilterCatalog {
        &self.catalog
    }

    fn preview(&self) -> &dyn RasterSource {
        &self.preview
    }

    fn render(&self, effects: &[EffectLayer], visible: PixelRect, zoom: f64) -> Job<PreviewDone, String> {
        let vis = Rect::new(visible.x0, visible.y0, visible.x1, visible.y1).intersect(&self.canvas);
        if vis.is_empty() {
            return Job::new(|_, _| Ok(PreviewDone::new(Duration::ZERO)));
        }
        let k = preview_factor(zoom);
        let params = self.preview_params(effects);
        let (src, canvas, picture) = (self.src.clone(), self.canvas, self.preview.clone());
        Job::new(move |progress, cancel| {
            let cancelled = || cancel.is_cancelled();
            let report = |fraction: f32| progress.report(fraction);
            let ctl = Interrupt::new(&cancelled, &report);
            paint_preview(&src, canvas, &params, vis, k, &picture, &ctl).map(PreviewDone::new)
        })
    }

    fn thumb_source(&self) -> &dyn ThumbSource<GalleryThumb> {
        self
    }
}

impl ThumbSource<GalleryThumb> for PcGallerySource {
    /// All filters use the same immutable source, and each filter has its own cache key.
    fn revision(&self, _key: &GalleryThumb, _request: &ThumbRequest) -> Revision {
        self.thumb_revision
    }

    fn render(&self, key: &GalleryThumb, _request: &ThumbRequest) -> ThumbRender {
        let p = json!({
            "effects": [{"filter": key.filter}],
            "foreground": [0.0, 0.0, 0.0, 1.0],
            "background": [1.0, 1.0, 1.0, 1.0],
        });
        let out = render(&self.thumb_src, &p);
        ThumbRender::Ready(image(&out, THUMB[0], THUMB[1]))
    }
}

/// An original mountain lake with flat shapes, soft gradients and sharp edges for the filters.
fn thumbnail_sample() -> Surface {
    let [w, h] = THUMB.map(|side| side as i32);
    let mut pixels = Vec::with_capacity(THUMB[0] * THUMB[1] * 4);
    for y in 0..h {
        for x in 0..w {
            let ridge = (12 + (x - 22).abs() / 2).min(19 + (x - 58).abs() / 3);
            let rgb = if y >= 37 {
                let water = (h - y) as f32 / (h - 37) as f32;
                [0.06 + 0.14 * water, 0.24 + 0.25 * water, 0.32 + 0.26 * water]
            } else if y >= ridge {
                if y < ridge + 5 { [0.84, 0.89, 0.94] } else { [0.17, 0.31, 0.27] }
            } else if (x - 58).pow(2) + (y - 11).pow(2) <= 36 {
                [0.98, 0.65, 0.17]
            } else {
                let sky = y as f32 / 37.0;
                [0.12 + 0.48 * sky, 0.32 + 0.37 * sky, 0.66 + 0.19 * sky]
            };
            pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 1.0]);
        }
    }
    let mut sample = Surface::new(photocraft_color::PixelFormat::RGBA8);
    sample.write_region(Rect::new(0, 0, w, h), &pixels);
    sample
}

/// What the app keeps of the open Filter Gallery: the dialog's id and what OK needs to run.
pub(crate) struct GalleryApp {
    id: DialogId,
    document: DocId,
    layer: LayerId,
    /// Editing smart filter `index` of the layer: OK updates it instead of adding a filter.
    smart_filter: Option<usize>,
    source: Arc<PcGallerySource>,
    /// The open Load Texture file dialog and the effect layer that asked for it.
    texture_pick: Option<(PickId, craft::imaging::ui::filter_gallery::LayerId)>,
}

/// The open gallery's fields for automation, with the document, layer and smart filter it edits.
pub(crate) fn describe(app: &PhotocraftApp) -> Option<Value> {
    let g = app.gallery.as_ref()?;
    let mut v: Value = crate::distort_ui::workspace_fields(app, KEY).unwrap_or_else(|| json!({}));
    strip_key(&mut v, TEXTURE_FOR);
    if let Some(o) = v.as_object_mut() {
        o.insert("document".into(), json!(g.document.0));
        o.insert("layer".into(), json!(g.layer.0));
        o.insert("smartFilter".into(), json!(g.smart_filter));
    }
    Some(v)
}

/// Whether automation is driving this request (its input, or the gate a control request installs for its length): then
/// the window looks at no texture file on its own (rule 18). Installed agent services alone don't count, so a person
/// using the window by hand is told about a file that is gone.
fn automation_gated(app: &PhotocraftApp) -> bool {
    app.automation_input || app.session.authorize.is_some()
}

/// Asks the automation gates, the session's and the services', whether `file` may be read as a texture of the gallery's
/// stack, as one effect of a stack as OK would run it (rule 18). The file is not looked at.
fn gates_refuse(app: &PhotocraftApp, file: &str) -> Result<(), String> {
    let effects = json!({"effects": [{"filter": GalleryFilter::Texturizer.key(), TEXTURE_FILE: file}]});
    if let Some(gate) = app.session.authorize.or(app.services.automation_authorize) {
        gate(KEY, &effects).map_err(|e| e.to_string())?;
    }
    if let Some(judge) = app.services.automation_command.as_ref() {
        judge(KEY, &effects).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Asks the automation policy whether the gallery's preview may read the texture files of its stack, as the filter and
/// adjustment previews ask it for their files ([`crate::automation_preview::refusal`]): the preview is what
/// `ui.screenshot` captures, so a file the policy refuses must not be decoded for it. The preview job has no app, so
/// the answer is a flag on the source, which renders with the built-in textures while it is set. It is renewed when the
/// window opens and at the end of [`take`], which runs after every pass and every automation edit, so before the next
/// preview job starts. The stack is judged as OK would run it ([`PcGallerySource::command_params`]); one that names no
/// file is judged with a placeholder file: an Undo or Redo in the window can bring a file back inside a pass, which
/// previews before this runs again, so the flag says whether the policy refuses texture files for this dialog at all.
pub(crate) fn judge_previews(app: &PhotocraftApp) {
    judge(app, false);
}

/// [`judge_previews`] at the start of a pass that carries synthetic input. That input can change the stack (an Undo)
/// and preview it in the same pass, before its reach can be seen, so the policy is asked for the dialog whatever the
/// input touches; [`take`] then renews the flag with the reach known, so a dialog the input left alone previews as
/// before.
pub(crate) fn judge_injected_pass(app: &PhotocraftApp) {
    if app.automation_input {
        judge(app, true);
    }
}

/// Sets the source's flag from the policy's answer for the open gallery; `whole_dialog` asks it for the dialog whatever
/// touched it.
fn judge(app: &PhotocraftApp, whole_dialog: bool) {
    let Some(g) = app.gallery.as_ref() else { return };
    let Some(hosted) = app.framework.dialogs.get_by_id::<Hosted>(g.id) else { return };
    let mut params = g.source.command_params(&hosted.workspace().session().effects);
    let names_a_file = |params: &Value| {
        let files = params.get("effects").and_then(Value::as_array).into_iter().flatten();
        files.filter_map(|e| e.get("params")?.get(TEXTURE_FILE)?.as_str()).any(|file| !file.is_empty())
    };
    if !names_a_file(&params)
        && let Some(settings) = params.pointer_mut("/effects/0/params").and_then(Value::as_object_mut)
    {
        settings.insert(TEXTURE_FILE.into(), json!("texture.psd"));
    }
    let refused = if whole_dialog {
        crate::automation_preview::policy_refusal(app, g.id, KEY, &params)
    } else {
        crate::automation_preview::refusal(app, g.id, KEY, &params)
    };
    g.source.textures_refused.store(refused.is_some(), Ordering::Release);
}

/// Judges each texture file an automation request on the open gallery names, before the window or its preview reads
/// it. Every automation gate is asked first, with the file as one effect of a stack as OK would run it (rule 18); a
/// file that passes is then checked as OK would find it, from the document's path, so a file the preview could not
/// show is refused here rather than after the window closed.
pub(crate) fn check_texture_request(app: &PhotocraftApp, request: &Value) -> Result<(), String> {
    fn texture_files<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v {
            Value::Object(map) => {
                out.extend(map.get(TEXTURE_FILE).and_then(Value::as_str).filter(|path| !path.is_empty()));
                map.values().for_each(|v| texture_files(v, out));
            }
            Value::Array(items) => items.iter().for_each(|v| texture_files(v, out)),
            _ => {}
        }
    }
    let mut files = Vec::new();
    texture_files(request, &mut files);
    let document = app.gallery.as_ref().and_then(|g| g.source.document_path.clone());
    // A file the window already holds (a reopened smart filter's, sent back unchanged) is not judged again: the smart
    // filter keeps it by design, and its re-render falls back.
    let held: Vec<String> = app
        .gallery
        .as_ref()
        .and_then(|g| app.framework.dialogs.get_by_id::<Hosted>(g.id))
        .map(|h| h.workspace().session().effects.iter().map(|e| field_text(&e.fields, TEXTURE_FILE).to_owned()).collect())
        .unwrap_or_default();
    for file in files {
        gates_refuse(app, file)?;
        if !held.iter().any(|h| h == file) {
            photocraft_engine::gallery_cmds::check_texture(file, document.as_deref())?;
        }
    }
    Ok(())
}

/// `v` without `key` at any depth: the window's own fields stay out of what automation reads.
fn strip_key(v: &mut Value, key: &str) {
    match v {
        Value::Object(map) => {
            map.remove(key);
            map.values_mut().for_each(|v| strip_key(v, key));
        }
        Value::Array(items) => items.iter_mut().for_each(|v| strip_key(v, key)),
        _ => {}
    }
}

/// Acts on what the gallery reported this frame: opens the colour picker for a swatch, hands the
/// picked colour back, and runs OK's stack. Takes only what is queued now, so a second pass in a
/// frame finds nothing left to repeat.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(id) = app.gallery.as_ref().map(|g| g.id) else { return };

    let events = app.framework.dialogs.get_mut_by_id::<Hosted>(id).map(|h| h.take_events()).unwrap_or_default();
    for event in events {
        if let FilterGalleryEvent::PickColor(request) = event {
            crate::color_picker_ui::open_for_request(app, id, request);
        }
    }
    if let Some((key, color)) = crate::color_picker_ui::answer_for(app, id)
        && let Some(h) = app.framework.dialogs.get_mut_by_id::<Hosted>(id)
    {
        h.workspace_mut().set_color(&key, color);
    }
    take_texture(app, ctx, id);
    judge_previews(app);
    let Some(result) = app.framework.dialogs.take_by_id::<Hosted>(id) else { return };
    let Some(mut g) = app.gallery.take() else { return };
    if let Some((ticket, _)) = g.texture_pick.take() {
        app.framework.host().files().forget(ticket);
    }
    // OK's run below still uses the textures the preview read; the cache is emptied after it.
    run_result(app, &g, result);
    photocraft_engine::gallery_cmds::forget_textures();
}

/// Runs what the closed gallery's OK asked for.
fn run_result(app: &mut PhotocraftApp, g: &GalleryApp, result: DialogResult<FilterGallerySession>) {
    let DialogResult::Ok(session) = result else { return };
    if !session.effects.iter().any(|e| e.visible) {
        return;
    }
    let params = g.source.command_params(&session.effects);
    let run = if let Some(index) = g.smart_filter {
        app.run("layer.smartFilter.setParams", json!({"layer": g.layer.0, "index": index, "params": params}))
    } else {
        let mut p = params;
        p["layer"] = json!(g.layer.0);
        app.run("filter.filterGallery", p)
    };
    if let Err(e) = run {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// Load Texture… (#30066): opens the file dialog the menu entry asked for, for the selected effect layer, and takes its
/// answer. A file the engine cannot use gives a message and leaves the texture as it was; Cancel changes nothing.
fn take_texture(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId) {
    let asked = ctx.data_mut(|data| data.remove_temp::<bool>(load_request_id())).unwrap_or(false);
    if asked && app.gallery.as_ref().is_some_and(|g| g.texture_pick.is_none()) {
        let layer = app.framework.dialogs.get_by_id::<Hosted>(id).and_then(|h| {
            let workspace = h.workspace();
            workspace.session().effects.get(workspace.selected()).map(|effect| effect.id)
        });
        if let Some(layer) = layer {
            let pick = PickRequest::open("gallery-texture").title(tl!("Load Texture").to_string()).filter(tl!("Photoshop (*.PSD)").to_string(), &["psd"]);
            let ticket = app.framework.host().files().pick(pick);
            if let Some(g) = app.gallery.as_mut() {
                g.texture_pick = Some((ticket, layer));
            }
        }
    }
    let Some((ticket, layer)) = app.gallery.as_ref().and_then(|g| g.texture_pick) else { return };
    let Some(picked) = app.framework.host().files().take_answer(ticket) else { return };
    if let Some(g) = app.gallery.as_mut() {
        g.texture_pick = None;
    }
    let path = match picked {
        Picked::Paths(_) | Picked::Saved { .. } => picked.first_path(),
        Picked::Failed(why) => {
            crate::notices::error(app, why);
            return;
        }
        _ => None,
    };
    let Some(path) = path else { return };
    let path = path.to_string_lossy().into_owned();
    // The layer that asked may be gone or hold another filter by now: then the file has nowhere to go.
    let Some(h) = app.framework.dialogs.get_by_id::<Hosted>(id) else { return };
    let Some(effect) = h.workspace().session().effects.iter().find(|effect| effect.id == layer) else { return };
    if !GalleryFilter::from_key(&effect.filter).is_some_and(photocraft_engine::gallery_cmds::has_texture_file) {
        return;
    }
    let list = effect.fields.get("texture").cloned();
    // The header is judged at once; the file is decoded by the preview's job, not in this frame.
    if let Err(why) = photocraft_engine::gallery_cmds::check_texture(&path, None) {
        crate::notices::error(app, crate::i18n::fmt(tl!("Could not load the texture: {why}"), &[("why", &why)]));
        return;
    }
    let Some(h) = app.framework.dialogs.get_mut_by_id::<Hosted>(id) else { return };
    let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut entries = vec![(TEXTURE_FILE.to_owned(), FieldValue::Text(path))];
    entries.extend(list.map(|list| (TEXTURE_FOR.to_owned(), list)));
    h.workspace_mut().set_layer_fields(layer, entries);
    announce(ctx, crate::i18n::fmt(tl!("Texture loaded: {name}"), &[("name", &name)]), Politeness::Polite);
}

/// A nearest-neighbour copy of `r` of `surf`, every `k`-th pixel, placed at the origin.
#[cfg(test)]
fn sample(surf: &Surface, r: Rect, k: u32) -> Surface {
    let k = k.max(1) as i32;
    let (w, h) = ((r.width() as i32 + k - 1) / k, (r.height() as i32 + k - 1) / k);
    let mut out = Surface::new(surf.format());
    if w <= 0 || h <= 0 {
        return out;
    }
    let n = surf.channels();
    let mut data = Vec::with_capacity((w * h) as usize * n);
    for j in 0..h {
        let y = r.y0 + j * k;
        let row = surf.read_region(Rect::new(r.x0, y, r.x1, y + 1));
        for i in 0..w {
            let o = (i * k) as usize * n;
            data.extend_from_slice(&row[o..o + n]);
        }
    }
    out.write_region(Rect::new(0, 0, w, h), &data);
    out
}

/// Runs a stack on a small surface (the thumbnails).
fn render(src: &Surface, params: &Value) -> Surface {
    let effects = photocraft_engine::gallery_cmds::effects_from_json(params).unwrap_or_default();
    let b = src.content_bounds().union(&Rect::new(0, 0, 1, 1));
    let b = Rect::new(0, 0, b.x1, b.y1);
    let mut out = photocraft_algo::apply_in(src, &FilterParams::FilterGallery { effects }, b, b, None, b);
    if let Ok(Some(colors)) = photocraft_engine::color_channels::explicit(params, src.format().mode.color_channels())
        && photocraft_engine::color_channels::restrict_surface(src, &mut out, colors).is_err()
    {
        return src.clone();
    }
    out
}

/// The preview of `vis` at 1/`k` (#2502): the stack runs at full resolution exactly as OK runs it
/// (same bounds, same canvas-edge handling, textures and noise seeded by document position), so
/// the pixels equal the same crop of the applied result; then `k`×`k` blocks are averaged.
/// `None` when cancelled.
fn preview_pixels(src: &Surface, canvas: Rect, params: &Value, vis: Rect, k: u32, ctl: &Interrupt) -> Option<Surface> {
    let mut effects = photocraft_engine::gallery_cmds::effects_from_json(params).unwrap_or_default();
    photocraft_engine::gallery_cmds::with_textures(&mut effects, None);
    let fp = FilterParams::FilterGallery { effects };
    let mut content = src.content_bounds();
    // The command filters a mask or channel over the whole canvas, also where nothing is stored.
    if photocraft_engine::channel_cmds::gray_target(params).is_some() {
        content = content.union(&canvas);
    }
    let area = photocraft_algo::output_area(&fp, content, canvas, None).intersect(&vis);
    let mut full = if area.is_empty() { src.clone() } else { photocraft_algo::apply_in_with(src, &fp, area, canvas, None, canvas.union(&content), ctl)? };
    if let Some(colors) = photocraft_engine::color_channels::explicit(params, src.format().mode.color_channels()).ok()? {
        photocraft_engine::color_channels::restrict_region(src, &mut full, colors, area).ok()?;
    }
    Some(reduce(&full, vis, k))
}

/// `r` of `surf` scaled down by `k`, each pixel the average of a `k`×`k` block (colour weighted by
/// alpha), placed at the origin.
pub(crate) fn reduce(surf: &Surface, r: Rect, k: u32) -> Surface {
    let k = k.clamp(1, 1 << 16) as usize;
    let (bw, bh) = (r.width() as usize, r.height() as usize);
    let (w, h) = (bw.div_ceil(k), bh.div_ceil(k));
    let mut out = Surface::new(surf.format());
    if w == 0 || h == 0 {
        return out;
    }
    let n = surf.channels().max(1);
    let alpha = surf.format().alpha;
    let colours = if alpha { n - 1 } else { n };
    // One output row from a band of `k` source rows.
    let row = |j: usize, out: &mut [f32]| {
        let y0 = r.y0.saturating_add((j * k) as i32);
        let band = surf.read_region(Rect::new(r.x0, y0, r.x1, y0.saturating_add(k as i32).min(r.y1)));
        let mut acc = vec![0.0f64; w * n];
        let mut count = vec![0u32; w];
        for (i, px) in band.chunks_exact(n).enumerate() {
            let x = (i % bw) / k;
            let (Some(sum), Some(c)) = (acc.get_mut(x * n..x * n + n), count.get_mut(x)) else { continue };
            let a = if alpha { px[n - 1] as f64 } else { 1.0 };
            for (s, v) in sum.iter_mut().zip(&px[..colours]) {
                *s += *v as f64 * a;
            }
            if alpha {
                sum[n - 1] += a;
            }
            *c += 1;
        }
        for ((sum, c), o) in acc.chunks_exact(n).zip(&count).zip(out.chunks_exact_mut(n)) {
            let a = if alpha { sum[n - 1] } else { *c as f64 };
            for (o, v) in o.iter_mut().zip(&sum[..colours]) {
                *o = if a > 0.0 { (v / a) as f32 } else { 0.0 };
            }
            if alpha {
                o[n - 1] = (a / (*c).max(1) as f64) as f32;
            }
        }
    };
    let mut data = vec![0.0f32; w * h * n];
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        data.par_chunks_mut(w * n).enumerate().for_each(|(j, out)| row(j, out));
    }
    #[cfg(target_arch = "wasm32")]
    for (j, out) in data.chunks_mut(w * n).enumerate() {
        row(j, out);
    }
    out.write_region(Rect::new(0, 0, w as i32, h as i32), &data);
    out
}

/// A length of `n` document pixels reduced by `k` (partial blocks count).
fn reduced(n: u32, k: u32) -> usize {
    (n as usize).div_ceil(k.max(1) as usize)
}

/// The top-left `w` × `h` pixels of `surf` as a display image (also the Wide Angle preview's).
pub(crate) fn image(surf: &Surface, w: usize, h: usize) -> egui::ColorImage {
    let mut px = vec![[0u8; 4]; w * h];
    for y in 0..h {
        surf.read_rgba8_into(Rect::new(0, y as i32, w as i32, y as i32 + 1), &mut px[y * w..(y + 1) * w]);
    }
    let alpha = surf.format().alpha;
    egui::ColorImage::new([w, h], px.iter().map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], if alpha { p[3] } else { 255 })).collect())
}

/// The effect layers of a `filter.filterGallery` params object: unknown filters are skipped and
/// every effect starts from its filter's defaults under the recorded values.
fn effects_from(p: &Value, catalog: &PcCatalog) -> Vec<EffectLayer> {
    let mut effects = p.get("effects").cloned().unwrap_or(Value::Null);
    map_glow_colors(&mut effects, egui::ecolor::gamma_from_linear);
    effects
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let mut e = e.clone();
            e.as_object_mut()?.entry("visible").or_insert(Value::Bool(true));
            let mut layer = serde_json::from_value::<EffectLayer>(e).ok()?;
            let filter = catalog.filter(&layer.filter)?;
            let mut fields = filter.defaults();
            for (k, v) in layer.fields.iter() {
                fields.set(k, v.clone());
            }
            // A recorded texture file stays until another texture is picked in the list. A Texture recorded as an index is
            // read as its name first, so the list showing it as a name does not count as another pick.
            if !field_text(&fields, TEXTURE_FILE).is_empty()
                && let Some(list) = fields.get("texture").cloned()
            {
                let list = texture_name(&layer.filter, &list).map_or(list, FieldValue::Text);
                fields.set("texture", list.clone());
                fields.set(TEXTURE_FOR, list);
            }
            layer.fields = fields;
            Some(layer)
        })
        .collect()
}

/// The Texture list's choice name for `value`, a recorded index into `filter`'s list; `None` for a name or another value.
fn texture_name(filter: &str, value: &FieldValue) -> Option<String> {
    let index = match value {
        FieldValue::Int(n) => u64::try_from(*n).ok()?,
        FieldValue::Number(n) if n.is_finite() && *n >= 0.0 => *n as u64,
        FieldValue::Json(Value::Number(n)) => n.as_u64()?,
        _ => return None,
    };
    let f = GalleryFilter::from_key(filter)?;
    let names = f.params().into_iter().find_map(|p| match (p.key, p.kind) {
        ("texture", photocraft_algo::GalleryParamKind::Choice(names)) => Some(names),
        _ => None,
    })?;
    // Past the list it is the last name, as the engine clamps it.
    let i = usize::try_from(index).ok()?.min(names.len().checked_sub(1)?);
    names.get(i).map(|name| (*name).to_owned())
}

/// Applies `convert` to the red, green and blue of every effect's `glowColor`. The command records it as
/// linear RGB; the dialog's swatch row holds encoded sRGB.
fn map_glow_colors(effects: &mut Value, convert: fn(f32) -> f32) {
    let colors = effects.as_array_mut().into_iter().flatten().filter_map(|e| e.get_mut("params")?.get_mut("glowColor")?.as_array_mut());
    for color in colors {
        for channel in color.iter_mut().take(3) {
            if let Some(v) = channel.as_f64() {
                *channel = json!(f64::from(convert(v as f32)));
            }
        }
    }
}

/// A recorded `[r, g, b, a]` colour param.
fn colour_param(p: &Value, key: &str) -> Option<[f32; 4]> {
    let a = p.get(key)?.as_array()?;
    let c = |j: usize, d: f32| a.get(j).and_then(Value::as_f64).map_or(Some(d), |v| Some(v as f32).filter(|v| v.is_finite()));
    Some([c(0, 0.0)?, c(1, 0.0)?, c(2, 0.0)?, c(3, 1.0)?])
}

/// Opens the dialog on the active layer, or on the targeted mask or channel where that layer has no
/// pixels, starting from the last gallery stack used. A document the
/// command refuses (its colour mode or bit depth) opens nothing, as OK would be refused there; a
/// targeted mask or colour channel passes, as the engine allows it.
pub fn open(app: &mut PhotocraftApp) -> Result<(), String> {
    let params = photocraft_engine::channel_cmds::inject_target(&app.session, KEY, app.with_mask_target(KEY, Value::Null));
    if let Some(why) = app.session.disabled_reason_with(KEY, &params) {
        return Err(why);
    }
    // A layer without pixels, such as an adjustment layer: its targeted mask or channel is what OK edits (#30210).
    let active = app.session.active().and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id)));
    let has_pixels = active.is_some_and(|l| matches!(l.content, LayerContent::Raster(_) | LayerContent::Smart(_)));
    let (layer, src, target) = if has_pixels {
        crate::distort_ui::active_filter_target(app)?
    } else {
        let (layer, src, target) = crate::distort_ui::dialog_source(app, KEY)?;
        (layer, src.clone(), target)
    };
    let last = app.session.journal.iter().rev().find(|(id, _)| id == KEY).map(|(_, p)| p.clone());
    let mut effects = last.as_ref().map(|p| effects_from(p, &PcCatalog)).unwrap_or_default();
    // A new run refuses a file it can't use, so the last stack starts with the list's texture in its place, as the
    // notice below says. Under an automation gate no file is looked at, but each one the gates refuse goes too: OK
    // would be refused for it after the window closed.
    let gated = automation_gated(app);
    let document = app.session.active().and_then(|st| st.link_path().map(PathBuf::from));
    for effect in &mut effects {
        let file = field_text(&effect.fields, TEXTURE_FILE).to_owned();
        if file.is_empty() {
            continue;
        }
        let unusable =
            if gated { gates_refuse(app, &file).is_err() } else { photocraft_engine::gallery_cmds::check_texture(&file, document.as_deref()).is_err() };
        if unusable {
            effect.fields.set(TEXTURE_FILE, "");
            effect.fields.remove(TEXTURE_FOR);
        }
    }
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    open_on(app, layer, src, target, effects, [fg, bg], None)?;
    if let Some(p) = &last {
        texture_notice(app, p);
    }
    Ok(())
}

/// Re-opens Filter Gallery smart filter `index` of smart object `layer` with its recorded stack,
/// previewing on the pixels below it; OK updates that filter (`layer.smartFilter.setParams`).
pub fn open_smart_filter(app: &mut PhotocraftApp, layer: LayerId, index: usize) -> Result<(), String> {
    let st = app.session.active().ok_or("no document")?;
    let Some(photocraft_doc::LayerContent::Smart(sm)) = st.doc.layer(layer).map(|l| &l.content) else {
        return Err("the layer is not a smart object".into());
    };
    let filter = sm.smart_filters.get(index).ok_or("no such smart filter")?;
    if filter.command != KEY {
        return Err("the smart filter is not a Filter Gallery filter".into());
    }
    let p = filter.params.clone();
    let src = photocraft_engine::smart_cmds::render_below_filter(&st.doc, sm, index)
        .map_err(|e| e.to_string())?
        .ok_or("the smart object's contents are unavailable (missing linked file?)")?;
    let fg = colour_param(&p, "foreground").unwrap_or(app.session.tools.foreground);
    let bg = colour_param(&p, "background").unwrap_or(app.session.tools.background);
    open_on(app, layer, src, json!("pixels"), effects_from(&p, &PcCatalog), [fg, bg], Some(index))?;
    texture_notice(app, &p);
    Ok(())
}

/// Tells the user which texture files of the stack `p` can no longer be used (#30066): the preview shows the list's
/// built-in texture, as the layer does. Hidden effects count too, as one shown later falls back the same way; the path is
/// followed as the re-render follows it. Under an automation gate no file is looked at.
fn texture_notice(app: &mut PhotocraftApp, p: &Value) {
    if automation_gated(app) {
        return;
    }
    let document = app.session.active().and_then(|st| st.link_path().map(PathBuf::from));
    let missing: Vec<String> = p
        .get("effects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| e.get("params").filter(|v| v.is_object()).unwrap_or(e).get(TEXTURE_FILE)?.as_str().filter(|f| !f.is_empty()).map(str::to_owned))
        .filter_map(|file| photocraft_engine::gallery_cmds::check_texture(&file, document.as_deref()).err())
        .map(|why| crate::i18n::fmt(tl!("{why}; the built-in texture is used"), &[("why", &why)]))
        .collect();
    crate::notices::io_warnings(app, tl!("Filter Gallery"), &missing);
}

fn open_on(
    app: &mut PhotocraftApp,
    layer: LayerId,
    src: Surface,
    target: Value,
    effects: Vec<EffectLayer>,
    colours: [[f32; 4]; 2],
    smart_filter: Option<usize>,
) -> Result<(), String> {
    let st = app.session.active().ok_or("no document")?;
    let canvas = st.doc.bounds();
    let document = st.doc.id;
    let layer_name = st.doc.layer(layer).map(|l| l.name.clone()).unwrap_or_default();
    let mut session = FilterGallerySession::new(GalleryFilter::ColoredPencil.key(), &PcCatalog);
    if !effects.is_empty() {
        session.effects = effects;
    }
    let size = PixelSize::new(canvas.width().max(1), canvas.height().max(1));
    let thumb_revision = Revision::new(app.texture_serials.mint());
    let document_path = st.link_path().map(PathBuf::from);
    let source = Arc::new(PcGallerySource::new(src, canvas, target, colours, thumb_revision, document_path));
    let workspace = FilterGalleryWorkspace::new(FilterGalleryOpen::new(size, layer_name, session));

    let shared: Arc<dyn FilterGallerySource> = source.clone();
    let id = app.framework.dialogs.open(HostedWorkspace::new(workspace, shared));
    // A gallery opened over another one leaves no file dialog waiting for the old one.
    if let Some((ticket, _)) = app.gallery.as_mut().and_then(|g| g.texture_pick.take()) {
        app.framework.host().files().forget(ticket);
    }
    app.gallery = Some(GalleryApp { id, document, layer, smart_filter, source, texture_pick: None });
    // Before the first preview job starts: a stored texture file the policy refuses is not read for it.
    judge_previews(app);
    Ok(())
}

#[cfg(test)]
#[path = "filter_gallery_entry_order_tests.rs"]
mod filter_gallery_entry_order_tests;
#[cfg(test)]
#[path = "filter_gallery_labels_tests.rs"]
mod filter_gallery_labels_tests;
#[cfg(test)]
#[path = "filter_gallery_load_texture_tests.rs"]
mod filter_gallery_load_texture_tests;
#[cfg(test)]
mod tests;
