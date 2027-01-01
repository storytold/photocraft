use super::METHODS;
use super::inspect::inspect;
use super::params::{
    BUTTONS, POINTER_MODIFIERS, UI_SET_FIELDS, bool_field, err, f32_field, f32_range, input_choice, input_modifiers, input_number, input_object, merged_object,
    modifiers_from, num_field, ok, uint_field,
};
use super::{ControlRequest, PhotocraftApp, Reply, Tool, Value, control_error, json, run_waiting_command};
use craft::behavior::dock::Action;
use craft::behavior::geometry::CropGuide;
use craft::behavior::kurbo::{Point, Size};
use craft::behavior::{CanvasView, PointerButton, PointerSample};
use craft::keymap::{CommandRef, Key, Mods};
use craft::ui::canvas::{ToolHost, ToolInput};
use craft::ui::runtime::windows::{WindowAction, WindowHost};
use photocraft_engine::EngineError;
use photocraft_engine::error::AutomationErrorCode;
use photocraft_engine::jobs::{CancelReport, JobId};

/// A domain handler: `Some` when it owns the request's method, `None` to let the next one try.
type Handler = fn(&mut PhotocraftApp, &egui::Context, &ControlRequest) -> Option<Reply>;

/// A validated `ui.set` field, applied after every field has parsed.
type Write = Box<dyn FnOnce(&mut PhotocraftApp)>;

pub(super) fn dispatch(app: &mut PhotocraftApp, ctx: &egui::Context, req: &ControlRequest) -> Reply {
    const HANDLERS: [Handler; 5] = [engine_methods, shell_methods, dialog_methods, input_methods, app_methods];
    HANDLERS.iter().find_map(|handler| handler(app, ctx, req)).unwrap_or_else(|| {
        control_error(EngineError::Automation {
            code: AutomationErrorCode::UnknownCommand,
            message: photocraft_engine::command_hints::unknown_method(&req.method, METHODS),
        })
    })
}

fn str_param<'a>(p: &'a Value, key: &str) -> Option<&'a str> {
    p.get(key).and_then(Value::as_str)
}

fn u64_param(p: &Value, key: &str) -> Option<u64> {
    p.get(key).and_then(Value::as_u64)
}

/// `app.save`'s `documentSave`: a document save unless `false` (the MCP bridge's `doc_export`, #16838).
fn document_save_param(p: &Value) -> std::result::Result<bool, String> {
    match p.get("documentSave") {
        None | Some(Value::Null) => Ok(true),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err("expected boolean for `documentSave`".into()),
    }
}

pub(super) fn wait_param(p: &Value) -> bool {
    p.get("wait").and_then(Value::as_bool).unwrap_or(true)
}

/// `v` read as the type `witness` has, or the error `error` says.
fn parse_like<T: serde::de::DeserializeOwned>(_witness: &T, v: &Value, error: impl FnOnce() -> String) -> std::result::Result<T, String> {
    serde_json::from_value(v.clone()).map_err(|_| error())
}

// ---- engine commands, menus and jobs ----

fn engine_methods(app: &mut PhotocraftApp, ctx: &egui::Context, req: &ControlRequest) -> Option<Reply> {
    Some(match req.method.as_str() {
        "ui.context.choose" => context_choose(app, ctx, &req.params),
        "engine.execute" | "ui.menu.invoke" => execute_command(app, ctx, req),
        "engine.commands" => Reply::from_result(engine_commands(app, &req.params)),
        // Background jobs (#210): running ones with progress, then the last few that ended.
        "jobs.list" => Reply::from_result(app.session.execute("jobs.list", json!({})).map_err(|e| e.to_string())),
        "jobs.cancel" => jobs_cancel(app, &req.params),
        "ui.menu.list" => {
            // Report the same enablement the native menu shows, so a listed item is invokable.
            let rows = crate::menus::model(app, ctx).rows().to_vec();
            ok(menu_list(app, &rows))
        }
        "ui.inspect" => ok(inspect(app, ctx)),
        _ => return None,
    })
}

/// `engine.commands {filter?}`: the command list, only the rows matching `filter` when one is given, as headless `serve` (#26174).
fn engine_commands(app: &mut PhotocraftApp, p: &Value) -> std::result::Result<Value, String> {
    let mut commands = shell_commands(app)?;
    if let (Some(filter), Some(rows)) = (str_param(p, "filter"), commands.as_array_mut()) {
        rows.retain(|row| photocraft_engine::commands::list_entry_matches(row, filter));
    }
    Ok(commands)
}

fn shell_commands(app: &mut PhotocraftApp) -> std::result::Result<Value, String> {
    let mut commands = app.run("command.list", json!({}))?;
    // Waiting Remove strokes hold commands `engine.execute` refuses, so the list reports them greyed too (#33029).
    if crate::retouch_ui::bar::strokes_wait(app)
        && let Some(rows) = commands.as_array_mut()
    {
        for row in rows.iter_mut() {
            if row["id"].as_str().is_some_and(|id| crate::retouch_ui::wait::blocks(app, id)) {
                row["enabled"] = json!(false);
                row["disabledReason"] = json!(crate::retouch_ui::wait::ANSWER_FIRST);
            } else if row["id"].as_str().is_some_and(crate::retouch_ui::wait::takes_back_stroke) {
                // Undo takes back the last stroke even when the document has no history step, as `engine.execute` and the menu do.
                row["enabled"] = json!(true);
                row["disabledReason"] = Value::Null;
            }
        }
    }
    // Free Transform opens an editor session, so its current availability comes from the shell.
    let Some(&(id, label, menu, shortcut)) = crate::menus::UI_COMMANDS.iter().find(|command| command.0 == "edit.freeTransform") else {
        return Ok(commands);
    };
    if let Some(rows) = commands.as_array_mut() {
        let enabled = crate::menus::is_enabled(app, id);
        let reason =
            (!enabled).then(|| crate::enable_rules::refusal(app, id, &Value::Null).unwrap_or_else(|| crate::shortcut_dispatch::disabled_reason(app, id)));
        let row = json!({"id": id, "label": label, "menu": menu, "shortcut": shortcut, "params": "{}",
            "enabled": enabled, "disabledReason": reason, "needsDocument": app.session.active().is_none()});
        if let Some(existing) = rows.iter_mut().find(|entry| entry["id"] == id) {
            *existing = row;
        } else {
            rows.push(row);
        }
    }
    Ok(commands)
}

/// The menu rows as `ui.menu.list` reports them: one flat entry per row, its menu path in `path`.
// The reply is flat (no `children` key): `Row` carries `path`. `color` is the Edit › Menus colour name of a tinted row.
fn menu_list(app: &PhotocraftApp, rows: &[craft::menu::Row]) -> Value {
    let colors = &app.session.prefs().menus.colors;
    Value::Array(
        rows.iter()
            .map(|row| {
                let color = row.tint.and_then(|_| colors.get(&row.command.id));
                let mut item = json!({
                    "id": row.command.id,
                    "label": row.label,
                    "path": row.path,
                    "shortcut": row.shortcut.as_ref().map(|chord| chord.to_string()),
                    "enabled": row.enabled && crate::menus::allows(app, &row.command),
                    "checked": row.kind.checked(),
                });
                if let Some(color) = color {
                    item["color"] = json!(color);
                }
                // The dash a row draws in place of its check (#18536): `checked` stays true, `mixed` tells it apart.
                if row.kind == craft::menu::ItemKind::Mixed {
                    item["mixed"] = json!(true);
                }
                item
            })
            .collect(),
    )
}

/// The id of the top hosted dialog as `ui.inspect` lists it (a decimal string).
fn top_dialog(app: &PhotocraftApp) -> Option<String> {
    app.framework.dialogs.stack().top().map(|id| id.value().to_string())
}

fn context_choose(app: &mut PhotocraftApp, ctx: &egui::Context, p: &Value) -> Reply {
    use crate::canvas_tool_menu::MenuKind;
    let Some(id) = str_param(p, "id") else { return err("missing `id`") };
    let Some(menu) = app.ui.canvas_tool_menu.as_ref() else { return err("no canvas context menu is open") };
    // A menu opened on another document closes, and its row runs nowhere (#12359).
    if !crate::canvas_tool_menu::opened_here(app, menu) {
        app.ui.canvas_tool_menu = None;
        return err("the canvas context menu was opened on another document; it is now closed");
    }
    if matches!(menu.kind, MenuKind::BrushMode { .. }) {
        return mode_menu_choose(app, id);
    }
    if !crate::canvas_tool_menu::available(app, menu, id) {
        return err("context action is unavailable");
    }
    // A pasteboard row changes a preference: the policy sees the `prefs.set` it runs.
    let (command, params) = crate::canvas_tool_menu::engine_call(app, menu, id);
    if let Some(authorize) = app.services.automation_command.as_ref()
        && let Err(error) = authorize(&command, &params)
    {
        return control_error(error);
    }
    crate::canvas_tool_menu::choose(app, ctx, id);
    ok(json!({"command": id, "dialog": top_dialog(app)}))
}

/// A row of the painting tools' Shift+right-click menu, by its English label (`brushModeMenu.choices`).
fn mode_menu_choose(app: &mut PhotocraftApp, label: &str) -> Reply {
    let item = match crate::brush_mode_menu::find(app, label) {
        Ok(item) => item,
        Err(e) => return err(e),
    };
    if let Some((command, params)) = crate::brush_mode_menu::engine_call(app, app.ui.tool, item)
        && let Some(authorize) = app.services.automation_command.as_ref()
        && let Err(error) = authorize(command, &params)
    {
        return control_error(error);
    }
    crate::brush_mode_menu::choose(app, item);
    ok(json!({"choice": label, "brushPicker": app.ui.brush_picker.is_some()}))
}

/// `engine.execute` and `ui.menu.invoke`: run command `command` (or `id`) with `params`, as the menu would or, for `engine.execute`, directly.
fn execute_command(app: &mut PhotocraftApp, ctx: &egui::Context, req: &ControlRequest) -> Reply {
    let p = &req.params;
    let Some(id) = str_param(p, "command").or(str_param(p, "id")) else {
        return Reply::Done(json!({"ok": false, "error": "missing `command`", "errorCode": "invalid_parameters"}));
    };
    if req.method == "engine.execute" && METHODS.contains(&id) && photocraft_engine::commands::find(id).is_none() {
        let error = photocraft_engine::command_hints::protocol_method_as_command(id);
        return Reply::Done(json!({"ok": false, "error": error, "errorCode": "unknown_command"}));
    }
    let params = p.get("params").cloned().unwrap_or(json!({}));
    let wait = wait_param(p);
    // A control-channel menu click must respect the same modal gate as the native menu.
    // The documented `ui` requests of Camera Raw and the full-window workspaces operate
    // the already-open one rather than click a menu. Only that continuation may pass its
    // own modal gate: one `ui` object, for the workspace that is the top of the hosted
    // stack. Both command entry points respect document ownership.
    let continuation = crate::distort_ui::modal_workspace(app) == Some(id)
        && params.as_object().is_some_and(|fields| fields.len() == 1 && fields.get("ui").is_some_and(Value::is_object))
        && app.framework.dialogs.open_dialogs().last().is_some_and(|dialog| dialog.key.as_deref() == Some(id))
        && !crate::crop_ui::blocks(app, id);
    // Deleting the selected snapshot moves the document as a click on the snapshot above does, so it is gated as one
    // (#30344); the command itself still runs as `id`.
    let gate_id = crate::panels::history::waits_as(app, id, &params);
    if !continuation && !crate::menus::allows(app, &CommandRef::new(gate_id)) {
        if crate::retouch_ui::wait::blocks(app, gate_id) {
            return control_error(EngineError::Automation {
                code: AutomationErrorCode::CommandDisabled,
                message: crate::retouch_ui::wait::ANSWER_FIRST.into(),
            });
        }
        let reason = "a modal dialog is open";
        return Reply::Done(json!({
            "ok": false, "error": "command is unavailable while a modal dialog is open", "errorCode": "command_disabled", "reason": reason,
        }));
    }
    // Under an open transform box the Layer menu is greyed whatever the params say: its commands would act on the
    // layers from before the box (#27896).
    if req.method == "ui.menu.invoke" && crate::transform_tool::greys_layer_menu(app, id) {
        return control_error(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message: crate::transform_tool::COMMIT_FIRST.into() });
    }
    // A bare click on a row `ui.menu.list` reports greyed does nothing in the menu, so it refuses here with the reason
    // instead of opening a dialog whose OK can only fail (#26187). A request with params is a call for that command and
    // goes on to its own checks, and with no document open the command's own no-document reply stands. `engine.execute`
    // of a menu-only id (Free Transform, which opens a box) runs it as that menu click, so it refuses the same (#26504).
    // Free Transform's route takes no params, so `{"x":1}` refuses too instead of skipping to the menu's own checks,
    // which miss the lock in place; other menu-only ids with params (`view.snapTo.grid {"on": true}`) are their own calls.
    let bare = params.as_object().is_none_or(serde_json::Map::is_empty);
    let menu_only = photocraft_engine::commands::find(id).is_none() && (bare || (req.method == "engine.execute" && id == "edit.freeTransform"));
    // A greyed row whose command still runs directly (Pixel Aspect Ratio Correction at square pixels, #27926) refuses
    // only the menu click.
    let available = if req.method == "engine.execute" { crate::menus::can_run } else { crate::menus::is_enabled };
    if ((req.method == "ui.menu.invoke" && bare) || menu_only)
        && app.session.active().is_some()
        && crate::menu_catalog::CATALOG.iter().any(|item| item.3 == id)
        && !available(app, id)
    {
        // The path of a missing file is for a client the policy lets revert, and so is the look at the disk.
        let allowed = || id == "file.revert" && app.services.automation_command.as_ref().is_none_or(|authorize| authorize(id, &params).is_ok());
        let reason = crate::enable_rules::refusal(app, id, &Value::Null)
            .or_else(|| allowed().then(|| crate::menus::missing_file_refusal(app, id)).flatten())
            .unwrap_or_else(|| crate::shortcut_dispatch::disabled_reason(app, id));
        return control_error(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message: reason });
    }
    // A Snap To row the menu greys, or any of them while the submenu is greyed with no document open, refuses a
    // control-channel click before it changes a saved flag: the menu's own availability check (#19605).
    if req.method == "ui.menu.invoke" && id.starts_with("view.snapTo.") && (app.session.active().is_none() || !crate::menus::is_enabled(app, id)) {
        return control_error(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message: format!("{id} is not available now") });
    }
    // A Type › OpenType row the menu greys because the run's face does not offer its feature for the run's script
    // and language, or at all for a run with no language (#32343), or because a pixel layer is selected beside the type
    // layer (#32344), refuses a control-channel click too, as the menus and shortcuts do (#18314). Only a click bound
    // to the selection, which the menu's state describes: a request that names its `layer`, `layers` or `range` is a
    // formatting request for that target and, like `engine.execute`, goes to the engine (a JSON null names nothing, as
    // the engine reads it). An unregistered id takes the unknown-command path.
    let targeted = ["layer", "layers", "range"].iter().any(|key| params.get(key).is_some_and(|value| !value.is_null()));
    if req.method == "ui.menu.invoke"
        && id.starts_with("type.openType.")
        && !targeted
        && photocraft_engine::commands::find(id).is_some()
        && !crate::menus::is_enabled(app, id)
    {
        return control_error(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message: format!("{id} is not available now") });
    }
    if req.method == "ui.menu.invoke" && id == "view.zoomOut" && crate::menus::zoom_out_at_minimum(app) {
        return control_error(EngineError::Automation {
            code: AutomationErrorCode::CommandDisabled,
            message: "Zoom Out is unavailable at the document's minimum zoom".into(),
        });
    }
    if id.starts_with("view.show.") && crate::view_cmds::is_enabled(app, id) == Some(false) {
        return err(format!("command `{id}` is not available right now"));
    }
    if let Some(authorize) = app.services.automation_command.as_ref()
        && let Err(error) = authorize(id, &params)
    {
        return control_error(error);
    }
    // `engine.execute` is programmatic: engine commands run directly with their default
    // params and never open a dialog (an agent would otherwise get a modal instead of a
    // result). `ui.menu.invoke` behaves like a menu click, so it may open the dialog.
    if req.method == "engine.execute" && photocraft_engine::commands::find(id).is_some() {
        return run_waiting_command(app, wait, |app| {
            // Waiting Remove strokes take Undo first, as in the menu: it takes back the last stroke and leaves the history.
            if crate::retouch_ui::wait::takes_back_stroke(id) && crate::retouch_ui::remove_pending_undo_last(app) {
                return Ok(json!({"strokes": app.remove_pending.len()}));
            }
            // These bypass `menus::invoke`: apply a live Type box first unless only its view changes.
            if !crate::menus::invoke::keeps_box_drag(id) {
                crate::type_box_preview::end_drag(app);
            }
            // Save a Copy and Save Contents write the path being drawn too, as from the menu (#33131).
            if let Some(done) = crate::menus::draft_before_save(app, id) {
                return done.map_err(EngineError::Other);
            }
            let revealed = (id == "layer.select").then(|| crate::layer_reveal::mark(app));
            let previous = std::mem::replace(&mut app.programmatic_playback, true);
            let missing_document = app.session.active().is_none() && matches!(id, "document.inspect" | "document.activate" | "file.close");
            let result = app.run_typed(id, params).map_err(|error| {
                if missing_document && matches!(error, EngineError::Disabled(..)) {
                    EngineError::Automation { code: AutomationErrorCode::NoDocument, message: error.to_string() }
                } else {
                    error
                }
            });
            app.programmatic_playback = previous;
            if let Some(revealed) = revealed {
                crate::layer_reveal::file(app, revealed);
            }
            result
        });
    }
    // A control-channel menu click is an automation client, not the person at the desktop:
    // while it runs, its Batch keeps Stop For Errors ending at the first failure instead of
    // parking on a question the waiting control reply cannot answer (#13667).
    run_waiting_command(app, wait, |app| {
        let previous = std::mem::replace(&mut app.control_invoked, true);
        let result = crate::menus::invoke_typed(app, ctx, id, params);
        app.control_invoked = previous;
        result
    })
}

fn jobs_cancel(app: &mut PhotocraftApp, p: &Value) -> Reply {
    let all = p.get("job").is_none_or(Value::is_null);
    match p.get("job").and_then(Value::as_u64) {
        // Same reply as the engine's `jobs.cancel`: `{cancelled: n}`, plus `notCancelled:
        // [{job, reason}]` for the jobs left running (a save already writing its file, a print).
        Some(j) if app.session.job(JobId(j)).is_some() => ok(cancel_each(app, vec![JobId(j)]).to_json()),
        Some(j) => err(format!("no running job {j}")),
        None if all => {
            let ids: Vec<_> = app.session.jobs().into_iter().map(|j| j.id).collect();
            ok(cancel_each(app, ids).to_json())
        }
        None => err("`job` must be a job id"),
    }
}

fn cancel_each(app: &mut PhotocraftApp, ids: Vec<JobId>) -> CancelReport {
    let mut report = CancelReport::default();
    for id in ids {
        match crate::jobs_ui::try_cancel(app, id) {
            Ok(()) => report.cancelled.push(id),
            Err(why) => report.refused.push((id, why)),
        }
    }
    report
}

// ---- the shell: view state, windows, GPU, focus, screenshots, notices ----

fn shell_methods(app: &mut PhotocraftApp, ctx: &egui::Context, req: &ControlRequest) -> Option<Reply> {
    let p = &req.params;
    Some(match req.method.as_str() {
        "ui.set" => ui_set(app, ctx, p),
        "ui.window.open" => {
            // A modal dialog acts on the document it opened for: switching documents under it would apply its
            // result to the wrong one (#13165).
            if app.dialog_open() {
                return Some(err("ui.window.open is unavailable while a modal dialog is open; close the dialog first"));
            }
            if let Some(d) = u64_param(p, "document")
                && !app.session.set_active(d as usize)
            {
                return Some(err(format!("no document {d}")));
            }
            // A file opened next in the same batch, with no frame in between, starts with this document's Snap To
            // targets and Pattern Preview (#19610, #32397).
            crate::view_cmds::sync_snap_to(app);
            Reply::from_result(crate::menus::invoke(app, ctx, "window.newWindowForDocument", json!({})))
        }
        "ui.window.close" => {
            let Some(id) = u64_param(p, "window") else { return Some(err("missing `window`")) };
            let before = app.ui.windows.len();
            app.ui.windows.retain(|w| w.id != id);
            if app.ui.windows.len() < before { ok(Value::Null) } else { err(format!("no window {id}")) }
        }
        "ui.resize" => {
            let (w, h) = (p.get("width").and_then(Value::as_f64).unwrap_or(1280.0), p.get("height").and_then(Value::as_f64).unwrap_or(800.0));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w as f32, h as f32)));
            ok(Value::Null)
        }
        "ui.gpu.simulateLoss" => simulate_gpu_loss(app, ctx, p),
        "ui.focus" => {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            // The window host sends `Minimized(false)` first and asks for attention where the platform cannot focus.
            WindowHost::of(ctx).act(egui::ViewportId::ROOT, WindowAction::Focus);
            ctx.request_repaint();
            ok(Value::Null)
        }
        "ui.screenshot" => screenshot(app, ctx, p),
        "ui.notice.post" => notice_post(app, p),
        _ => return None,
    })
}

fn simulate_gpu_loss(app: &mut PhotocraftApp, ctx: &egui::Context, p: &Value) -> Reply {
    if p.get("destroy").and_then(Value::as_bool).unwrap_or(false) {
        let destroyed = app.destroy_window_device();
        ctx.request_repaint();
        return ok(json!({"destroyed": destroyed}));
    }
    let error = p.get("error").and_then(Value::as_bool).unwrap_or(false);
    let fault = if error {
        photocraft_gpu::Fault::Error("simulated error (ui.gpu.simulateLoss)".into())
    } else {
        photocraft_gpu::Fault::Lost("simulated (ui.gpu.simulateLoss)".into())
    };
    let active = match app.gpu_health() {
        Some(h) => {
            h.mark(fault);
            true
        }
        None => false,
    };
    app.check_gpu(ctx);
    ctx.request_repaint();
    ok(json!({"wasActive": active, "gpuInfo": app.perf.gpu_info}))
}

fn screenshot(app: &mut PhotocraftApp, ctx: &egui::Context, p: &Value) -> Reply {
    let parsed = input_object(p, None, &["path", "focus", "window"]).and_then(|p| {
        Ok((
            input_choice(&p, "path", "path", &[])?.map(str::to_string),
            bool_field(&p, "focus")?,
            input_choice(&p, "window", "window", &[])?.map(str::to_string),
        ))
    });
    let (path, focus, window) = match parsed {
        Ok(parsed) => parsed,
        Err(e) => return err(e),
    };
    let host = WindowHost::of(ctx);
    let viewport = match window.as_deref() {
        None | Some("main") => egui::ViewportId::ROOT,
        Some(id) => match host.viewport_of(egui::Id::unique(id)) {
            Some(viewport) => viewport,
            None => return err(format!("no open window `{id}`")),
        },
    };
    // Occluded windows don't render on macOS, so the screenshot would never arrive: raise first.
    if focus.unwrap_or(true) {
        host.act(viewport, WindowAction::Focus);
    }
    // The capture itself is admitted by `PhotocraftApp::drain_control` (budget and
    // geometry) and issued from a later `App::ui` pass once open/close animations
    // (modals, popups) have settled (craft-automation's screenshot queue).
    let token = app.ui.alloc_id();
    ctx.request_repaint();
    let mut params = craft::automation::screenshot::ScreenshotParams::default();
    params.path = path;
    Reply::screenshot(token, params, viewport)
}

/// `ui.notice.post {title, lines?, tone?}`: shows a notice in the named tone and replies its id.
fn notice_post(app: &mut PhotocraftApp, p: &Value) -> Reply {
    const TONES: [&str; 6] = ["neutral", "accent", "info", "good", "warn", "bad"];
    let parsed = input_object(p, None, &["title", "lines", "tone"]).and_then(|p| {
        let title = input_choice(&p, "title", "title", &[])?.ok_or_else(|| "missing `title`".to_string())?.to_string();
        let lines = match p.get("lines") {
            None => Vec::new(),
            Some(Value::Array(lines)) => lines
                .iter()
                .map(|line| line.as_str().map(str::to_string).ok_or_else(|| "lines must be an array of strings".to_string()))
                .collect::<std::result::Result<Vec<_>, _>>()?,
            Some(_) => return Err("lines must be an array of strings".to_string()),
        };
        let name = input_choice(&p, "tone", "tone", &TONES)?.unwrap_or("neutral");
        let tone = craft::theme::variant::Tone::from_name(name).ok_or_else(|| format!("unknown tone `{name}`"))?;
        Ok((title, lines, tone))
    });
    let (title, lines, tone) = match parsed {
        Ok(parsed) => parsed,
        Err(e) => return err(e),
    };
    let id = crate::notices::post(app, title, lines, tone, None);
    ok(json!({"id": id}))
}

// ---- ui.set: every field is validated and materialized into a `UiSet` before the first one is applied ----

fn ui_set(app: &mut PhotocraftApp, ctx: &egui::Context, p: &Value) -> Reply {
    if let Some(field) = p.as_object().and_then(|o| o.keys().find(|k| !UI_SET_FIELDS.contains(&k.as_str()))) {
        return err(format!("unknown field `{field}` (fields: {})", UI_SET_FIELDS.join(", ")));
    }
    // The tool preset picker hangs from the options bar's tool icon: with the bar off or the Home screen up nothing
    // would open, so `true` is refused rather than reported as done.
    if p.get("toolPresetPicker").and_then(Value::as_bool) == Some(true) {
        if !app.ui.panels.options_bar {
            return err("toolPresetPicker needs the options bar: turn it on first");
        }
        if app.home_screen_up() {
            return err("toolPresetPicker needs the options bar, which the Home screen hides: leave Home first");
        }
        if crate::panels::options_bar::frame_greyed(app) {
            return err("toolPresetPicker is greyed during a crop, a text edit or Free Transform: commit or cancel it first");
        }
    }
    // Everything is validated and materialized before the first field is applied, so a
    // rejected call applies none of its fields (#412's guarantee, down to the values
    // and nested keys).
    Reply::from_result(UiSet::parse(app, ctx, p).and_then(|set| {
        if let Some((id, _)) = &set.theme {
            app.check_theme(id)?;
        }
        set.apply(app, ctx)
    }))
}

struct UiSet {
    tools: ToolSet,
    crop: CropSet,
    panels: PanelSet,
    view: ViewSet,
    /// The suite theme to show and whether it is the dark one.
    theme: Option<(craft::theme::ThemeId, bool)>,
    brush: BrushSet,
    selection_brush: Option<SelectionBrushSet>,
    /// The workspace edits of `panels`, `dockTabs`, `dock` and `dockWidth`, run as one atomic list.
    workspace: Vec<Action<String>>,
}

impl UiSet {
    fn parse(app: &PhotocraftApp, ctx: &egui::Context, p: &Value) -> std::result::Result<Self, String> {
        let tools = ToolSet::parse(app, p)?;
        let crop = CropSet::parse(app, p)?;
        let panels = PanelSet::parse(app, p)?;
        let view = ViewSet::parse(app, p)?;
        let theme = theme_param(app, ctx, p)?;
        let brush = BrushSet::parse(app, p)?;
        let selection_brush = SelectionBrushSet::parse(app, p)?;
        // The filter applies first and deselects the layers it hides: a `filterMaskTarget` it would leave
        // without its smart object refuses the whole request (#13157).
        if panels.filter_mask_target == Some(true)
            && let Some((filter, off)) = &tools.layer_filter
            && !crate::layer_filter_ui::keeps_active(app, filter, *off)
        {
            return Err("filterMaskTarget needs the active smart object, which layerFilter hides".into());
        }
        // A refused `dock.order` or `dock.heights` refuses the whole request.
        let mut workspace = crate::panel_docking::legacy_actions(app, panels.panels_legacy.as_ref(), panels.dock_tabs.as_ref(), p.get("dock"))?;
        if let Some(total) = panels.dock_width {
            workspace.extend(crate::panel_docking::width_actions(app, ctx, total as f32));
        }
        // Tab 0 is Brush Settings, tab 1 the Brushes panel.
        if let Some(tab) = uint_field(p, "brushTab")? {
            workspace.push(Action::open(if tab == 0 { "brushSettings" } else { "brushes" }.to_owned(), None));
        }
        // The whole list is checked on a clone of the workspace, so `apply` cannot refuse it.
        crate::panel_docking::check(app, &workspace)?;
        Ok(Self { tools, crop, panels, view, theme, brush, selection_brush, workspace })
    }

    /// Apply (nothing but the frame selection, the layer filter's deselection and the final `brushSize` command can fail;
    /// the workspace list was checked).
    fn apply(mut self, app: &mut PhotocraftApp, ctx: &egui::Context) -> std::result::Result<Value, String> {
        // All fields are validated and the workspace list is checked. Select the requested frame
        // thumbnail before applying anything else, so a denied selection leaves every field intact.
        self.tools.select_frame_target(app)?;
        // Then the layer filter, whose deselection an automation policy can refuse: a refusal puts the filter back
        // and refuses the request before any other field changes (#10877).
        if let Some((filter, off)) = self.tools.layer_filter.take() {
            crate::layer_filter_ui::set(app, filter, off)?;
        }
        if !self.workspace.is_empty() {
            crate::panel_docking::apply(app, std::mem::take(&mut self.workspace))?;
        }
        self.tools.apply(app);
        self.crop.apply(app);
        self.panels.apply_options(app);
        let note = self.theme.and_then(|(id, dark)| app.pick_theme(ctx, &id, dark));
        self.panels.apply_color(app);
        self.view.apply(app);
        if let Some(selection_brush) = &self.selection_brush {
            selection_brush.apply(app)?;
        }
        self.brush.apply(app)?;
        Ok(note.map_or(Value::Null, |note| json!({"note": note})))
    }
}

/// `theme`: a suite theme id, shown in the mode on screen (the saved one while
/// Preferences previews another), or a name PhotoCraft took before theme
/// ids (`proMedium`, `Pro (Medium Gray)`, `gnome`, ...), shown in its own mode.
fn theme_param(app: &PhotocraftApp, ctx: &egui::Context, p: &Value) -> std::result::Result<Option<(craft::theme::ThemeId, bool)>, String> {
    let Some(name) = str_param(p, "theme") else { return Ok(None) };
    let (id, dark) = photocraft_engine::prefs::theme_ids::parse(name).ok_or_else(|| format!("unknown theme `{name}`"))?;
    Ok(Some((id, dark.unwrap_or_else(|| crate::prefs_ui::saved_look(app, ctx).is_dark()))))
}

// -- tools: stroke, tool, gradient, eyedropper, Content-Aware Move, tile grid, layer filter, marquee --

struct ToolSet {
    use_aligned_rendering: Option<bool>,
    gradient_blend: Option<photocraft_color::BlendMode>,
    shape_stroke: Option<Option<photocraft_doc::ShapeStroke>>,
    frame_shape: Option<String>,
    frame_sides: Option<u32>,
    frame_target: Option<crate::frame_tool::Target>,
    tool: Option<Tool>,
    gradient_classic: Option<bool>,
    stroke_trace: Option<&'static str>,
    eyedropper_size: Option<craft::color_ui::ui::SampleSize>,
    eyedropper_sample: Option<craft::color_ui::ui::SampleSource>,
    eyedropper_ring: Option<bool>,
    cam_transform_on_drop: Option<bool>,
    move_show_transform: Option<bool>,
    rotate_all_windows: Option<bool>,
    object_show_all_objects: Option<bool>,
    tile_grid: Option<bool>,
    /// The filter and whether its switch is off (#18186).
    layer_filter: Option<(craft::layers::ui::filter::LayerFilter, bool)>,
    pen_mode: Option<craft::draw::ui::shape::VectorMode>,
    pen_path_op: Option<String>,
    /// The marquees `marqueeStyle` and `marqueeSize` set, each with its new options.
    marquees: Vec<(Tool, crate::state::MarqueeOptions)>,
    /// Path Selection's and Direct Selection's Select: `"all"` (All Layers) or `"active"` (Active Layers), #13272.
    path_select_all_layers: Option<bool>,
}

impl ToolSet {
    /// Validate the complete tool patch before applying any field; omitted settings are retained.
    fn parse(app: &PhotocraftApp, p: &Value) -> std::result::Result<Self, String> {
        Ok(Self {
            use_aligned_rendering: bool_field(p, "useAlignedRendering")?,
            gradient_blend: gradient_blend_param(app, p)?,
            shape_stroke: shape_stroke_param(app, p)?,
            frame_shape: frame_shape_param(p)?,
            frame_sides: frame_sides_param(p)?,
            frame_target: frame_target_param(p)?,
            tool: tool_param(p)?,
            gradient_classic: bool_field(p, "gradientClassic")?,
            stroke_trace: stroke_trace_param(p)?,
            // The Eyedropper's options bar (#1649): Sample Size, Sample, Show Sampling Ring.
            eyedropper_size: eyedropper_size_param(p)?,
            eyedropper_sample: eyedropper_sample_param(p)?,
            eyedropper_ring: bool_field(p, "eyedropperRing")?,
            // Content-Aware Move's Transform On Drop checkbox.
            cam_transform_on_drop: bool_field(p, "camTransformOnDrop")?,
            move_show_transform: bool_field(p, "moveShowTransform")?,
            rotate_all_windows: bool_field(p, "rotateAllWindows")?,
            // Object Selection's Show all objects toggle (#18430).
            object_show_all_objects: bool_field(p, "objectShowAllObjects")?,
            // Developer overlay of the active layer's storage tiles (tile_overlay.rs).
            tile_grid: bool_field(p, "tileGrid")?,
            // The active document's filter (#10877): without a document there is none to set.
            layer_filter: match p.get("layerFilter") {
                Some(_) if app.session.active().is_none() => return Err("layerFilter needs an open document".into()),
                Some(v) => {
                    Some((crate::layer_filter_ui::patched(&app.ui.layer_filter, v)?, crate::layer_filter_ui::switch_patched(app.ui.layer_filter_off, v)?))
                }
                None => None,
            },
            pen_mode: pen_mode_param(p)?,
            pen_path_op: pen_path_op_param(p)?,
            marquees: marquee_params(app, p)?,
            path_select_all_layers: match p.get("pathSelectLayers") {
                None => None,
                Some(v) => match v.as_str() {
                    Some("all") => Some(true),
                    Some("active") => Some(false),
                    _ => return Err("pathSelectLayers must be active or all".into()),
                },
            },
        })
    }

    fn select_frame_target(&self, app: &mut PhotocraftApp) -> std::result::Result<(), String> {
        let Some(target) = self.frame_target else { return Ok(()) };
        if let Some(id) = crate::frame_tool::selected(app).map(|l| l.id) {
            crate::frame_tool::select_result(app, id, target)?;
        } else {
            app.ui.frame_tool.target = target;
            app.ui.frame_tool.selected = None;
        }
        Ok(())
    }

    /// Apply a validated patch, selecting the tool before its per-tool settings.
    fn apply(self, app: &mut PhotocraftApp) {
        if let Some(shape) = &self.frame_shape {
            app.ui.frame_tool.ellipse = shape == "ellipse";
            app.ui.frame_tool.shape.clone_from(shape);
        }
        if let Some(sides) = self.frame_sides {
            app.ui.frame_tool.sides = sides;
        }
        if let Some(t) = self.tool {
            crate::tool_memory::select(app, t);
            // Each tool keeps its own brush (#218), so switch it in before `brushSize`
            // sets the new tool's size.
            crate::paint_mouse::sync_tool_brush(app);
        }
        if let Some(stroke) = &self.shape_stroke {
            // A preceding request can have changed the tool before frame reconciliation.
            if app.ui.tool_options.needs_shape_stroke_sync(app.ui.tool) {
                app.ui.tool_options.sync_shape_stroke(app.ui.tool);
            }
            if let Some(stroke) = stroke {
                app.ui.tool_options.stroke_width = stroke.width;
                app.ui.tool_options.shape_stroke = crate::shape_stroke_ui::StrokeOptions::from(stroke);
            } else {
                app.ui.tool_options.stroke_width = 0.0;
            }
        }
        if let Some(value) = self.use_aligned_rendering {
            app.ui.tool_options.align_edges = value;
        }
        self.apply_gradient_and_trace(app);
        let eyedropper = &mut app.ui.tool_options.eyedropper;
        if let Some(size) = self.eyedropper_size {
            eyedropper.size = size;
        }
        if let Some(source) = self.eyedropper_sample {
            eyedropper.source = source;
        }
        if let Some(ring) = self.eyedropper_ring {
            eyedropper.show_ring = ring;
        }
        if let Some(on) = self.cam_transform_on_drop {
            app.ui.tool_options.cam_transform_on_drop = on;
        }
        if let Some(on) = self.move_show_transform {
            app.ui.tool_options.move_show_transform = on;
        }
        if let Some(on) = self.rotate_all_windows {
            app.ui.tool_options.rotate_all_windows = on;
        }
        if let Some(on) = self.object_show_all_objects {
            app.ui.tool_options.object_show_all_objects = on;
        }
        if let Some(on) = self.tile_grid {
            app.ui.view.tile_grid = on;
        }
        if let Some(m) = self.pen_mode {
            app.ui.tool_options.vector_mode = m;
        }
        if let Some(o) = self.pen_path_op {
            // The reference's `shapeOperation` is the option of the tool that is active: the Pen
            // family and the two selection tools now take the pick for the mode they are in, the
            // Path-mode value all five share (#12905). With a Shape tool active it keeps today's
            // route of writing the Pens' setting, which is what the control channel did there; the
            // Path-mode value is pinned first, so an unset one does not follow that Shape-mode write.
            if crate::vector_ui::is_shape_tool(app.ui.tool) {
                let path_mode = crate::vector_ui::pen_path_mode_op(&app.ui.tool_options);
                app.ui.tool_options.pen_path_mode_op.get_or_insert_with(|| path_mode.to_string());
                app.ui.tool_options.pen_path_op = o;
            } else {
                crate::vector_ui::set_path_op(app, &o);
            }
        }
        let o = &mut app.ui.tool_options;
        for (tool, options) in self.marquees {
            if let Some(marquee) = o.marquee_mut(tool) {
                *marquee = options;
            }
        }
        if let Some(all) = self.path_select_all_layers {
            o.path_select_all_layers = all;
        }
    }

    fn apply_gradient_and_trace(&self, app: &mut PhotocraftApp) {
        if let Some(mode) = self.gradient_blend {
            app.ui.tool_options.gradient_blend_mode = mode;
            app.ui.tool_options.gradient_behind = false;
        }
        if let Some(v) = &self.stroke_trace {
            app.stroke_trace.set(v);
        }
        if let Some(classic) = self.gradient_classic {
            app.ui.tool_options.gradient_classic = classic;
        }
    }
}

fn frame_shape_param(p: &Value) -> std::result::Result<Option<String>, String> {
    p.get("frameShape")
        .filter(|v| !v.is_null())
        .map(|v| {
            v.as_str()
                .filter(|s| ["rectangle", "ellipse", "triangle", "polygon", "custom"].contains(s))
                .map(str::to_string)
                .ok_or_else(|| "frameShape must be rectangle, ellipse, triangle, polygon or custom".to_string())
        })
        .transpose()
}

fn frame_sides_param(p: &Value) -> std::result::Result<Option<u32>, String> {
    match uint_field(p, "frameSides")? {
        Some(n) if !(3..=100).contains(&n) => Err("frameSides must be 3..=100".into()),
        n => Ok(n.map(|n| n as u32)),
    }
}

fn frame_target_param(p: &Value) -> std::result::Result<Option<crate::frame_tool::Target>, String> {
    p.get("frameTarget")
        .filter(|v| !v.is_null())
        .map(|v| serde_json::from_value::<crate::frame_tool::Target>(v.clone()).map_err(|_| "frameTarget must be frame, content or both".to_string()))
        .transpose()
}

/// The Pen tools' options bar (#1397): Path or Shape mode.
fn pen_mode_param(p: &Value) -> std::result::Result<Option<craft::draw::ui::shape::VectorMode>, String> {
    use craft::draw::ui::shape::VectorMode;
    let Some(v) = p.get("penMode") else { return Ok(None) };
    match v.as_str() {
        Some("path") => Ok(Some(VectorMode::Path)),
        Some("shape") => Ok(Some(VectorMode::Shape)),
        _ => Err("penMode must be \"path\" or \"shape\"".to_string()),
    }
}

/// The Pen tools' Path Operation.
fn pen_path_op_param(p: &Value) -> std::result::Result<Option<String>, String> {
    let Some(v) = p.get("penPathOp") else { return Ok(None) };
    v.as_str()
        .filter(|o| crate::vector_ui::PATH_OPS.iter().any(|(id, ..)| id == o))
        .map(|o| Some(o.to_string()))
        .ok_or_else(|| "penPathOp must be one of newLayer, combine, subtract, intersect, exclude".to_string())
}

/// The marquee's Style (`normal`, `fixedRatio`, `fixedSize`) and its Width and Height, which must fit the range the
/// style (the new one, else the current one) gives them. They are the options of the marquee this request picks, else of
/// the current one; with another tool they go to both marquees. A size alone then needs both to have the same Style.
fn marquee_params(app: &PhotocraftApp, p: &Value) -> std::result::Result<Vec<(Tool, crate::state::MarqueeOptions)>, String> {
    let style = match p.get("marqueeStyle") {
        None => None,
        Some(v) => match v.as_str() {
            Some(s @ ("normal" | "fixedRatio" | "fixedSize")) => Some(s),
            _ => return Err("marqueeStyle must be normal, fixedRatio or fixedSize".into()),
        },
    };
    let size = match p.get("marqueeSize") {
        None => None,
        Some(v) => {
            let numbers = v.as_array().filter(|a| a.len() == 2).and_then(|a| Some([a[0].as_f64()?, a[1].as_f64()?]));
            let Some(size) = numbers.filter(|n| n.iter().all(f32_range)) else {
                return Err("marqueeSize must be [width, height] of two finite numbers".into());
            };
            Some(size)
        }
    };
    if style.is_none() && size.is_none() {
        return Ok(Vec::new());
    }
    let picked = tool_param(p)?.unwrap_or(app.ui.tool);
    let o = &app.ui.tool_options;
    let has_style = o.marquee(picked).is_some();
    if !has_style && style.is_none() && o.rect_marquee.style != o.ellipse_marquee.style {
        return Err("marqueeSize needs marqueeStyle, or the marquee as tool: the two marquees have different styles".into());
    }
    let mut marquees = Vec::new();
    for tool in [Tool::RectMarquee, Tool::EllipseMarquee] {
        let Some(mut options) = o.marquee(tool).filter(|_| tool == picked || !has_style).cloned() else { continue };
        if let Some(style) = style {
            options.set_style(style);
        }
        if let Some(size) = size {
            let range = crate::tool_memory::style_range(&options.style);
            if !size.iter().all(|n| range.contains(&(*n as f32))) {
                return Err(format!("marqueeSize must be within {} and {} for this style", range.start(), range.end()));
            }
            // A ratio keeps 3 decimals, as the options bar's fields do.
            let [w, h] = if options.style == "fixedSize" { size } else { size.map(craft::ui::bars::ConstraintFields::ratio) };
            (options.width, options.height) = (w as f32, h as f32);
        }
        marquees.push((tool, options));
    }
    Ok(marquees)
}

/// The Gradient tool's Mode: a mode its list greys for the document or target is refused, as the list can't pick it (#26504).
fn gradient_blend_param(app: &PhotocraftApp, p: &Value) -> std::result::Result<Option<photocraft_color::BlendMode>, String> {
    let Some(value) = p.get("gradientBlendMode") else { return Ok(None) };
    let Some(name) = value.as_str() else { return Err("gradientBlendMode must be a blend mode name".into()) };
    let mode = photocraft_engine::commands::parse_blend(name)
        .filter(|m| photocraft_color::BlendMode::LAYER_MODES.contains(m))
        .ok_or_else(|| format!("unknown gradient blend mode `{name}`"))?;
    // The mask target fields of the same request apply after the mode: check it against the target they leave. A vector
    // mask target untargets the layer mask; a `false` one keeps the current target. A filter mask target applies last and
    // moves a layer mask target (also the Channels panel's) onto the filter mask (`select_filter_mask_target`). A
    // `frameTarget` with a frame selected runs first: it makes the frame or its content the active layer and untargets
    // the mask (`frame_tool::select_result`), unless `maskTarget` targets it again.
    let flag = |key| p.get(key).and_then(Value::as_bool);
    let filter_mask = flag("filterMaskTarget") == Some(true);
    let layer = frame_target_param(p)?.and_then(|target| crate::frame_tool::selected_target_layer(app, target));
    let mask_target = if flag("vectorMaskTarget") == Some(true) { Some(false) } else { flag("maskTarget").or(layer.map(|_| false)) };
    if crate::gradient_ui::mode_greyed(app, mode, mask_target, filter_mask, layer) {
        return Err(format!("gradient blend mode `{name}` is not available for this document or target"));
    }
    Ok(Some(mode))
}

fn shape_stroke_param(app: &PhotocraftApp, p: &Value) -> std::result::Result<Option<Option<photocraft_doc::ShapeStroke>>, String> {
    let Some(v) = p.get("shapeStroke") else { return Ok(None) };
    if let Some(object) = v.as_object() {
        let keys = ["width", "opacity", "align", "cap", "join", "miterLimit", "dashes", "dashOffset"];
        if let Some(key) = object.keys().find(|key| !keys.contains(&key.as_str())) {
            return Err(format!("unknown shapeStroke field `{key}`"));
        }
    }
    // Parse against the destination group's options without mutating either group before validation succeeds.
    let mut destination = (*app.ui.tool_options).clone();
    destination.sync_shape_stroke(tool_param(p)?.unwrap_or(app.ui.tool));
    let o = &destination;
    let base = o.shape_stroke.stroke(o.stroke_width, photocraft_doc::Fill::Solid(photocraft_doc::Color::BLACK));
    Ok(Some(photocraft_engine::vector_cmds::parse_stroke(v, Some(base), photocraft_doc::Color::BLACK)?))
}

fn tool_param(p: &Value) -> std::result::Result<Option<Tool>, String> {
    match str_param(p, "tool") {
        Some(t) => Tool::from_name(t).map(Some).ok_or_else(|| format!("unknown tool `{t}`")),
        None => Ok(None),
    }
}

/// The stroke latency trace (`stroke_trace`), at runtime: on (stderr) or off. A CSV
/// file is only for the user's own launch (`--stroke-trace <path>`): a path over the
/// control channel would write outside the automation write root.
fn stroke_trace_param(p: &Value) -> std::result::Result<Option<&'static str>, String> {
    match p.get("strokeTrace") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(if *b { "stderr" } else { "off" })),
        Some(Value::String(v)) => match v.trim() {
            "stderr" | "on" | "true" => Ok(Some("stderr")),
            "off" | "false" => Ok(Some("off")),
            _ => Err("strokeTrace must be true, false, \"stderr\" or \"off\"; a CSV file is set at launch (--stroke-trace <path>)".into()),
        },
        Some(_) => Err("strokeTrace must be true, false, \"stderr\" or \"off\"".into()),
    }
}

fn eyedropper_size_param(p: &Value) -> std::result::Result<Option<craft::color_ui::ui::SampleSize>, String> {
    use craft::color_ui::ui::SampleSize;
    let Some(v) = p.get("eyedropperSampleSize") else { return Ok(None) };
    let refused = || format!("eyedropperSampleSize must be \"point\" or one of {:?}", photocraft_engine::sample_cmds::SAMPLE_SIZES);
    let pixels = photocraft_engine::sample_cmds::size_param("ui.set", &json!({"size": v})).map_err(|_| refused())?;
    SampleSize::from_pixels(pixels).map(Some).ok_or_else(refused)
}

fn eyedropper_sample_param(p: &Value) -> std::result::Result<Option<craft::color_ui::ui::SampleSource>, String> {
    use craft::color_ui::ui::SampleSource;
    let Some(v) = p.get("eyedropperSample") else { return Ok(None) };
    let ids: Vec<&str> = photocraft_engine::sample_cmds::SampleLayers::ALL.iter().map(|(_, n)| *n).collect();
    let refused = || format!("eyedropperSample must be one of {}", ids.join(", "));
    let id = v.as_str().filter(|id| ids.contains(id)).ok_or_else(refused)?;
    SampleSource::from_id(id).map(Some).ok_or_else(refused)
}

// -- the Crop tool's overlay, Fill and gear menu --

struct CropSet {
    writes: Vec<Write>,
}

impl CropSet {
    fn parse(app: &PhotocraftApp, p: &Value) -> std::result::Result<Self, String> {
        let crop = &app.ui.tool_options.crop;
        let mut writes: Vec<Write> = Vec::new();
        // The Crop tool's overlay menu (#1919).
        if let Some(v) = p.get("cropOverlay") {
            let guide = parse_like(&crop.guide, v, || {
                let ids: Vec<String> = CropGuide::ALL.iter().filter_map(|g| serde_json::to_value(g).ok()?.as_str().map(str::to_string)).collect();
                format!("cropOverlay must be one of {}", ids.join(", "))
            })?;
            writes.push(Box::new(move |app| app.ui.tool_options.crop.guide = guide));
        }
        if let Some(v) = p.get("cropOverlayShow") {
            let show = parse_like(&crop.guide_show, v, || "cropOverlayShow must be one of auto, always, never".to_string())?;
            writes.push(Box::new(move |app| app.ui.tool_options.crop.guide_show = show));
        }
        // Up to the Golden Spiral's eight (#17672); a guide with fewer starts over when it shows.
        let orientations = CropGuide::ALL.iter().map(|g| g.orientations()).max().unwrap_or(1);
        match uint_field(p, "cropOverlayOrientation")? {
            Some(o) if o < u64::from(orientations) => writes.push(Box::new(move |app| app.ui.tool_options.crop.guide_orientation = o as u8)),
            Some(_) => return Err(format!("cropOverlayOrientation must be 0 to {}", orientations - 1)),
            None => {}
        }
        // The Crop tool's Fill (#3823): "background" (Background (default), or Transparent
        // (default) with Delete Cropped Pixels off) or "contentAware".
        if let Some(v) = p.get("cropFill") {
            if !matches!(v.as_str(), Some("background" | "contentAware")) {
                return Err("cropFill must be \"background\" or \"contentAware\"".into());
            }
            let fill = parse_like(&crop.fill, v, || "cropFill must be \"background\" or \"contentAware\"".to_string())?;
            // Greyed in the bar for the active layer (#17686): refused here too, with the bar's reason.
            if fill == craft::draw::ui::crop::CropFill::ContentAware
                && let Some(reason) = crate::crop_ui::content_aware_unavailable(app)
            {
                return Err(reason);
            }
            writes.push(Box::new(move |app| app.ui.tool_options.crop.fill = fill));
        }
        // The Crop tool's gear menu: Show Cropped Area and the shield (#1919).
        if let Some(shield) = merged_object(&crop.shield, p.get("cropShield"), "cropShield")? {
            if !(0.0..=100.0).contains(&shield.opacity) {
                return Err("cropShield.opacity must be 0..100".into());
            }
            writes.push(Box::new(move |app| app.ui.tool_options.crop.shield = shield));
        }
        Ok(Self { writes })
    }

    fn apply(self, app: &mut PhotocraftApp) {
        for write in self.writes {
            write(app);
        }
    }
}

// -- panels: Histogram, masks targets, docking, Color panel, chrome --

/// The `panels` object split in two: the keys `Panels` has, as a patch with its `task_bar` merged into the bar's
/// current place (so `{"at": [x, y]}` keeps a pin and `{"pinned": true}` keeps a dragged position, #10890), and the
/// group words of the old panel list (`layers`, `history`, ...), as an object for `panel_docking::legacy_actions`.
/// A key in neither is refused with its name.
fn panels_patch(app: &PhotocraftApp, patch: Option<&Value>) -> std::result::Result<(Option<Value>, Option<Value>), String> {
    let Some(patch) = patch else { return Ok((None, None)) };
    let Some(object) = patch.as_object() else { return Err("panels must be an object".into()) };
    let own: Vec<String> =
        serde_json::to_value(&app.ui.panels).map_err(|e| e.to_string())?.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    let groups = crate::panel_docking::legacy_view(app);
    let group_known = |key: &str| groups.get("panels").is_some_and(|panels| panels.get(key).is_some());
    let mut own_patch = serde_json::Map::new();
    let mut legacy = serde_json::Map::new();
    for (key, value) in object {
        if own.contains(key) {
            own_patch.insert(key.clone(), value.clone());
        } else if group_known(key) {
            legacy.insert(key.clone(), value.clone());
        } else {
            return Err(format!("unknown panels field `{key}`"));
        }
    }
    if let Some(bar) = own_patch.get("task_bar") {
        let merged = merged_object(&app.ui.panels.task_bar, Some(bar), "panels.task_bar")?;
        own_patch.insert("task_bar".into(), serde_json::to_value(merged).map_err(|e| e.to_string())?);
    }
    let own_patch = (!own_patch.is_empty()).then_some(Value::Object(own_patch));
    let legacy = (!legacy.is_empty()).then_some(Value::Object(legacy));
    Ok((own_patch, legacy))
}

struct PanelSet {
    histogram_refresh: Option<bool>,
    panels: Option<crate::state::Panels>,
    /// The group words of `panels` (`layers`, `history`, ...), for `legacy_actions`.
    panels_legacy: Option<Value>,
    mask_target: Option<bool>,
    updates_open: Option<bool>,
    vector_mask_target: Option<bool>,
    filter_mask_target: Option<bool>,
    selection_mode: Option<u64>,
    /// `dockTabs` merged onto the workspace's legacy view.
    dock_tabs: Option<Value>,
    color_panel: Option<crate::state::ColorPanelState>,
    dock_width: Option<f64>,
    /// The Histogram settings and range, the Actions panel and preset browser settings, the toolbar columns, the recent
    /// view and the status bar item, written in the order given.
    writes: Vec<Write>,
}

impl PanelSet {
    fn parse(app: &PhotocraftApp, p: &Value) -> std::result::Result<Self, String> {
        let mut writes: Vec<Write> = Vec::new();
        // The Histogram panel: its options, the dragged tonal range ([from, to] levels or
        // null) and Uncached Refresh.
        if let Some(settings) = merged_object(&app.ui.histogram.settings, p.get("histogramPanel"), "histogramPanel")? {
            writes.push(Box::new(move |app| {
                app.ui.histogram.settings = settings;
                crate::histogram_panel::persist_options(app);
            }));
        }
        if let Some(range) = histogram_range_param(p)? {
            writes.push(Box::new(move |app| app.ui.histogram.range = range));
        }
        if let Some(settings) = merged_object(&app.ui.actions.panel.settings, p.get("actionsPanel"), "actionsPanel")? {
            writes.push(Box::new(move |app| app.ui.actions.panel.settings = settings));
        }
        writes.extend(preset_browsers_param(app, p)?);
        // The options bar's tool preset picker (#16796): true opens it under the tool icon, false closes it.
        if let Some(open) = bool_field(p, "toolPresetPicker")? {
            writes.push(Box::new(move |app| app.ui.tool_preset_picker = open));
        }
        // The toolbar's width in tool columns: its dock column's steps, from one to the cells of its grid.
        if let Some(columns) = uint_field(p, "toolbarColumns")? {
            // With the "…" slot hidden and every tool in the extras the grid has no cell of its own
            // (#14622); one column is still a width the channel can set.
            let most = crate::panels::toolbar::cells(app).max(1);
            let steps = u16::try_from(columns).ok().filter(|steps| (1..=most).contains(&usize::from(*steps)));
            let steps = steps.ok_or_else(|| format!("toolbarColumns must be 1 to {most}"))?;
            writes.push(Box::new(move |app| {
                let action = Action::set_column_steps(crate::panels::registry::TOOLBAR.to_owned(), steps);
                if let Err(error) = crate::panel_docking::apply(app, vec![action]) {
                    app.ui.status = error;
                }
            }));
        }
        if let Some(v) = p.get("recentView") {
            let view = parse_like(&app.ui.chrome.home_recent_view, v, || "recentView must be grid or list".to_string())?;
            writes.push(Box::new(move |app| app.ui.chrome.home_recent_view = view));
        }
        if let Some(v) = p.get("statusInfo") {
            let key = v
                .as_str()
                .filter(|key| crate::chrome_ui::status_item_of(key).is_some())
                .ok_or_else(|| "statusInfo is not a status bar item".to_string())?
                .to_string();
            // The active document's item, or with no document the one the next document starts with (#27867).
            writes.push(Box::new(move |app| {
                if let Some(item) = crate::chrome_ui::status_item_of(&key) {
                    let active = app.session.active().map(|st| st.doc.id);
                    crate::chrome_ui::set_status_item(&mut app.ui.chrome, active, item);
                }
            }));
        }
        let dock_tabs = if p.get("dockTabs").is_some() {
            // Every group is a known field, hidden ones too: the request may open the group and pick its tab at once.
            let mut current = crate::panel_docking::legacy_view(app).get("dockTabs").and_then(Value::as_object).cloned().unwrap_or_default();
            for (group, _) in crate::panels::registry::LEGACY_GROUPS {
                current.entry((*group).to_owned()).or_insert(Value::Null);
            }
            let mut merged = merged_object(&Value::Object(current), p.get("dockTabs"), "dockTabs")?;
            if let Some(Value::Object(tabs)) = merged.as_mut() {
                tabs.retain(|_, tab| !tab.is_null());
            }
            merged
        } else {
            None
        };
        let (panels_patch, panels_legacy) = panels_patch(app, p.get("panels"))?;
        Ok(Self {
            histogram_refresh: bool_field(p, "histogramRefresh")?,
            panels: merged_object(&app.ui.panels, panels_patch.as_ref(), "panels")?,
            panels_legacy,
            mask_target: bool_field(p, "maskTarget")?,
            updates_open: bool_field(p, "updatesOpen")?,
            vector_mask_target: bool_field(p, "vectorMaskTarget")?,
            filter_mask_target: filter_mask_target_param(app, p)?,
            selection_mode: uint_field(p, "selectionMode")?,
            dock_tabs,
            // Which chip the Color panel edits.
            color_panel: merged_object(&app.ui.color_panel, p.get("colorPanel"), "colorPanel")?,
            dock_width: f32_field(p, "dockWidth")?,
            writes,
        })
    }

    /// Everything that precedes the theme.
    fn apply_options(&mut self, app: &mut PhotocraftApp) {
        if let Some(v) = self.panels.take() {
            app.ui.panels = v;
        }
        for write in std::mem::take(&mut self.writes) {
            write(app);
        }
        if self.histogram_refresh == Some(true) {
            crate::histogram_panel::uncached_refresh(app);
        }
        self.apply_mask_targets(app);
        // Selection tools' options-bar mode: 0 New, 1 Add, 2 Subtract, 3 Intersect.
        if let Some(m) = self.selection_mode {
            app.ui.set_selection_mode(m.min(3) as u8);
        }
    }

    fn apply_mask_targets(&self, app: &mut PhotocraftApp) {
        if let Some(m) = self.mask_target {
            app.end_filter_mask_view();
            app.ui.filter_mask_target = None;
            app.ui.mask_target = m;
            app.ui.properties_layer = None;
            app.ui.vector_mask_target &= !m;
            if m {
                app.target_mask_over_colour_rows();
            }
            app.sync_mask_targets();
        }
        if let Some(open) = self.updates_open {
            app.ui.updates_open = open;
        }
        if let Some(m) = self.vector_mask_target {
            app.end_filter_mask_view();
            app.ui.filter_mask_target = None;
            app.ui.vector_mask_target = m;
            app.ui.mask_target &= !m;
            app.sync_mask_targets();
        }
        if let Some(m) = self.filter_mask_target {
            let layer = if m { app.session.active().and_then(|st| st.active_layer).map(|id| id.0) } else { None };
            app.select_filter_mask_target(layer);
        }
    }

    /// Applies the Color panel state.
    fn apply_color(&mut self, app: &mut PhotocraftApp) {
        if let Some(v) = self.color_panel.take() {
            app.ui.color_panel = v;
        }
    }
}

/// `presetBrowsers {<panel>: {view, zoom}}`: the preset panels' browser settings, each merged into the panel's own.
fn preset_browsers_param(app: &PhotocraftApp, p: &Value) -> std::result::Result<Vec<Write>, String> {
    let Some(v) = p.get("presetBrowsers") else { return Ok(Vec::new()) };
    let Some(panels) = v.as_object() else { return Err("presetBrowsers must be an object".into()) };
    let mut writes: Vec<Write> = Vec::new();
    for (panel, patch) in panels {
        let Some(current) = app.ui.presets_ui.browsers.get(panel.as_str()) else { return Err(format!("unknown preset panel `{panel}`")) };
        let field = format!("presetBrowsers.{panel}");
        if let Some(key) = patch.as_object().and_then(|o| o.keys().find(|k| !["view", "zoom"].contains(&k.as_str()))) {
            return Err(format!("unknown {field} field `{key}` (fields: view, zoom)"));
        }
        if patch.get("zoom").is_some_and(|z| !z.as_f64().is_some_and(f64::is_finite)) {
            return Err(format!("{field}.zoom must be a finite number"));
        }
        let Some(merged) = merged_object(current, Some(patch), &field)? else { continue };
        let panel = panel.clone();
        writes.push(Box::new(move |app| {
            if let Some(slot) = app.ui.presets_ui.browsers.get_mut(panel.as_str()) {
                *slot = merged;
            }
        }));
    }
    Ok(writes)
}

fn histogram_range_param(p: &Value) -> std::result::Result<Option<Option<craft::imaging::ui::histogram::LevelRange>>, String> {
    let Some(v) = p.get("histogramRange") else { return Ok(None) };
    serde_json::from_value::<Option<[u8; 2]>>(v.clone())
        .map(|range| Some(range.map(|[from, to]| craft::imaging::ui::histogram::LevelRange::new(f32::from(from), f32::from(to)))))
        .map_err(|_| "histogramRange must be [from, to] levels 0..255, or null".to_string())
}

/// Target the active smart object's filter mask (FILE-215-3): it needs smart filters.
fn filter_mask_target_param(app: &PhotocraftApp, p: &Value) -> std::result::Result<Option<bool>, String> {
    let target = bool_field(p, "filterMaskTarget")?;
    if target == Some(true) {
        check_filter_mask_target(app)?;
    }
    Ok(target)
}

fn check_filter_mask_target(app: &PhotocraftApp) -> std::result::Result<(), String> {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let st = app.session.active().ok_or("filterMaskTarget needs an open document")?;
    let l = st.active_layer.and_then(|id| st.doc.layer(id)).ok_or("filterMaskTarget needs an active layer")?;
    if !matches!(&l.content, photocraft_doc::LayerContent::Smart(sm) if !sm.smart_filters.is_empty()) {
        return Err("filterMaskTarget needs an active smart object with smart filters".into());
    }
    let composite = matches!(st.channel_view.target, ChannelTarget::Composite | ChannelTarget::LayerMask | ChannelTarget::VectorMask);
    if !composite || st.channel_view.quick_mask_takes_composite(&st.doc) {
        return Err("filterMaskTarget can't be set while a single channel or Quick Mask is targeted".into());
    }
    Ok(())
}

// -- the document view: zoom, centre, rotation, fit --

struct ViewSet {
    zoom: Option<f64>,
    rotation: Option<f64>,
    center: Option<[f32; 2]>,
    fit: bool,
}

impl ViewSet {
    fn parse(app: &PhotocraftApp, p: &Value) -> std::result::Result<Self, String> {
        let zoom = f32_field(p, "zoom")?;
        let rotation = f32_field(p, "rotation")?;
        if rotation.is_some() && app.session.active_index().is_none() {
            return Err("no document open".into());
        }
        let center = center_param(p)?;
        let fit = bool_field(p, "fit")? == Some(true);
        Ok(Self { zoom, rotation, center, fit })
    }

    /// Writes the view the canvas binds (`app.ui.views[i]`), which the canvas shows on its next pass.
    fn apply(&self, app: &mut PhotocraftApp) {
        let Some(i) = app.session.active_index() else { return };
        if self.zoom.is_some() || self.center.is_some() || self.rotation.is_some() || self.fit {
            app.ui.views[i].zoom_animating = false;
            app.ui.views[i].zoom_anchor = None;
        }
        if let Some(z) = self.zoom {
            let size = app.session.documents().get(i).map_or(Size::ZERO, |st| Size::new(f64::from(st.doc.size.width), f64::from(st.doc.size.height)));
            app.ui.views[i].zoom = craft::behavior::canvas::ZoomScheme::PHOTOSHOP.clamp(z, size) as f32;
            app.ui.views[i].clear_pending();
        }
        if let Some(c) = self.center {
            app.ui.views[i].center = c;
            app.ui.views[i].clear_pending();
        }
        if self.fit {
            app.ui.views[i].clear_pending();
            // The menu's command, so both give the same zoom, but without its ease.
            app.ui.views[i].request_zoom_jump();
            app.ui.views[i].request(craft::ui::canvas::ViewCommands::FitOnScreen);
        }
        if let Some(r) = self.rotation {
            app.ui.views[i].rotation = crate::canvas::document_display::kept_angle(r) as f32;
        }
    }
}

fn center_param(p: &Value) -> std::result::Result<Option<[f32; 2]>, String> {
    let Some(v) = p.get("center") else { return Ok(None) };
    let a = v.as_array().ok_or_else(|| "center must be [x, y]".to_string())?;
    if a.len() != 2 {
        return Err("center must be exactly [x, y]".into());
    }
    let (Some(x), Some(y)) = (a.first().and_then(Value::as_f64), a.get(1).and_then(Value::as_f64)) else {
        return Err("center must be [x, y] of two numbers".into());
    };
    if !f32_range(&x) || !f32_range(&y) {
        return Err("center must be finite numbers within f32 range".into());
    }
    Ok(Some([x as f32, y as f32]))
}

// -- brushes: sections, picker, size --

struct BrushSet {
    section: Option<u64>,
    brushes_view: Option<craft::ui::patterns::presets::PresetView>,
    picker_name: Option<bool>,
    picker_stroke: Option<bool>,
    picker_tip: Option<bool>,
    picker_scale: Option<f32>,
    picker: Option<Option<[f32; 2]>>,
    size: Option<f64>,
}

impl BrushSet {
    fn parse(app: &PhotocraftApp, p: &Value) -> std::result::Result<Self, String> {
        let section = uint_field(p, "brushSection")?;
        let brushes_view = brushes_view_param(p)?;
        // The three parts of the picker's cards. At least one stays on (a rejected call
        // leaves them all alone).
        let picker_name = bool_field(p, "brushPickerName")?;
        let picker_stroke = bool_field(p, "brushPickerStroke")?;
        let picker_tip = bool_field(p, "brushPickerTip")?;
        check_picker_parts(app, [picker_name, picker_stroke, picker_tip])?;
        Ok(Self {
            section,
            brushes_view,
            picker_name,
            picker_stroke,
            picker_tip,
            picker_scale: picker_scale_param(p)?,
            picker: picker_param(p)?,
            size: brush_size_param(p)?,
        })
    }

    fn apply(&self, app: &mut PhotocraftApp) -> std::result::Result<(), String> {
        if let Some(i) = self.section {
            app.ui.brush_section = (i as usize).min(crate::brush_panel::SECTIONS.len() - 1);
        }
        if let Some(v) = self.brushes_view {
            app.ui.brushes_panel.view = v;
            crate::brush_panel::brushes::persist_view(app);
        }
        self.apply_picker(app);
        if let Some(size) = self.size {
            app.run("tools.setBrush", json!({"brush": {"size": size}})).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn apply_picker(&self, app: &mut PhotocraftApp) {
        let state = &mut app.ui.brush_picker_state;
        if let Some(v) = self.picker_name {
            state.parts.name = v;
        }
        if let Some(v) = self.picker_stroke {
            state.parts.stroke = v;
        }
        if let Some(v) = self.picker_tip {
            state.parts.tip = v;
        }
        if let Some(v) = self.picker_scale {
            state.browser.zoom = f64::from(v);
        }
        match self.picker {
            Some(Some([x, y])) => crate::brush_picker::open(app, [x, y]),
            Some(None) => crate::brush_picker::close(app),
            None => {}
        }
    }
}

fn brushes_view_param(p: &Value) -> std::result::Result<Option<craft::ui::patterns::presets::PresetView>, String> {
    let Some(v) = p.get("brushesView") else { return Ok(None) };
    serde_json::from_value(v.clone()).map(Some).map_err(|e| format!("brushesView: {e} (list, grid)"))
}

fn check_picker_parts(app: &PhotocraftApp, parts: [Option<bool>; 3]) -> std::result::Result<(), String> {
    if parts.iter().all(Option::is_none) {
        return Ok(());
    }
    let shown = &app.ui.brush_picker_state.parts;
    let on = [parts[0].unwrap_or(shown.name), parts[1].unwrap_or(shown.stroke), parts[2].unwrap_or(shown.tip)];
    if on.iter().any(|b| *b) { Ok(()) } else { Err("brushPickerName, brushPickerStroke and brushPickerTip: at least one must stay on".into()) }
}

/// The picker footer slider: the preset cards' size scale (1 standard; 0.30 and
/// below the tips drop their size numbers).
fn picker_scale_param(p: &Value) -> std::result::Result<Option<f32>, String> {
    match num_field(p, "brushPickerScale")? {
        Some(s) if !(0.15..=2.0).contains(&s) => Err("brushPickerScale must be between 0.15 and 2".into()),
        Some(s) => Ok(Some(s as f32)),
        None => Ok(None),
    }
}

/// `Some(None)` is an explicit null, which closes the picker (a missing field leaves it alone).
fn picker_param(p: &Value) -> std::result::Result<Option<Option<[f32; 2]>>, String> {
    let Some(v) = p.get("brushPicker") else { return Ok(None) };
    let at =
        serde_json::from_value::<Option<[f32; 2]>>(v.clone()).map_err(|_| "brushPicker must be [x, y] in screen points, or null to close it".to_string())?;
    if at.is_some_and(|[x, y]| !x.is_finite() || !y.is_finite()) {
        return Err("brushPicker must be [x, y] in screen points, or null to close it".into());
    }
    Ok(Some(at))
}

/// Validate `brushSize` before applying a mixed update. The journaled
/// `tools.setBrush` command stores the size as f32, so a finite f64 that rounds
/// to infinity must be rejected here, and so must a size below the brush's minimum (#26499), which the command
/// would refuse only after the other fields were applied. Nonnumeric values remain a no-op (#744).
fn brush_size_param(p: &Value) -> std::result::Result<Option<f64>, String> {
    let Some(size) = p.get("brushSize").and_then(Value::as_f64) else { return Ok(None) };
    let min = photocraft_engine::brush_defs::MIN_BRUSH_SIZE;
    if !(size as f32).is_finite() || size < f64::from(min) || size > f64::from(photocraft_paint::MAX_BRUSH_SIZE) {
        return Err(format!("brushSize must be between {min} and {} px", photocraft_paint::MAX_BRUSH_SIZE));
    }
    Ok(Some(size))
}

// -- the Selection Brush's options bar (#16848) --

/// `selectionBrush`: any of `mode` (`add`, `subtract`), `opacity` (1-100), `size` (1-5000 px),
/// `hardness` (0-100 %) and `overlayColor` (an Overlay Option colour id such as `magenta`), the
/// controls of the tool's options bar. Subtract needs a selection, as the
/// bar's greyed button does. Opacity, Size and Hardness are the tool's own brush, set also while
/// another tool is active; numbers are whole, as the bar's fields hold them.
struct SelectionBrushSet {
    subtract: Option<bool>,
    opacity: Option<f32>,
    size: Option<f32>,
    hardness: Option<f32>,
    overlay: Option<crate::state::SelectionOverlayColor>,
}

impl SelectionBrushSet {
    const FIELDS: [&'static str; 5] = ["mode", "opacity", "size", "hardness", "overlayColor"];

    fn parse(app: &PhotocraftApp, p: &Value) -> std::result::Result<Option<Self>, String> {
        let Some(v) = p.get("selectionBrush") else { return Ok(None) };
        let o = v.as_object().ok_or_else(|| "selectionBrush must be an object of mode, opacity, size, hardness and overlayColor".to_string())?;
        if let Some(key) = o.keys().find(|k| !Self::FIELDS.contains(&k.as_str())) {
            return Err(format!("unknown selectionBrush field `{key}` (fields: {})", Self::FIELDS.join(", ")));
        }
        let subtract = match o.get("mode").map(Value::as_str) {
            None => None,
            Some(Some("add")) => Some(false),
            Some(Some("subtract")) => Some(true),
            Some(_) => return Err("selectionBrush.mode must be \"add\" or \"subtract\"".into()),
        };
        if subtract == Some(true) && !crate::tool_feedback::has_selection(app) {
            return Err("selectionBrush.mode \"subtract\" needs a selection; without one the options bar's Subtract is greyed".into());
        }
        let number = |key: &str, range: std::ops::RangeInclusive<f64>| -> std::result::Result<Option<f32>, String> {
            let Some(v) = o.get(key) else { return Ok(None) };
            v.as_f64()
                .filter(|n| range.contains(n))
                .map(|n| Some(n.round() as f32))
                .ok_or_else(|| format!("selectionBrush.{key} must be a number from {} to {}", range.start(), range.end()))
        };
        use crate::state::SelectionOverlayColor;
        let overlay = match o.get("overlayColor") {
            None => None,
            Some(v) => Some(SelectionOverlayColor::ALL.into_iter().find(|c| v.as_str() == Some(c.id())).ok_or_else(|| {
                let ids: Vec<&str> = SelectionOverlayColor::ALL.iter().map(|c| c.id()).collect();
                format!("selectionBrush.overlayColor must be one of {}", ids.join(", "))
            })?),
        };
        Ok(Some(Self {
            subtract,
            opacity: number("opacity", 1.0..=100.0)?,
            size: number("size", 1.0..=5000.0)?,
            hardness: number("hardness", 0.0..=100.0)?,
            overlay,
        }))
    }

    fn apply(&self, app: &mut PhotocraftApp) -> std::result::Result<(), String> {
        if let Some(subtract) = self.subtract {
            app.ui.tool_options.selection_brush_subtract = subtract;
        }
        if let Some(overlay) = self.overlay {
            app.ui.tool_options.selection_brush_overlay = overlay;
        }
        let set = |b: &mut photocraft_engine::BrushSettings| {
            if let Some(size) = self.size {
                b.size = size;
            }
            if let Some(hardness) = self.hardness {
                b.hardness = hardness / 100.0;
            }
            if let Some(opacity) = self.opacity {
                b.opacity = opacity / 100.0;
            }
        };
        if self.size.is_none() && self.hardness.is_none() && self.opacity.is_none() {
            return Ok(());
        }
        // The live brush is the Selection Brush's: edit it as the bar does, one journaled command.
        if app.ui.brush_tool == Tool::SelectionBrush {
            let before = (*app.session.tools.brush).clone();
            let mut after = before.clone();
            set(&mut after);
            crate::brush_panel::commit_keyed(app, &before, &after, None);
            return Ok(());
        }
        // Another tool's brush is live: the Selection Brush's own waits in `tool_brushes`.
        let current = (*app.session.tools.brush).clone();
        let brushes = &mut app.ui.tool_brushes;
        if !brushes.iter().any(|(t, _)| *t == Tool::SelectionBrush) {
            brushes.push((Tool::SelectionBrush, crate::paint_mouse::fresh_brush(Tool::SelectionBrush, &current)));
        }
        if let Some((_, brush)) = brushes.iter_mut().find(|(t, _)| *t == Tool::SelectionBrush) {
            set(brush);
        }
        Ok(())
    }
}

// ---- dialogs ----

/// Every `ui.dialog.*` method: `control::dialogs::method` resolves the hosted dialog by its id or `"top"`. The
/// request is automation input, so a Save on a hosted prompt is judged by the automation policy.
fn dialog_methods(app: &mut PhotocraftApp, ctx: &egui::Context, req: &ControlRequest) -> Option<Reply> {
    if !req.method.starts_with("ui.dialog.") {
        return None;
    }
    let previous = std::mem::replace(&mut app.automation_input, true);
    let reply = super::dialogs::method(app, ctx, req);
    app.automation_input = previous;
    reply
}

// ---- synthetic input: pointer events, clicks, moves, wheel, keys, text, Caps Lock ----

/// `ui.pointer` queues its events for the canvas's tool host; the window methods go to craft-automation's
/// synthetic input, which the window host injects pass by pass. Their document points map through the main
/// canvas's view.
fn input_methods(app: &mut PhotocraftApp, ctx: &egui::Context, req: &ControlRequest) -> Option<Reply> {
    if req.method == "ui.pointer" {
        return Some(pointer(app, ctx, &req.params));
    }
    // Paste while editing type (#18254): the runtime would ask the window for the clipboard text, which nothing answers
    // under automation, so the key pastes the text itself when it can read it; else the key goes on as input.
    if req.method == "ui.key"
        && is_paste_chord(&req.params)
        && app.ui.text_edit.is_some()
        // A modal dialog takes the key, as it takes a real one: the type layer behind it is not written.
        && !app.dialog_open()
        // Another text field holding the keyboard (the task bar's Size) takes its own paste, not the type layer.
        && !ctx.text_edit_focused()
        && let Some(pasted) = crate::menus::paste_clipboard_text_into_type_edit(app, ctx)
    {
        return Some(match pasted {
            Ok(result) => ok(result),
            Err(e) => err(e),
        });
    }
    if req.method == "ui.key" && pastes_typed_text(app, ctx, &req.params) {
        // No clipboard text could be read here: ask the window for it, as `shortcuts::clipboard_keys` does for a real
        // ⌘V press while typing; it arrives as a Paste event next frame and goes in at the caret. Queued as a key, the
        // press would reach the focused editor as a paste with no text, which pastes nothing (#18254).
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::RequestPaste);
        return Some(ok(json!({"text": true, "pending": true})));
    }
    // Ctrl+Shift+Backspace and Ctrl+Shift+Delete do nothing while text is edited, as the real keys (#28596): injected keys
    // join the pass after `raw_input_hook` has dropped those.
    if req.method == "ui.key" && app.ui.text_edit.is_some() && !app.dialog_open() && is_ctrl_shift_delete(&req.params) {
        return Some(ok(json!({"ignored": true})));
    }
    let alt_tap = if req.method == "ui.key" { alt_tap(&req.params) } else { None };
    let params = match alt_tap {
        Some(Ok(params)) => params,
        Some(Err(error)) => return Some(err(error)),
        None => req.params.clone(),
    };
    let view = crate::canvas::document_display::active_view(app);
    let map = move |_page: usize, at: egui::Pos2| view.as_ref().map(|view| view.to_screen(Point::new(f64::from(at.x), f64::from(at.y))));
    let host = WindowHost::of(ctx);
    let queued = craft::automation::synthetic::input_method(&req.method, &params, &host, egui::ViewportId::ROOT, &map)?;
    Some(match queued {
        Ok(()) => {
            app.input_queued_for = Some(app.input_target());
            Reply::AfterInput
        }
        Err(e) => err(e),
    })
}

/// `ui.key {key: "AltLeft"}` (or `AltRight`): the documented lone Alt tap, which puts the keyboard on the in-window menu
/// bar (#26189). Synthetic keys name no modifier key, so the tap goes in as F10, which the bar takes the same way. Only a
/// bare tap: Alt held with another key is that key's `alt` flag. `None` for any other key.
fn alt_tap(params: &Value) -> Option<Result<Value, String>> {
    let key = params.get("key").and_then(Value::as_str)?;
    if !(key.eq_ignore_ascii_case("AltLeft") || key.eq_ignore_ascii_case("AltRight")) {
        return None;
    }
    let bare = params.as_object().is_some_and(|fields| {
        fields
            .iter()
            .all(|(name, value)| name == "key" || value.is_null() || *value == json!(false) || value.as_object().is_some_and(serde_json::Map::is_empty))
    });
    Some(if bare {
        Ok(json!({"key": "F10"}))
    } else {
        Err(format!("`{key}` is a lone Alt tap and takes no other field; to hold Alt with a key or click, set `alt: true` on it"))
    })
}

/// Whether a `ui.key` is the plain paste chord: V with Command (or Ctrl off the Mac), not held, with no other modifier.
/// The flags are read at the top level, or under `modifiers` when it is given (top-level ones are then ignored, as
/// for `ui.pointer`). A flag that is not a boolean (or null) is no chord: the key goes on to `ui.key`'s own checks,
/// which refuse it.
fn is_paste_chord(params: &Value) -> bool {
    let flags = match params.get("modifiers") {
        None | Some(Value::Null) => params,
        Some(grouped @ Value::Object(_)) => grouped,
        Some(_) => return false,
    };
    let flag = |name: &str| match flags.get(name) {
        None | Some(Value::Null) => Some(false),
        Some(Value::Bool(on)) => Some(*on),
        Some(_) => None,
    };
    let (Some(command), Some(ctrl), Some(shift), Some(alt)) = (flag("command"), flag("ctrl"), flag("shift"), flag("alt")) else {
        return false;
    };
    // `hold` is the key's own field, not a modifier: a held V is no paste.
    let released = matches!(params.get("hold"), None | Some(Value::Null) | Some(Value::Bool(false)));
    let v = params.get("key").and_then(Value::as_str).is_some_and(|key| key.eq_ignore_ascii_case("v"));
    v && (command || (ctrl && !cfg!(target_os = "macos"))) && !shift && !alt && released
}

/// Whether `ui.key` `params` is a ⌘V (Ctrl+V off the Mac) press, without ⇧ or ⌥ and not held, while a text field or
/// the type editor has the keys: the press a text field pastes the clipboard text on. Only with no injected input still
/// queued, so the paste cannot overtake keys sent before it.
fn pastes_typed_text(app: &PhotocraftApp, ctx: &egui::Context, params: &Value) -> bool {
    let Ok(press) = craft::automation::synthetic::KeyPress::from_params(params) else { return false };
    let command = press.mods.cmd || (press.mods.ctrl && !cfg!(target_os = "macos"));
    let typing = ctx.text_edit_focused() || app.ui.text_edit.is_some();
    press.key == Key::V && command && !press.mods.alt && !press.mods.shift && !press.hold && typing && WindowHost::of(ctx).injected_idle()
}

/// Whether `ui.key` `params` is Ctrl+Shift+Backspace or Ctrl+Shift+Delete, without Alt, off the Mac
/// (`type_tool::drop_ctrl_shift_deletes` for the window's keys).
fn is_ctrl_shift_delete(params: &Value) -> bool {
    craft::automation::synthetic::KeyPress::from_params(params).is_ok_and(|press| {
        let ctrl = press.mods.cmd || press.mods.ctrl;
        !cfg!(target_os = "macos") && matches!(press.key, Key::Backspace | Key::Delete) && ctrl && press.mods.shift && !press.mods.alt
    })
}

/// What one `ui.pointer` event does.
#[derive(Clone, Copy, PartialEq)]
enum PointerKind {
    Down,
    Move,
    Up,
    /// Rest at the event's document point without changing the button: holds and timed tools (Zoom's
    /// press-and-hold) advance for `wait` seconds of wall time.
    Wait,
}

/// Seconds an event's `wait` may rest; matches the framework synthetic move's rest ceiling.
const POINTER_WAIT_MAX: f64 = 10.0;

/// One validated `ui.pointer` event: document point, pressure, and the simulated pen's tilt and rotation in degrees.
struct PointerStep {
    kind: PointerKind,
    x: f64,
    y: f64,
    pressure: f32,
    tilt: [f32; 2],
    rotation: Option<f32>,
    /// Seconds the pointer rests at this point after the event (or as the whole `wait` event).
    wait: f64,
}

struct ParsedPointer {
    tool: Option<Tool>,
    button: String,
    modifiers: Value,
    events: Vec<PointerStep>,
}

/// Validate every event, then queue them in order for the tool host of the canvas they drive (an open full-window
/// workspace's, else the active document's main canvas); the canvas takes them on
/// its next pass and the reply does not wait for that. The tool host families own every interception (dialog
/// pickers, Color Range, the preview locator, context menus, Move transform controls). The host takes the
/// whole queue on its next pass; a held Space is queued with the events (`hold`, then `let_go`), so it is down for
/// exactly the events between them. An event's `wait` (or a `kind: "wait"` event) rests the pointer at that
/// document point for that many seconds so timed tools (Zoom press-and-hold) advance while the button stays down.
///
/// An armed Properties eyedropper samples document-point presses here. With a Color Picker as the top dialog,
/// press and drag also sample here so the window's input does not click the dialog's own controls (#16747).
fn pointer(app: &mut PhotocraftApp, ctx: &egui::Context, p: &Value) -> Reply {
    // Every field and event is validated before the first event is queued, so a rejected call
    // changes nothing (#2449).
    let parsed = match parse_pointer(p) {
        Ok(parsed) => parsed,
        Err(e) => return err(e),
    };
    // An open full-window workspace (Liquify, Filter Gallery, Vanishing Point) takes the events on its own canvas, in
    // that canvas's view, as the editor that is open; else the active document's main canvas takes them.
    let canvas = app
        .framework
        .dialogs
        .canvas()
        .or_else(|| app.session.active_index().map(|idx| crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id()));
    let Some((canvas, view)) = canvas.and_then(|canvas| ToolHost::shown_space(ctx, canvas).map(|space| (canvas, space.view))) else {
        return err("no canvas to drive");
    };
    if let Some(t) = parsed.tool {
        crate::tool_memory::select(app, t);
        // The tool's own brush now, not at the next frame, so a paint command right after uses
        // it (the Pencil's 1 px tip, #12200; any tool's remembered brush).
        crate::paint_mouse::sync_tool_brush(app);
    }
    let button = match parsed.button.as_str() {
        "secondary" | "right" => PointerButton::Secondary,
        "middle" => PointerButton::Middle,
        _ => PointerButton::Primary,
    };
    // A document point far enough out lands on the screen at a point that is not finite: refused here, before the
    // first event is queued, as the framework's own requests refuse one.
    if let Some(i) = parsed.events.iter().position(|step| {
        let at = view.to_screen(Point::new(step.x, step.y));
        !(at.x.is_finite() && at.y.is_finite())
    }) {
        return err(format!("events[{i}] is too far off the canvas: the point must be finite"));
    }
    // #16747: with a Color Picker as the top dialog, whose canvas eyedropper it arms as top, a primary
    // `down` and the `move`s of its drag sample the composite at their document points into the picker's
    // new colour - the same pick a press on the canvas runs through the dialog tool - and the tool
    // underneath is not driven. Nothing is queued for the window either: the dialog's modal layer sits
    // over the canvas, so the picker's own controls would take the synthetic events as clicks. A gesture
    // the canvas is already running keeps its tool to its release (the picker's pick begins at the next press).
    if button == PointerButton::Primary
        && !ToolHost::in_gesture(ctx, canvas)
        && crate::dialogs::canvas_input::armed(app) == Some(crate::dialogs::canvas_input::DialogPick::Color)
    {
        let mut held = false;
        for step in &parsed.events {
            match step.kind {
                PointerKind::Down => {
                    held = true;
                    crate::dialogs::canvas_input::pick_color(app, [step.x, step.y]);
                }
                PointerKind::Move if held => {
                    crate::dialogs::canvas_input::pick_color(app, [step.x, step.y]);
                }
                // A release ends the gesture without sampling (as the dialog tool's release does), and a
                // move before any press is a hover: the picker's pipette samples neither. A wait rests
                // without sampling.
                PointerKind::Up => held = false,
                PointerKind::Move | PointerKind::Wait => {}
            }
        }
        ctx.request_repaint();
        return ok(json!({"status": app.ui.status}));
    }
    // Read the held key before considering a direct Properties pick. The tool host handles Space
    // navigation, as well as repositioning a Crop frame or a selection or shape still being drawn.
    let space = parsed.modifiers.get("space").and_then(Value::as_bool).unwrap_or(false);
    // The nonmodal Properties picker owns the press as it does for a physical click. Use the
    // document point directly, and do not interrupt a gesture the canvas has already started.
    if button == PointerButton::Primary
        && !ToolHost::in_gesture(ctx, canvas)
        && !space
        && !craft::ui::runtime::keys::held(ctx).contains(&Key::Space)
        && !app.dialog_open()
        && app.discard.is_none()
        && !crate::prefs_ui::shortcuts_open(app)
    {
        let mut presses = parsed.events.iter().filter(|step| matches!(step.kind, PointerKind::Down));
        if let Some(first) = presses.next()
            && crate::layer_picker::sample_at(app, first.x, first.y)
        {
            for step in presses {
                crate::layer_picker::sample_at(app, step.x, step.y);
            }
            ctx.request_repaint();
            return ok(json!({"status": app.ui.status}));
        }
    }
    let mods = tool_mods(modifiers_from(&parsed.modifiers));
    if space {
        ToolHost::inject(ctx, canvas, ToolInput::hold(Key::Space));
    }
    // The pen's reading a rest keeps: the last press or move's, so a held pressure-sensitive tool goes on as pressed.
    let mut pen = None;
    for step in &parsed.events {
        match step.kind {
            PointerKind::Wait => {
                ToolHost::inject(ctx, canvas, rest_input(&view, step, pen.unwrap_or_else(|| pen_sample(step)), mods));
            }
            _ => {
                if matches!(step.kind, PointerKind::Down | PointerKind::Move) {
                    pen = Some(pen_sample(step));
                }
                ToolHost::inject(ctx, canvas, tool_input(&view, step, button, mods));
                if step.wait > 0.0 {
                    ToolHost::inject(ctx, canvas, rest_input(&view, step, pen.unwrap_or_else(|| pen_sample(step)), mods));
                }
            }
        }
    }
    if space {
        ToolHost::inject(ctx, canvas, ToolInput::let_go(Key::Space));
    }
    ctx.request_repaint();
    ok(json!({"status": app.ui.status}))
}

/// The modifiers the tool host reads, from the request's egui modifiers (command and Control apart on the Mac only).
fn tool_mods(m: egui::Modifiers) -> Mods {
    Mods { cmd: m.command, ctrl: cfg!(target_os = "macos") && m.ctrl, alt: m.alt, shift: m.shift }
}

/// The tool host's input for one step: the document point on the canvas's screen, with the pen's reading.
fn tool_input(view: &CanvasView, step: &PointerStep, button: PointerButton, mods: Mods) -> ToolInput {
    let at = view.to_screen(Point::new(step.x, step.y));
    let sample = pen_sample(step);
    match step.kind {
        PointerKind::Down => ToolInput::down(button, at).mods(mods).sample(sample),
        PointerKind::Move => ToolInput::moved(at).mods(mods).sample(sample),
        PointerKind::Up => ToolInput::up(at).mods(mods),
        PointerKind::Wait => rest_input(view, step, sample, mods),
    }
}

/// The simulated pen's reading of one step: pressure, and tilt and rotation in radians.
fn pen_sample(step: &PointerStep) -> PointerSample {
    let mut sample = PointerSample::new(step.pressure).with_rotation(step.rotation.map(f32::to_radians));
    sample.tilt = step.tilt.map(f32::to_radians);
    sample
}

/// A resting move at the step's document point with the pen's reading `pen`: the button state from earlier downs
/// stays held, and a pressure-sensitive tool repeats at the pressure it was pressed with.
fn rest_input(view: &CanvasView, step: &PointerStep, pen: PointerSample, mods: Mods) -> ToolInput {
    let at = view.to_screen(Point::new(step.x, step.y));
    ToolInput::moved(at).mods(mods).sample(pen).rest(step.wait)
}

fn parse_pointer(p: &Value) -> std::result::Result<ParsedPointer, String> {
    let fields = ["events", "tool", "modifiers", "button", "shift", "alt", "command", "ctrl", "space"];
    let p = input_object(p, None, &fields)?;
    let tool = match input_choice(&p, "tool", "tool", &[])? {
        Some(t) => Some(Tool::from_name(t).ok_or_else(|| format!("unknown tool `{t}`"))?),
        None => None,
    };
    let button = input_choice(&p, "button", "button", &BUTTONS)?.unwrap_or("left").to_string();
    // Modifier flags may be top-level or grouped under "modifiers".
    let modifiers = input_modifiers(&p, &POINTER_MODIFIERS)?;
    let Some(events) = p.get("events") else { return Err("missing `events`".into()) };
    let Some(events) = events.as_array() else { return Err("events must be an array".into()) };
    let events = events.iter().enumerate().map(|(i, e)| parse_pointer_event(i, e)).collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(ParsedPointer { tool, button, modifiers, events })
}

fn parse_pointer_event(i: usize, e: &Value) -> std::result::Result<PointerStep, String> {
    let name = format!("events[{i}]");
    let e = input_object(e, Some(&name), &["kind", "x", "y", "pressure", "tiltX", "tiltY", "rotation", "wait"])?;
    let num = |k: &str, range| input_number(&e, k, &format!("{name}.{k}"), range);
    let (x, y) = (num("x", None)?.unwrap_or(0.0), num("y", None)?.unwrap_or(0.0));
    let pressure = num("pressure", Some((0.0, 1.0)))?.unwrap_or(1.0) as f32;
    let kind = match input_choice(&e, "kind", &format!("{name}.kind"), &["down", "move", "up", "wait"])?.unwrap_or("move") {
        "down" => PointerKind::Down,
        "up" => PointerKind::Up,
        "wait" => PointerKind::Wait,
        _ => PointerKind::Move,
    };
    let degrees = |k: &str, range| num(k, Some(range)).map(|v| v.map_or(0.0, |v| v as f32));
    let tilt = [degrees("tiltX", (-90.0, 90.0))?, degrees("tiltY", (-90.0, 90.0))?];
    let rotation = num("rotation", Some((0.0, 360.0)))?.map(|value| value as f32);
    let wait = num("wait", Some((0.0, POINTER_WAIT_MAX)))?.unwrap_or(0.0);
    Ok(PointerStep { kind, x, y, pressure, tilt, rotation, wait })
}

// ---- the application: open, save, quit ----

/// The application-level control methods: open, save and quit.
fn app_methods(app: &mut PhotocraftApp, ctx: &egui::Context, req: &ControlRequest) -> Option<Reply> {
    let p = &req.params;
    Some(match req.method.as_str() {
        "app.open" => match str_param(p, "path") {
            Some(path) => match p.get("approveHighMemory") {
                None | Some(Value::Null) => app_open(app, path, false, p),
                Some(Value::Bool(approved)) => app_open(app, path, *approved, p),
                Some(_) => control_error(EngineError::Automation {
                    code: AutomationErrorCode::InvalidParameters,
                    message: "expected boolean for `approveHighMemory`".into(),
                }),
            },
            None => control_error(EngineError::Automation { code: AutomationErrorCode::InvalidParameters, message: "missing `path`".into() }),
        },
        "app.save" => app_save(app, p),
        // The agent settings the window applies now, saved or not: `mcp` checks them against its roots (#26173).
        "agents.settings" => match serde_json::to_value(&app.session.prefs().integrations.agents) {
            Ok(settings) => ok(settings),
            Err(e) => control_error(EngineError::Other(format!("agent settings: {e}"))),
        },
        "app.quit" => {
            app.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ok(Value::Null)
        }
        _ => return None,
    })
}

fn invalid_params(message: impl Into<String>) -> Reply {
    control_error(EngineError::Automation { code: AutomationErrorCode::InvalidParameters, message: message.into() })
}

/// Optional SVG open settings from `app.open` params (`None` when none are given). A setting of the wrong type is not
/// refused here, where the file type is not known: the options carry the reason and only an SVG import fails on it
/// (`SvgOpenOptions::validate`), so any other file opens without the settings and with a warning.
fn app_open_svg_param(params: &Value) -> Option<photocraft_io::svg::SvgOpenOptions> {
    match parse_app_open_svg_param(params) {
        Ok(opts) => opts,
        Err(why) => Some(photocraft_io::svg::SvgOpenOptions { invalid: Some(why), ..Default::default() }),
    }
}

fn parse_app_open_svg_param(params: &Value) -> Result<Option<photocraft_io::svg::SvgOpenOptions>, String> {
    use photocraft_color::ColorMode;
    use photocraft_io::svg::{SvgDimension, SvgOpenOptions, SvgSizeUnit};
    const KEYS: &[&str] = &["width", "height", "units", "resolution", "mode", "antiAlias", "constrainProportions"];
    if !KEYS.iter().any(|key| params.get(*key).is_some_and(|v| !v.is_null())) {
        return Ok(None);
    }
    let given = |key: &str| params.get(key).filter(|v| !v.is_null());
    let unit = match given("units") {
        None => SvgSizeUnit::Pixels,
        Some(v) => match v.as_str() {
            Some("px") => SvgSizeUnit::Pixels,
            Some("pt") => SvgSizeUnit::Points,
            Some("percent") => SvgSizeUnit::Percent,
            _ => return Err(format!("expected `px`, `pt`, or `percent` for `units`, not {v}")),
        },
    };
    let dim = |key: &str| -> Result<Option<SvgDimension>, String> {
        match given(key) {
            None => Ok(None),
            Some(v) => {
                let value = v.as_f64().ok_or_else(|| format!("expected a number for `{key}`"))?;
                Ok(Some(SvgDimension { value, unit }))
            }
        }
    };
    let resolution = match given("resolution") {
        None => None,
        Some(v) => Some(v.as_f64().ok_or("expected a number for `resolution`")?),
    };
    let mode = match given("mode") {
        None => None,
        Some(v) => {
            let s = v.as_str().ok_or("expected a string for `mode`")?;
            let m = match s.to_ascii_lowercase().as_str() {
                "rgb" => ColorMode::Rgb,
                "grayscale" | "gray" => ColorMode::Grayscale,
                "cmyk" => ColorMode::Cmyk,
                "lab" => ColorMode::Lab,
                "bitmap" => ColorMode::Bitmap,
                "indexed" => ColorMode::Indexed,
                "multichannel" => ColorMode::Multichannel,
                _ => return Err(format!("unknown colour mode {s:?} for `mode`")),
            };
            Some(m)
        }
    };
    let anti_alias = match given("antiAlias") {
        None => None,
        Some(v) => Some(v.as_bool().ok_or("expected boolean for `antiAlias`")?),
    };
    let constrain_proportions = match given("constrainProportions") {
        None => None,
        Some(v) => Some(v.as_bool().ok_or("expected boolean for `constrainProportions`")?),
    };
    let opts = SvgOpenOptions { width: dim("width")?, height: dim("height")?, resolution, mode, anti_alias, constrain_proportions, invalid: None };
    if given("units").is_some() && opts.width.is_none() && opts.height.is_none() {
        return Err("`units` needs `width` or `height`".into());
    }
    Ok(Some(opts))
}

fn open_automation_svg_bytes(
    app: &mut PhotocraftApp,
    name: &str,
    bytes: &[u8],
    approved: bool,
    svg_open: photocraft_io::svg::SvgOpenOptions,
) -> photocraft_engine::Result<(Vec<String>, Option<Value>)> {
    // A preset file is no SVG: it opens as it does without the settings, which the result says it ignored.
    if crate::preset_files_ui::is_preset_file(name) {
        let (mut warnings, profile) = app.open_automation_bytes_typed(name, bytes, approved)?;
        warnings.push(photocraft_io::svg_open_ignored_warning(name));
        return Ok((warnings, profile));
    }
    let events_enabled = app.session.prefs().script_events.enabled;
    if events_enabled {
        app.session.edit_prefs(|prefs| prefs.script_events.enabled = false);
    }
    let result = (|| {
        app.sync_document_snap();
        app.sync_document_show();
        let mut opts = photocraft_engine::jobs::import_options(app.session.prefs());
        opts.psd_high_memory_approved = approved;
        opts.svg_open = Some(svg_open);
        let (mut doc, mut warnings) = if let Some(import) = app.services.automation_import {
            import(name, bytes, &opts)?
        } else {
            let import = app.services.import.as_ref().ok_or_else(|| EngineError::Other("no importer configured".into()))?;
            import(name, bytes, &opts).map_err(EngineError::Other)?
        };
        photocraft_engine::file_cmds::raw_defaults(&app.session, &warnings, &mut doc);
        photocraft_engine::file_cmds::apply_raw_opening_preset(&app.session, name, bytes, &mut doc, &mut warnings)?;
        let profile = app.automation_open_policy(&mut doc, &mut warnings);
        app.session.add_document(doc, None);
        if let Some(st) = app.session.active_mut() {
            st.source_read_only = photocraft_io::affinity::is_affinity(bytes) || photocraft_io::is_tx_texture(name, bytes);
        }
        app.sync_views();
        app.ui.status = crate::i18n::fmt(tl!("Opened {name}"), &[("name", name)]);
        app.ui.status_error = false;
        crate::notices::io_warnings(app, &crate::i18n::fmt(tl!("Opened {name}"), &[("name", name)]), &warnings);
        Ok((warnings, Some(profile)))
    })();
    if events_enabled {
        app.session.edit_prefs(|prefs| prefs.script_events.enabled = true);
    }
    result
}

fn app_save(app: &mut PhotocraftApp, params: &Value) -> Reply {
    let quality_percent = match params.get("qualityPercent").filter(|value| !value.is_null()) {
        None => None,
        Some(value) => {
            if params.get("quality").is_some_and(|quality| !quality.is_null()) {
                return invalid_params("app.save: pass either `quality` or `qualityPercent`");
            }
            let Some(quality) = value.as_u64().filter(|quality| (1..=100).contains(quality)) else {
                return invalid_params("app.save: `qualityPercent` must be a whole number from 1 to 100");
            };
            Some(quality as u8)
        }
    };
    let choices = match crate::FormatChoices::from_params(params, "app.save") {
        Ok(choices) => choices,
        Err(error) => return err(error),
    };
    let document_save = match document_save_param(params) {
        Ok(document_save) => document_save,
        Err(error) => return invalid_params(error),
    };
    let path = str_param(params, "path").map(str::to_string);
    run_waiting_command(app, wait_param(params), move |app| {
        // Saving bypasses `menus::invoke`: a Type box drag in progress applies its box first.
        crate::type_box_preview::end_drag(app);
        app.save_automation_typed(path, choices, quality_percent, document_save)
    })
}

/// The `app.open` control method: opens a path through the configured automation read
/// capability, with optional high-memory approval and SVG open settings.
fn app_open(app: &mut PhotocraftApp, path: &str, approved: bool, params: &Value) -> Reply {
    let svg_open = app_open_svg_param(params);
    if let Some(outcome) = open_pcraft_directory(app, path, svg_open.is_some()) {
        return outcome;
    }
    // The version about to be read: one another app writes during the open is a change. Without a read location, the
    // file is the one the tab would write back to.
    #[cfg(not(target_arch = "wasm32"))]
    let version = automation_location(app, path)
        .or_else(|| app.services.automation_write_location.as_ref().and_then(|locate| locate(path)))
        .and_then(|file| crate::doc_watch::version_at(&file));
    let opened = match app.services.automation_read.as_mut() {
        Some(read) => read(path),
        None => Err(EngineError::Automation { code: AutomationErrorCode::PathNotAuthorized, message: "automation read authority is not configured".into() }),
    };
    match opened.and_then(|crate::AutomationReadResult { name, bytes, save_path }| {
        let name = app.open_name(&name);
        let (warnings, profile) = match svg_open {
            Some(svg_opts) => open_automation_svg_bytes(app, &name, &bytes, approved, svg_opts)?,
            None => app.open_automation_bytes_typed(&name, &bytes, approved)?,
        };
        // Brushes/gradients go to the preset libraries: no document, no Open Recent entry.
        if !crate::preset_files_ui::is_preset_file(&name) {
            let recent = automation_location(app, path);
            // Read through the automation read authority: nothing of the open reads its file's
            // contents from the path, and a later version of the file is read through it too.
            #[cfg(not(target_arch = "wasm32"))]
            app.doc_watch.opening_for_automation(true);
            app.opened_from_listed(path, recent.as_deref());
            // The file the tab writes back to, by where it is: a root-relative request path names a
            // file in the working directory to File › Save and to the comparison of files (#21863).
            // With a write-location service that names no location (the file's path isn't lossless
            // text), the tab records no file, as an automation save does: File › Save asks where to
            // save. The request path is the file only when no such service is configured.
            let save_path = match (save_path, app.services.automation_write_location.as_ref()) {
                (Some(request), Some(locate)) => locate(&request),
                (save_path, _) => save_path,
            };
            let mut recorded = None;
            if let Some(state) = app.session.active_mut()
                && state.path.is_some()
            {
                state.path = save_path;
                recorded = Some((state.doc.id, state.path.clone()));
            }
            // `opened_from_listed` stamped the request path; File › Save checks the recorded one for
            // another app's changes, so stamp the file it names, or drop the stamp when it names none.
            match recorded {
                Some((doc, Some(own))) => app.remember_stamp(doc, &own),
                Some((doc, None)) => {
                    app.disk_stamps.remove(&doc);
                }
                None => {}
            }
            #[cfg(not(target_arch = "wasm32"))]
            app.doc_watch.opening_for_automation(false);
            #[cfg(not(target_arch = "wasm32"))]
            if let Some((doc, own)) = app.session.active().and_then(|state| Some((state.doc.id, state.path.clone()?))) {
                app.doc_watch.opened_by_automation(doc, path, recent.as_deref(), &own, &bytes, version);
            }
        }
        Ok(json!({"path": path, "name": name, "warnings": warnings, "profile": profile}))
    }) {
        Ok(result) => ok(result),
        Err(error) => control_error(error),
    }
}

/// Where the file an automation open read is on disk, for Open Recent. The request path is
/// relative to an automation root, so it names nothing when the person reopens it from Open
/// Recent or Home; without a location the open is not listed there.
fn automation_location(app: &PhotocraftApp, path: &str) -> Option<String> {
    app.services.automation_locate.as_ref().and_then(|locate| locate(path))
}

/// Directory .pcraft (the native on-disk form) loads through a capability-scoped
/// source; the single-file (zip) form falls back to the bytes path, as do all
/// other formats. `None` means "not a directory .pcraft". A directory .pcraft is no SVG: with
/// `svg_settings_given` it opens as it does without them, and the result says they were ignored.
fn open_pcraft_directory(app: &mut PhotocraftApp, path: &str, svg_settings_given: bool) -> Option<Reply> {
    if !path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case(photocraft_format::EXTENSION)) {
        return None;
    }
    let open = app.services.automation_open_pcraft.as_mut()?;
    match open(path) {
        Ok(Some((name, mut doc))) => {
            let mut warnings = Vec::new();
            let profile = app.automation_open_policy(&mut doc, &mut warnings);
            app.session.add_document(doc, None);
            // Recent files, but no save-back target: the capability writer
            // replaces files, never directories.
            if let Some(recent) = automation_location(app, path) {
                app.push_recent(&recent);
            }
            app.sync_views();
            app.ui.status = crate::i18n::fmt(tl!("Opened {name}"), &[("name", &name)]);
            app.ui.status_error = false;
            if svg_settings_given {
                warnings.push(photocraft_io::svg_open_ignored_warning(path));
            }
            crate::notices::io_warnings(app, &crate::i18n::fmt(tl!("Opened {name}"), &[("name", &name)]), &warnings);
            Some(ok(json!({"path": path, "name": name, "warnings": warnings, "profile": profile})))
        }
        Ok(None) => None, // a regular file: the bytes path reads the zip form
        Err(error) => Some(control_error(error)),
    }
}

#[cfg(test)]
mod pointer_rotation_tests {
    use super::*;

    #[test]
    fn simulated_pointer_distinguishes_omitted_rotation_from_explicit_zero() {
        let view = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64.0, 64.0)), Point::ZERO, 1.0);
        for (event, expected) in [(json!({"pressure": 0.6}), Some(false)), (json!({"pressure": 0.6, "rotation": 0}), Some(true))] {
            let step = parse_pointer_event(0, &event).unwrap();
            let ToolInput::Move { sample: Some(sample), .. } = tool_input(&view, &step, PointerButton::Primary, Mods::NONE) else {
                panic!("expected a simulated pointer move");
            };
            assert_eq!(sample.rotation, 0.0);
            assert_eq!(sample.rotation_available, expected);
            assert_eq!(sample.pressure, 0.6);
        }
    }

    #[test]
    fn simulated_pointer_wait_keeps_rotation_availability_and_duration() {
        for (rotation, expected) in [(Value::Null, Some(false)), (json!(0.0), Some(true)), (json!(90.0), Some(true))] {
            let step = parse_pointer_event(0, &json!({"kind":"wait", "wait":0.25, "pressure":0.6, "rotation":rotation})).unwrap();
            assert!(matches!(step.kind, PointerKind::Wait));
            assert_eq!(step.wait, 0.25);
            assert_eq!(pen_sample(&step).rotation_available, expected);
        }
    }
}
