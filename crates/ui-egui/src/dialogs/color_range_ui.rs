//! Select › Color Range… on the framework's `HostedColorRange`.
//!
//! The dialog, its sampling and its Selection / Image views are the framework's. This module is the
//! app side: it opens the dialog, maps its value to the `select.colorRange` parameters, builds the
//! preview pictures from a small proxy of the document, and runs the command at OK.
//!
//! The preview and OK run the same engine command, so the GUI, MCP and scripts select identically;
//! the preview compares a small proxy against samples from the original document; OK selects at
//! full resolution (one history step). Reduced previews approximate fine detail and effects.
//! Cancel never touches the document, so the previous selection stays as it was.

use photocraft_engine::color_cmds::ColorExt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft::behavior::PixelSize;
use craft::imaging::selection::PreviewMode;
use craft::imaging::trace::{MaskRect, MaskSource};
use craft::imaging::ui::color_range::{ColorRangeSelect, ColorRangeValue, HostedColorRange};
use craft::ui::canvas::{PixelRect, RasterSource};
use craft::ui::dialog::{DialogId, DialogResult};
use craft::ui::primitives::Revision;
use egui::Color32;
use photocraft_doc::{DocId, Document};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;

/// A rendered preview picture the framework dialog shows as a raster: one fixed image per revision.
pub struct SharedPicture {
    image: egui::ColorImage,
    revision: Revision,
}

impl SharedPicture {
    /// A picture of `image`; `revision` changes whenever the pixels do.
    pub fn new(image: egui::ColorImage, revision: u64) -> Self {
        Self { image, revision: Revision::new(revision) }
    }
}

impl RasterSource for SharedPicture {
    fn size(&self) -> PixelSize {
        PixelSize::new(self.image.size[0] as u32, self.image.size[1] as u32)
    }

    fn revision(&self) -> Revision {
        self.revision
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        (since == self.revision).then(PixelRect::default)
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut egui::ColorImage) {
        let [w, h] = self.image.size;
        let factor = factor.max(1) as i32;
        let columns = out.size[0].max(1);
        for (i, pixel) in out.pixels.iter_mut().enumerate() {
            let x = region.x0 + (i % columns) as i32 * factor;
            let y = region.y0 + (i / columns) as i32 * factor;
            *pixel = if x < 0 || y < 0 || x as usize >= w || y as usize >= h { Color32::TRANSPARENT } else { self.image.pixels[y as usize * w + x as usize] };
        }
    }
}

/// The engine command the dialog drives.
pub const COMMAND: &str = "select.colorRange";

/// Longest side of the preview thumbnail, in points.
const PREVIEW: u32 = 200;
/// Canvas overlays are view state; keep their allocation bounded on very large documents.
const CANVAS_PREVIEW: u32 = 1024;

/// The proxy's coverage as a mask the framework's `SelectionOverlay` draws and traces.
pub struct ProxyMask {
    size: [u32; 2],
    revision: u64,
    coverage: Arc<[f32]>,
}

impl MaskSource for ProxyMask {
    fn size(&self) -> [u32; 2] {
        self.size
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn content_bounds(&self) -> MaskRect {
        MaskRect::of_size(self.size)
    }

    fn read_row(&self, y: i32, x0: i32, step: u32, out: &mut [f32]) {
        let [w, h] = self.size;
        for (i, value) in out.iter_mut().enumerate() {
            let x = x0 + i as i32 * step as i32;
            *value = if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 { 0.0 } else { self.coverage[y as usize * w as usize + x as usize] };
        }
    }
}

/// What the canvas shows over the document while the dialog is open: Selection Preview on the image.
pub struct SelectionPreview {
    /// The proxy's coverage.
    pub mask: Arc<ProxyMask>,
    /// The dialog's Selection Preview mode (never `None`: that shows nothing).
    pub mode: PreviewMode,
    /// Document pixels per proxy pixel.
    pub reduction: u32,
}

/// The last confirmed Color Range state for one application session: the scalar settings plus the
/// sampled colours, resolved to Lab D50 (never positions or source RGB), in click order. Session
/// only: a restart starts at the defaults again, and nothing here is saved.
#[derive(Clone)]
struct Remembered {
    value: ColorRangeValue,
    /// Added and subtracted Lab D50 colours, in the order they were picked.
    added: Vec<[f32; 3]>,
    subtracted: Vec<[f32; 3]>,
    order: Vec<bool>,
}

/// Where the last confirmed state lives for the rest of this app run: the app's own egui
/// context temp data (never saved), so a new app starts fresh and a dropped app's memory
/// dies with its context. The ids are fixed; the storage is per context.
fn remembered_id() -> egui::Id {
    egui::Id::unique("photocraft.color_range.remembered")
}

fn opening_id() -> egui::Id {
    egui::Id::unique("photocraft.color_range.opening")
}

fn remembered_of(app: &PhotocraftApp) -> Option<Remembered> {
    app.ctx().data(|d| d.get_temp::<Option<Remembered>>(remembered_id())).flatten()
}

fn opening_of(app: &PhotocraftApp) -> Option<Remembered> {
    app.ctx().data(|d| d.get_temp::<Option<Remembered>>(opening_id())).flatten()
}

fn store_remembered(app: &PhotocraftApp, remembered: Option<Remembered>) {
    app.ctx().data_mut(|d| {
        d.insert_temp(remembered_id(), remembered);
    });
}

fn store_opening(app: &PhotocraftApp, opening: Option<Remembered>) {
    app.ctx().data_mut(|d| {
        d.insert_temp(opening_id(), opening);
    });
}

/// Whether `select` is offered in a document of `mode`: the hue and skin-tone entries need colour.
fn select_offered(select: &ColorRangeSelect, mode: photocraft_doc::ColorMode) -> bool {
    !matches!(mode, photocraft_doc::ColorMode::Grayscale | photocraft_doc::ColorMode::Bitmap)
        || matches!(select, ColorRangeSelect::Sampled | ColorRangeSelect::Highlights | ColorRangeSelect::Midtones | ColorRangeSelect::Shadows | ColorRangeSelect::OutOfGamut)
}

/// The click order of a value's samples as booleans (`true` = added).
fn sample_order(value: &ColorRangeValue) -> Vec<bool> {
    value
        .samples
        .order()
        .map(|order| order.iter().map(|sign| matches!(sign, craft::imaging::ui::color_range::SampleSign::Add)).collect())
        .unwrap_or_else(|| std::iter::repeat_n(true, value.samples.add.len()).chain(std::iter::repeat_n(false, value.samples.subtract.len())).collect())
}

/// The Lab D50 colour at a sample point, through the composite profile the owning session
/// shows the document in, so an untagged document uses its working space exactly as
/// instant selection does (the free `composite_profile` would fall back to the mode default).
fn pixel_lab(profile: &Arc<craft::cms::Profile>, doc: &Document, point: [f64; 2]) -> Option<[f32; 3]> {
    let area = doc.bounds();
    let (x, y) = (point[0].floor() as i32, point[1].floor() as i32);
    if !area.contains(x, y) {
        return None;
    }
    let px = photocraft_compose::render(doc, photocraft_geom::Rect::from_xywh(x, y, 1, 1)).px.first().copied()?;
    let transform = craft::cms::cached(profile, craft::cms::Builtin::LabD50.profile(), craft::cms::TransformOptions::default()).ok()?;
    let mut out = [0.0f32; 3];
    let _ = transform.eval(&[px[0].clamp(0.0, 1.0), px[1].clamp(0.0, 1.0), px[2].clamp(0.0, 1.0)], &mut out);
    Some([out[0] * 100.0, out[1] * 255.0 - 128.0, out[2] * 255.0 - 128.0])
}

/// The remembered state an OK confirms: scalar settings plus, for sampled colours, the Lab
/// colours at the picked points in click order, on top of any remembered colours this opening
/// still carried. No sample at all keeps the foreground fallback: nothing is remembered.
fn capture(app: &PhotocraftApp, value: &ColorRangeValue, opening: Option<&Remembered>) -> Remembered {
    let mut stored = value.clone();
    stored.samples.clear();
    stored.localized = false;
    stored.range = 100.0;
    let mut added = Vec::new();
    let mut subtracted = Vec::new();
    let mut order = Vec::new();
    if value.samples.recorded_color_count() > 0 && let Some(opening) = opening {
        added = opening.added.clone();
        subtracted = opening.subtracted.clone();
        order = opening.order.clone();
    }
    if matches!(value.select, ColorRangeSelect::Sampled) {
        let mut iter_add = value.samples.add.iter();
        let mut iter_sub = value.samples.subtract.iter();
        if let Some(doc) = app.session.active().map(|st| st.doc.clone()) {
            let profile = app.session.color().composite_profile(&doc);
            for add in sample_order(value) {
                let colour = if add {
                    iter_add.next().and_then(|pt| pixel_lab(&profile, &doc, *pt)).map(|c| (true, c))
                } else {
                    iter_sub.next().and_then(|pt| pixel_lab(&profile, &doc, *pt)).map(|c| (false, c))
                };
                if let Some((add, c)) = colour {
                    if add { added.push(c) } else { subtracted.push(c) }
                    order.push(add);
                }
            }
        }
        if added.is_empty() && subtracted.is_empty() {
            order.clear();
        }
    }
    Remembered { value: stored, added, subtracted, order }
}

/// Open the dialog with Photoshop's defaults (the value's `Default`). `Err` without a document: the
/// dialog's sample points are clamped to the document's size.
pub fn open(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let label = crate::dialogs::filter_dialog::title_of(photocraft_engine::commands::find(COMMAND).map_or(tl!("Color Range…"), |c| c.label));
    let idx = app.session.active_index().ok_or("no document")?;
    let size = app.session.active().map(|st| [st.doc.size.width, st.doc.size.height]).ok_or("no document")?;
    app.color_range = None;
    let mode = app.session.active().map_or(photocraft_doc::ColorMode::Rgb, |st| st.doc.mode);
    let initial = remembered_of(app);
    let mut value = initial.as_ref().map_or_else(ColorRangeValue::default, |r| r.value.clone());
    if !select_offered(&value.select, mode) {
        value.select = ColorRangeSelect::Sampled;
    }
    value.samples.clear();
    value.localized = false;
    value.range = 100.0;
    value.samples.set_recorded_color_count(initial.as_ref().map_or(0, |r| r.added.len() + r.subtracted.len()));
    store_opening(app, initial.clone());
    let dialog = HostedColorRange::new(label, value, size).canvas(CanvasHost::primary(app, idx).canvas_id());
    Ok(app.framework.dialogs.open(dialog))
}

/// The engine's id of the value's Select entry (`"sampledColors"`, `"reds"`, …): the value's own serialization.
fn select_id(select: &ColorRangeSelect) -> String {
    serde_json::to_value(select).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "sampledColors".into())
}

/// The `select.colorRange` params for the dialog's value: only what the Select mode uses.
/// Pure: it sends no remembered colours. App paths use `params_with_opening` with the opening
/// state of the owning app.
pub fn params(value: &ColorRangeValue) -> Value {
    params_with_opening(value, None)
}

fn params_with_opening(value: &ColorRangeValue, opening: Option<&Remembered>) -> Value {
    let select = select_id(&value.select);
    let c = value.controls();
    let mut p = Map::new();
    p.insert("select".into(), json!(select));
    p.insert("invert".into(), json!(value.invert));
    if c.sampling {
        p.insert("fuzziness".into(), json!(value.fuzziness));
        let (add, sub) = (&value.samples.add, &value.samples.subtract);
        let picked = !add.is_empty() || !sub.is_empty();
        // Colours remembered from the last OK, still carried by this opening: the host owns them,
        // and the command applies them (signed, in order) before this opening's points.
        let opening = (value.samples.recorded_color_count() > 0).then_some(opening).flatten();
        if let Some(opening) = opening {
            if !opening.added.is_empty() {
                p.insert("addedLab".into(), json!(opening.added));
            }
            if !opening.subtracted.is_empty() {
                p.insert("subtractedLab".into(), json!(opening.subtracted));
            }
            let mut order: Vec<&str> = opening.order.iter().map(|add| if *add { "+" } else { "-" }).collect();
            order.extend(sample_order(value).iter().map(|add| if *add { "+" } else { "-" }));
            p.insert("order".into(), json!(order));
        }
        if !add.is_empty() {
            p.insert("points".into(), json!(add));
        }
        if !sub.is_empty() {
            p.insert("subtractPoints".into(), json!(sub));
            if opening.is_none() && let Some(order) = value.samples.order() {
                p.insert("order".into(), json!(order));
            }
        }
        // Localized clusters need a picked position; until then it is the plain colour range.
        if c.range && picked {
            p.insert("localized".into(), json!(true));
            p.insert("range".into(), json!(value.range));
        }
    } else if matches!(value.select, ColorRangeSelect::SkinTones) {
        p.insert("fuzziness".into(), json!(value.fuzziness));
    } else if c.tonal {
        p.insert("fuzziness".into(), json!(value.tone_fuzziness));
        let range = match value.select {
            ColorRangeSelect::Shadows => json!(value.shadows_level),
            ColorRangeSelect::Highlights => json!(value.highlights_level),
            _ => {
                let (lo, hi) = (value.midtones_low, value.midtones_high);
                json!([lo.min(hi), lo.max(hi)])
            }
        };
        p.insert("tonalRange".into(), range);
    }
    Value::Object(p)
}

/// What the canvas shows of the open Color Range dialog's Selection Preview, for the document area's version
/// (`region_versions::canvas`): the preview mode and the fields, which change with no command.
pub(crate) fn canvas_key(app: &PhotocraftApp) -> Option<(PreviewMode, String)> {
    let dialog = app.framework.dialogs.get::<HostedColorRange>()?;
    Some((dialog.preview_mode(), params_with_opening(dialog.value(), opening_of(app).as_ref()).to_string()))
}

/// Cached preview: the document proxy (per revision) and the pictures drawn from it.
pub struct Preview {
    doc: DocId,
    revision: u64,
    /// Proxy scale: proxy pixel = `k` document pixels.
    k: u32,
    proxy: Arc<Document>,
    /// The proxy's thumbnail, the dialog's Image view.
    image: Option<Arc<SharedPicture>>,
    /// Why the thumbnail couldn't be made.
    image_error: Option<String>,
    /// Hash of the params the mask picture shows.
    mask_key: u64,
    mask: Option<Arc<SharedPicture>>,
    /// Why the preview couldn't be drawn (shown in the dialog and logged, never silent: #145).
    error: Option<String>,
    canvas_proxy: Option<(u32, Arc<Document>)>,
    canvas_mask: Option<Arc<ProxyMask>>,
}

fn query_key(app: &PhotocraftApp, params: &Value) -> u64 {
    let mut key = std::collections::hash_map::DefaultHasher::new();
    params.to_string().hash(&mut key);
    let foreground = app.session.tools.foreground;
    foreground.map(f32::to_bits).hash(&mut key);
    // This runs several times per frame, including mere pointer motion. Debug-formatting a
    // ProofView serializes the whole ICC profile/LUT. Borrow the state and use the profile's
    // memoized content hash instead.
    let doc = app.session.active().map(|st| st.doc.id);
    let proof = doc.and_then(|id| app.session.color().proof_ref(id));
    proof.is_some().hash(&mut key);
    if let Some(proof) = proof {
        let setup = &proof.setup;
        (setup.profile.content_hash(), setup.intent, setup.bpc, setup.simulate_paper, setup.kind).hash(&mut key);
        (proof.enabled, proof.gamut_warning, proof.gamut_threshold.to_bits()).hash(&mut key);
    } else if params.get("select").and_then(Value::as_str) == Some("outOfGamut")
        && let Some(id) = doc
    {
        // Without a state the document is judged by the working CMYK, whose ICC file can be replaced or
        // become readable under the same setting. The profile is shared, not copied.
        app.session.color().proof(id).setup.profile.content_hash().hash(&mut key);
    }
    // Both fast paths judge colour in the space the session shows the document in (#14224): the
    // sampled-colour box runs through the document's profile, and so does the gamut mask, which for
    // an untagged RGB or Grayscale document is Color Settings' working space. Hash the setting
    // rather than the resolved profile, for the same reason as the proof setup above.
    let color = app.session.color();
    for mode in [photocraft_doc::ColorMode::Rgb, photocraft_doc::ColorMode::Grayscale] {
        color.working_space_spec(mode).hash(&mut key);
    }
    key.finish().max(1)
}

/// Keep the accelerated preview paths in sync with the engine's Color Range replacement.
/// The full-resolution engine handles other combine modes itself.
fn scope_preview(proxy: &Document, params: &Value, mask: &mut [f32]) {
    if matches!(params.get("mode").and_then(Value::as_str), Some("add" | "subtract" | "intersect")) {
        return;
    }
    if let Some(selection) = proxy.selection.as_ref() {
        let prior = photocraft_algo::selection::mask_from_surface(Some(selection), proxy.bounds());
        for (value, bound) in mask.iter_mut().zip(prior) {
            *value = value.min(bound);
        }
    }
}

/// The selection mask `params` would make, on the proxy: the engine command run on a scratch
/// session (Out Of Gamut uses the document's own proof setup).
fn proxy_mask(app: &PhotocraftApp, proxy: &Document, k: u32, params: &Value) -> Result<Vec<f32>, String> {
    let area = proxy.bounds();
    if params.get("select").and_then(Value::as_str).unwrap_or("sampledColors") == "sampledColors" {
        // Pick on the original document, not the thumbnail's nearest retained pixel. The
        // prepared Lab query is the same one the command uses at full resolution.
        let query = photocraft_engine::selection_cmds::ColorRangeSamples::new(&app.session, params).map_err(|e| e.to_string())?;
        // Like the command (and OK): `sampleAllLayers: false` judges the active layer's own
        // pixels, otherwise the composite.
        let all_layers = params.get("sampleAllLayers").and_then(Value::as_bool).unwrap_or(true);
        let layer = app.session.active().and_then(|d| d.active_layer).and_then(|id| proxy.layer(id)).and_then(|l| l.surface());
        let px = match (all_layers, layer) {
            (false, Some(surf)) => {
                let mut px = vec![[0.0f32; 4]; area.width() as usize * area.height() as usize];
                surf.read_rgba_into(area, &mut px);
                px
            }
            _ => photocraft_compose::render(proxy, area).into_px(),
        };
        let invert = params.get("invert").and_then(Value::as_bool).unwrap_or(false);
        let mut mask: Vec<f32> = query
            .coverage(&px, area.width() as usize, k as f32, [0.0, 0.0])
            .into_iter()
            .map(|v| {
                let v = if invert { 1.0 - v } else { v };
                // Match the command's GRAY8 mask rounding, before display interpolation.
                (v.clamp(0.0, 1.0) * 255.0 + 0.5).floor() / 255.0
            })
            .collect();
        scope_preview(proxy, params, &mut mask);
        return Ok(mask);
    }
    if params.get("select").and_then(Value::as_str) == Some("outOfGamut") {
        let pv = app.session.color().proof(proxy.id);
        let (m, _) = app.session.color().gamut_mask(proxy, &pv.setup, pv.gamut_threshold).map_err(|e| e.to_string())?;
        let invert = params.get("invert").and_then(Value::as_bool).unwrap_or(false);
        let mut mask: Vec<f32> = m.iter().map(|v| f32::from(*v) / 255.0).map(|v| if invert { 1.0 - v } else { v }).collect();
        scope_preview(proxy, params, &mut mask);
        return Ok(mask);
    }
    let mut p = params.clone();
    // Eyedropper points are in document pixels; the proxy is 1/k the size.
    let (w, h) = (f64::from(area.width().max(1)), f64::from(area.height().max(1)));
    if let Some(o) = p.as_object_mut() {
        for key in ["points", "subtractPoints"] {
            if let Some(Value::Array(a)) = o.get_mut(key) {
                for v in a.iter_mut() {
                    if let Some([x, y]) = v.as_array().map(Vec::as_slice).and_then(|s| match s {
                        [x, y] => Some([x.as_f64()?, y.as_f64()?]),
                        _ => None,
                    }) {
                        *v = json!([(x / f64::from(k)).floor().clamp(0.0, w - 1.0), (y / f64::from(k)).floor().clamp(0.0, h - 1.0)]);
                    }
                }
            }
        }
    }
    let mut s = photocraft_engine::Session::new();
    s.tools = app.session.tools.clone();
    // Preserve the proxy's pre-existing selection so preview and OK use the same scope.
    s.add_document(proxy.clone(), None);
    if let Some(id) = app.session.active().and_then(|d| d.active_layer) {
        let _ = s.select_layer(id);
    }
    s.execute(COMMAND, p).map_err(|e| e.to_string())?;
    let d = s.active().ok_or("no preview document")?;
    Ok(photocraft_algo::selection::mask_from_surface(d.doc.selection.as_ref(), area))
}

/// Record why the preview failed (logged once per new reason), or clear it. A thumbnail failure stays shown.
fn report(app: &mut PhotocraftApp, error: Option<String>) {
    let Some(p) = app.color_range.as_mut() else { return };
    let error = error.or_else(|| p.image_error.clone());
    if p.error != error {
        if let Some(e) = &error {
            log::warn!("Color Range preview: {e}");
        }
        p.error = error;
    }
}

/// The proxy's thumbnail as the dialog's Image view shows it.
fn thumbnail(app: &PhotocraftApp, proxy: &Document) -> Result<Arc<SharedPicture>, String> {
    let (w, h) = (proxy.size.width as usize, proxy.size.height as usize);
    let buf = photocraft_compose::thumbnail_buffer(proxy, proxy.size.width.max(proxy.size.height));
    let thumb = app.session.color().canvas_display(proxy).map_err(|e| e.to_string())?.to_rgba8(&buf);
    let size = [thumb.width as usize, thumb.height as usize];
    if size != [w, h] || thumb.pixels.len() != w * h * 4 {
        return Err(format!("the image thumbnail is {}×{}, expected {w}×{h}", thumb.width, thumb.height));
    }
    Ok(Arc::new(SharedPicture::new(egui::ColorImage::from_rgba_unmultiplied(size, &thumb.pixels), 1)))
}

/// Makes the cached proxy current for the active document and its revision. `None` without a document.
fn ensure_proxy(app: &mut PhotocraftApp) -> Option<()> {
    let (doc_id, revision, doc) = {
        let st = app.session.active()?;
        (st.doc.id, st.revision, st.doc.clone())
    };
    if matches!(&app.color_range, Some(p) if p.doc == doc_id && p.revision == revision) {
        return Some(());
    }
    let side = doc.size.width.max(doc.size.height).max(1);
    let k = side.div_ceil(PREVIEW).max(1);
    let proxy = Arc::new(crate::proxy::proxy_document(&doc, k));
    let (image, image_error) = match thumbnail(app, &proxy) {
        Ok(picture) => (Some(picture), None),
        Err(e) => {
            log::warn!("Color Range preview: {e}");
            (None, Some(e))
        }
    };
    app.color_range = Some(Preview {
        doc: doc_id,
        revision,
        k,
        proxy,
        image,
        error: image_error.clone(),
        image_error,
        mask_key: 0,
        mask: None,
        canvas_proxy: None,
        canvas_mask: None,
    });
    Some(())
}

/// Rebuilds the dialog's mask picture when `params` differ from the cached ones and hands the pictures to the dialog.
fn refresh(app: &mut PhotocraftApp, params: &Value) {
    if ensure_proxy(app).is_none() {
        return;
    }
    let key = query_key(app, params);
    let Some((proxy, k)) = app.color_range.as_ref().filter(|p| p.mask_key != key || p.mask.is_none()).map(|p| (p.proxy.clone(), p.k)) else { return };
    let (w, h) = (proxy.size.width as usize, proxy.size.height as usize);
    let mask = match proxy_mask(app, &proxy, k, params) {
        Ok(m) => {
            report(app, None);
            m
        }
        Err(e) => {
            report(app, Some(e));
            vec![0.0; w * h]
        }
    };
    if mask.len() != w * h {
        report(app, Some(format!("the selection preview has {} pixels, expected {}", mask.len(), w * h)));
        return;
    }
    let px: Vec<Color32> = mask.iter().map(|v| Color32::from_gray((v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)).collect();
    let picture = Arc::new(SharedPicture::new(egui::ColorImage::new([w, h], px), key));
    let Some(p) = app.color_range.as_mut() else { return };
    p.mask = Some(picture);
    p.mask_key = key;
    if let Some(dialog) = app.framework.dialogs.get_mut::<HostedColorRange>() {
        dialog.set_preview(p.mask.clone().map(|m| m as _), p.image.clone().map(|i| i as _), p.k, p.error.clone().map(Into::into));
    }
}

/// The dialog's turn each pass (a `TAKERS` entry): runs OK, drops the cache on Cancel, and while the dialog is open
/// keeps its preview pictures current. Rebuilds nothing while the params, document and proof setup are unchanged.
pub fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    match app.framework.dialogs.take::<HostedColorRange>() {
        Some(DialogResult::Ok(value)) => {
            app.color_range = None;
            let opening = opening_of(app);
            let remembered = capture(app, &value, opening.as_ref());
            let params = params_with_opening(&value, opening.as_ref());
            store_opening(app, None);
            if let Err(e) = app.run(COMMAND, params) {
                log::warn!("Color Range: {e}");
                return;
            }
            store_remembered(app, Some(remembered));
            return;
        }
        Some(DialogResult::Cancel) => {
            app.color_range = None;
            store_opening(app, None);
            return;
        }
        Some(_) | None => {}
    }
    let Some(dialog) = app.framework.dialogs.get::<HostedColorRange>() else {
        app.color_range = None;
        return;
    };
    let params = params_with_opening(dialog.value(), opening_of(app).as_ref());
    refresh(app, &params);
}

/// The Selection Preview the canvas shows over the active document, `None` while the dialog is closed or its
/// Selection Preview mode is None. The canvas proxy's mask is rebuilt only when the params, document or proof setup
/// change.
pub fn selection_preview(app: &mut PhotocraftApp, _ctx: &egui::Context) -> Option<SelectionPreview> {
    let dialog = app.framework.dialogs.get::<HostedColorRange>()?;
    let mode = dialog.preview_mode();
    if matches!(mode, PreviewMode::None) {
        return None;
    }
    let params = params_with_opening(dialog.value(), opening_of(app).as_ref());
    ensure_proxy(app)?;
    if app.color_range.as_ref()?.canvas_proxy.is_none() {
        let original = app.session.active()?.doc.clone();
        let k = original.size.width.max(original.size.height).max(1).div_ceil(CANVAS_PREVIEW);
        let proxy = Arc::new(crate::proxy::proxy_document(&original, k));
        app.color_range.as_mut()?.canvas_proxy = Some((k, proxy));
    }
    let key = query_key(app, &params);
    let (k, proxy) = app.color_range.as_ref()?.canvas_proxy.clone()?;
    if app.color_range.as_ref()?.canvas_mask.as_ref().is_none_or(|m| m.revision != key) {
        let coverage = match proxy_mask(app, &proxy, k, &params) {
            Ok(mask) => mask,
            Err(e) => {
                report(app, Some(e));
                return None;
            }
        };
        let size = [proxy.size.width, proxy.size.height];
        if coverage.len() != size[0] as usize * size[1] as usize {
            report(app, Some(format!("the canvas preview has {} pixels, expected {}×{}", coverage.len(), size[0], size[1])));
            return None;
        }
        app.color_range.as_mut()?.canvas_mask = Some(Arc::new(ProxyMask { size, revision: key, coverage: coverage.into() }));
    }
    Some(SelectionPreview { mask: app.color_range.as_ref()?.canvas_mask.clone()?, mode, reduction: k })
}

#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "color_range_remember_tests.rs"]
mod color_range_remember_tests;
