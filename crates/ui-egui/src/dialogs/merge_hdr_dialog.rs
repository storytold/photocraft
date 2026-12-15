//! The 32-bit controls of Merge to HDR Pro; the source and manual-EV flows are unchanged.
//! The white point scales only a bounded display proxy, never the merged radiance/output.

use crate::PhotocraftApp;
use craft::ui::contract::{Bind, Show as _, ShowContainer as _};
use craft::ui::dialog::DialogId;
use craft::ui::layout_components::Stack;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;
use craft::ui::value_drag::SliderScale;
use serde_json::Value;
use std::sync::{Arc, Mutex, PoisonError};

#[path = "merge_hdr_preview_worker.rs"]
mod preview_worker;

pub const COMMAND: &str = "file.automate.mergeToHdrPro";
pub const WHITE_POINT: &str = "__whitePointPreview";
pub const TONING: &str = "toneInRaw";

struct Shown {
    image: photocraft_engine::photo_cmds::HdrPreview,
    texture: Mutex<Option<(f32, egui::TextureHandle)>>,
}
#[derive(Default)]
struct PreviewState {
    request: Option<preview_worker::Request>,
    result: Option<Result<Shown, String>>,
    attempts: i64,
}
type SharedPreview = Arc<Mutex<PreviewState>>;
#[derive(Clone, Default)]
struct Feeds {
    dialogs: Vec<(DialogId, SharedPreview)>,
    worker: Arc<Mutex<preview_worker::Worker>>,
}
fn feed_key() -> egui::Id {
    egui::Id::unique("merge-hdr-white-point-feeds")
}

/// Pump one background preparation after remembered values have been applied. Retain the worker
/// even after its dialog closes, so a noninterruptible decoder cannot overlap the next request.
pub(crate) fn feed(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let mut feeds = ctx.data_mut(|data| data.get_temp::<Feeds>(feed_key()).unwrap_or_default());
    feeds.dialogs.retain(|(id, _)| app.framework.dialogs.get_by_id::<HostedParamDialog>(*id).is_some());
    let wanted = feeds.dialogs.last().and_then(|(id, shared)| {
        let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(*id)?;
        if dialog.fields().text("mode") != Some("32") {
            return None;
        }
        let params = super::filter_dialog::command_params(COMMAND, dialog.fields());
        let mut request = serde_json::Map::new();
        for key in ["paths", "useOpenDocuments", "align", "exposures", "removeGhosts", "ghostBase"] {
            if let Some(value) = params.get(key) {
                request.insert(key.to_owned(), value.clone());
            }
        }
        let params = Value::Object(request);
        let documents = if params.get("useOpenDocuments").and_then(Value::as_bool) == Some(true) {
            app.session.documents().iter().map(|state| (state.doc.id.0, state.revision)).collect()
        } else {
            Vec::new()
        };
        let request = preview_worker::Request { dialog: *id, params, documents };
        let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
        if state.request.as_ref() != Some(&request) {
            state.request = Some(request.clone());
            state.result = None;
        }
        Some((request, Arc::clone(shared)))
    });
    let mut completed = None;
    {
        let mut worker = feeds.worker.lock().unwrap_or_else(PoisonError::into_inner);
        worker.want(wanted.as_ref().map(|(request, _)| request.clone()));
        if let Some((request, outcome)) = worker.poll()
            && let Some((_, shared)) = wanted.as_ref().filter(|(wanted, _)| *wanted == request)
        {
            // Recheck the live and captured policy before exposing a result prepared off-thread.
            let result = preview_authorized(app, request.dialog, &request.params).and(outcome).map(|image| Shown { image, texture: Mutex::new(None) });
            completed = Some(result.is_ok());
            shared.lock().unwrap_or_else(PoisonError::into_inner).result = Some(result);
        }
        if !worker.busy()
            && let Some((request, shared)) = &wanted
        {
            let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
            if state.result.is_none() {
                state.attempts = state.attempts.saturating_add(1);
                let prepared = preview_authorized(app, request.dialog, &request.params)
                    .and_then(|()| photocraft_engine::photo_cmds::hdr_preview::prepare(&app.session, &request.params).map_err(|error| error.to_string()));
                match prepared {
                    Ok(prepared) => {
                        if let Err(error) = worker.start(request.clone(), ctx.clone(), move |cancel| prepared.run(cancel).map_err(|error| error.to_string())) {
                            completed = Some(false);
                            state.result = Some(Err(error));
                        }
                    }
                    Err(error) => {
                        completed = Some(false);
                        state.result = Some(Err(error));
                    }
                }
            }
        }
        if worker.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
    }
    if let Some(ready) = completed {
        let status =
            if ready { tl!("White point preview ready.") } else { tl!("HDR preview could not be prepared. Check the source files and reopen the dialog.") };
        announce(&ctx, status.to_string(), Politeness::Polite);
    }
    for (id, shared) in &feeds.dialogs {
        let state = shared.lock().unwrap_or_else(PoisonError::into_inner);
        if state.request.is_none() {
            continue;
        }
        let ready = matches!(state.result, Some(Ok(_)));
        let error = match &state.result {
            Some(Err(error)) => error.clone(),
            _ => String::new(),
        };
        // Reset drops shell keys added after opening. Restore them even when the proxy remains valid.
        let refresh = app.framework.dialogs.get_by_id::<HostedParamDialog>(*id).is_some_and(|dialog| {
            let fields = dialog.fields();
            fields.bool("__previewReady") != Some(ready)
                || fields.int("__previewAttempts") != Some(state.attempts)
                || fields.text("__previewError") != Some(error.as_str())
        });
        if refresh {
            if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(*id) {
                dialog.set_field("__previewReady", ready.into());
                dialog.set_field("__previewAttempts", state.attempts.into());
                dialog.set_field("__previewError", error.into());
            }
            ctx.request_repaint();
        }
    }
    ctx.data_mut(|data| data.insert_temp(feed_key(), feeds));
}

fn preview_authorized(app: &PhotocraftApp, id: DialogId, request: &Value) -> Result<(), String> {
    // The source dialog checks automation reads; direct/recorded settings must retain those gates.
    crate::actions::authorize_panel_preview(app, id, COMMAND, request)?;
    crate::actions::authorize_owned(app, COMMAND, request, None, app.automation_input)
}

/// A plain linear display-only scale. The left end lowers the white point and brightens the proxy.
pub(crate) fn display_pixels(pixels: &[[f32; 4]], white: f32, position: f64) -> Vec<u8> {
    let position = if position.is_finite() { position.clamp(1.0 / 256.0, 1.0) as f32 } else { 1.0 };
    let scale = 1.0 / (white.max(0.000001) * position);
    let channel = |v: f32| (photocraft_color::convert::linear_to_srgb((v * scale).clamp(0.0, 1.0)) * 255.0).round() as u8;
    pixels.iter().flat_map(|q| [channel(q[0]), channel(q[1]), channel(q[2]), 255]).collect()
}

fn draw_preview(ui: &mut egui::Ui, shown: &Shown, tone: bool, position: f64) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(300.0, 210.0), egui::Sense::hover());
    craft::ui::display::Picture::painter(tl!("Set White Point Preview:"), craft::ui::list::ThumbAspect::SQUARE, |cx, rect| {
        paint_preview(&cx.painter, rect, shown, tone, position);
    })
    .show_at(ui, rect);
}

fn paint_preview(painter: &egui::Painter, rect: egui::Rect, shown: &Shown, tone: bool, position: f64) {
    let tokens = crate::theme::Tokens::get(painter.ctx());
    painter.rect_filled(rect, 0.0, tokens.field);
    let mut texture = shown.texture.lock().unwrap_or_else(PoisonError::into_inner);
    let key = position as f32;
    if texture.as_ref().is_none_or(|(at, _)| *at != key) {
        let rgba = display_pixels(&shown.image.pixels, shown.image.white, position);
        let image = egui::ColorImage::from_rgba_unmultiplied([shown.image.width, shown.image.height], &rgba);
        match texture.as_mut() {
            Some((at, texture)) => {
                texture.set(image, egui::TextureOptions::LINEAR);
                *at = key;
            }
            None => *texture = Some((key, painter.ctx().load_texture("hdr-white-point", image, egui::TextureOptions::LINEAR))),
        }
    }
    if let Some((_, texture)) = texture.as_ref() {
        let room = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.bottom() - 60.0));
        let scale = (room.width() / shown.image.width as f32).min(room.height() / shown.image.height as f32);
        let fitted = egui::Rect::from_center_size(room.center(), egui::vec2(shown.image.width as f32 * scale, shown.image.height as f32 * scale));
        painter.image(texture.id(), fitted, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
    }
    let histogram = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 50.0), egui::pos2(rect.right(), rect.bottom() - 8.0));
    let top = shown.image.histogram.iter().copied().max().unwrap_or(1).max(1) as f32;
    let ink = if tone { tokens.text_faint } else { tokens.text };
    for (i, count) in shown.image.histogram.iter().enumerate() {
        let x = histogram.left() + histogram.width() * i as f32 / 255.0;
        painter.line_segment(
            [egui::pos2(x, histogram.bottom()), egui::pos2(x, histogram.bottom() - histogram.height() * *count as f32 / top)],
            egui::Stroke::new(1.0, ink),
        );
    }
    for i in 0..9 {
        let x = histogram.left() + histogram.width() * i as f32 / 8.0;
        painter.line_segment(
            [egui::pos2(x, histogram.bottom() + 4.0), egui::pos2(x, histogram.bottom() + 8.0)],
            egui::Stroke::new(1.0, if tone { tokens.text_faint } else { tokens.danger }),
        );
    }
}

fn rows(rows: Vec<Param>, shown: SharedPreview) -> Vec<Param> {
    let mut rows: Vec<_> = rows
        .into_iter()
        .map(|row| {
            let row = match row.key.as_str() {
                "method" => row.enabled_when_in("mode", ["16", "8"]),
                "radius" | "strength" | "gamma" | "exposure" | "detail" | "saturation" | "shadow" | "highlight" | "vibrance" | "curve" => {
                    row.visible_when_in("mode", ["16", "8"])
                }
                _ => row,
            };
            if row.key == "mode" { row } else { row.not_remembered() }
        })
        .collect();
    let mode_at = rows.iter().position(|row| row.key == "mode").unwrap_or(rows.len());
    rows.insert(
        mode_at,
        Param::new(
            "__preset32",
            tl!("Preset"),
            ParamKind::choice(vec![("default".into(), Label::from(tl!("Default"))), ("custom".into(), Label::from(tl!("Custom")))], Some("default".into())),
        )
        .disabled()
        .visible_when("mode", "32")
        .not_remembered(),
    );
    rows.push(
        Param::custom("__whitePointImage", Label::Empty, move |ui, fields, _| {
            let state = shown.lock().unwrap_or_else(PoisonError::into_inner);
            Stack::new()
                .show(ui, |ui, _| {
                    // Full-width custom rows have no automatic caption.
                    craft::ui::display::Text::new(tl!("Set White Point Preview:")).show(ui);
                    match &state.result {
                        Some(Ok(shown)) => draw_preview(ui, shown, fields.bool(TONING).unwrap_or(true), fields.number(WHITE_POINT).unwrap_or(1.0)),
                        Some(Err(error)) => {
                            craft::ui::display::Text::new(tl!("HDR preview could not be prepared. Check the source files and reopen the dialog.")).show(ui);
                            craft::ui::display::Text::new(error.clone()).show(ui);
                        }
                        None => {
                            craft::ui::display::Text::new(tl!("Preparing the white point preview…")).show(ui);
                        }
                    }
                })
                .output
        })
        .full_width()
        .visible_when("mode", "32")
        .not_remembered(),
    );
    rows.push(
        Param::new(WHITE_POINT, tl!("White Point Preview"), ParamKind::range(1.0 / 256.0, 1.0, 1.0, SliderScale::Linear))
            .decimals(3)
            .visible_when("mode", "32")
            .enabled_when(TONING, false)
            .enabled_when("__previewReady", true)
            .not_remembered(),
    );
    rows.push(
        Param::new(TONING, tl!("Complete Toning in RAW Develop"), ParamKind::bool(true))
            .visible_when("mode", "32")
            .tooltip(tl!("Open RAW Develop to tone-map the merged image.")),
    );
    rows
}

pub(crate) fn open(app: &mut PhotocraftApp, rows_in: Vec<Param>, fields: DialogFields, fixed: Value, title: Label) -> DialogId {
    let shared = SharedPreview::default();
    let rows = rows(rows_in, Arc::clone(&shared));
    let id = super::params::open_param(app, COMMAND, fields, fixed, move |fields: &mut DialogFields| {
        crate::view_cmds::dialogs::derive_hdr_gamma(fields);
        let mode = fields.text("mode").unwrap_or("32").to_owned();
        if fields.text("__previousMode").is_some_and(|before| before != mode) && mode == "32" {
            fields.set("__preset32", "custom");
        }
        fields.set("__previousMode", mode.clone());
        let tone = mode == "32" && fields.bool(TONING).unwrap_or(true);
        let mut reset = DialogFields::new();
        reset.set(TONING, true);
        reset.set(WHITE_POINT, 1.0);
        ParamDialog::command(COMMAND, title.clone(), crate::view_cmds::dialogs::rows_for_fields(COMMAND, &rows, fields))
            .values(Bind::bound(fields))
            .reset_to(reset)
            .ok_label(Label::from(if tone { tl!("Tone in RAW Develop") } else { tl!("OK") }))
    });
    app.ctx().data_mut(|data| data.get_temp_mut_or_default::<Feeds>(feed_key()).dialogs.push((id, shared)));
    id
}

/// The generic form runner can resume an action before returning; do not tone another document or replace an editor.
pub(crate) fn handoff(app: &mut PhotocraftApp, ctx: &egui::Context, reply: &Value) -> Result<(), String> {
    if reply.get(TONING).and_then(Value::as_bool) != Some(true) {
        return Ok(());
    }
    if app.session.active().map(|state| state.doc.id.0) != reply.get("documentId").and_then(Value::as_u64) {
        return Err(tl!("The merged HDR result is no longer active. Activate it and open RAW Develop to continue toning.").to_string());
    }
    if app.raw.is_some() {
        return Err(tl!("RAW Develop is already open. Finish that edit before toning the merged result.").to_string());
    }
    super::camera_raw_ui::open(app, ctx)
}

/// Both OK paths run the final command synchronously. Retire our preview first, including an
/// in-flight decoder/solver stage, without holding the worker or egui state lock while waiting.
fn drain_preview_before_merge(ctx: &egui::Context) {
    let feeds = ctx.data(|data| data.get_temp::<Feeds>(feed_key()));
    let Some(feeds) = feeds else { return };
    let terminal = feeds.worker.lock().unwrap_or_else(PoisonError::into_inner).cancel_for_merge();
    if let Some(terminal) = terminal {
        #[cfg(not(target_arch = "wasm32"))]
        let _ = terminal.recv();
        // The browser preparation already ran inline; never wait on the browser event loop.
        #[cfg(target_arch = "wasm32")]
        let _ = terminal.try_recv();
    }
}

pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, mut result: ParamResult) {
    for key in [WHITE_POINT, "__whitePointImage", "__preset32", "__previousMode", "__previewReady", "__previewAttempts", "__previewError"] {
        result.fields.remove(key);
    }
    drain_preview_before_merge(ctx);
    let outcome = super::filter_dialog::run_command(app, ctx, COMMAND, result).and_then(|reply| handoff(app, ctx, &reply));
    // A refused/failed editor leaves the already merged, converted and flattened result open.
    if let Err(error) = outcome {
        crate::notices::error(app, error);
    }
}

/// Hold only the next native preparation for deterministic tests of the real dialog pump.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(super) fn hold_next_preview(ctx: &egui::Context) -> (std::sync::mpsc::SyncSender<()>, std::sync::mpsc::Receiver<photocraft_engine::jobs::JobCtx>) {
    let feeds = ctx.data_mut(|data| data.get_temp::<Feeds>(feed_key()).unwrap_or_default());
    let held = feeds.worker.lock().unwrap_or_else(PoisonError::into_inner).hold_next();
    ctx.data_mut(|data| data.insert_temp(feed_key(), feeds));
    held
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(super) fn start_test_preview(
    ctx: &egui::Context,
    dialog: DialogId,
    compute: impl FnOnce(&photocraft_engine::jobs::JobCtx) -> Result<photocraft_engine::photo_cmds::HdrPreview, String> + Send + 'static,
) -> Result<(), String> {
    let feeds = ctx.data(|data| data.get_temp::<Feeds>(feed_key())).ok_or("the HDR dialog does not own a preview worker")?;
    let request = preview_worker::Request { dialog, params: Value::Null, documents: Vec::new() };
    let mut worker = feeds.worker.lock().unwrap_or_else(PoisonError::into_inner);
    worker.want(Some(request.clone()));
    worker.start(request, ctx.clone(), compute)?.then_some(()).ok_or_else(|| "the HDR preview worker did not start".into())
}
