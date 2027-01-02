//! The Crop tool's host. The tool itself is the framework's `CropTool`: its session keeps the frame, its history,
//! Straighten and the default-frame rules, and its pass handles the gestures, keys, cursors and the overlay. This module
//! builds each pass's input from the app (`CropRun`), maps what a pass reports to the app (`finish`: `image.crop`, the
//! stored options, an upright view) and gives the other parts of the app their reads of the crop state.

use serde_json::{Value, json};

use craft::behavior::geometry::CropBox;
use craft::behavior::kurbo::{Rect, Size};
use craft::draw::ui::crop::{
    CropBarWords, CropCommit, CropDocKey, CropDocument, CropEvent, CropFill, CropInput, CropLength, CropOutput, CropRatio, CropSettings, CropSizeFields,
    CropTool, ResolutionUnit,
};
use craft::ui::canvas::ShieldColor;
use craft::ui::runtime::env::{Env, UnitKind, Units};

use crate::PhotocraftApp;
use crate::state::Tool;

pub(crate) mod bar;

#[cfg(test)]
mod bitmap_straighten_tests;

/// The `dialog` that an action playback paused at a Crop step names.
pub const ACTION_CROP: &str = "crop";

/// An action playback paused at an interactive Crop step until the user commits or cancels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PausedActionCrop {
    pub(crate) token: u64,
    pub(crate) doc: photocraft_doc::DocId,
    /// Recorded frame waiting for the tool's first pass to bind its document key.
    pub(crate) initial_frame: Option<CropBox>,
    /// The step's recorded `resample` (the name `image.crop` reads), which a commit with a target size keeps in place of
    /// the Preferences interpolation; a step with a target size and no method records the engine's default, bicubic.
    /// `None` when the step records neither, so a target size the user adds takes the preference.
    pub(crate) resample: Option<&'static str>,
    /// The frame the step opened on when it recorded no rectangle: the selection's bounds, else the whole canvas.
    /// Left as it is, `image.crop` is sent no rectangle: it crops to the selection, which leaves an artboard alone where
    /// an explicit rectangle fits the canvas artboard to it, and with no selection it refuses ("nothing to crop") as the
    /// step does without its dialog, instead of cropping to the whole canvas.
    pub(crate) rectless_frame: Option<Rect>,
    /// The step's recorded Content-Aware Fill is still the Fill in the options. The app's sync of the options (which puts
    /// Fill back on Background where the manual control is unavailable) leaves it alone until the user picks another Fill,
    /// as `image.crop` fills for the step whatever the manual control offers.
    pub(crate) content_aware: bool,
}

/// What opening an action's Crop step gives the runner to bind to its paused playback.
pub(crate) struct OpenedActionCrop {
    pub(crate) doc: photocraft_doc::DocId,
    pub(crate) frame: CropBox,
    pub(crate) resample: Option<&'static str>,
    pub(crate) rectless_frame: Option<Rect>,
    pub(crate) content_aware: bool,
}

/// The crop host kept at `app.canvas_tools.crop`: the framework tool, the hand-over of the key focus and the frames the
/// options made.
#[derive(Default)]
pub(crate) struct CropHost {
    /// The Crop tool, with the pending frame and its history.
    pub(crate) tool: CropTool,
    /// The frames a ratio, size or preset made from an unedited one, for [`edited`]: all that the box's Undo and Redo
    /// can bring back.
    chosen: Vec<CropBox>,
    /// A ratio, a size or Selection was chosen with the pointer: the canvas takes the key focus from the control it left
    /// it on, so the next Enter applies the crop instead of opening the list again (#27078).
    pub(crate) canvas_focus_pending: bool,
}

/// What one pass of the Crop tool needs from the app, taken before the app is lent to the tool host.
pub(crate) struct CropRun {
    settings: CropSettings,
    document: CropDocument,
    nudge_pause: Option<f64>,
}

impl CropRun {
    /// The run for this pass; `None` unless the Crop tool is current on a document.
    pub(crate) fn of(app: &PhotocraftApp) -> Option<CropRun> {
        if app.ui.tool != Tool::Crop {
            return None;
        }
        Some(CropRun { settings: settings(app), document: document(app)?, nudge_pause: None })
    }

    /// The tool's input for the pass on `ctx`.
    pub(crate) fn input<'a>(&'a self, ctx: &'a egui::Context) -> CropInput<'a> {
        CropInput::new(ctx, &self.settings, &self.document).nudge_pause(self.nudge_pause)
    }
}

/// The units of the app's root scope, for code that runs outside a pass.
pub(crate) fn units(app: &PhotocraftApp) -> Units {
    Env::of_root(app.ctx()).units()
}

/// The crop bar's words, for code that runs outside a pass.
pub(crate) fn words(app: &PhotocraftApp) -> std::sync::Arc<CropBarWords> {
    Env::of_root(app.ctx()).words::<CropBarWords>()
}

/// The active document always deletes cropped pixels (Indexed, Bitmap and Multichannel): Delete Cropped Pixels shows
/// greyed and checked and the tool crops as with it on, as `image.crop` does (#17676).
pub(crate) fn delete_forced(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| photocraft_engine::image_cmds::crop_deletes_always(st.doc.mode))
}

/// Why the Fill select's Content-Aware Fill entry is greyed, `None` while it can be picked (#17686): it needs exactly
/// one selected layer (#28492), and that layer is a plain pixel layer, or the Background when that is the only layer.
/// Any other layer (a smart object, a shape, type or adjustment layer), the Background with other layers, several
/// selected layers of any kind or no selected layer greys it. `None` without a document, which keeps the entry as it is.
pub(crate) fn content_aware_unavailable(app: &PhotocraftApp) -> Option<String> {
    let st = app.session.active()?;
    if st.selected_layers().len() > 1 {
        return Some("Content-Aware Fill is unavailable with more than one layer selected".to_string());
    }
    let Some(layer) = st.active_layer().and_then(|id| st.doc.layer(id)) else {
        return Some("Content-Aware Fill is unavailable with no layer selected".to_string());
    };
    if !matches!(layer.content, photocraft_doc::LayerContent::Raster(_)) {
        let kind = layer.content.kind_name().to_lowercase();
        return Some(format!("Content-Aware Fill is unavailable with {} {kind} layer active", layer.content.article()));
    }
    (st.doc.is_background(layer.id) && st.doc.layer_count() > 1)
        .then(|| "Content-Aware Fill is unavailable with the Background active while the document has other layers".to_string())
}

/// The active document has no Background layer: Fill's first entry reads Transparent also with Delete Cropped Pixels
/// on (#17688).
pub(crate) fn no_background(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.doc.background().is_none())
}

/// The options the tool works with: the stored ones, with Delete Cropped Pixels on where the document forces it. The
/// stored option keeps the user's value for the next document.
pub(crate) fn settings(app: &PhotocraftApp) -> CropSettings {
    let mut settings = app.ui.tool_options.crop.clone();
    settings.delete_pixels |= delete_forced(app);
    settings
}

/// The active document as the Crop tool sees it: identity, size, resolution and the selection's bounds on the canvas.
pub(crate) fn document(app: &PhotocraftApp) -> Option<CropDocument> {
    let st = app.session.active()?;
    let canvas = st.doc.bounds();
    let selection = st.doc.selection.as_ref().map(|s| s.content_bounds().intersect(&canvas)).filter(|b| !b.is_empty());
    let bounds = selection.map(|b| Rect::new(f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1)));
    let size = Size::new(f64::from(st.doc.size.width), f64::from(st.doc.size.height));
    // The Units preferences' column size: W and H then also take Columns (#16812).
    let units = &app.session.prefs().units_and_rulers;
    let columns = craft::ui::runtime::env::ColumnSize::new(units.column_width, units.gutter);
    Some(CropDocument::new(CropDocKey::new(st.doc.id.0), size, f64::from(st.doc.resolution_dpi)).selection(bounds).upright(upright(app)).column_size(columns))
}

/// The active document cannot be turned (a Bitmap document, #17678): `image.crop` refuses an angle there as Image
/// Rotation › Arbitrary does, so Straighten is greyed and a drag outside the frame moves it instead of turning it.
pub(crate) fn upright(app: &PhotocraftApp) -> bool {
    app.session.active().is_some() && !app.session.is_enabled("image.rotation.arbitrary")
}

/// Outcome of committing one crop: whether `image.crop` ran, and the paused action to resume after `tool.applied`.
struct ApplyOutcome {
    accepted: bool,
    resume: Option<u64>,
}

/// Validates and opens the interactive Crop tool with a recorded `image.crop` step's box and options so a dialog-toggled
/// action pauses for user adjustment. Returns the target document, the recorded box, the recorded `resample` and the
/// opening frame of a step without a rectangle, so the caller can bind the paused token.
pub(crate) fn open_for_action(app: &mut PhotocraftApp, params: &Value) -> Result<OpenedActionCrop, String> {
    if app.paused_playbacks.crop.is_some() {
        return Err("Crop is already open for another action".into());
    }
    if pending(app) {
        return Err("Crop is already open".into());
    }
    if let Some(Err(why)) = photocraft_engine::commands::find("image.crop").map(|c| (c.enabled)(&app.session)) {
        return Err(why);
    }
    let st = app.session.active().ok_or("No active document")?;
    let doc_id = st.doc.id;
    let doc_crop = document(app).ok_or("No active document")?;
    let delete = match params.get("deleteCroppedPixels") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(v)) => *v,
        Some(v) => return Err(format!("`deleteCroppedPixels` must be true or false, not {v}")),
    };
    let content_aware = match params.get("contentAware") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(v)) => *v,
        Some(v) => return Err(format!("`contentAware` must be true or false, not {v}")),
    };
    let (rect, rectless_frame) = action_crop_rect(params, &doc_crop)?;
    let no_rotation =
        doc_crop.upright.then(|| app.session.disabled_reason("image.rotation.arbitrary").unwrap_or_else(|| "this document can't be turned".into()));
    let angle = action_crop_angle(params, no_rotation.as_deref())?;
    let (ratio, size, resample) = action_crop_target(params)?;

    // The step's values stand in the options bar only while it is paused: the user's own come back when it ends
    // (`restore_options`), before the steps after a committed Crop run, so a step that pauses again takes a new copy.
    if app.paused_playbacks.crop_options.is_none() {
        app.paused_playbacks.crop_options = Some(Box::new(app.ui.tool_options.crop.clone()));
    }
    let opts = &mut app.ui.tool_options.crop;
    opts.delete_pixels = delete;
    opts.fill = if content_aware { CropFill::ContentAware } else { CropFill::Background };
    opts.ratio = ratio;
    opts.ratio_fields = [0.0, 0.0];
    opts.size = size;

    crate::tool_memory::select(app, Tool::Crop);
    app.canvas_tools.crop.tool = CropTool::new();
    app.ctx().request_repaint();
    // A turned frame needs an explicit rectangle, whatever the step recorded.
    Ok(OpenedActionCrop { doc: doc_id, frame: CropBox::new(rect, angle), resample, rectless_frame: rectless_frame.filter(|_| angle == 0.0), content_aware })
}

/// Whether the paused action's recorded Content-Aware Fill stands in the options, for the sync that would put the Fill
/// back on Background where the manual control is unavailable (#17687). Picking another Fill ends it: what the user
/// picks, and picks again, follows the manual rules.
pub(crate) fn keeps_recorded_fill(app: &mut PhotocraftApp) -> bool {
    let recorded = app.ui.tool_options.crop.fill == CropFill::ContentAware;
    let Some(paused) = app.paused_playbacks.crop.as_mut() else { return false };
    paused.content_aware &= recorded;
    paused.content_aware
}

/// The frame a step opens on, and the same frame when the step recorded no rectangle (the selection's bounds, else the canvas).
fn action_crop_rect(params: &Value, doc: &CropDocument) -> Result<(Rect, Option<Rect>), String> {
    const MAX_SIDE: i32 = 300_000;
    const TOGETHER: &str = "`x`, `y`, `width` and `height` go together: pass all four as numbers of pixels, with `width` and `height` rounding to at least 1";
    let given = ["x", "y", "width", "height"].into_iter().any(|k| params.get(k).is_some_and(|v| !v.is_null()));
    if !given {
        let frame = doc.selection.unwrap_or_else(|| doc.canvas());
        return Ok((frame, Some(frame)));
    }
    // The pixel rules of `image.crop`: each number rounds to a whole pixel and must fit 32 bits; the size limit and the far
    // edges are then checked on the rounded values.
    let (x, y, w, h) = (recorded_pixel(params, "x")?, recorded_pixel(params, "y")?, recorded_pixel(params, "width")?, recorded_pixel(params, "height")?);
    let (Some(x), Some(y), Some(w), Some(h)) = (x, y, w, h) else {
        return Err(TOGETHER.into());
    };
    if w < 1 || h < 1 {
        return Err(TOGETHER.into());
    }
    if w > MAX_SIDE || h > MAX_SIDE {
        return Err(format!("{w} x {h} exceeds the {MAX_SIDE} px limit per side"));
    }
    let end = |o: i32, len: i32, ko: &str, kl: &str| {
        o.checked_add(len).ok_or_else(|| format!("`{ko}` + `{kl}` = {} is outside the 32-bit coordinate range", i64::from(o) + i64::from(len)))
    };
    let (x1, y1) = (end(x, w, "x", "width")?, end(y, h, "y", "height")?);
    Ok((Rect::new(f64::from(x), f64::from(y), f64::from(x1), f64::from(y1)), None))
}

/// A recorded pixel number as `image.crop` reads it: a whole number as it is, any other rounded, and `None` for what is
/// not a number. One past the 32-bit coordinate range is refused.
fn recorded_pixel(params: &Value, key: &str) -> Result<Option<i32>, String> {
    let Some(v) = params.get(key) else { return Ok(None) };
    let Some(n) = v.as_i64().or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f.round() as i64)) else { return Ok(None) };
    i32::try_from(n).map(Some).map_err(|_| format!("`{key}` = {n} is outside the 32-bit coordinate range"))
}

/// The recorded `angle` as `image.crop` takes it, normalised to (-180, 180], zero for none. An angle that turns the frame
/// is refused with the engine's own refusal where the document can't be turned (`no_rotation`, a Bitmap document): it is
/// never replaced by zero, which would crop other pixels than the step does.
fn action_crop_angle(params: &Value, no_rotation: Option<&str>) -> Result<f64, String> {
    /// The largest angle `image.crop` accepts; it normalises the angle itself, as the lines below do.
    const MAX_ANGLE: f64 = 3600.0;
    let Some(v) = params.get("angle").filter(|v| !v.is_null()) else { return Ok(0.0) };
    let a = v
        .as_f64()
        .filter(|a| a.is_finite() && a.abs() <= MAX_ANGLE)
        .ok_or_else(|| format!("`angle` must be a finite number of degrees within ±{MAX_ANGLE}"))?;
    let a = a.rem_euclid(360.0);
    let a = if a > 180.0 { a - 360.0 } else { a };
    if a.abs() < 1e-9 {
        return Ok(0.0);
    }
    if let Some(why) = no_rotation {
        return Err(photocraft_engine::EngineError::Disabled("image.crop".into(), why.into()).to_string());
    }
    Ok(a)
}

/// The method name `image.crop` reads for a recorded `resample`, which takes any other name as bicubic.
fn recorded_resample(name: &str) -> &'static str {
    match name {
        "none" => "none",
        "automatic" => "automatic",
        "nearest" | "nearestNeighbor" => "nearest",
        "bilinear" => "bilinear",
        "bicubicSmoother" => "bicubicSmoother",
        "bicubicSharper" => "bicubicSharper",
        "bicubicAutomatic" => "bicubicAutomatic",
        "lanczos" => "lanczos",
        "preserveDetails" => "preserveDetails",
        _ => "bicubic",
    }
}

fn action_crop_target(params: &Value) -> Result<(CropRatio, CropSizeFields, Option<&'static str>), String> {
    const MAX_SIDE: f64 = 300_000.0;
    const MAX_RES: f64 = 10_000.0;
    let side = |k: &str| -> Result<Option<f64>, String> {
        match params.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_f64()
                .filter(|n| n.is_finite() && n.fract() == 0.0 && (1.0..=MAX_SIDE).contains(n))
                .map(Some)
                .ok_or_else(|| format!("`{k}` = {v} must be a whole number of pixels from 1 to {MAX_SIDE}")),
        }
    };
    let size_pair = match (side("targetWidth")?, side("targetHeight")?) {
        (Some(w), Some(h)) => Some((w, h)),
        (None, None) => None,
        _ => return Err("`targetWidth` and `targetHeight` go together".into()),
    };
    let resolution = match params.get("resolution") {
        None | Some(Value::Null) => None,
        Some(v) => v
            .as_f64()
            .filter(|r| r.is_finite() && (1.0..=MAX_RES).contains(r))
            .map(Some)
            .ok_or_else(|| format!("`resolution` = {v} must be a number of pixels per inch from 1 to {MAX_RES}"))?,
    };
    let resample = match params.get("resample") {
        None | Some(Value::Null) => None,
        Some(v) => Some(recorded_resample(v.as_str().ok_or("`resample` must be a string")?)),
    };
    if size_pair.is_some() && resample == Some("none") {
        return Err("a `targetWidth` x `targetHeight` crop needs resampling: `resample` can't be \"none\"".into());
    }
    if let Some((w, h)) = size_pair {
        let mut fields = CropSizeFields::default();
        fields.width = Some(CropLength::new(w, UnitKind::Pixels));
        fields.height = Some(CropLength::new(h, UnitKind::Pixels));
        if let Some(r) = resolution {
            fields.resolution = format_resolution(r);
            fields.resolution_unit = ResolutionUnit::PixelsPerInch;
        }
        // A recorded target size with no method resamples with `image.crop`'s own default (bicubic), whatever the user's
        // Preferences interpolation says: confirming the step unchanged gives what it gives without its dialog.
        Ok((CropRatio::Size, fields, resample.or(Some("bicubic"))))
    } else if let Some(r) = resolution {
        let mut fields = CropSizeFields::default();
        fields.resolution = format_resolution(r);
        fields.resolution_unit = ResolutionUnit::PixelsPerInch;
        Ok((CropRatio::Size, fields, resample))
    } else {
        Ok((CropRatio::Free, CropSizeFields::default(), resample))
    }
}

fn format_resolution(r: f64) -> String {
    let s = format!("{r:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Loads the recorded action crop frame into `tool` once the tool's own pass has made its default frame, which ties the
/// frame to the document (Esc needs that to discard it). A region query or another call before that pass finds no frame
/// and leaves the recorded one waiting; so does a frame the tool refuses.
fn load_initial_action_frame(app: &mut PhotocraftApp, tool: &mut CropTool) -> bool {
    let active = app.session.active().map(|st| st.doc.id);
    let Some(paused) = app.paused_playbacks.crop.as_mut() else { return false };
    if active != Some(paused.doc) || tool.frame().is_none() {
        return false;
    }
    let Some(frame) = paused.initial_frame else { return false };
    if tool.crop_to(frame).is_none() {
        return false;
    }
    paused.initial_frame = None;
    true
}

fn ensure_action_frame_loaded(app: &mut PhotocraftApp) {
    if app.paused_playbacks.crop.is_some_and(|c| c.initial_frame.is_some()) {
        let mut tool = std::mem::take(&mut app.canvas_tools.crop.tool);
        load_initial_action_frame(app, &mut tool);
        app.canvas_tools.crop.tool = tool;
    }
}

/// The user's own Crop options while an action's Crop step shows its recorded ones, for what remembers the options.
pub(crate) fn remembered_options(app: &PhotocraftApp) -> Option<&CropSettings> {
    app.paused_playbacks.crop_options.as_deref()
}

/// Puts the user's Crop options back once no action is paused at a Crop step (committed, cancelled, abandoned or its
/// document changed), as the Crop step never touched them before it paused. Waits while a committed step's resume is
/// queued: [`drain_action_resume`] puts them back just before the rest of the action runs, so a later Crop step that
/// pauses takes a fresh copy.
pub(crate) fn restore_options(app: &mut PhotocraftApp) {
    if app.paused_playbacks.crop.is_none()
        && app.paused_playbacks.pending_crop_resume.is_none()
        && let Some(saved) = app.paused_playbacks.crop_options.take()
    {
        app.ui.tool_options.crop = *saved;
    }
}

/// Resumes a paused action whose interactive Crop step committed. Every commit (the canvas tool's, Done in the task bar,
/// the canvas menu, the bar, the menus) queues it and the next pass does it, before any canvas shows: the commit may
/// have come from inside a canvas pass, and a later step that closes or switches the document must not change what that
/// pass was still drawing for the document. It goes on only while the cropped document is still the active one. The
/// user's options come back before the rest of the action runs: a later step may set Crop options itself (a tool preset),
/// which must stay, and a later Crop step that pauses takes a fresh copy of the options then in effect.
pub(crate) fn drain_action_resume(app: &mut PhotocraftApp) {
    if let Some(token) = app.paused_playbacks.pending_crop_resume.take() {
        restore_options(app);
        resume_action(app, token);
    }
    restore_options(app);
}

/// Queues the paused action's continuation after its committed Crop step for the next pass ([`drain_action_resume`]).
fn queue_resume(app: &mut PhotocraftApp, token: u64) {
    app.paused_playbacks.pending_crop_resume = Some(token);
    app.ctx().request_repaint();
}

/// Resumes the paused action after its Crop step. The steps after it can open, close or switch documents, so the views
/// follow them before anything else draws in this pass.
fn resume_action(app: &mut PhotocraftApp, token: u64) {
    let _ = crate::actions::resume_crop_step(app, token);
    app.sync_views();
}

/// Maps what a canvas pass reported and acknowledges the crop on the tool that emitted it.
pub(crate) fn finish(app: &mut PhotocraftApp, tool: &mut CropTool, output: CropOutput) {
    let discarded = output.events.iter().any(|e| matches!(e, CropEvent::Discard(_)));
    if !discarded && load_initial_action_frame(app, tool) {
        app.ctx().request_repaint();
    }
    for event in output.events {
        if let CropEvent::Apply(commit) = event {
            let outcome = apply_commit(app, &commit);
            tool.applied(outcome.accepted);
            if let Some(token) = outcome.resume {
                queue_resume(app, token);
            }
        } else {
            handle_event(app, event);
        }
    }
}

/// Runs once per pass: while another tool is current, a drawn frame is cropped as leaving the tool does, and the view
/// is upright after it.
pub(crate) fn each_pass(app: &mut PhotocraftApp) {
    drain_action_resume(app);
    pass_of_tool(app);
    restore_options(app);
}

fn pass_of_tool(app: &mut PhotocraftApp) {
    if let Some(paused) = app.paused_playbacks.crop
        && app.session.active().map(|st| st.doc.id) != Some(paused.doc)
    {
        end_on_other_document(app, paused.token);
        return;
    }
    // Without box history nothing can bring an earlier frame back.
    if !app.canvas_tools.crop.tool.session().owns_undo() {
        app.canvas_tools.crop.chosen.clear();
    }
    if app.ui.tool == Tool::Crop {
        return;
    }
    app.canvas_tools.crop.canvas_focus_pending = false;
    let Some(document) = document(app) else { return };
    let keeps_pending = app.stylus.tool_before_eraser == Some(Tool::Crop);
    if !keeps_pending {
        ensure_action_frame_loaded(app);
    }
    let (settings, units) = (settings(app), units(app));
    let event = app.canvas_tools.crop.tool.leave(&settings, &document, &units, keeps_pending);
    // The tool drives the view only while it is picked: the view a default-mode crop turned goes upright with the
    // commit leaving the tool makes, accepted or refused, as Enter's does (#16330).
    let commits = matches!(event, Some(CropEvent::Apply(_)));
    let accepted = handle_event(app, event);
    if commits {
        upright_view(app, document.key);
        if !accepted && let Some(paused) = app.paused_playbacks.crop.take() {
            crate::actions::abandoned(app, paused.token);
        }
    } else if !keeps_pending && let Some(paused) = app.paused_playbacks.crop.take() {
        crate::actions::stopped(app, paused.token);
    }
}

/// The one commit: the menus, the bar, the task bar and the canvas menu call it. True when the document was cropped.
pub(crate) fn apply(app: &mut PhotocraftApp) -> bool {
    let applied = apply_frame(app);
    restore_options(app);
    applied
}

fn apply_frame(app: &mut PhotocraftApp) -> bool {
    if let Some(paused) = app.paused_playbacks.crop
        && app.session.active().map(|st| st.doc.id) != Some(paused.doc)
    {
        end_on_other_document(app, paused.token);
        return false;
    }
    let Some(document) = document(app) else { return false };
    ensure_action_frame_loaded(app);
    let (settings, units) = (settings(app), units(app));
    let event = app.canvas_tools.crop.tool.apply(&settings, &document, &units);
    let event = event
        .or_else(|| default_trim_frame(app).map(|frame| CropEvent::Apply(CropCommit::new(frame, &settings, &document, &units))))
        .or_else(|| app.paused_playbacks.crop.and_then(|_| frame(app)).map(|frame| CropEvent::Apply(CropCommit::new(frame, &settings, &document, &units))));
    handle_event(app, event)
}

/// The active document is no longer the one a paused action's Crop step opened on: the frame is dropped as Esc drops it, so
/// the view it turned goes upright (the tool's discard names the document the frame belongs to), and the playback ends
/// without running the steps after it on another document.
fn end_on_other_document(app: &mut PhotocraftApp, token: u64) {
    if let Some(CropEvent::Discard(key)) = app.canvas_tools.crop.tool.discard() {
        upright_view(app, key);
    }
    app.paused_playbacks.crop = None;
    app.canvas_tools.crop.tool = CropTool::new();
    crate::actions::fail_crop_doc_changed(app, token);
}

/// Drops the pending frame (Esc, the cancel button).
pub(crate) fn discard(app: &mut PhotocraftApp) {
    discard_frame(app);
    restore_options(app);
}

fn discard_frame(app: &mut PhotocraftApp) {
    let event = app.canvas_tools.crop.tool.discard();
    if event.is_some() {
        handle_event(app, event);
    } else if let Some(paused) = app.paused_playbacks.crop.take() {
        app.canvas_tools.crop.tool = CropTool::new();
        if app.session.active().map(|st| st.doc.id) == Some(paused.doc) {
            crate::actions::stopped(app, paused.token);
        } else {
            crate::actions::fail_crop_doc_changed(app, paused.token);
        }
    }
}

/// Reset: the default frame again.
pub(crate) fn reset(app: &mut PhotocraftApp) {
    let Some(document) = document(app) else { return };
    ensure_action_frame_loaded(app);
    let (settings, units) = (settings(app), units(app));
    let event = app.canvas_tools.crop.tool.reset_frame(&settings, &document, &units);
    handle_event(app, event);
}

/// Fits the frame to the options after the ratio or W × H × Resolution changed from `before`'s; `editing` while a ratio
/// field is scrubbed. The fit makes even an untouched frame a pending crop, so any other change (an overlay, the same
/// ratio again) leaves the frame alone.
pub(crate) fn refit(app: &mut PhotocraftApp, before: &CropSettings, editing: bool) {
    if same_ratio(app, before) {
        return;
    }
    let Some(document) = document(app) else { return };
    ensure_action_frame_loaded(app);
    let (settings, units) = (settings(app), units(app));
    fit(app, |tool| tool.refit(&settings, &document, &units, editing));
}

/// The options still have the ratio, its fields and the size of `before`.
fn same_ratio(app: &PhotocraftApp, before: &CropSettings) -> bool {
    let now = &app.ui.tool_options.crop;
    now.ratio == before.ratio && now.ratio_fields == before.ratio_fields && now.size == before.size
}

/// Runs a ratio or size choice of the tool, and keeps the frame it makes from an unedited one in [`CropHost::chosen`].
fn fit(app: &mut PhotocraftApp, choose: impl FnOnce(&mut CropTool) -> Option<CropEvent>) {
    let edited = edited(app);
    let host = &mut app.canvas_tools.crop;
    let event = choose(&mut host.tool);
    if !edited
        && event.is_some()
        && let Some(frame) = host.tool.frame()
        && !host.chosen.contains(&frame)
    {
        host.chosen.push(frame);
    }
    handle_event(app, event);
}

/// Escape cancelled a scrub of a ratio field over the selection's frame: the tool counts the ratio and size just put back
/// as the stored ones again, which do not shape that frame.
fn cancel_refit(app: &mut PhotocraftApp) {
    let Some(document) = document(app) else { return };
    let settings = settings(app);
    app.canvas_tools.crop.tool.cancel_refit(&settings, &document);
}

/// The options as the controls show them: no ratio or size while Selection is the chosen entry, so choosing the stored
/// one again is a change that [`refit`] fits the frame to.
pub(crate) fn shown_options(app: &PhotocraftApp) -> CropSettings {
    let mut shown = app.ui.tool_options.crop.clone();
    if app.canvas_tools.crop.tool.shows_selection_entry(&shown) {
        shown.clear();
    }
    shown
}

/// Turns the frame, or fits it to the canvas anew, after the bar's swap button swapped the two sides of `before`'s ratio
/// or size (#32929). Two equal sides stay as they are, and so does the frame: also when the options changed only in how
/// they name the ratio (Original on a square document becomes the 1 : 1 sides), as long as both give the same number.
fn swap_frame(app: &mut PhotocraftApp, before: &CropSettings) {
    if same_ratio(app, before) {
        return;
    }
    let Some(document) = document(app) else { return };
    ensure_action_frame_loaded(app);
    let (settings, units) = (settings(app), units(app));
    // A pair that gives no ratio (Free, half typed) reaches the tool.
    if let (Some(was), Some(now)) = (before.ratio_value(&document, &units), settings.ratio_value(&document, &units))
        && (was - now).abs() <= 1e-9 * was.abs().max(now.abs())
    {
        return;
    }
    fit(app, |tool| tool.swap_frame(&settings, &document, &units));
}

/// The Straighten button.
pub(crate) fn toggle_straighten(app: &mut PhotocraftApp) {
    if upright(app) {
        return;
    }
    app.canvas_tools.crop.tool.toggle_straighten();
}

/// Runs one event of the tool. True for an `Apply` that cropped the document.
pub(super) fn handle_event(app: &mut PhotocraftApp, event: impl Into<Option<CropEvent>>) -> bool {
    match event.into() {
        Some(CropEvent::Apply(commit)) => {
            let outcome = apply_commit(app, &commit);
            app.canvas_tools.crop.tool.applied(outcome.accepted);
            if let Some(token) = outcome.resume {
                queue_resume(app, token);
            }
            outcome.accepted
        }
        Some(CropEvent::Discard(key)) => {
            upright_view(app, key);
            if let Some(paused) = app.paused_playbacks.crop.take() {
                if app.session.active().map(|st| st.doc.id) == Some(paused.doc) {
                    crate::actions::stopped(app, paused.token);
                } else {
                    crate::actions::fail_crop_doc_changed(app, paused.token);
                }
            }
            false
        }
        Some(CropEvent::Settings(mut settings)) => {
            // The tool reports the options it was given: a forced Delete Cropped Pixels stays out of the stored ones.
            if delete_forced(app) {
                settings.delete_pixels = app.ui.tool_options.crop.delete_pixels;
            }
            app.ui.tool_options.crop = settings;
            false
        }
        // The tool mirrored the frame itself; Crop To has no command in the app.
        Some(CropEvent::Frame(_) | CropEvent::Straightened(_) | CropEvent::CropTo(_)) | None => false,
        Some(_) => false,
    }
}

/// The whole pixels a crop to the frame `rect` keeps, as x, y, width and height.
pub(crate) fn kept_pixels(rect: Rect) -> [f64; 4] {
    [rect.x0.round(), rect.y0.round(), rect.width().round().max(1.0), rect.height().round().max(1.0)]
}

/// Runs `image.crop` for `commit` and returns whether the document accepted it (plus any paused action to resume).
fn apply_commit(app: &mut PhotocraftApp, commit: &CropCommit) -> ApplyOutcome {
    let rect = commit.frame.rect;
    let px = |v: f64| v.round().max(1.0) as u64;
    let paused = app.paused_playbacks.crop;
    // A step without a rectangle that the user left on the frame it opened on stays one: `image.crop` then crops to the
    // selection, as it does without the dialog, and leaves an artboard alone; with no selection it refuses, as it does
    // without the dialog. Any other frame is explicit.
    let current = document(app);
    let still_there = |d: &CropDocument| d.selection == Some(rect) || (d.selection.is_none() && d.canvas() == rect);
    let keeps_origin =
        commit.frame.angle == 0.0 && paused.and_then(|p| p.rectless_frame).is_some_and(|frame| frame == rect && current.as_ref().is_some_and(still_there));
    let mut params = json!({ "deleteCroppedPixels": commit.delete_pixels });
    if !keeps_origin {
        let [x, y, width, height] = kept_pixels(rect);
        params["x"] = json!(x);
        params["y"] = json!(y);
        params["width"] = json!(px(width));
        params["height"] = json!(px(height));
    }
    if commit.fill == CropFill::ContentAware {
        params["contentAware"] = json!(true);
    }
    if commit.frame.angle != 0.0 {
        params["angle"] = json!(commit.frame.angle);
    }
    if let Some(target) = &commit.target {
        params["targetWidth"] = json!(px(target.width));
        params["targetHeight"] = json!(px(target.height));
        // A paused action's step keeps the method it recorded; the preference stands in only where none was, and where
        // the step recorded "none" (no resampling) before the user gave it a target size, which needs a method.
        let resample = paused
            .and_then(|p| p.resample)
            .filter(|method| *method != "none")
            .unwrap_or_else(|| crate::sizing::pref_resample(app.session.prefs().general.image_interpolation));
        params["resample"] = json!(resample);
        if let Some(resolution) = target.resolution {
            params["resolution"] = json!(resolution);
        }
    } else if paused.is_some()
        && app.ui.tool_options.crop.ratio == CropRatio::Size
        && let Some(resolution) = app.ui.tool_options.crop.size.resolution_ppi()
    {
        // A recorded resolution without a target size sets the document's resolution, as the step does without its dialog.
        params["resolution"] = json!(resolution);
    }
    let (result, resume) = if let Some(paused) = paused {
        if app.session.active().map(|st| st.doc.id) != Some(paused.doc) {
            app.paused_playbacks.crop = None;
            crate::actions::fail_crop_doc_changed(app, paused.token);
            return ApplyOutcome { accepted: false, resume: None };
        }
        let r = crate::actions::run_crop_step(app, paused.token, params);
        if r.is_ok() {
            app.paused_playbacks.crop = None;
        }
        (r, Some(paused.token))
    } else {
        (app.run("image.crop", params), None)
    };
    match result {
        Ok(_) => {
            if let Some(view) = app.session.active_index().and_then(|i| app.ui.views.get_mut(i)) {
                view.place(craft::ui::canvas::ViewCommands::FitOnScreen);
            }
            ApplyOutcome { accepted: true, resume }
        }
        Err(error) => {
            app.ui.status = error;
            app.ui.status_error = true;
            ApplyOutcome { accepted: false, resume: None }
        }
    }
}

/// The default mode turned the view of the document whose frame was dropped: it goes upright (Classic Mode never turns it).
fn upright_view(app: &mut PhotocraftApp, key: CropDocKey) {
    if !app.ui.tool_options.crop.image_mode() {
        return;
    }
    // `ui.views` is still in the order of `view_docs` while the documents are being synced.
    let synced = app.view_docs.iter().position(|d| d.0 == key.0);
    let index = synced.or_else(|| app.session.documents().iter().position(|st| st.doc.id.0 == key.0));
    if let Some(view) = index.and_then(|i| app.ui.views.get_mut(i)) {
        view.rotation = 0.0;
    }
}

/// A crop is pending: a frame was drawn, moved, resized, turned or keyed, not just the untouched default one.
pub fn pending(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::Crop && (app.canvas_tools.crop.tool.session().pending() || app.paused_playbacks.crop.is_some())
}

/// An action is paused at its Crop step. The Esc route calls this after the overlay's chance to take Esc, so a pass that
/// has no frame for the overlay yet (the first one after the pause) still cancels the playback.
pub(crate) fn paused_at_crop(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::Crop && app.paused_playbacks.crop.is_some()
}

/// A crop is pending and its frame was drawn or changed, not only fitted by a ratio, a size or a tool preset. Picking
/// those starts the crop too, but the tool preset picker stays usable through it (#19790, #31225).
pub(crate) fn edited(app: &PhotocraftApp) -> bool {
    let host = &app.canvas_tools.crop;
    pending(app) && host.tool.frame().is_some_and(|frame| !host.chosen.contains(&frame))
}

/// A pending crop in default mode: the document shows the Crop Preview layer in place of its layers, as Photoshop
/// does. Classic Mode keeps the real layers.
pub(crate) fn previews_layer(app: &PhotocraftApp) -> bool {
    pending(app) && app.ui.tool_options.crop.image_mode()
}

/// A press in the panel `ui` shows (the Layers panel) while a crop is pending commits the crop first, so the panel then
/// acts on the cropped document, as in Photoshop. A right press that commits opens no row menu: `true` until its
/// release, for the panel to hold its menu back. Classic Mode keeps the panel as it was (not measured there).
pub(crate) fn commit_on_panel_press(app: &mut PhotocraftApp, ui: &egui::Ui) -> bool {
    let hold = egui::Id::unique("crop-commit-holds-menu");
    let (pressed, secondary_held) = ui.input(|i| {
        let pressed = (i.pointer.primary_pressed() || i.pointer.secondary_pressed()).then(|| i.pointer.press_origin()).flatten();
        (pressed.map(|at| (at, i.pointer.secondary_pressed())), i.pointer.secondary_down() || i.pointer.secondary_released())
    });
    let mut holds = secondary_held && ui.ctx().data(|d| d.get_temp::<bool>(hold)).unwrap_or(false);
    let on_panel = |at: egui::Pos2| ui.clip_rect().intersect(ui.max_rect()).contains(at) && ui.ctx().layer_id_at(at) == Some(ui.layer_id());
    if let Some((at, secondary)) = pressed
        && on_panel(at)
        && pending(app)
        && app.ui.tool_options.crop.image_mode()
        && apply(app)
    {
        holds = secondary;
    }
    ui.ctx().data_mut(|d| d.insert_temp(hold, holds));
    holds
}

#[cfg(test)]
/// The frame is the untouched default one, not a drawn, moved, resized or turned box.
pub(crate) fn is_default_frame(app: &PhotocraftApp) -> bool {
    app.canvas_tools.crop.tool.session().is_default()
}

#[cfg(test)]
/// A drag of the frame or a Straighten line runs.
pub(crate) fn dragging(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::Crop && (app.canvas_tools.crop.tool.dragging() || app.canvas_tools.crop.tool.session().straighten().on())
}

#[cfg(test)]
/// The Straighten line is armed or held.
pub(crate) fn straightening(app: &PhotocraftApp) -> bool {
    app.canvas_tools.crop.tool.straighten_armed() || app.canvas_tools.crop.tool.session().straighten().on()
}

/// The untouched canvas may be explicitly applied to delete pixels lying outside it.
/// It is still a default frame, so leaving the tool never commits it.
pub(super) fn default_trim_frame(app: &PhotocraftApp) -> Option<CropBox> {
    use craft::draw::ui::crop::CropRatio;

    let settings = &app.ui.tool_options.crop;
    let tool = &app.canvas_tools.crop.tool;
    let session = tool.session();
    if app.ui.tool != Tool::Crop
        || !(settings.delete_pixels || delete_forced(app))
        || settings.ratio != CropRatio::Free
        || !session.is_default()
        || session.from_selection()
        || session.dismissed()
        || tool.dragging()
        || tool.straighten_armed()
    {
        return None;
    }
    let st = app.session.active()?;
    let canvas = st.doc.bounds();
    let frame = tool.frame()?;
    let full = Rect::new(0.0, 0.0, f64::from(canvas.width()), f64::from(canvas.height()));
    if frame.angle != 0.0 || frame.rect != full {
        return None;
    }

    // The options bar can ask several times per pass. Scan only when the document changes.
    let key = egui::Id::unique("crop-default-has-outside-pixels");
    let stamp = (st.doc.id, st.revision);
    let cached = app.ctx().data(|d| d.get_temp::<((photocraft_doc::DocId, u64), bool)>(key)).filter(|(cached, _)| *cached == stamp);
    let outside = cached.map(|(_, outside)| outside).unwrap_or_else(|| {
        let clips = |surface: &photocraft_raster::Surface| {
            let bounds = photocraft_compose::bounds::content_bounds(surface);
            !bounds.is_empty() && !canvas.contains_rect(&bounds)
        };
        // These are the surfaces cropped by image.crop with Delete Cropped Pixels enabled.
        let outside = st.doc.walk().into_iter().any(|(_, _, layer)| {
            matches!(&layer.content, photocraft_doc::LayerContent::Raster(surface) if clips(surface))
                || layer.fill_cache.as_ref().is_some_and(|cache| clips(&cache.surface))
                || layer.video.as_ref().is_some_and(|video| video.frames.iter().chain(video.original_frames.iter().flatten()).any(clips))
        });
        app.ctx().data_mut(|d| d.insert_temp(key, (stamp, outside)));
        outside
    });
    if outside { frame_on_document(session, stamp.0) } else { None }
}

fn frame_on_document(session: &craft::draw::ui::crop::CropSession, doc: photocraft_doc::DocId) -> Option<CropBox> {
    // The SDK's owner check drops stale frames. Check a copy so the UI does not change tool state
    // if a document switch occurs before the canvas pass updates the frame.
    let mut session = session.clone();
    let _ = session.for_document(CropDocKey::new(doc.0));
    session.frame()
}

/// The frame after the last pass (or the recorded frame waiting for the first pass of a paused action Crop step).
pub fn frame(app: &PhotocraftApp) -> Option<CropBox> {
    app.paused_playbacks.crop.and_then(|c| c.initial_frame).or_else(|| app.canvas_tools.crop.tool.frame())
}

/// The canvas shows the pixels past its edges under the shield. Default mode only: in Classic Mode the frame lies over
/// the pasteboard and the layers stop at the canvas edge, as in Photoshop.
pub(crate) fn shows_beyond_canvas(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::Crop && app.ui.tool_options.crop.image_mode() && app.canvas_tools.crop.tool.shows_beyond_canvas()
}

/// The colour the area a crop adds past the canvas previews in (`shows_beyond_canvas`): the background colour on a
/// visible Background with Delete Cropped Pixels on, whatever Fill is (Content-Aware Fill makes its pixels on commit,
/// #28488). `None` previews transparency (Delete off turns the Background into a layer).
pub(crate) fn grown_fill(app: &PhotocraftApp, doc: &photocraft_doc::Document) -> Option<[f32; 4]> {
    let fills = settings(app).delete_pixels && doc.background().is_some_and(|layer| layer.visible);
    fills.then_some(app.session.tools.background)
}

/// Whether the preview of `doc` past the canvas cuts the layers at the frame, as the commit does with Delete Cropped
/// Pixels on. Not for Content-Aware Fill on a visible Background: that cut would fill the new area with a colour.
pub(crate) fn preview_deletes(app: &PhotocraftApp, doc: &photocraft_doc::Document) -> bool {
    let crop = settings(app);
    crop.delete_pixels && (crop.fill == CropFill::Background || !doc.background().is_some_and(|layer| layer.visible))
}

/// The active layer can't take Fill: Content-Aware Fill ([`content_aware_unavailable`] has a reason).
pub(crate) fn content_aware_fill_greyed(app: &PhotocraftApp) -> bool {
    content_aware_unavailable(app).is_some()
}

/// Show Cropped Area is off with the Crop tool showing a frame: nothing outside it shows.
pub(crate) fn hides_canvas_edge(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::Crop && frame(app).is_some() && !app.ui.tool_options.crop.shield.shows_cropped_area()
}

/// The selection's marching ants are hidden, as in the reference application: the untouched frame of the selection shows
/// in their place, and a pending crop hides them until it ends. Classic Mode keeps them, and so does a document the frame
/// was not made for (the first pass after a switch).
pub(crate) fn hides_ants(app: &PhotocraftApp) -> bool {
    let session = app.canvas_tools.crop.tool.session();
    let own = session.frame_document().is_some_and(|key| app.session.active().is_some_and(|st| key == CropDocKey::new(st.doc.id.0)));
    own && moves_view(app) && !session.dismissed() && (session.pending() || session.from_selection())
}

/// The gestures move and turn the image rather than the frame (default mode with the Crop tool).
pub(crate) fn moves_view(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::Crop && app.ui.tool_options.crop.image_mode()
}

/// The Crop tool drives the view: it shows a frame on the active document.
pub(crate) fn turns_view(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::Crop && frame(app).is_some() && app.session.active().is_some()
}

/// The Info panel's W and H while the Crop tool shows a frame: its own size before any turn.
pub fn info_size(app: &PhotocraftApp) -> Option<[f64; 2]> {
    if app.ui.tool != Tool::Crop {
        return None;
    }
    let r = frame(app)?.rect;
    let (w, h) = (r.width(), r.height());
    (w.is_finite() && h.is_finite()).then(|| [w.round().max(1.0), h.round().max(1.0)])
}

/// While the Crop tool has box history, Undo/Redo step the box, not the document. `Some(enabled)` for those commands,
/// else `None` so the caller falls back to document history.
pub fn is_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    let session = app.canvas_tools.crop.tool.session();
    if app.ui.tool != Tool::Crop || !session.owns_undo() {
        return None;
    }
    match id {
        "edit.undo" => Some(session.can_undo()),
        "edit.redo" => Some(session.can_redo()),
        "edit.toggleLastState" => Some(false),
        _ => None,
    }
}

/// An open Crop tool frame is committed by Image › Crop, selection or not (#30441): `Some(a document is open and no
/// background job would refuse the command)` for that command while a frame is pending, else `None`.
pub fn commit_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    (id == "image.crop" && pending(app)).then(|| app.session.active().is_some() && app.session.job_conflict_reason(id).is_none())
}

/// Intercepts Undo/Redo/Toggle Last State while the Crop tool owns box history, for every caller (menus, shortcuts, the
/// control channel).
pub fn intercept(app: &mut PhotocraftApp, id: &str) -> Option<Result<Value, String>> {
    if holds_history(app, id) {
        return Some(Err("Commit or cancel the crop first".into()));
    }
    if app.ui.tool != Tool::Crop || !app.canvas_tools.crop.tool.session().owns_undo() {
        return None;
    }
    match id {
        "edit.undo" => {
            app.canvas_tools.crop.tool.undo();
            Some(Ok(Value::Null))
        }
        "edit.redo" => {
            app.canvas_tools.crop.tool.redo();
            Some(Ok(Value::Null))
        }
        "edit.toggleLastState" => Some(Err("Commit or cancel the crop first".into())),
        _ => None,
    }
}

/// A History jump waits for a drawn frame: it would resize the document under the frame, which keeps its coordinates.
pub fn holds_history(app: &PhotocraftApp, id: &str) -> bool {
    pending(app) && matches!(id, "history.selectState" | "history.selectSnapshot" | "history.stepBackward" | "history.stepForward" | "history.deleteState")
}

/// Why [`blocks`] greys a command (English; shown translated).
pub(crate) const COMMIT_FIRST: &str = "commit or cancel the current crop first";

/// Menu commands Photoshop greys out while a crop is pending, until it is committed or cancelled.
pub fn blocks(app: &PhotocraftApp, id: &str) -> bool {
    pending(app) && !available_while_pending(id)
}

/// Whether command `id` still runs while a crop is pending: everything except Close, Save, Save As, Save a Copy; Undo,
/// Redo, Toggle Last State, Search; Image › Crop; Manage Plugins…; the View menu but Proof Setup, Pixel Aspect Ratio (Correction), 32-bit
/// Preview Options, Flip Horizontal and Screen Mode; the Window menu but Workspace and Adjustments; Help but System Info.
pub(crate) fn available_while_pending(id: &str) -> bool {
    if id.starts_with("workspace.") {
        return false;
    }
    if let Some(v) = id.strip_prefix("view.") {
        let greyed = ["proofSetup.", "pixelAspectRatio", "thirtyTwoBitPreviewOptions", "flipHorizontal", "screenMode."];
        return !greyed.iter().any(|g| v.starts_with(g));
    }
    if let Some(w) = id.strip_prefix("window.") {
        return !(w.starts_with("workspace.") || w == "panel.adjustments");
    }
    if id.starts_with("help.") {
        return id != "help.systemInfo";
    }
    matches!(
        id,
        "file.close"
            | "file.save"
            | "file.saveAs"
            | "file.saveACopy"
            | "file.exit"
            | "edit.undo"
            | "edit.redo"
            | "edit.toggleLastState"
            | "edit.search"
            | "image.crop"
            | "plugin.manage"
            | "updates.status"
    )
}

/// The Color Picker's OK for the custom shield colour (`"#rrggbb"`).
pub(crate) fn set_shield_color(app: &mut PhotocraftApp, hex: &str) -> Result<(), String> {
    let rgb = crate::color_picker_ui::parse_hex(hex).ok_or_else(|| format!("not a colour: {hex}"))?;
    let shield = &mut app.ui.tool_options.crop.shield;
    shield.custom_color = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    shield.color = ShieldColor::Custom;
    Ok(())
}

#[cfg(test)]
mod default_canvas_trim_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod delete_forced_tests;

#[cfg(test)]
#[path = "crop_ui_live_fill_tests.rs"]
mod live_fill_tests;
