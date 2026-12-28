use craft::imaging::ui::live_preview::{PreviewSession, settings_hash};
use craft::ui::canvas::PixelRect;
use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::color_cmds::ColorExt;

use super::display::canvas_display;
use super::textures::texture_buffer;
use super::{Document, PhotocraftApp};
use photocraft_doc::LayerContent;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod duotone_preview_tests;
#[cfg(test)]
mod every_ink_tests;
#[cfg(test)]
mod tests;

/// The proxy factor of a live preview of filter `cmd` with `params` on `doc`, the active document:
/// reduced on a large document (Preferences › Performance › Low Resolution Previews), except for
/// filters whose features don't scale with a proxy (#2063), and never coarser than the active view,
/// so at 100 % the preview shows every pixel instead of k-pixel blocks (#6326, as adjustment
/// previews have since #5764). Zoomed out, the proxy keeps previews of large documents fast.
///
/// The in-dialog preview window ([`crate::filter_preview_ui`]) sizes its own textures from this
/// too, so the canvas and the window never disagree about the factor.
///
/// Full resolution costs a whole filter per parameter change, which only the background worker
/// absorbs. The web build has no worker and computes the preview inline on the UI thread (#1676),
/// where that would freeze the page: there the document's proxy stands. The test and
/// `PHOTOCRAFT_INLINE_JOBS` inline paths keep the cap deliberately, because `background_jobs` is
/// flipped mid-session (a shell save during `actions.play`): a factor that followed it would change
/// [`crate::filter_dialog::FilterPreviewKey`] under a finished preview and recompute it inline,
/// the very stall this avoids.
///
/// Crystallize divides its cell size evenly by the factor (#27718). On the web build a size with no
/// divisor above 1 (293) keeps the document's factor instead of dropping to full size: that preview rounds
/// its cells, and OK does not.
pub(crate) fn filter_preview_factor(app: &PhotocraftApp, doc: &Document, cmd: &str, params: &serde_json::Value) -> u32 {
    // A smart filter edit re-renders the whole stack: every stage constrains the factor.
    // The view's cap comes first: a filter that wants a divisor of its cell size (Mosaic, Crystallize) must
    // pick it at the factor the preview runs at, not before a cap that does not divide it lowers it (#27718).
    let k = filter_preview_view_limit(app, doc, crate::proxy::app_factor(app, doc));
    crate::filter_dialog::smart_preview_factor(doc, cmd, params, k, !cfg!(target_arch = "wasm32"))
}

/// Plan an ordinary filter request, preserving the Smart Filter planner when the request targets a Smart Object.
pub(crate) fn direct_filter_preview_factor(app: &PhotocraftApp, doc: &Document, cmd: &str, params: &serde_json::Value) -> u32 {
    if cmd == "filter.noise.median"
        && let Ok(id) = photocraft_engine::commands::layer_param(&app.session, params)
        && doc.layer(id).is_some_and(|layer| matches!(layer.content, photocraft_doc::LayerContent::Raster(_)))
    {
        // Check the rounded radius at the actual view ceiling. A smaller factor can fit it less well.
        let k = filter_preview_view_limit(app, doc, crate::proxy::app_factor(app, doc));
        return crate::filter_dialog::median_preview_factor(params, k);
    }
    filter_preview_factor(app, doc, cmd, params)
}

fn filter_preview_view_limit(app: &PhotocraftApp, doc: &Document, k: u32) -> u32 {
    if cfg!(target_arch = "wasm32") { k } else { crate::proxy::view_factor(k, app.current_zoom(), crate::proxy::planning_area(app, doc)) }
}

/// The open adjustment dialog (a plain one or a Smart Filter edit) while its preview shows: its dialog id and what OK
/// would run (`adjust_dialog::confirmed_command`). A plain dialog previews through `adjust_preview`'s layer path where
/// that matches the command (checked before this); every other target (a mask, the Quick Mask, a channel, a mode or
/// layer the layer path refuses) runs the command here. A compare hold shows the original, as on the layer path.
pub(crate) fn adjust_request(app: &PhotocraftApp) -> Option<(craft::ui::dialog::DialogId, String, serde_json::Value)> {
    let open = crate::adjust_dialog::open_value(app)?;
    let hosted = crate::adjust_dialog::hosted(app, open.id)?;
    if !hosted.is_previewing() || hosted.is_comparing() {
        return None;
    }
    let (cmd, params, _) = crate::adjust_dialog::confirmed_command(app, open, hosted.value(), hosted.edited()).ok()?;
    Some((open.id, cmd, params))
}

/// An open preview dialog's request: the dialog, its command and its parameters.
type PreviewRequest = (craft::ui::dialog::DialogId, String, String);

/// What the canvas shows of an open filter or adjustment dialog's preview, for the document area's version
/// (`region_versions::canvas`): the request the dialog asks for (its fields change with no command) and the result
/// on screen, with whether OK's job is running.
pub(crate) fn canvas_key(app: &PhotocraftApp) -> (Option<PreviewRequest>, Option<(usize, bool)>) {
    let request = adjust_request(app).map(|(id, command, params)| (id, command, params.to_string()));
    let shown = app.filter_preview.as_ref().map(|p| (p.result.as_ref().map_or(0, |doc| std::sync::Arc::as_ptr(doc) as usize), p.committing));
    (request, shown)
}

/// Live preview for an open filter dialog: run the filter on the proxy and upload it. With
/// background jobs (the desktop app) it computes on one background worker
/// (`filter_preview_worker`); otherwise (web, tests, `PHOTOCRAFT_INLINE_JOBS`) it keeps the
/// deterministic inline path (#1676), which also lets headless/CPU tests inspect previews
/// without a GPU texture.
pub(crate) fn ensure_filter_preview(app: &mut PhotocraftApp, idx: usize, ctx: &egui::Context) -> Option<(u32, u64, [u32; 2])> {
    // Alt+P toggles the Calculations dialog's Preview box: the pinned framework draws the box but keys no
    // shortcut to it, and the canvas pass is where a live preview is asked for (#14530).
    crate::dialogs::calculations_ui::preview_shortcut(app, ctx);
    if let Some(held) = committed_filter_preview(app, idx) {
        return held;
    }
    // Command dialogs always edit the active document. Never show their preview in another tab.
    if app.session.active_index() != Some(idx) {
        return None;
    }
    if crate::adjust_preview::on_layer(app, idx) {
        #[cfg(not(target_arch = "wasm32"))]
        app.filter_preview_worker.cancel_and_poll();
        return None;
    }
    // The open dialog with its Preview box on, whichever family hosts it; its key is the command.
    let (id, cmd, params) = match adjust_request(app) {
        Some(request) => request,
        None => hosted_param_request(app)?,
    };
    crate::actions::authorize_panel_preview(app, id, &cmd, &params).ok()?;
    // A dialog automation drove previews only what the policy lets it confirm: the preview reads
    // the same files (a Displace map, a Color Lookup file) and the client can screenshot it.
    let refused =
        crate::automation_preview::refusal(app, id, &cmd, &params).or_else(|| photocraft_engine::channel_cmds::ink_filter_refusal(&app.session, &cmd, &params));
    // Legacy Brightness/Contrast pivots at the mean luma of the pixels it adjusts: a downscaled proxy
    // would measure box-averaged pixels, so the preview carries the pivot measured on the full-size
    // pixels (#14346).
    let mean_pivot_layer = cmd.strip_prefix("image.adjustments.").and_then(|kind| {
        photocraft_engine::commands::layer_param(&app.session, &params)
            .ok()
            .filter(|layer| crate::dialogs::adjust_preview::mean_pivot_command(app, idx, *layer, kind, &params))
    });
    // Every session keeps the proxy and reuses the full-size pivot, measured once, until the document,
    // layer or selection changes. The desktop worker measures an uncached one itself, off the UI thread.
    let pivot = mean_pivot_layer.filter(|_| refused.is_none()).map(|layer| mean_pivot_plan(app, idx, layer, &params));
    let st = app.session.documents().get(idx)?;
    let bounds = st.doc.bounds();
    // Fade previews at full size: it blends one area, like OK does, and has no proxy (#8230).
    let full_size = cmd == FADE || (mean_pivot_layer.is_some() && refused.is_some());
    let k = if full_size { 1 } else { direct_filter_preview_factor(app, &st.doc, &cmd, &params) };
    let k = if cmd == crate::dialogs::calculations_ui::COMMAND && k > 1 && !photocraft_engine::channel_cmds::calculations_proxy_faithful(&app.session, &params)
    {
        // A source a reduced copy would draw wrongly (effect sizes, uncached shapes and patterns) previews at
        // full size, as a document with a filter layer does (`proxy::app_factor`).
        1
    } else {
        k
    };
    let params = with_round_corner_layers(app, idx, &cmd, params);
    let params = match &pivot {
        Some(PivotPlan::Known { pivot, .. }) => with_legacy_pivot(params, *pivot),
        _ => params,
    };
    // While every ink is targeted the view's target names the first alone, but these filters run on all of them, or on
    // a layer with pixels (#27246). The one ink of a document without another channel is that target.
    let only_ink = st.doc.is_multichannel_inks_only() && !photocraft_engine::channel_cmds::uses_multichannel_shortcuts(&st.doc);
    let every_ink = st.channel_view.all_inks && !only_ink && photocraft_engine::channel_cmds::INK_FILTERS.contains(&cmd.as_str());
    let request = crate::filter_dialog::FilterPreviewKey {
        doc: st.doc.id,
        revision: st.revision,
        sources: crate::filter_dialog::preview_source_revisions(&app.session, &cmd, &params),
        dialog: id,
        open: app.framework.dialogs.open_serial(id).unwrap_or(0),
        active: st.active_layer,
        target: if every_ink { photocraft_engine::channel_cmds::ChannelTarget::Composite } else { st.channel_view.target },
        command: cmd,
        params,
        k,
        tool_colors: (app.session.tools.foreground, app.session.tools.background),
        scratch: crate::scratch_reads::generation(),
    };
    if let Some(error) = refused {
        // Show the document without a preview, and say why once per set of values.
        if !app.filter_preview.as_ref().is_some_and(|p| p.key == request && p.result.is_none()) {
            app.filter_preview = Some(crate::filter_dialog::FilterPreview { key: request, result: None, pane_composite: None, fast: false, committing: false });
            crate::notices::error(app, error);
        }
        return None;
    }
    app.filter_live.begin(session_of(&request), PixelRect::new(bounds.x0, bounds.y0, bounds.x1, bounds.y1));
    let key = request.doc.0 ^ (1u64 << 61);
    // Every filter's preview computes off the UI thread in the desktop app: Gaussian Blur at
    // 1000 px takes long enough to freeze the window. A refinement running for an older value is
    // cancelled at once; any other preview once the slider settles.
    #[cfg(not(target_arch = "wasm32"))]
    if app.background_jobs {
        // Native only, and this block always returns, so the request it refines (a shadow of the one above) is
        // refined only here. The key this request's pivot is (or will be) cached under: a worker measurement
        // counts only if it was measured under this same key. No mean-pivot target, no key.
        let mut request = request;
        let current_key = pivot.as_ref().and_then(PivotPlan::key).cloned();
        // The worker measures the pivot when the request has none cached (a `Measure` plan), under the request's key.
        let mut measure = match pivot {
            Some(PivotPlan::Measure { layer, legacy, key }) => Some((layer, legacy, key)),
            _ => None,
        };
        let now = crate::gpu_canvas::now_ms();
        app.filter_preview_worker.supersede(&request, now);
        if let Some((mut finished, computed)) = app.filter_preview_worker.poll() {
            match computed {
                Ok(mut computed) => {
                    // The worker measured the pivot for this preview under the key it was measured for. Only a
                    // measurement under the current request's own key is cached and applied: it then serves the
                    // current request (whose brightness and contrast may differ) and the frame is keyed by it, so the
                    // request needs no measurement of its own. An obsolete one (another layer, selection, revision,
                    // scratch or target) is neither cached nor shown; the current request keeps its measurement plan.
                    let mut obsolete = false;
                    if let Some((pivot_key, pivot)) = computed.pivot.take() {
                        if current_key.as_ref() == Some(&pivot_key) {
                            app.mean_pivot = Some((pivot_key, pivot));
                            request.params = with_legacy_pivot(request.params.clone(), pivot);
                            finished.params = with_legacy_pivot(finished.params, pivot);
                            measure = None;
                        } else {
                            obsolete = true;
                        }
                    }
                    // Mid-drag, keep showing completed frames from this target, unless the
                    // canvas already shows the requested settings (a drag out and back).
                    let show = !obsolete
                        && (finished == request
                            || (computed.result.is_some() && same_target(app, &finished) && !app.filter_preview.as_ref().is_some_and(|p| p.key == request)));
                    if show {
                        if computed.fast {
                            app.filter_preview_worker.first_frame_published(ctx);
                        }
                        publish_filter_preview(app, idx, finished, computed.result, computed.ms, computed.fast);
                    }
                }
                // Errors stay on the exact request: a value the pointer has already dragged past
                // must not raise a notice, and a still one will raise it when it is recomputed.
                Err(error) if finished == request => {
                    app.filter_preview =
                        Some(crate::filter_dialog::FilterPreview { key: finished, result: None, pane_composite: None, fast: false, committing: false });
                    crate::notices::error(app, error);
                }
                Err(_) => {}
            }
        }
        let current = app.filter_preview.as_ref().filter(|p| p.key == request);
        let refining = current.is_some_and(|p| p.fast);
        let wait_to_refine = app.filter_preview_worker.waits_to_refine(ctx, refining);
        if (current.is_none() || refining) && !wait_to_refine && !app.filter_preview_worker.busy() {
            let fast = !refining && can_preview_fast(app, &request);
            let doc = app.session.documents().get(idx)?.doc.clone();
            let documents: Vec<_> = app.session.documents().iter().map(|d| d.doc.clone()).collect();
            let color = app.session.color().settings.clone();
            let task = request.clone();
            let fade = fade_job(app, &task);
            #[cfg(test)]
            let reductions = app.filter_preview_worker.reductions.clone();
            if let Err(error) = app.filter_preview_worker.start(request.clone(), ctx.clone(), refining, move |cancel| {
                // The pivot is measured on this copy of the document, cancelled with the preview (before the draft below).
                let measured = measure.map(|(layer, legacy, key)| {
                    #[cfg(test)]
                    reductions.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let pivot = photocraft_engine::adjust_cmds::legacy_contrast_pivot_of_layer(&doc, layer, legacy, &|| cancel.cancelled());
                    (key, pivot)
                });
                let params = match &measured {
                    Some((_, pivot)) => with_legacy_pivot(task.params.clone(), *pivot),
                    None => task.params.clone(),
                };
                let draft = fast.then(|| cancel.for_fast_filter_preview());
                let cancel = draft.as_ref().unwrap_or(cancel);
                // Starts after the pivot's measurement: `ms` times the preview's own render, not a cold request end to end.
                let t0 = crate::gpu_canvas::now_ms();
                let result = match fade {
                    Some(fade) => fade.and_then(|f| f.render().ok()),
                    None => crate::filter_dialog::preview_document_for_target(
                        &doc,
                        task.active,
                        &task.command,
                        &params,
                        task.k,
                        Some(cancel),
                        task.target,
                        &documents,
                        &color,
                        Some(task.tool_colors),
                    ),
                }
                .filter(|_| !cancel.cancelled())
                .map(|doc| {
                    let buffer = canvas_buffer(&task.command, &doc);
                    (std::sync::Arc::new(doc), buffer)
                });
                crate::dialogs::filter_preview_worker::Computed {
                    fast: fast && result.is_some(),
                    result,
                    ms: crate::gpu_canvas::now_ms() - t0,
                    pivot: measured,
                }
            }) {
                app.filter_preview =
                    Some(crate::filter_dialog::FilterPreview { key: request.clone(), result: None, pane_composite: None, fast: false, committing: false });
                crate::notices::error(app, error);
            }
        }
        if app.filter_preview_worker.busy() || wait_to_refine {
            craft::ui::runtime::frame::request_repaint_after(ctx, std::time::Duration::from_millis(16).as_secs_f64());
        }
        let preview = app.filter_preview.as_ref()?;
        // Keep the last preview during a drag, but never one from another source or dialog. It is
        // drawn at its own factor, so a drag that changes the factor keeps it too (#10474).
        if !same_target(app, &preview.key) {
            return None;
        }
        let result = preview.result.as_ref()?;
        return Some((preview.key.k, key, [result.size.width, result.size.height]));
    }
    // Web and explicitly inline sessions keep the deterministic synchronous path (#1676):
    // computed inline, uploaded when a GPU texture exists, still inspectable without one.
    // Flattened once, as the background worker does; `publish_filter_preview` uploads it (#7490).
    let _ = ctx;
    if app.filter_preview.as_ref().is_none_or(|p| p.key != request) {
        let doc = app.session.documents().get(idx)?.doc.clone();
        let t0 = crate::gpu_canvas::now_ms();
        let computed = inline_preview(app, &doc, &request);
        publish_filter_preview(app, idx, request, computed, crate::gpu_canvas::now_ms() - t0, false);
    }
    let preview = app.filter_preview.as_ref()?;
    let result = preview.result.as_ref()?;
    Some((preview.key.k, key, [result.size.width, result.size.height]))
}

/// The request of the open command dialog (a filter, a Smart Filter or filter layer edit, Calculations) while its preview
/// shows: its dialog, command and parameters, as OK would run them.
fn hosted_param_request(app: &PhotocraftApp) -> Option<(craft::ui::dialog::DialogId, String, serde_json::Value)> {
    let (id, key, dialog_fields, fields) = {
        let d = app.framework.dialogs.get::<HostedParamDialog>()?;
        if !d.is_previewing() {
            return None;
        }
        let key = d.key()?.to_owned();
        // The values OK runs: a document choice is its index, a colour its hex.
        let serde_json::Value::Object(fields) = crate::filter_dialog::command_params(&key, d.fields()) else { return None };
        (d.id(), key, d.fields().clone(), fields)
    };
    // Previews edit what the command will: a targeted layer mask included (#780).
    let target = crate::dialogs::params::captured(app, &key);
    crate::filter_dialog::validate_match_color_destination(app, &key, &target, &fields).ok()?;
    crate::filter_dialog::validate_lens_blur_document(app, &key, &target, fields.get("depthMap").and_then(serde_json::Value::as_str)).ok()?;
    let (cmd, params) = if crate::smart_filter_dialog::owns(&key) {
        crate::smart_filter_dialog::blend_command(app, &target, &dialog_fields).ok()?
    } else if crate::smart_filter_dialog::is_target(&target) {
        crate::smart_filter_dialog::params_command(app, &target, &key, crate::filter_dialog::params_of(&fields)).ok()?
    } else if crate::filter_layer_dialog::is_target(&target) {
        crate::filter_layer_dialog::params_command(app, &target, crate::filter_dialog::params_of(&fields)).ok()?
    } else if key == crate::dialogs::calculations_ui::COMMAND {
        // Calculations previews the result channel as a grey image over the whole canvas, not the
        // (unchanged) post-OK document: the values run as their New Document result (#14530).
        crate::dialogs::calculations_ui::preview_request(app, &fields)?
    } else {
        (key.clone(), app.with_mask_target(&key, crate::filter_dialog::params_of(&fields)))
    };
    Some((id, cmd, params))
}

/// The inline path's preview of `request` on `doc`: the stored result and the pixels the canvas shows of it.
fn inline_preview(
    app: &PhotocraftApp,
    doc: &Document,
    request: &crate::filter_dialog::FilterPreviewKey,
) -> Option<(std::sync::Arc<Document>, photocraft_compose::Buffer)> {
    let documents: Vec<_> = app.session.documents().iter().map(|d| d.doc.clone()).collect();
    match fade_job(app, request) {
        Some(fade) => fade.and_then(|f| f.render().ok()),
        None => crate::filter_dialog::preview_document_for_target(
            doc,
            request.active,
            &request.command,
            &request.params,
            request.k,
            None,
            request.target,
            &documents,
            &app.session.color().settings,
            Some(request.tool_colors),
        ),
    }
    .map(|doc| {
        let buffer = canvas_buffer(&request.command, &doc);
        (std::sync::Arc::new(doc), buffer)
    })
}

/// The pixels the canvas shows of the preview `doc` of `command`: Image › Mode › Duotone changes no pixels, so its preview
/// is flattened with the inks on top, as the canvas shows the document after OK. The stored result stays without
/// them, for the channel views.
fn canvas_buffer(command: &str, doc: &Document) -> photocraft_compose::Buffer {
    let inked = if command == "image.mode.duotone" { photocraft_engine::mode_cmds::display_document(doc) } else { None };
    photocraft_compose::flatten(inked.as_ref().unwrap_or(doc))
}

/// Round Corners rounds every selected shape layer drawn as a path, but the preview's session selects the active
/// layer alone: the preview parameters carry the whole layer selection as `layers` for
/// `preview_document_for_target`, and the command picks the path shapes from it as OK does.
fn with_round_corner_layers(app: &PhotocraftApp, idx: usize, command: &str, mut params: serde_json::Value) -> serde_json::Value {
    if command != "shape.roundCorners" || !params.get("layer").is_none_or(serde_json::Value::is_null) {
        return params;
    }
    let Some(st) = app.session.documents().get(idx) else { return params };
    let layers: Vec<u64> = st.selected_layers().iter().map(|id| id.0).collect();
    if let Some(object) = params.as_object_mut() {
        object.insert("layers".into(), serde_json::json!(layers));
    }
    params
}

/// The params of a legacy Brightness/Contrast preview on the proxy with `pivot`, the pivot measured on
/// the full-size document (`None`: the fixed pivot), as `legacyPivot`, which
/// [`crate::filter_dialog::preview_document_for_target`] gives the command instead of its own
/// measurement of the proxy (#14346). Being in the params, it is part of the preview's key.
pub(crate) fn with_legacy_pivot(mut params: serde_json::Value, pivot: Option<f32>) -> serde_json::Value {
    if let Some(object) = params.as_object_mut() {
        object.insert(crate::filter_dialog::LEGACY_PIVOT_PARAM.into(), serde_json::json!(pivot));
    }
    params
}

/// Where a legacy Brightness/Contrast request's pivot comes from (#14346, #21590): the cache, known now,
/// or, on the desktop background worker, a measurement that worker makes off the UI thread under `key`.
enum PivotPlan {
    /// The pivot is known now: `pivot` (`None`: the fixed pivot) under `key`, or no key at all when there is no
    /// mean-pivot measurement to match. Only the desktop worker's match reads the key.
    Known {
        #[cfg(not(target_arch = "wasm32"))]
        key: Option<crate::dialogs::adjust_preview::MeanPivotKey>,
        pivot: Option<f32>,
    },
    /// Desktop background worker only: the pivot is measured off the UI thread under `key`.
    #[cfg(not(target_arch = "wasm32"))]
    Measure { layer: photocraft_doc::LayerId, legacy: bool, key: crate::dialogs::adjust_preview::MeanPivotKey },
}

#[cfg(not(target_arch = "wasm32"))]
impl PivotPlan {
    /// The [`MeanPivotKey`](crate::dialogs::adjust_preview::MeanPivotKey) the request's pivot is cached under, if it has one.
    fn key(&self) -> Option<&crate::dialogs::adjust_preview::MeanPivotKey> {
        match self {
            PivotPlan::Known { key, .. } => key.as_ref(),
            PivotPlan::Measure { key, .. } => Some(key),
        }
    }
}

/// The pivot plan of a request on `layer` (`mean_pivot_command` has routed it to the layer's pixels): the
/// cached pivot if the key matches; else, on the desktop background worker, a `Measure` plan so the UI
/// thread never scans the full-size pixels; else measured here (inline and web sessions).
fn mean_pivot_plan(app: &mut PhotocraftApp, idx: usize, layer: photocraft_doc::LayerId, params: &serde_json::Value) -> PivotPlan {
    let Some((key, _)) = crate::dialogs::adjust_preview::mean_pivot_key(app, idx, layer, params) else {
        return PivotPlan::Known {
            #[cfg(not(target_arch = "wasm32"))]
            key: None,
            pivot: None,
        };
    };
    if let Some(pivot) = crate::dialogs::adjust_preview::cached_mean_pivot(app, &key) {
        return PivotPlan::Known {
            #[cfg(not(target_arch = "wasm32"))]
            key: Some(key),
            pivot,
        };
    }
    #[cfg(not(target_arch = "wasm32"))]
    if app.background_jobs {
        let legacy = params.get("legacy").and_then(serde_json::Value::as_bool) == Some(true);
        return PivotPlan::Measure { layer, legacy, key };
    }
    let pivot = crate::dialogs::adjust_preview::mean_pivot_at_full_size(app, idx, layer, params);
    PivotPlan::Known {
        #[cfg(not(target_arch = "wasm32"))]
        key: Some(key),
        pivot,
    }
}

/// Start with a detail-preserving frame only when the preview would otherwise need
/// to process a large raster at full resolution. The user can disable the proxy
/// in Performance preferences. Other targets keep their ordinary full preview.
#[cfg(not(target_arch = "wasm32"))]
fn can_preview_fast(app: &PhotocraftApp, request: &crate::filter_dialog::FilterPreviewKey) -> bool {
    let Some(st) = app.session.active() else { return false };
    request.k == 1
        && request.target == photocraft_engine::channel_cmds::ChannelTarget::Composite
        && request.params.get("target").is_none()
        && st.doc.quick_mask.is_none()
        && st.doc.mode == photocraft_color::ColorMode::Rgb
        && st.doc.depth != photocraft_color::SampleType::F32
        && crate::proxy::app_factor(app, &st.doc) > 1
        && photocraft_engine::commands::layer_param(&app.session, &request.params)
            .ok()
            .and_then(|id| st.doc.layer(id))
            .is_some_and(|layer| matches!(layer.content, LayerContent::Raster(_)))
        && photocraft_engine::filters::params_for(&request.command, &request.params).is_some_and(|filter| filter.supports_fast_preview())
}

const FADE: &str = "edit.fade";

/// The preview session of `key`: everything that makes two requests the same target at any scale (document,
/// revision, active layer, dialog and its open, the channel target, the addressed document, layer and mask or
/// filter mask of the parameters, sources, command, tool colours and Match Color's source layer), not the other
/// parameters and not `k`. A frame of another session is foreign to the dialog's preview.
pub(crate) fn session_of(key: &crate::filter_dialog::FilterPreviewKey) -> PreviewSession {
    let layer = key.active.map_or(0, |l| l.0 + 1);
    let addressed = ["document", "layer", "target", "sourceLayer"].map(|name| key.params.get(name));
    let mut target = format!("{:?}|{:?}|{}|{:?}|{:?}", key.target, key.sources, key.command, key.tool_colors, addressed);
    if key.command == crate::dialogs::calculations_ui::COMMAND {
        // A finished frame from another source selection cannot replace this Calculations preview.
        use std::fmt::Write as _;
        // The hosted Mask group sends flat selectors, unlike the two nested sources.
        let flat_mask = ["maskDocument", "maskLayer", "maskChannel"].map(|name| key.params.get(name));
        let _ = write!(
            target,
            "|{:?}|{flat_mask:?}",
            ["source1", "source2", "mask"].map(|name| {
                let source = key.params.get(name);
                ["document", "layer", "channel"].map(|field| source.and_then(|source| source.get(field)))
            })
        );
    }
    PreviewSession::new(key.doc.0, key.revision, layer).and(key.dialog.value()).and(key.open).and(settings_hash(&[target.as_bytes()]))
}

/// Whether `key` is a preview of the open dialog's target, at any proxy factor (a frame is drawn at its own factor,
/// #10474).
pub(crate) fn same_target(app: &PhotocraftApp, key: &crate::filter_dialog::FilterPreviewKey) -> bool {
    app.filter_live.session() == Some(session_of(key))
}

/// Edit › Fade blends back towards the pixels before the last step, which only the session's
/// history holds, so its preview is captured from the session here (cheap: the copy shares its
/// tiles) and blended where filter previews compute (#8230). `None` for every other command.
fn fade_job(app: &PhotocraftApp, request: &crate::filter_dialog::FilterPreviewKey) -> Option<Option<photocraft_engine::edit_menu_cmds::FadePreview>> {
    (request.command == FADE).then(|| photocraft_engine::edit_menu_cmds::fade_preview(&app.session, &request.params).ok())
}

/// Channel overlays must use the filter's current proxy too, including on the CPU canvas.
/// The cache key changes with the completed request; unchanged frames reuse the overlay texture.
pub(crate) fn filter_channel_preview(app: &mut PhotocraftApp, idx: usize, ctx: &egui::Context) -> Option<(std::sync::Arc<Document>, u64)> {
    use std::hash::{Hash, Hasher};
    ensure_filter_preview(app, idx, ctx)?;
    let preview = app.filter_preview.as_ref()?;
    let doc = preview.result.as_ref()?.clone();
    let mut key = std::collections::hash_map::DefaultHasher::new();
    format!("{:?}", preview.key).hash(&mut key);
    preview.fast.hash(&mut key);
    Some((doc, key.finish() | (1 << 59)))
}

fn publish_filter_preview(
    app: &mut PhotocraftApp,
    idx: usize,
    request: crate::filter_dialog::FilterPreviewKey,
    computed: Option<(std::sync::Arc<photocraft_doc::Document>, photocraft_compose::Buffer)>,
    ms: f64,
    fast: bool,
) {
    let (result, buffer) = computed
        .and_then(|(result, buffer)| {
            let t0 = crate::gpu_canvas::now_ms();
            let doc = app.session.documents().get(idx)?.doc.clone();
            // Shown through the preview's own colour management, as the result will be: Assign and
            // Convert to Profile change the profile (and Convert the mode), not just the pixels.
            let (display, _) = canvas_display(app, &result, None);
            // A GPU texture is an optimisation: headless/CPU tests must still see the preview.
            if let Some(gpu) = app.gpu.as_ref() {
                gpu.upload_buffer_full(request.doc.0 ^ (1u64 << 61), &texture_buffer(display.as_deref(), &buffer), doc.depth);
            }
            let refresh = if fast { "filter-preview-fast" } else { "filter-preview" };
            app.perf.record(refresh, result.size.area(), ms, crate::gpu_canvas::now_ms() - t0);
            Some((result, buffer))
        })
        .unzip();
    let pane_composite = buffer.filter(|_| crate::filter_preview_ui::shows(&request.command));
    app.filter_preview = Some(crate::filter_dialog::FilterPreview { key: request, result, pane_composite, fast, committing: false });
}

/// The document whose colour management the canvas texture under `key` is shown through: a filter
/// preview's own result (it keeps the document's id, so Proof Colors still apply), else `doc`.
/// Assign Profile changes only the profile, so through `doc`'s its preview looked unchanged.
pub(super) fn filter_preview_display_doc(app: &PhotocraftApp, doc: &std::sync::Arc<Document>, key: u64) -> std::sync::Arc<Document> {
    if key != doc.id.0 ^ (1u64 << 61) {
        return doc.clone();
    }
    app.filter_preview.as_ref().and_then(|p| p.result.clone()).filter(|r| r.id == doc.id).unwrap_or_else(|| doc.clone())
}

/// After a filter dialog's OK: `Some(shown)` while its preview stands in for the background job
/// that commits it (the document unchanged and the job still running, for this document's views),
/// `None` otherwise (other documents' views included). A job that lands, fails or is cancelled
/// drops it.
pub(crate) fn committed_filter_preview(app: &mut PhotocraftApp, idx: usize) -> Option<Option<(u32, u64, [u32; 2])>> {
    let p = app.filter_preview.as_ref().filter(|p| p.committing)?;
    let st = app.session.documents().get(idx)?;
    if st.doc.id != p.key.doc {
        return None;
    }
    let size = p.result.as_ref().map(|r| [r.size.width, r.size.height]);
    if let Some(size) = size
        && st.revision == p.key.revision
        && app.session.job_on(p.key.doc).is_some()
    {
        return Some(Some((p.key.k, p.key.doc.0 ^ (1u64 << 61), size)));
    }
    app.filter_preview = None;
    Some(None)
}

/// Zoomed-out Image › Adjustments preview on a large document: the wgpu compositor renders the
/// reduced preview document (`adjust_preview::gpu_proxy`) into its own texture, over the target's
/// area after the first frame. Returns (factor, gpu key, dimensions) to draw.
pub(super) fn ensure_adjust_proxy(app: &mut PhotocraftApp, idx: usize, zoom: f32) -> Option<(u32, u64, [u32; 2])> {
    let frame = crate::adjust_preview::gpu_proxy(app, idx, zoom)?;
    let key = frame.doc.id.0;
    let size = [frame.doc.size.width, frame.doc.size.height];
    let gpu = app.gpu.clone()?;
    if frame.stale || !gpu.has(key, size) {
        let doc = app.session.documents().get(idx)?.doc.clone();
        let (display, _) = canvas_display(app, &doc, None);
        let r = gpu.refresh(key, &frame.doc, frame.damage, display.as_deref());
        app.perf.record(if r.kind.starts_with("gpu") { "gpu-adjust-proxy" } else { "adjust-proxy" }, r.px, r.composite_ms, r.upload_ms);
        if let Some(t) = r.gpu {
            app.perf.record_gpu(t);
        }
        crate::adjust_preview::proxy_drawn(app, &frame);
    }
    Some((frame.k, key, size))
}

/// If a live adjustment preview is active on a large document, composite it on the proxy and upload
/// it under its own GPU key. Returns (factor, gpu key, dimensions) when the proxy should be drawn.
/// `zoom` is the view's (physical screen pixels per document pixel).
pub(super) fn ensure_proxy_preview(app: &mut PhotocraftApp, idx: usize, zoom: f32) -> Option<(u32, u64, [u32; 2])> {
    app.live_adjust.as_ref()?;
    let (doc_id, opening, revision, doc) = {
        let st = app.session.documents().get(idx)?;
        (st.doc.id, st.opening, st.revision, st.doc.clone())
    };
    // A slow drag shows what it drew last until the pointer rests (#6978); the committed document is no preview.
    let (layer, params) = crate::adjust_preview::live_shown(app, &doc, revision)?;
    // Low-resolution previews off: k is 1 and the canvas shows `display_doc` (full size).
    let mut k = crate::proxy::app_factor(app, &doc);
    // Zoomed in, a proxy coarser than the screen showed the drag in k-pixel blocks (#5764): when
    // the wgpu compositor draws the full-size document, use a proxy only as coarse as the screen
    // (none at 50 % and closer). Otherwise the full size would be a CPU composite per change.
    let fine = crate::proxy::view_factor(k, zoom, crate::proxy::planning_area(app, &doc));
    if fine < k && app.gpu.as_ref().is_some_and(|g| g.supports(&doc)) {
        k = fine;
    }
    if k <= 1 || photocraft_compose::proxy::grain_needs_full_preview(&doc, layer) {
        return None;
    }
    // A proxy of a document with a spatial adjustment (Clarity and Dehaze: its blurs are counted
    // in document pixels, and the reduction can drop the brightest one), committed or previewed here, would show another picture than the result
    // on release.
    let spatial_preview = {
        let l = doc.layer(layer)?;
        let LayerContent::Adjustment(a) = &l.content else { return None };
        let kind = photocraft_engine::commands::adjustment_kind(a);
        let preview = photocraft_engine::adjust_params::from_params(kind, &params, Some(a), doc.mode).unwrap_or_else(|_| a.clone());
        photocraft_compose::adjust::spatial_reach(&preview) > 0
    };
    if spatial_preview || photocraft_compose::spatial_reach_in(&doc.layers) > 0 {
        return None;
    }
    let fresh = matches!(&app.proxy, Some((d, r, kk, _)) if *d == doc_id && *r == revision && *kk == k);
    if !fresh {
        // Built once per revision: the drag's first step does it, which a slow-drag check must not count as a step.
        let started = crate::gpu_canvas::now_ms();
        app.proxy = Some((doc_id, revision, k, std::sync::Arc::new(crate::proxy::proxy_document(&doc, k))));
        crate::adjust_preview::live_setup(app, crate::gpu_canvas::now_ms() - started);
    }
    let proxy = app.proxy.as_ref()?.3.clone();
    let key = doc_id.0 ^ (1u64 << 62);
    let hash = params.to_string().bytes().fold(k as u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64));
    if app.proxy_uploaded != Some((doc_id, hash)) {
        let l = proxy.layer(layer)?;
        let LayerContent::Adjustment(a) = &l.content else { return None };
        let kind = photocraft_engine::commands::adjustment_kind(a);
        let preview = photocraft_engine::adjust_params::layer_from_params(kind, &params, a, proxy.mode, (opening, layer)).unwrap_or_else(|_| a.clone());
        let mut p = (*proxy).clone();
        if let Some(lm) = p.layer_mut(layer) {
            lm.content = LayerContent::Adjustment(preview);
        }
        let t0 = crate::gpu_canvas::now_ms();
        let buf = photocraft_compose::flatten(&p);
        let t1 = crate::gpu_canvas::now_ms();
        let (display, _) = canvas_display(app, &doc, None);
        app.gpu.as_ref()?.upload_buffer_full(key, &texture_buffer(display.as_deref(), &buf), doc.depth);
        app.perf.record("proxy", p.size.area(), t1 - t0, crate::gpu_canvas::now_ms() - t1);
        app.proxy_uploaded = Some((doc_id, hash));
    }
    Some((k, key, [proxy.size.width, proxy.size.height]))
}
