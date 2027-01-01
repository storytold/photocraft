//! Live canvas preview for the Image › Adjustments dialogs (`adjust_dialog`).
//!
//! While a dialog is open on a pixel layer the canvas shows the committed document with a
//! temporary adjustment layer (the dialog's settings, the selection as its mask) clipped to the
//! target layer. That composite equals what the destructive command will produce (see the tests:
//! within 1/255 for every kind, depth and mode below), but it is drawn by the regular canvas path,
//! so on the GPU canvas a change re-runs the wgpu compositor instead of the command on a CPU
//! proxy (the layer textures stay resident; just the adjustment's uniforms / LUT change):
//! - over the target's area within the selection only (`switch_region`), and of that only what
//!   the view shows; the rest catches up as the view moves (`uncovered`);
//! - zoomed out on a large document, on a copy reduced to about the screen's resolution, built
//!   once per session ([`gpu_proxy`]), unless Preferences › Performance › Low Resolution Previews
//!   is off.
//!
//! OK still runs the real command (one history step); Cancel just drops the preview. The base
//! document (with the preview layer) and the region are built once per dialog session; a change
//! only swaps the layer's adjustment in a shallow copy.
//!
//! An already-clipped, unstyled target becomes a group in the preview document only: its raw
//! raster and the temporary adjustment are children, while its external compositing properties
//! stay on the group. This applies the adjustment before the target blends into its clipping
//! group, as the destructive command does.
//!
//! Cases where an adjustment-layer composite differs from the destructive result, or where it
//! would not be cheap, keep the CPU proxy preview (`canvas::ensure_filter_preview`), see
//! [`unsupported`]:
//! - the target is not a plain pixel layer (smart object, type, shape, group: the command edits
//!   a smart object's filters or refuses);
//! - a clipped target has enabled effects on itself or an enclosing group (their effect shape
//!   maps would rebuild on the UI thread for every settings change);
//! - the target uses Blend If (its "Current Layer" ranges test the layer's adjusted colour);
//! - the target's untouched area is visible (a surface without alpha whose content doesn't cover
//!   the canvas: the command only edits content);
//! - the command targets an alpha channel, the Quick Mask or a single colour channel;
//! - CMYK, Lab and the other non-RGB modes except Grayscale: the command converts each pixel to
//!   RGB, adjusts and converts back (CMYK even changes when the settings are neutral), which a
//!   composite in display RGB can't reproduce;
//! - in Grayscale documents, kinds that make colour from gray (Vibrance, Color Balance, Black &
//!   White, Photo Filter, Channel Mixer, Gradient Map, Selective Color, colorized Hue/Saturation):
//!   the command folds each pixel back to gray, the composite would carry the colour through;
//! - legacy Brightness/Contrast with a contrast in 8 and 16 bit: the command scales contrast around
//!   another level than an adjustment layer does (see [`with_settings`]);
//! - on the GPU canvas, documents the wgpu compositor doesn't cover (it would fall back to a
//!   full CPU composite per change); on the CPU canvas, documents above the proxy size.

use std::sync::Arc;

use craft::imaging::ui::live_preview::{LivePreview, PreviewKey, PreviewLane, PreviewSession, ProxyPlan, settings_hash};
use craft::ui::canvas::PixelRect;
use craft::ui::dialog::DialogId;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Adjustment, DocId, Document, Group, Layer, LayerContent, LayerId, LayerMask};
use photocraft_engine::jobs::JobId;
use photocraft_geom::Rect;
use serde_json::Value;

use crate::PhotocraftApp;

/// Id of the temporary preview layer. Fixed so the GPU compositor keeps its mask (the selection)
/// resident from one change to the next. Never reaches a committed document.
pub const PREVIEW_LAYER: LayerId = LayerId(u64::MAX - 77);
/// Id of the raw-raster carrier inside a clipped target's preview group (see [`base_document`]).
/// Fixed like [`PREVIEW_LAYER`] so its GPU textures stay resident across settings changes.
const CARRIER_LAYER: LayerId = LayerId(u64::MAX - 76);

/// The framework's pixel rectangle of a document rectangle; an empty one is the default empty rectangle.
fn pixel_rect(r: &Rect) -> PixelRect {
    if r.is_empty() { PixelRect::default() } else { PixelRect::new(r.x0, r.y0, r.x1, r.y1) }
}

/// The document rectangle of a framework pixel rectangle.
fn doc_rect(r: PixelRect) -> Rect {
    Rect::new(r.x0, r.y0, r.x1, r.y1)
}

/// The time of the pass the app runs in, in seconds: the unit the live preview's settle time is in. It is the frame
/// time, not the wall clock, so a driver that steps the frame clock steps the settle too.
fn now_s(app: &PhotocraftApp) -> f64 {
    app.ctx().input(|i| i.time)
}

/// Why `target` in `doc` can't preview through the temporary layer path, or None when it can.
pub fn unsupported(doc: &Document, target: LayerId) -> Option<&'static str> {
    if !matches!(doc.mode, ColorMode::Rgb | ColorMode::Grayscale) {
        return Some("colour mode composites through display RGB");
    }
    let Some(l) = doc.layer(target) else { return Some("no target layer") };
    let LayerContent::Raster(s) = &l.content else { return Some("not a pixel layer") };
    // A clipped target is previewed inside a new group. If the target or a group around it is
    // styled, every slider change invalidates that group's effect shape maps, and rebuilding
    // them is CPU work on the UI thread. The CPU proxy has its own worker, so styled clips keep
    // it; an unrelated styled sibling doesn't affect this target's clip.
    if l.clipped && (photocraft_compose::effects::has_effects(l) || styled_ancestor(doc, target)) {
        return Some("clipped target or enclosing group has layer effects");
    }
    if photocraft_compose::blend_if_active(l, doc.mode) {
        return Some(tl!("Blend If"));
    }
    let shows_default = !s.format().alpha || s.default_pixel().last().is_some_and(|a| *a > 0.0);
    if shows_default && !s.content_bounds().contains_rect(&doc.bounds()) {
        return Some("untouched area is visible");
    }
    None
}

/// Whether a group enclosing `target` has enabled layer effects.
fn styled_ancestor(doc: &Document, target: LayerId) -> bool {
    let Some(path) = doc.path_of(target) else { return false };
    (1..path.len()).any(|n| path.get(..n).and_then(|p| doc.layer_at(p)).is_some_and(photocraft_compose::effects::has_effects))
}

/// Whether `adj` maps gray to gray. Others make colour in a grayscale document, which the command
/// folds back to gray per pixel while the composite carries it to the end.
fn keeps_gray(adj: &Adjustment) -> bool {
    match adj {
        Adjustment::BrightnessContrast { .. }
        | Adjustment::Light { .. }
        | Adjustment::Levels { .. }
        | Adjustment::Curves { .. }
        | Adjustment::Exposure { .. }
        | Adjustment::Posterize { .. }
        | Adjustment::Threshold { .. }
        | Adjustment::Invert
        | Adjustment::ClarityDehaze { .. } => true,
        Adjustment::HueSaturation { colorize, .. } => !colorize,
        _ => false,
    }
}

/// Whether the command and an adjustment layer scale `adj`'s contrast around different levels in a
/// document of `depth` (`photocraft_compose::adjust`: `LEGACY_PIVOT` and `LEGACY_LAYER_PIVOT`).
fn pivots_apart(adj: &Adjustment, depth: SampleType) -> bool {
    depth != SampleType::F32 && matches!(adj, Adjustment::BrightnessContrast { contrast, legacy: true, .. } if *contrast != 0.0)
}

/// `doc` with a placeholder temporary adjustment layer clipped to `target` (the selection as its
/// mask): built once per dialog session, then [`with_settings`] per change. Errors when the target
/// isn't eligible ([`unsupported`]).
///
/// An already-clipped target becomes a group containing its raw raster and the adjustment, so
/// only its own pixels are adjusted. Its id and external compositing properties stay on the group.
pub fn base_document(doc: &Document, target: LayerId) -> Result<Document, String> {
    if let Some(why) = unsupported(doc, target) {
        return Err(why.into());
    }
    let mut preview = Layer::new(tl!("Adjustment Preview"), LayerContent::Adjustment(Adjustment::Invert));
    preview.id = PREVIEW_LAYER;
    preview.clipped = true;
    if let Some(sel) = &doc.selection {
        preview.mask = Some(LayerMask { surface: sel.clone(), enabled: true, linked: false, density: 1.0, feather: 0.0 });
    }
    let mut out = doc.clone();
    if !out.layer(target).is_some_and(|l| l.clipped) {
        out.insert_above(Some(target), preview);
        return Ok(out);
    }
    let l = out.layer_mut(target).ok_or("no target layer")?;
    let content = std::mem::replace(&mut l.content, LayerContent::Group(Group { children: Vec::new(), expanded: true, artboard: None, frame_stroke: None }));
    let LayerContent::Raster(surface) = content else { return Err("not a pixel layer".into()) };
    let mut carrier = Layer::new(l.name.clone(), LayerContent::Raster(surface));
    carrier.id = CARRIER_LAYER;
    if let LayerContent::Group(g) = &mut l.content {
        g.children = vec![carrier, preview];
    }
    Ok(out)
}

/// A [`base_document`] with the dialog's settings in its preview layer (a shallow copy: pixel
/// tiles are shared). Errors on invalid settings and on kinds the layer can't reproduce here.
pub fn with_settings(base: &Document, kind: &str, params: &Value) -> Result<Document, String> {
    let out = set_adjustment(base, PREVIEW_LAYER, kind, params)?;
    if out.layer(PREVIEW_LAYER).is_some_and(|l| matches!(&l.content, LayerContent::Adjustment(adj) if pivots_apart(adj, base.depth))) {
        return Err("legacy contrast scales around another level on a layer".into());
    }
    Ok(out)
}

fn set_adjustment(base: &Document, layer: LayerId, kind: &str, params: &Value) -> Result<Document, String> {
    let adj = photocraft_engine::adjust_params::from_params(kind, params, None, base.mode).map_err(|e| e.to_string())?;
    if base.mode == ColorMode::Grayscale && !keeps_gray(&adj) {
        return Err("colour result in a grayscale document".into());
    }
    let mut out = base.clone();
    let l = out.layer_mut(layer).ok_or("no preview layer")?;
    l.content = LayerContent::Adjustment(adj);
    Ok(out)
}

/// `doc` with the dialog's adjustment as a temporary layer clipped to `target` (the selection as
/// its mask): [`base_document`] then [`with_settings`].
pub fn preview_document(doc: &Document, target: LayerId, kind: &str, params: &Value) -> Result<Document, String> {
    with_settings(&base_document(doc, target)?, kind, params)
}

/// The canvas area the preview can change: the target's content within the selection, grown by
/// the reach of layer effects (the target's and its groups').
pub fn region(doc: &Document, target: LayerId) -> Rect {
    let Some(s) = doc.layer(target).and_then(Layer::surface) else { return Rect::EMPTY };
    let mut r = s.content_bounds().intersect(&doc.bounds());
    if let Some(sel) = &doc.selection {
        r = r.intersect(&sel.content_bounds());
    }
    if r.is_empty() {
        return r;
    }
    r.inflate(crate::canvas::effect_reach(&doc.layers)).intersect(&doc.bounds())
}

/// Per-dialog preview state on the app.
pub struct AdjustPreview {
    /// The document the session belongs to, for [`retain_documents`].
    doc: DocId,
    /// The document revision the session began at: a switch asked for another revision is not this session's.
    // PLAN: decisions.md drops `revision` from this struct, but `switch_region` and its trial ("another revision" gives None) take the revision as an argument, which only a stored one can be compared with.
    revision: u64,
    /// The dialog lane's keys, session (document, revision, target, channel target), region, covered area and settle time.
    live: LivePreview,
    /// The session's [`base_document`], or None when it previews on the CPU proxy.
    base: Option<Arc<Document>>,
    /// The session survives Cancel for switch-back damage tracking. Its reason is shown only while open.
    cpu_reason: Option<&'static str>,
    /// The last key `live` gave: the key of the settings shown, [`PreviewKey::NONE`] before the first.
    keyed: PreviewKey,
    /// Hash of the kind, settings and Preview checkbox (0: no dialog).
    hash: u64,
    /// Whether the layer path handles these settings (false: CPU proxy preview).
    layer_path: bool,
    /// The preview document and its key, or None (proxy path, or the Preview checkbox is off).
    shown: Option<(Arc<Document>, PreviewKey)>,
    /// The dialog's kind and parameters.
    settings: (String, Value),
    /// Reduced-resolution copy for zoomed-out views (see [`gpu_proxy`]).
    proxy: Option<GpuProxy>,
    /// OK's background job, while it runs: the preview stands in for its result ([`hold_for_job`]).
    committing: Option<JobId>,
}

/// A [`base_document`] scaled down by `k` for zoomed-out GPU previews, with its own document and
/// layer ids (so its textures live beside the full-size document's), plus the preview built from
/// it for the current settings.
struct GpuProxy {
    k: u32,
    base: Arc<Document>,
    /// (the shown key, preview).
    shown: Option<(PreviewKey, Arc<Document>)>,
    /// The key last composited into the proxy's texture.
    drawn: Option<PreviewKey>,
}

/// The open adjustment dialog: (kind, params, Preview on and not held to compare). None for a Smart Filter edit, which
/// previews through the filter machinery.
fn dialog(app: &PhotocraftApp) -> Option<(String, Value, bool)> {
    let open = crate::adjust_dialog::open_value(app).filter(|open| open.smart_filter.is_none())?;
    let hosted = crate::adjust_dialog::hosted(app, open.id)?;
    let params = hosted.value().params(hosted.edited());
    crate::actions::authorize_panel_preview(app, open.id, &open.command, &params).ok()?;
    // Building the preview reads what the params name (a Color Lookup `file`): a dialog
    // automation drove has no layer preview the policy would refuse to confirm.
    if crate::automation_preview::refusal(app, open.id, &open.command, &params).is_some() {
        return None;
    }
    Some((open.kind.clone(), params, hosted.is_previewing() && !hosted.is_comparing()))
}

/// Whether Image › Adjustments `kind` on document `idx` would edit a channel (the Channels panel's
/// target or the Quick Mask) or the active layer's mask instead of the layer's pixels.
pub(crate) fn targets_channel(app: &PhotocraftApp, idx: usize, kind: &str, params: &Value) -> bool {
    // The dialog's own target choice, when it has one, decides.
    if let Some(target) = params.get("target") {
        return target.as_str() != Some("pixels");
    }
    let Some(st) = app.session.documents().get(idx) else { return false };
    st.channel_view.target != photocraft_engine::channel_cmds::ChannelTarget::Composite
        || st.channel_view.quick_mask_takes_composite(&st.doc)
        || !app.with_mask_target(&format!("image.adjustments.{kind}"), Value::Null).is_null()
}

/// Whether the command applies Brightness/Contrast `kind` with `params` about the mean luma of
/// `target`'s pixels, as Use Legacy does on an 8-bit RGB layer of an RGB document. Without a
/// Contrast no pivot shows, so the layer path draws it.
pub(crate) fn pivots_at_mean_luma(doc: &Document, target: LayerId, kind: &str, params: &Value) -> bool {
    let legacy = params.get("legacy").and_then(Value::as_bool) == Some(true);
    let contrast = params.get("contrast").and_then(Value::as_f64).is_some_and(|c| c != 0.0);
    let Some(LayerContent::Raster(s)) = doc.layer(target).map(|l| &l.content) else { return false };
    let f = s.format();
    kind == "brightnessContrast" && legacy && contrast && doc.mode == ColorMode::Rgb && f.mode == ColorMode::Rgb && f.sample == photocraft_color::SampleType::U8
}

/// Whether the command about to run for Brightness/Contrast `kind` with `params` on document `idx`
/// pivots at the mean luma of `target`'s pixels: [`pivots_at_mean_luma`], and the engine, after the
/// panel's and the session's target routing, leaves it on the layer's pixels (not a colour channel, a mask, an alpha
/// channel or the Quick Mask). A vector-mask target or a stale alpha index route to the pixels.
pub(crate) fn mean_pivot_command(app: &PhotocraftApp, idx: usize, target: LayerId, kind: &str, params: &Value) -> bool {
    let Some(st) = app.session.documents().get(idx) else { return false };
    if !pivots_at_mean_luma(&st.doc, target, kind, params) {
        return false;
    }
    let id = format!("image.adjustments.{kind}");
    let routed = photocraft_engine::channel_cmds::inject_target(&app.session, &id, app.with_mask_target(&id, params.clone()));
    // `destructive_adjust` sends colour channels (one or several) to `color_channels::adjust`, with the
    // fixed pivot, before it looks at a mask or gray channel.
    matches!(photocraft_engine::color_channels::target(&app.session, &routed), Ok(None)) && photocraft_engine::channel_cmds::gray_target(&routed).is_none()
}

/// What the full-size mean-luma pivot of legacy Brightness/Contrast depends on (#14346): the
/// open document instance (saved copies can share an id), its revision (every pixel, layer and
/// selection edit moves it), the scratch read generation (a recovered tile read can change pixels
/// without an edit), the layer, the Channels panel's target and the command parameters other than
/// Brightness and Contrast.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MeanPivotKey {
    doc: crate::view_cmds::DocInstance,
    revision: u64,
    scratch: u64,
    layer: LayerId,
    target: photocraft_engine::channel_cmds::ChannelTarget,
    colors: Vec<usize>,
    params: String,
}

/// The pivot legacy Brightness/Contrast with `params` scales contrast about on `layer` of document
/// `idx` (the active one), measured on the full-size pixels as OK measures it
/// (`adjust_cmds::legacy_contrast_pivot_at_full_size`), `None` for the fixed pivot. Measured once per
/// [`MeanPivotKey`] and reused while only Brightness and Contrast change, so a preview on the
/// document's proxy pivots where OK will without a full-size pass for every value.
///
/// This scans every pixel of the layer on the calling thread, so only a session that computes its
/// previews inline (the web build, tests) calls it. The desktop worker measures through
/// [`mean_pivot_plan`] with its cancellation instead.
pub(crate) fn mean_pivot_at_full_size(app: &mut PhotocraftApp, idx: usize, layer: LayerId, params: &Value) -> Option<f32> {
    let plan = mean_pivot_plan(app, idx, layer, params)?;
    if let Some(pivot) = plan.cached {
        return pivot;
    }
    let pivot = photocraft_engine::adjust_cmds::legacy_contrast_pivot_at_full_size(&app.session, &plan.routed);
    app.mean_pivot = Some((plan.key, pivot));
    pivot
}

/// What a legacy Brightness/Contrast preview needs to take its full-size pivot: the cache key, the
/// params it was measured with, the layer to measure (`None` where the target keeps the fixed
/// pivot) and the cached pivot when [`MeanPivotKey`] matches the one cached.
pub(crate) struct MeanPivotPlan {
    key: MeanPivotKey,
    routed: Value,
    layer: Option<LayerId>,
    cached: Option<Option<f32>>,
}

impl MeanPivotPlan {
    /// The cached pivot: `Some` when the key matches the measurement already held.
    pub(crate) fn cached(&self) -> Option<Option<f32>> {
        self.cached
    }

    /// Measure the pivot of `doc`, the full-size document the plan was made for, stopping early once
    /// `cancelled` is true: `None` for a cancelled measurement (nothing to cache), else the
    /// measurement with the key to cache it under. The caller checks `cancelled` itself afterwards.
    pub(crate) fn measure(&self, doc: &Document, cancelled: &(impl Fn() -> bool + Sync)) -> Option<(MeanPivotKey, Option<f32>)> {
        let pivot = self.layer.and_then(|layer| photocraft_engine::adjust_cmds::legacy_contrast_pivot_of(doc, layer, &self.routed, cancelled));
        (!cancelled()).then(|| (self.key.clone(), pivot))
    }
}

/// The plan for the pivot of legacy Brightness/Contrast with `params` on `layer` of document `idx`
/// (the active one): `None` when the document, the view or its instance is gone. Cheap, with no
/// pixel read.
pub(crate) fn mean_pivot_plan(app: &PhotocraftApp, idx: usize, layer: LayerId, params: &Value) -> Option<MeanPivotPlan> {
    if app.session.active_index() != Some(idx) {
        return None;
    }
    let st = app.session.documents().get(idx)?;
    let mut routed = app.with_mask_target("image.adjustments.brightnessContrast", params.clone());
    if let Some(o) = routed.as_object_mut() {
        o.remove("brightness");
        o.remove("contrast");
    }
    let key = MeanPivotKey {
        doc: crate::view_cmds::doc_instance(app, st.doc.id)?,
        revision: st.revision,
        scratch: crate::scratch_reads::generation(),
        layer,
        target: st.channel_view.target,
        colors: st.channel_view.selected_colors.clone(),
        params: routed.to_string(),
    };
    let cached = app.mean_pivot.as_ref().filter(|(cached, _)| *cached == key).map(|(_, pivot)| *pivot);
    // The layer the command measures, which `routed`'s target and the session's Channels panel decide:
    // the session leaves it out where the command keeps the fixed pivot.
    let layer = photocraft_engine::adjust_cmds::legacy_contrast_pivot_layer(&app.session, &routed);
    Some(MeanPivotPlan { key, routed, layer, cached })
}

/// Whether the layer path can draw `doc` cheaply on this app's canvas.
fn cheap(app: &PhotocraftApp, doc: &Document) -> bool {
    match &app.gpu {
        Some(g) => g.supports(doc),
        None => crate::proxy::app_factor(app, doc) <= 1,
    }
}

/// Bring the cached preview up to date for document `idx` (the active one) and return it.
fn update(app: &mut PhotocraftApp, idx: usize) -> Option<&AdjustPreview> {
    if app.session.active_index() != Some(idx) {
        return None;
    }
    let Some((kind, params, preview)) = dialog(app) else {
        // Keep a closed dialog's session for the canvas's switch back (see `switch_region`) but
        // never show it, except while OK's job runs: then it stays as it is, whichever document is
        // drawn, until `job_ended` or `retain_documents`.
        let doc = app.session.documents().get(idx)?.doc.id;
        if app.adjust_preview.as_ref().is_some_and(|p| p.committing.is_some() && p.doc == doc) {
            return app.adjust_preview.as_ref();
        }
        if let Some(p) = app.adjust_preview.as_mut().filter(|p| p.committing.is_none()) {
            (p.hash, p.layer_path, p.shown) = (0, false, None);
        }
        crate::render_path::adjust_preview_ok(app);
        return None;
    };
    let st = app.session.documents().get(idx)?;
    let target = photocraft_engine::commands::layer_param(&app.session, &params).ok()?;
    let (doc_id, revision) = (st.doc.id, st.revision);
    // Commands that target a channel (Channels panel / Quick Mask) or a layer mask keep the proxy
    // preview.
    // Legacy Brightness/Contrast on 8-bit RGB pivots at the mean luma of the pixels (#14346), which
    // the layer's fixed pivot can't draw: it keeps the proxy too.
    let mean_pivot = mean_pivot_command(app, idx, target, &kind, &params);
    let channel_target = targets_channel(app, idx, &kind, &params) || mean_pivot;
    let session = PreviewSession::new(doc_id.0, revision, target.0).and(u64::from(channel_target)).and(u64::from(mean_pivot));
    let h = settings_hash(&[kind.as_bytes(), params.to_string().as_bytes(), &[u8::from(preview)]]);
    if let Some(p) = &app.adjust_preview
        && p.doc == doc_id
        && p.live.session() == Some(session)
        && p.hash == h
    {
        return app.adjust_preview.as_ref();
    }
    if app.adjust_preview.as_ref().is_none_or(|p| p.doc != doc_id || p.live.session() != Some(session)) {
        let doc = st.doc.clone();
        let base = if channel_target { None } else { base_document(&doc, target).ok() };
        // A target the layer path can't preview (or the GPU can't draw) falls to the CPU proxy: say
        // why (#7487), in the preview's own slot. A channel target's proxy is by design, not a
        // fallback.
        let gpu_refuses = app.gpu.as_ref().zip(base.as_ref()).is_some_and(|(g, b)| !g.supports(b));
        let why = (!channel_target).then(|| unsupported(&doc, target)).flatten().or(gpu_refuses.then_some("the GPU can't draw the result"));
        let base = base.filter(|b| cheap(app, b)).map(Arc::new);
        let region = if base.is_some() { region(&doc, target) } else { Rect::EMPTY };
        let mut live = LivePreview::new(PreviewLane::Dialog);
        live.begin(session, pixel_rect(&region));
        app.adjust_preview = Some(AdjustPreview {
            doc: doc_id,
            revision,
            live,
            base,
            cpu_reason: why.or(mean_pivot.then_some(tl!("Use Legacy pivots at the mean luma"))),
            keyed: PreviewKey::NONE,
            hash: 0,
            layer_path: false,
            shown: None,
            settings: (String::new(), Value::Null),
            proxy: None,
            committing: None,
        });
    }
    // A new session and a retained session on reopen both start with no dialog settings.
    if let Some(p) = &app.adjust_preview
        && p.hash == 0
    {
        match p.cpu_reason {
            Some(why) => crate::render_path::adjust_preview_cpu(app, doc_id.0, why),
            None => crate::render_path::adjust_preview_ok(app),
        }
    }
    let now = now_s(app);
    let base = app.adjust_preview.as_ref()?.base.clone();
    let built = base.as_ref().and_then(|b| with_settings(b, &kind, &params).ok());
    // The target can preview through the layer, but not with every setting: the reason follows them.
    match (&base, &built) {
        (Some(_), None) => crate::render_path::adjust_preview_cpu(app, doc_id.0, "a layer can't reproduce these settings"),
        (Some(_), Some(_)) => crate::render_path::adjust_preview_ok(app),
        (None, _) => {}
    }
    let p = app.adjust_preview.as_mut()?;
    let key = p.live.key(h, now);
    p.keyed = key;
    p.layer_path = built.is_some();
    p.shown = built.filter(|_| preview).map(|d| (Arc::new(d), key));
    p.hash = h;
    p.settings = (kind, params);
    p.committing = None;
    app.adjust_preview.as_ref()
}

/// Brings the layer preview up to the open dialog's values. OK can follow an edit before the canvas draws again (a
/// control request, a typed value confirmed in one pass), and the preview [`hold_for_job`] keeps must be what OK runs.
pub(crate) fn refresh(app: &mut PhotocraftApp) {
    if let Some(idx) = app.session.active_index() {
        update(app, idx);
    }
}

/// OK in `dialog` ran the command, with this `reply`: while it runs as a background job the preview the dialog was
/// showing stays on screen instead of the picture without the adjustment, until [`job_ended`].
pub(crate) fn hold_for_job(app: &mut PhotocraftApp, dialog: DialogId, reply: &Value) {
    let Some(job) = crate::jobs_ui::pending_job(reply) else { return };
    // The slot can still hold another document's preview for its own job.
    let active = app.session.active().map(|st| st.doc.id);
    let layer = app.adjust_preview.as_mut().filter(|p| Some(p.doc) == active);
    let on_layer = layer.as_ref().is_some_and(|p| p.layer_path);
    if let Some(p) = layer {
        p.committing = Some(job);
    }
    // The CPU proxy preview of a target the layer path can't show. One left from before Preview was unticked, or
    // before the layer path took over, is not on screen and must not come back.
    let previewing = crate::adjust_dialog::hosted(app, dialog).is_some_and(|d| d.is_previewing() && !d.is_comparing());
    if app.filter_preview.as_ref().is_some_and(|p| p.key.dialog == dialog) {
        if previewing && !on_layer {
            if let Some(p) = app.filter_preview.as_mut() {
                p.committing = true;
                app.adjust_cpu_job = Some((job, dialog));
            }
        } else {
            app.filter_preview = None;
        }
    }
}

/// Background job `id` landed, failed or was cancelled: the document shows again, with no preview held for it. The CPU
/// preview is dropped here, not left for the canvas to find that its document has no job, which another job started
/// before the next draw would defeat.
pub(crate) fn job_ended(app: &mut PhotocraftApp, id: JobId) {
    if let Some(p) = app.adjust_preview.as_mut().filter(|p| p.committing == Some(id)) {
        (p.hash, p.layer_path, p.shown, p.committing) = (0, false, None, None);
    }
    if let Some((_, dialog)) = app.adjust_cpu_job.filter(|(job, _)| *job == id) {
        app.adjust_cpu_job = None;
        if app.filter_preview.as_ref().is_some_and(|p| p.committing && p.key.dialog == dialog) {
            app.filter_preview = None;
        }
    }
}

/// The document the canvas shows for document `idx` while an adjustment dialog previews through
/// the layer path: (document, preview key).
pub fn display_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    update(app, idx)?.shown.as_ref().map(|(doc, key)| (doc.clone(), key.raw()))
}

/// Whether the open adjustment dialog previews through the layer path (so the CPU proxy preview
/// must stay off).
pub fn on_layer(app: &mut PhotocraftApp, idx: usize) -> bool {
    update(app, idx).is_some_and(|p| p.layer_path)
}

/// The canvas area to recomposite when document `idx` (at `revision`) switches from the preview
/// key `from` to `to` (raw keys, display transform removed): both must be this dialog's previews
/// or the committed document (0). None means "everything".
pub fn switch_region(app: &PhotocraftApp, doc: DocId, revision: u64, from: u64, to: u64) -> Option<Rect> {
    let p = app.adjust_preview.as_ref().filter(|p| p.doc == doc && p.revision == revision)?;
    let (from, to) = (PreviewKey::from_raw(from), PreviewKey::from_raw(to));
    (p.live.owns(from) && p.live.owns(to) && (!from.is_none() || !to.is_none())).then(|| doc_rect(p.live.region()))
}

/// The key of the preview currently shown, if any.
pub fn shown_key(app: &PhotocraftApp) -> Option<u64> {
    app.adjust_preview.as_ref()?.shown.as_ref().map(|s| s.1.raw())
}

/// The part of a switch's region (from [`switch_region`]) to composite now: to a preview, only
/// what the view shows (`visible`, document pixels), remembering it so [`uncovered`] catches up
/// as the view moves; back to the committed document (key 0), the whole region.
pub fn switch_damage(app: &mut PhotocraftApp, to: u64, region: Rect, visible: Rect) -> Rect {
    let Some(p) = app.adjust_preview.as_mut() else { return region };
    let to = PreviewKey::from_raw(to);
    // The switch's own `from` is not known here and no key is recorded with an area, so the damage is the region
    // either way; going back to the committed document (no key of its own) switches from the key last given.
    let from = if to.is_none() { p.keyed } else { to };
    p.live.switch(from, to, pixel_rect(&visible)).map_or(region, doc_rect)
}

/// Where the main canvas texture (showing preview `key`) is out of date within `visible`: the
/// region's visible part when the view moved past what was composited. Marks it covered.
pub fn uncovered(app: &mut PhotocraftApp, doc: DocId, key: u64, visible: Rect) -> Option<Rect> {
    let p = app.adjust_preview.as_mut().filter(|p| p.doc == doc)?;
    p.live.uncovered(PreviewKey::from_raw(key), pixel_rect(&visible)).map(doc_rect)
}

/// True while the preview's settings changed within the last `ms` milliseconds (secondary views
/// such as the Navigator wait for the settings to settle instead of recompositing every change).
pub fn settling(app: &PhotocraftApp, ms: f64) -> bool {
    app.adjust_preview.as_ref().is_some_and(|p| p.shown.is_some() && p.live.settling(now_s(app), ms / 1000.0))
}

/// Proxy document ids: the document's id with this bit flipped.
const PROXY_DOC_BIT: u64 = 1 << 60;
/// Proxy layer ids: the layer's id with this bit flipped (document layer ids are small counters;
/// [`PREVIEW_LAYER`] has it set).
const PROXY_LAYER_BIT: u64 = 1 << 62;

fn flip_ids(layers: &mut [Layer]) {
    for l in layers {
        l.id = LayerId(l.id.0 ^ PROXY_LAYER_BIT);
        if let Some(ch) = l.children_mut() {
            flip_ids(ch);
        }
    }
}

/// A [`base_document`] scaled down by `k` with its own document and layer ids (so the GPU keeps
/// its textures beside the full-size document's).
pub fn proxy_base(base: &Document, k: u32) -> Document {
    let mut d = photocraft_compose::proxy::proxy_document(base, k);
    d.id = photocraft_doc::DocId(base.id.0 ^ PROXY_DOC_BIT);
    flip_ids(&mut d.layers);
    d
}

/// [`with_settings`] for a [`proxy_base`].
pub fn proxy_with_settings(proxy: &Document, kind: &str, params: &Value) -> Result<Document, String> {
    set_adjustment(proxy, LayerId(PREVIEW_LAYER.0 ^ PROXY_LAYER_BIT), kind, params)
}

/// A frame of the zoomed-out preview: composite `doc` (the proxy preview, its own document id)
/// into its GPU texture over `damage` (None: everything), then draw it scaled by `k`.
pub struct ProxyFrame {
    pub k: u32,
    pub doc: Arc<Document>,
    pub damage: Option<Rect>,
    /// False when the texture already shows this preview.
    pub stale: bool,
    key: PreviewKey,
}

/// The zoomed-out preview for document `idx` at `zoom`, when the dialog previews through the layer
/// and the view is far enough out that a reduced copy shows the same detail as the full-size
/// composite: each change then composites ~1/k² of the pixels. Built once per session and factor.
pub fn gpu_proxy(app: &mut PhotocraftApp, idx: usize, zoom: f32) -> Option<ProxyFrame> {
    if !crate::proxy::reduced_previews(app) {
        return None;
    }
    let gpu = app.gpu.clone()?;
    update(app, idx)?;
    let p = app.adjust_preview.as_ref()?;
    let (_, key) = p.shown.as_ref()?;
    let key = *key;
    let base = p.base.clone()?;
    // `ProxyPlan::factor` is 1 for a document too small for a proxy, which `k < 2` refuses with the near views.
    let k = ProxyPlan::factor(zoom, crate::proxy::planning_area(app, &base), true);
    if k < 2 || !photocraft_compose::proxy::proxy_faithful(&base) {
        return None;
    }
    let p = app.adjust_preview.as_mut()?;
    if p.proxy.as_ref().is_none_or(|g| g.k != k) {
        let d = proxy_base(&base, k);
        if !gpu.supports(&d) {
            return None;
        }
        p.proxy = Some(GpuProxy { k, base: Arc::new(d), shown: None, drawn: None });
    }
    let (kind, params) = &p.settings;
    let region = p.live.region();
    let g = p.proxy.as_mut()?;
    if g.shown.as_ref().is_none_or(|(shown, _)| *shown != key) {
        let d = proxy_with_settings(&g.base, kind, params).ok()?;
        g.shown = Some((key, Arc::new(d)));
    }
    let doc = g.shown.as_ref()?.1.clone();
    let scaled = doc_rect(ProxyPlan::scaled(region, k)).intersect(&doc.bounds());
    let damage = g.drawn.map(|_| scaled);
    Some(ProxyFrame { k, doc, damage, stale: g.drawn != Some(key), key })
}

/// Record that `frame` was composited into the proxy's texture.
pub fn proxy_drawn(app: &mut PhotocraftApp, frame: &ProxyFrame) {
    if let Some(g) = app.adjust_preview.as_mut().and_then(|p| p.proxy.as_mut())
        && g.k == frame.k
    {
        g.drawn = Some(frame.key);
    }
}

pub(crate) fn retain_documents(app: &mut PhotocraftApp) {
    // Native reopen can reuse the ID and revision; neither the old base document nor its
    // coverage and upload markers may survive after that document leaves the session.
    if app.adjust_preview.as_ref().is_some_and(|p| !app.session.documents().iter().any(|st| st.doc.id == p.doc)) {
        app.adjust_preview = None;
    }
    if app.live_adjust_preview.as_ref().is_some_and(|p| !app.session.documents().iter().any(|st| st.doc.id == p.doc)) {
        app.live_adjust_preview = None;
    }
}

/// GPU texture keys the preview uses besides the documents' own (keep them alive).
pub fn gpu_keys(app: &PhotocraftApp) -> Option<u64> {
    let p = app.adjust_preview.as_ref().filter(|p| p.hash != 0)?;
    p.proxy.as_ref().map(|g| g.base.id.0)
}

// ---------------------------------------------------------------------------------------------
// The Properties panel's live adjustment-layer preview (`canvas::display_doc`'s `live_adjust`).
//
// Dragging a control there shows the document with that layer's adjustment replaced. Unlike the
// dialog above it needs no temporary layer: the layer is already in the document. What it did
// lack was a damage region, so every parameter value recomposited the whole document — on the
// GPU canvas at 100 % zoom that is the full size, measured at about 7 ms per megapixel, which
// made #5778 a latency regression (#6839). These give that path the same treatment the dialog
// gets: a session-tagged key, the layer's area as the damage, and of that only what the view
// shows, catching up as the view moves.

/// One Properties-panel drag: which layer of which document revision (the session of its own
/// lane, so its keys are never mistaken for the dialog's), the area its adjustment can change, and
/// what the canvas has composited of it so far.
pub struct LiveAdjust {
    /// The document the session belongs to, for [`retain_documents`].
    doc: DocId,
    /// The document revision the session began at (see [`AdjustPreview`]).
    revision: u64,
    live: LivePreview,
    /// The last key `live` gave.
    keyed: PreviewKey,
    /// What the canvas draws for the drag ([`live_shown`]).
    shown: Option<LiveShown>,
    /// The newest value the panel proposed: its session, its settings hash and since when (s).
    wanted: Option<(PreviewSession, u64, f64)>,
    /// The last value drawn and timed ([`live_drawn`]): the frame it was drawn in, its session and settings hash, and
    /// the canvas time that frame took (ms).
    timed: Option<(u64, (PreviewSession, u64), f64)>,
    /// Drawing the drag's last new value took longer than [`LIVE_SLOW_MS`].
    slow: bool,
    /// Whether the primary button was down when [`live_shown`] last looked.
    held: bool,
    /// The viewport that saw the press `held` stands for.
    holder: Option<egui::ViewportId>,
    /// Counts the primary presses [`live_shown`] saw, so a gesture is told from the next.
    gesture: u64,
    /// One-time work (ms) the canvas did for this frame's picture before drawing it ([`live_setup`]), which is no part
    /// of what a step costs.
    setup_ms: f64,
}

impl LiveAdjust {
    fn new(doc: DocId, revision: u64) -> Self {
        Self {
            doc,
            revision,
            live: LivePreview::new(PreviewLane::Properties),
            keyed: PreviewKey::NONE,
            shown: None,
            wanted: None,
            timed: None,
            slow: false,
            held: false,
            holder: None,
            gesture: 0,
            setup_ms: 0.0,
        }
    }
}

/// The value a slow drag's canvas keeps while the pointer moves ([`live_shown`]).
struct LiveShown {
    /// The document it was drawn on.
    doc: DocId,
    session: PreviewSession,
    /// The primary press (`LiveAdjust::gesture`) of the drag that drew it; `None` when the button was up.
    press: Option<u64>,
    /// Its settings hash and parameters; `None` is the committed document.
    settings: Option<(u64, Value)>,
}

/// A Properties-panel drag step whose canvas took longer than this to draw (ms) makes the drag's next steps wait for the
/// pointer to rest (#6978). About three frames at 60 Hz: a machine that keeps up draws every step.
const LIVE_SLOW_MS: f64 = 50.0;

/// How long (s) the pointer rests during a slow drag before the canvas draws the newest value: longer than the gaps
/// between the moves of one gesture, short enough to read as the image following a pause.
pub const LIVE_SETTLE_S: f64 = 0.25;

/// The area an adjustment layer can change: the whole document.
///
/// It is deliberately not narrowed by the layer's mask. A mask's coverage can live entirely in
/// its surface's *default pixel* with no tiles written — [`LayerMask::reveal_all`], which is what
/// `layer.newAdjustmentLayer` gives every adjustment layer — and such a mask reports an empty
/// `content_bounds()`. Intersecting with that emptied the region, so the damage was empty and the
/// compositor drew nothing at all for the whole drag. A mask only bounds the effect when it hides
/// outside its content (default pixel 0); that narrowing is worth little here, since the damage is
/// clipped to the view anyway ([`live_switch_damage`]), and is not worth the risk of showing stale
/// pixels. Too large only costs pixels; too small freezes the preview.
fn live_region(doc: &Document, layer: LayerId) -> Rect {
    if doc.layer(layer).is_none() {
        return Rect::EMPTY;
    }
    doc.bounds()
}

/// The preview key for `params` on `layer` of `doc` at `revision`, starting a session (and
/// measuring its region) when the document, revision or layer changes.
pub fn live_key(app: &mut PhotocraftApp, doc: &Document, revision: u64, layer: LayerId, params: &Value) -> u64 {
    let session = PreviewSession::new(doc.id.0, revision, layer.0);
    let now = now_s(app);
    let p = live_state(app, doc.id, revision);
    // The region is measured once per session.
    if p.live.session() != Some(session) {
        p.live.begin(session, pixel_rect(&live_region(doc, layer)));
    }
    p.keyed = p.live.key(settings_hash(&[params.to_string().as_bytes()]), now);
    p.keyed.raw()
}

/// The Properties-panel drag state, for `doc` at `revision`.
fn live_state(app: &mut PhotocraftApp, doc: DocId, revision: u64) -> &mut LiveAdjust {
    let p = app.live_adjust_preview.get_or_insert_with(|| LiveAdjust::new(doc, revision));
    (p.doc, p.revision) = (doc, revision);
    p
}

/// What the canvas shows of the Properties panel's live adjustment (`app.live_adjust`) on `doc` at `revision`: the
/// layer and the parameters to draw, or `None` for the committed document.
///
/// A drag whose steps take longer than [`LIVE_SLOW_MS`] to draw (a large image on the CPU compositor of a slow
/// machine) blocked the window on every pointer move: the curve or slider fell far behind the pointer, and a curve
/// point seemed stuck to it after the release (#6978). While such a drag holds the button, the canvas keeps what it
/// drew for this drag (the committed document at its start) and draws the newest value once the pointer has rested
/// for [`LIVE_SETTLE_S`], or as soon as the button is up. A drag that draws in time shows every step. Each drag
/// is timed afresh: its first value draws at once, and what the last drag learned ends with it.
///
/// Only the active document, which the panel edits, takes part: the other documents of a tiled or floating layout
/// show the newest value as before, and drawing them leaves the drag's state alone.
pub fn live_shown(app: &mut PhotocraftApp, doc: &Document, revision: u64) -> Option<(LayerId, Value)> {
    let Some((layer, params)) = app.live_adjust.clone() else {
        live_ended(app);
        return None;
    };
    let edited =
        app.session.active().is_some_and(|st| st.doc.id == doc.id) && matches!(doc.layer(layer).map(|l| &l.content), Some(LayerContent::Adjustment(_)));
    if !edited {
        return Some((layer, params));
    }
    let ctx = app.ctx().clone();
    let viewport = ctx.viewport_id();
    let (now, down) = ctx.input(|i| (i.time, i.pointer.primary_down()));
    let session = PreviewSession::new(doc.id.0, revision, layer.0);
    let hash = settings_hash(&[params.to_string().as_bytes()]);
    let p = live_state(app, doc.id, revision);
    // The primary button only: another button going down or up is not another gesture. Only the viewport that saw the
    // press ends the hold: a pass in another viewport (a Navigator or Histogram in its own window, which reports the
    // button as up) neither ends nor restarts it, and just reads what the drag shows.
    let primary = down || (p.held && p.holder.is_some_and(|h| h != viewport));
    if down && !p.held {
        p.gesture += 1;
        p.holder = Some(viewport);
        // Each drag is timed afresh, also when the panel stays open between drags (the Color Picker): a slow earlier
        // drag does not hold this one's first value back.
        p.slow = false;
    }
    if !primary {
        p.holder = None;
    }
    p.held = primary;
    let press = primary.then_some(p.gesture);
    if p.wanted.is_none_or(|(s, h, _)| s != session || h != hash) {
        p.wanted = Some((session, hash, now));
    }
    let wait = p.wanted.map_or(0.0, |(_, _, since)| since + LIVE_SETTLE_S - now);
    if p.slow && press.is_some() && wait > 0.0 {
        // A frame when the pointer will have rested, though no input comes. Asked through the frame runtime, which runs
        // the memoized canvas again at that time: egui's own request would only run the passes that are not replayed.
        craft::ui::runtime::frame::request_repaint_after(&ctx, wait.min(LIVE_SETTLE_S));
        // What this drag drew so far; a new press (a new gesture) starts from the committed document.
        let kept = p.shown.take().filter(|s| s.session == session && s.press == press).unwrap_or(LiveShown { doc: doc.id, session, press, settings: None });
        let out = kept.settings.as_ref().map(|(_, v)| (layer, v.clone()));
        p.shown = Some(kept);
        return out;
    }
    p.shown = Some(LiveShown { doc: doc.id, session, press, settings: Some((hash, params.clone())) });
    Some((layer, params))
}

/// The drag ended (the panel's commit or Cancel): what was learned of it, and the value it waited on, is of no use to
/// the next one.
fn live_ended(app: &mut PhotocraftApp) {
    if let Some(p) = app.live_adjust_preview.as_mut() {
        (p.shown, p.wanted, p.timed, p.slow, p.held, p.holder, p.setup_ms) = (None, None, None, false, false, None, 0.0);
    }
}

/// Records that the canvas needed `ms` to set up the picture it draws in this frame, once for the document (the proxy
/// of a large one): [`live_drawn`] leaves it out of what a step costs.
pub fn live_setup(app: &mut PhotocraftApp, ms: f64) {
    if let Some(p) = app.live_adjust_preview.as_mut() {
        p.setup_ms += ms;
    }
}

/// Records that the canvas of `doc` took `ms` to bring its picture up to date in this frame, when it prepared one
/// (`canvas::document_display`). The frames that draw a new value of a Properties-panel drag tell whether the drag
/// keeps up ([`live_shown`]).
pub fn live_drawn(app: &mut PhotocraftApp, doc: DocId, ms: f64) {
    if app.live_adjust.is_none() {
        live_ended(app);
        return;
    }
    let frame = app.ctx().cumulative_frame_nr();
    let Some(p) = app.live_adjust_preview.as_mut() else { return };
    let ms = (ms - std::mem::take(&mut p.setup_ms)).max(0.0);
    let Some(drawn) = p.shown.as_ref().filter(|s| s.doc == doc).and_then(|s| s.settings.as_ref().map(|(hash, _)| (s.session, *hash))) else { return };
    let total = match p.timed {
        // Another canvas of the document, or another pass, in the frame that drew it.
        Some((at, timed, so_far)) if timed == drawn && at == frame => so_far + ms,
        // Timed in an earlier frame: what follows only catches up as the view moves.
        Some((_, timed, _)) if timed == drawn => return,
        _ => ms,
    };
    p.timed = Some((frame, drawn, total));
    p.slow = total > LIVE_SLOW_MS;
}

/// The canvas area to recomposite when document `doc` (at `revision`) switches between two of
/// this drag's previews, or between one and the committed document (0).
pub fn live_switch_region(app: &PhotocraftApp, doc: DocId, revision: u64, from: u64, to: u64) -> Option<Rect> {
    let p = app.live_adjust_preview.as_ref().filter(|p| p.doc == doc && p.revision == revision)?;
    let (from, to) = (PreviewKey::from_raw(from), PreviewKey::from_raw(to));
    (p.live.owns(from) && p.live.owns(to) && (!from.is_none() || !to.is_none())).then(|| doc_rect(p.live.region()))
}

/// The part of a switch's region to composite now: to a preview, only what the view shows,
/// remembered so [`live_uncovered`] catches up as the view moves; back to the committed
/// document (key 0), the whole region.
pub fn live_switch_damage(app: &mut PhotocraftApp, to: u64, region: Rect, visible: Rect) -> Rect {
    let Some(p) = app.live_adjust_preview.as_mut() else { return region };
    let to = PreviewKey::from_raw(to);
    // Going back to the committed document switches from the key last given (no key of it is shown).
    let from = if to.is_none() { p.keyed } else { to };
    p.live.switch(from, to, pixel_rect(&visible)).map_or(region, doc_rect)
}

/// Where the main canvas texture (showing preview `key`) is out of date within `visible`: the
/// region's visible part when the view moved past what was composited. Marks it covered.
pub fn live_uncovered(app: &mut PhotocraftApp, doc: DocId, key: u64, visible: Rect) -> Option<Rect> {
    let p = app.live_adjust_preview.as_mut().filter(|p| p.doc == doc)?;
    p.live.uncovered(PreviewKey::from_raw(key), pixel_rect(&visible)).map(doc_rect)
}

#[cfg(test)]
mod tests;
