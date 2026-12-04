use craft::imaging::ui::live_preview::{PreviewSession, settings_hash};
use craft::ui::canvas::PixelRect;
use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::color_cmds::ColorExt;

use super::display::canvas_display;
use super::textures::texture_buffer;
use super::{Document, PhotocraftApp};
use photocraft_doc::LayerContent;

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
pub(crate) fn filter_preview_factor(app: &PhotocraftApp, doc: &Document, cmd: &str, params: &serde_json::Value) -> u32 {
    // A smart filter edit re-renders the whole stack: every stage constrains the factor.
    let k = crate::filter_dialog::smart_preview_factor(doc, cmd, params, crate::proxy::app_factor(app, doc));
    if cfg!(target_arch = "wasm32") { k } else { crate::proxy::view_factor(k, app.current_zoom(), crate::proxy::planning_area(app, doc)) }
}

/// The open adjustment dialog (a plain one or a Smart Filter edit) while its preview shows: its dialog id and what OK
/// would run (`adjust_dialog::confirmed_command`). A plain dialog previews through `adjust_preview`'s layer path where
/// that matches the command (checked before this); every other target (a mask, the Quick Mask, a channel, a mode or
/// layer the layer path refuses) runs the command here. A compare hold shows the original, as on the layer path.
fn adjust_request(app: &PhotocraftApp) -> Option<(craft::ui::dialog::DialogId, String, serde_json::Value)> {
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
        return None;
    }
    // Previewing on the GPU (a layer operator): no CPU preview.
    if crate::filter_gpu_preview::on_gpu(app, idx) {
        return None;
    }
    // The open dialog with its Preview box on, whichever family hosts it; its key is the command.
    let (id, cmd, params) = if let Some(request) = adjust_request(app) {
        request
    } else {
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
        } else if key == crate::dialogs::calculations_ui::COMMAND {
            // Calculations previews the result channel as a grey image over the whole canvas, not the
            // (unchanged) post-OK document: the values run as their New Document result (#14530).
            crate::dialogs::calculations_ui::preview_request(app, &fields)
        } else {
            (key.clone(), app.with_mask_target(&key, crate::filter_dialog::params_of(&fields)))
        };
        (id, cmd, params)
    };
    crate::actions::authorize_panel_preview(app, id, &cmd, &params).ok()?;
    let st = app.session.documents().get(idx)?;
    let bounds = st.doc.bounds();
    // Fade previews at full size: it blends one area, like OK does, and has no proxy (#8230).
    let k = if cmd == FADE { 1 } else { filter_preview_factor(app, &st.doc, &cmd, &params) };
    let request = crate::filter_dialog::FilterPreviewKey {
        doc: st.doc.id,
        revision: st.revision,
        sources: crate::filter_dialog::preview_source_revisions(&app.session, &cmd, &params),
        dialog: id,
        open: app.framework.dialogs.open_serial(id).unwrap_or(0),
        active: st.active_layer,
        target: st.channel_view.target,
        command: cmd,
        params,
        k,
        tool_colors: (app.session.tools.foreground, app.session.tools.background),
        scratch: crate::scratch_reads::generation(),
    };
    app.filter_live.begin(session_of(&request), PixelRect::new(bounds.x0, bounds.y0, bounds.x1, bounds.y1));
    let key = request.doc.0 ^ (1u64 << 61);
    // Every filter's preview computes off the UI thread in the desktop app: Gaussian Blur at
    // 1000 px takes long enough to freeze the window. Once the slider settles, a preview still
    // running for an older value is cancelled.
    #[cfg(not(target_arch = "wasm32"))]
    if app.background_jobs {
        app.filter_preview_worker.supersede(&request, crate::gpu_canvas::now_ms());
        if let Some((finished, computed)) = app.filter_preview_worker.poll() {
            match computed {
                // The dialog still holds these exact parameters. Publish as before, including an
                // empty result: that is how a filter which no longer applies clears the canvas.
                Ok(computed) if finished == request => publish_filter_preview(app, idx, finished, computed.result, computed.ms),
                // Mid-drag, a frame for the value the pointer has just left is what makes the
                // canvas follow the drag. Three things have to hold for it: it belongs to this
                // preview (at any proxy factor: it is drawn at its own, and a radius drag can move
                // the factor, #10474), it has a frame to show (an empty one would blank a good
                // preview), and it must not displace a frame that is already exact for the dialog,
                // which is what a slider dragged out and back would otherwise make the canvas do.
                Ok(computed) if same_target(app, &finished) && computed.result.is_some() && !app.filter_preview.as_ref().is_some_and(|p| p.key == request) => {
                    publish_filter_preview(app, idx, finished, computed.result, computed.ms);
                }
                Ok(_) => {}
                // Errors stay on the exact request: a value the pointer has already dragged past
                // must not raise a notice, and a still one will raise it when it is recomputed.
                Err(error) if finished == request => {
                    app.filter_preview = Some(crate::filter_dialog::FilterPreview {
                        key: finished,
                        result: None,
                        flat: None,
                        uploaded: photocraft_geom::Rect::EMPTY,
                        committing: false,
                    });
                    crate::notices::error(app, error);
                }
                Err(_) => {}
            }
        }
        let fresh = app.filter_preview.as_ref().is_some_and(|p| p.key == request);
        if !fresh && !app.filter_preview_worker.busy() {
            let doc = app.session.documents().get(idx)?.doc.clone();
            let documents: Vec<_> = app.session.documents().iter().map(|d| d.doc.clone()).collect();
            let color = app.session.color().settings.clone();
            let task = request.clone();
            let fade = fade_job(app, &task);
            if let Err(error) = app.filter_preview_worker.start(request.clone(), ctx.clone(), move |cancel| {
                let t0 = crate::gpu_canvas::now_ms();
                let result = match fade {
                    Some(fade) => fade.and_then(|f| f.render().ok()),
                    None => crate::filter_dialog::preview_document_for_target(
                        &doc,
                        task.active,
                        &task.command,
                        &task.params,
                        task.k,
                        Some(cancel),
                        task.target,
                        &documents,
                        &color,
                        Some(task.tool_colors),
                    ),
                }
                .map(|doc| {
                    let buffer = photocraft_compose::flatten(&doc);
                    (std::sync::Arc::new(doc), buffer)
                });
                crate::dialogs::filter_preview_worker::Computed { result, ms: crate::gpu_canvas::now_ms() - t0 }
            }) {
                app.filter_preview = Some(crate::filter_dialog::FilterPreview {
                    key: request.clone(),
                    result: None,
                    flat: None,
                    uploaded: photocraft_geom::Rect::EMPTY,
                    committing: false,
                });
                crate::notices::error(app, error);
            }
        }
        if app.filter_preview_worker.busy() {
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
        let documents: Vec<_> = app.session.documents().iter().map(|d| d.doc.clone()).collect();
        let t0 = crate::gpu_canvas::now_ms();
        let computed = match fade_job(app, &request) {
            Some(fade) => fade.and_then(|f| f.render().ok()),
            None => crate::filter_dialog::preview_document_for_target(
                &doc,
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
            let buffer = photocraft_compose::flatten(&doc);
            (std::sync::Arc::new(doc), buffer)
        });
        publish_filter_preview(app, idx, request, computed, crate::gpu_canvas::now_ms() - t0);
    }
    let preview = app.filter_preview.as_ref()?;
    let result = preview.result.as_ref()?;
    Some((preview.key.k, key, [result.size.width, result.size.height]))
}

const FADE: &str = "edit.fade";

/// The preview session of `key`: everything that makes two requests the same target at any scale (document,
/// revision, active layer, dialog and its open, the channel target, the addressed document, layer and mask or
/// filter mask of the parameters, sources, command, tool colours and Match Color's source layer), not the other
/// parameters and not `k`. A frame of another session is foreign to the dialog's preview.
pub(crate) fn session_of(key: &crate::filter_dialog::FilterPreviewKey) -> PreviewSession {
    let layer = key.active.map_or(0, |l| l.0 + 1);
    let addressed = ["document", "layer", "target", "sourceLayer"].map(|name| key.params.get(name));
    let target = format!("{:?}|{:?}|{}|{:?}|{:?}", key.target, key.sources, key.command, key.tool_colors, addressed);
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
    Some((doc, key.finish() | (1 << 59)))
}

fn publish_filter_preview(
    app: &mut PhotocraftApp,
    idx: usize,
    request: crate::filter_dialog::FilterPreviewKey,
    computed: Option<(std::sync::Arc<photocraft_doc::Document>, photocraft_compose::Buffer)>,
    ms: f64,
) {
    let mut uploaded = photocraft_geom::Rect::EMPTY;
    let computed = computed.and_then(|(result, buffer)| {
        let t0 = crate::gpu_canvas::now_ms();
        let doc = app.session.documents().get(idx)?.doc.clone();
        // A GPU texture is an optimisation: headless/CPU tests must still see the preview.
        if let Some(gpu) = app.gpu.as_ref() {
            let key = request.doc.0 ^ (1u64 << 61);
            // At 100 % the canvas uploads only what its view shows (`upload_filter_preview_view`):
            // the whole result was converted and uploaded, every mip level, for every result.
            // A proxy is already small and goes up whole.
            if request.k > 1 || !gpu.reserve_buffer(key, [result.size.width, result.size.height], doc.depth) {
                // Shown through the preview's own colour management, as the result will be: Assign
                // and Convert to Profile change the profile (and Convert the mode), not the pixels.
                let (display, _) = canvas_display(app, &result, None);
                // Recorded only when it went up, so a failed upload is retried rather than taken as shown.
                if gpu.upload_buffer_full(key, &texture_buffer(display.as_deref(), &buffer), doc.depth) {
                    uploaded = result.bounds();
                }
            }
        }
        app.perf.record("filter-preview", result.size.area(), ms, crate::gpu_canvas::now_ms() - t0);
        Some((result, std::sync::Arc::new(buffer)))
    });
    let (result, flat) = computed.unzip();
    app.filter_preview = Some(crate::filter_dialog::FilterPreview { key: request, result, flat, uploaded, committing: false });
}

/// How far past the view a 100 % filter preview is uploaded, so a small pan needs nothing new.
const FILTER_PREVIEW_MARGIN: i32 = 256;

/// The pixels of `buf` inside `region` (transparent if `buf` doesn't hold them all).
pub(crate) fn crop(buf: &photocraft_compose::Buffer, region: photocraft_geom::Rect) -> photocraft_compose::Buffer {
    let r = region.intersect(&buf.rect);
    let stride = buf.rect.width() as usize;
    let (dx, w) = ((r.x0 - buf.rect.x0) as usize, r.width() as usize);
    let mut px = Vec::with_capacity(w * r.height() as usize);
    for y in r.y0..r.y1 {
        let start = (y - buf.rect.y0) as usize * stride + dx;
        px.extend_from_slice(buf.px.get(start..start + w).unwrap_or_default());
    }
    if px.len() == w * r.height() as usize { photocraft_compose::Buffer { rect: r, px } } else { photocraft_compose::Buffer::transparent(r) }
}

/// Upload the part of a 100 % filter preview that the view at `visible` (preview pixels) shows and
/// isn't on the GPU texture yet: the view plus a margin at first, then only the strips a pan
/// uncovers, cropped from the worker's composite (#5772).
pub(crate) fn upload_filter_preview_view(app: &mut PhotocraftApp, key: u64, visible: photocraft_geom::Rect) {
    let Some(gpu) = app.gpu.clone() else { return };
    let Some(p) = app.filter_preview.as_ref() else { return };
    let Some(result) = p.result.clone() else { return };
    if key != p.key.doc.0 ^ (1u64 << 61) {
        return;
    }
    // A reduced preview goes up whole when it's published, and again when nothing is recorded:
    // after Retry GPU built a new canvas (`gpu_status::retry_now` clears the record).
    if p.key.k != 1 {
        if p.uploaded.is_empty() {
            let buffer = p.flat.clone().unwrap_or_else(|| std::sync::Arc::new(photocraft_compose::flatten(&result)));
            let (display, _) = canvas_display(app, &result, None);
            let whole = gpu.upload_buffer_full(key, &texture_buffer(display.as_deref(), &buffer), result.depth);
            if let Some(p) = app.filter_preview.as_mut().filter(|_| whole) {
                p.uploaded = result.bounds();
            }
        }
        return;
    }
    let (flat, have) = (p.flat.clone(), p.uploaded);
    // View › Pattern Preview draws copies of the texture around the document, from anywhere in
    // it: all of it is uploaded, as `ensure_gpu` composites all of it.
    let want = if app.ui.view.pattern_preview { result.bounds() } else { snap_out(visible.inflate(FILTER_PREVIEW_MARGIN), 64).intersect(&result.bounds()) };
    if have.contains_rect(&want) {
        return;
    }
    let t0 = crate::gpu_canvas::now_ms();
    // A jump to a part that doesn't meet what is there uploads only the new part: the union would
    // send the whole gap between them too. What was there stays on the texture, unrecorded.
    let have = if have.intersect(&want).is_empty() { photocraft_geom::Rect::EMPTY } else { have };
    let target = have.union(&want);
    let (display, _) = canvas_display(app, &result, None);
    let mut px = 0u64;
    // A linear composite is sRGB-encoded for the texture (`texture_buffer`), so its part is copied
    // out first; otherwise the texels are converted straight from the worker's composite.
    let encodes = display.as_deref().is_some_and(|d| d.encode_srgb);
    for part in missing_rects(target, have) {
        let uploaded = match &flat {
            Some(flat) if !encodes && flat.rect.contains_rect(&part) => gpu.upload_buffer_part(key, flat, part),
            Some(flat) if flat.rect.contains_rect(&part) => gpu.upload_buffer_rect(key, &texture_buffer(display.as_deref(), &crop(flat, part))),
            _ => gpu.upload_buffer_rect(key, &texture_buffer(display.as_deref(), &photocraft_compose::render(&result, part))),
        };
        if !uploaded {
            // No texture to add to (the device was lost or the size changed): upload it whole.
            // If that fails too (an unhealthy GPU), nothing is recorded, so a later frame tries again.
            // The worker's composite when there is one: flattening again is a full CPU composite.
            let buffer = flat.clone().unwrap_or_else(|| std::sync::Arc::new(photocraft_compose::flatten(&result)));
            let whole = gpu.upload_buffer_full(key, &texture_buffer(display.as_deref(), &buffer), result.depth);
            px = if whole { result.size.area() } else { 0 };
            if let Some(p) = app.filter_preview.as_mut() {
                p.uploaded = if whole { result.bounds() } else { photocraft_geom::Rect::EMPTY };
            }
            app.perf.record("filter-preview-view", px, 0.0, crate::gpu_canvas::now_ms() - t0);
            return;
        }
        px += u64::from(part.width()) * u64::from(part.height());
    }
    if let Some(p) = app.filter_preview.as_mut() {
        p.uploaded = target;
    }
    app.perf.record("filter-preview-view", px, 0.0, crate::gpu_canvas::now_ms() - t0);
}

/// `r` grown outwards to multiples of `step`.
fn snap_out(r: photocraft_geom::Rect, step: i32) -> photocraft_geom::Rect {
    let down = |v: i32| v.saturating_sub(v.rem_euclid(step));
    let up = |v: i32| v.saturating_add((step - v.rem_euclid(step)) % step);
    photocraft_geom::Rect::new(down(r.x0), down(r.y0), up(r.x1), up(r.y1))
}

/// The parts of `target` outside `have`, as at most four rectangles (all of `target` when they
/// don't meet). `target` is expected to contain `have`.
fn missing_rects(target: photocraft_geom::Rect, have: photocraft_geom::Rect) -> Vec<photocraft_geom::Rect> {
    use photocraft_geom::Rect;
    let have = have.intersect(&target);
    if have.is_empty() {
        return vec![target].into_iter().filter(|r| !r.is_empty()).collect();
    }
    [
        Rect::new(target.x0, target.y0, target.x1, have.y0),
        Rect::new(target.x0, have.y1, target.x1, target.y1),
        Rect::new(target.x0, have.y0, have.x0, have.y1),
        Rect::new(have.x1, have.y0, target.x1, have.y1),
    ]
    .into_iter()
    .filter(|r| !r.is_empty())
    .collect()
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
    let (layer, params) = app.live_adjust.clone()?;
    let (doc_id, revision, doc) = {
        let st = app.session.documents().get(idx)?;
        (st.doc.id, st.revision, st.doc.clone())
    };
    // Low-resolution previews off: k is 1 and the canvas shows `display_doc` (full size).
    let mut k = crate::proxy::app_factor(app, &doc);
    // Zoomed in, a proxy coarser than the screen showed the drag in k-pixel blocks (#5764): when
    // the wgpu compositor draws the full-size document, use a proxy only as coarse as the screen
    // (none at 50 % and closer). Otherwise the full size would be a CPU composite per change.
    let fine = crate::proxy::view_factor(k, zoom, crate::proxy::planning_area(app, &doc));
    if fine < k && app.gpu.as_ref().is_some_and(|g| g.supports(&doc)) {
        k = fine;
    }
    if k <= 1 {
        return None;
    }
    let fresh = matches!(&app.proxy, Some((d, r, kk, _)) if *d == doc_id && *r == revision && *kk == k);
    if !fresh {
        app.proxy = Some((doc_id, revision, k, std::sync::Arc::new(crate::proxy::proxy_document(&doc, k))));
    }
    let proxy = app.proxy.as_ref()?.3.clone();
    let key = doc_id.0 ^ (1u64 << 62);
    let hash = params.to_string().bytes().fold(k as u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64));
    if app.proxy_uploaded != Some((doc_id, hash)) {
        let l = proxy.layer(layer)?;
        let LayerContent::Adjustment(a) = &l.content else { return None };
        let kind = photocraft_engine::commands::adjustment_kind(a);
        let preview = photocraft_engine::adjust_params::from_params(kind, &params, Some(a), proxy.mode).unwrap_or_else(|_| a.clone());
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

#[cfg(test)]
#[path = "filter_preview_view_tests.rs"]
mod view_tests;
