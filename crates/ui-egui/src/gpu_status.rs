//! GPU health in the shell (#243, #4): when the wgpu device is lost or reports an error, the
//! GPU canvas is dropped and every document keeps drawing through the CPU compositor and egui
//! textures, with a recovery warning. After an error Retry GPU builds a new GPU canvas on the same
//! device (#6577); after a loss the CPU canvas stays for the rest of the session. Also runs the desktop app's
//! "started" hook once the first frames have rendered (the crash-safe startup marker), and
//! provides the Help › System Info text (including the monitor profile in use).

use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_engine::color_cmds::ColorExt;
use serde_json::json;

use crate::PhotocraftApp;

/// Notice title when the device was lost.
pub const LOST_MESSAGE: &str = "GPU device was lost; using the CPU renderer.";
/// Notice title when the device reported an error (out of memory, validation, internal).
pub const ERROR_MESSAGE: &str = "GPU error; using the CPU renderer.";
/// Frames after which startup counts as done even if a document never drew.
const STARTED_MAX_FRAMES: u64 = 120;

/// Hook run once the app has rendered its first frames (see [`PhotocraftApp::on_started`]).
pub type StartedHook = Box<dyn FnOnce(&mut PhotocraftApp)>;

/// Out-of-memory errors after which the GPU canvas is rebuilt by itself; past them the CPU
/// renderer stays until the user chooses Retry GPU, so a document that never fits doesn't rebuild
/// the canvas on every frame.
pub const OOM_AUTO_RETRIES: u32 = 3;

/// Per-frame check: switch to the CPU canvas when the GPU faulted, and run the started hook. An
/// out-of-memory error on a device that still works is not the end of the GPU for the session
/// (#6564): the dropped canvas freed its memory, so a new one is built at once and the views
/// redraw through it, up to [`OOM_AUTO_RETRIES`] times.
pub fn check(app: &mut PhotocraftApp, ctx: &egui::Context) {
    recover_after_panic(app, ctx);
    if let Some(fault) = app.gpu.as_ref().and_then(|g| g.fault()) {
        // A panic in the work around the GPU calls that polling the device did not find lost leaves the window
        // drawable: the app stays open on the CPU canvas, which runs the same compositor, so unsaved work is saved for
        // recovery first (as the loss path does) in case the bug takes the process down next. A device that is lost
        // (now, or when its callback reports it a frame later) takes the loss path in `check_window` instead.
        // The device decides, not the recorded fault: a `Lost` fault can be recorded without a real loss (the text of an
        // error, a timed-out wait, a simulated loss) and must not make a recorded panic skip its save.
        let (panicked, device_lost) = app.gpu.as_ref().map_or((None, false), |g| (g.health().panicked(), g.health().device_lost()));
        let fault = match panicked {
            Some(detail) if !device_lost => photocraft_gpu::Fault::Panicked(detail),
            _ => fault,
        };
        drop_canvas(app, &fault);
        if matches!(fault, photocraft_gpu::Fault::Panicked(_)) {
            app.gpu_panic_recovery = Some(0.0);
            app.gpu_panic_attempts = 0;
            recover_after_panic(app, ctx);
        }
        let mut rebuilt = false;
        if fault.recovery(app.gpu_oom_retries, OOM_AUTO_RETRIES) == photocraft_gpu::Recovery::RebuildCanvas && can_retry_now(app) {
            app.gpu_oom_retries += 1;
            if retry_now(app) {
                app.retry_compositor(ctx);
                log::warn!("{fault}; rebuilt the GPU canvas (automatic retry {} of {OOM_AUTO_RETRIES})", app.gpu_oom_retries);
                rebuilt = true;
            }
        }
        // The prompt opens only when the CPU path stays, so nothing has to close it.
        if !rebuilt {
            queue_fallback_notice(app, fault.to_string());
        }
        ctx.request_repaint();
    }
    if app.started.is_some() {
        // Frames 1–2 set up fonts; by frame 3 the window has presented, and a document open at
        // launch has drawn its canvas (or the GPU path was abandoned).
        let drawn = app.session.documents().is_empty() || !app.perf.last_refresh.is_empty() || app.gpu.is_none();
        if app.frame >= 3 && (drawn || app.frame >= STARTED_MAX_FRAMES) {
            if let Some(hook) = app.started.take() {
                hook(app);
            }
        } else {
            ctx.request_repaint();
        }
    }
}

/// End-of-frame check of the device the window itself draws with (#3438). Once wgpu reports it
/// lost (a driver reset, for example after the PC slept), egui-wgpu can't draw another frame: one
/// with shapes panics creating its staging buffers (#1215), and one without leaves a frozen window
/// whose close button opens an unsaved-changes prompt nobody can see. So this frame and every later
/// one draw nothing; the first writes every unsaved document to crash recovery, waits for the
/// writes, and closes the app without asking once all of them are saved. The next launch reopens
/// the documents; when the host can restart ([`crate::Services::restart_after_window_loss`]) it
/// does that itself, so the user gets a new window instead of a closed app (#10464). If a write
/// fails (a full disk, say) the app stays open with the documents in memory and tries again every
/// [`RECOVERY_RETRY_SECS`]: closing would lose them.
pub fn check_window(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some((device, health)) = app.window_device.as_ref() else { return };
    // A loss while the app sat idle or the PC slept is noticed here, before the next frame.
    health.probe(device);
    if !health.device_lost() {
        return;
    }
    ctx.graphics_mut(|g| *g = Default::default());
    let now = ctx.input(|i| i.time);
    let fault = health.fault();
    if !app.window_lost {
        app.window_lost = true;
        let reason = fault.as_ref().map_or_else(|| "GPU device lost".to_string(), ToString::to_string);
        let cause = fault.as_ref().and_then(photocraft_gpu::Fault::loss_cause).map_or("cause unknown", photocraft_gpu::LossCause::describe);
        log::error!("{reason} ({cause}; {}): the window can't be drawn any more; saving unsaved documents for recovery and closing", adapter_summary(app));
    } else {
        match app.window_recovery_retry {
            // Saved, and the close is on its way.
            None => return,
            Some(at) if now < at => {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64((at - now).max(0.0)));
                return;
            }
            Some(_) => {}
        }
    }
    match save_for_recovery(app) {
        Ok(()) => {
            // Count after `save_for_recovery`: it cancels a running performance report and removes
            // its temporary test document, which isn't unsaved user work.
            let unsaved = app.session.documents().iter().filter(|d| d.is_dirty()).count();
            app.window_recovery_retry = None;
            app.allow_close = true;
            request_restart(app, fault.as_ref().map_or("GPU device lost", photocraft_gpu::Fault::detail), unsaved);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        Err(e) => {
            log::error!("{e}; keeping the documents open and trying again in {RECOVERY_RETRY_SECS} s");
            app.window_recovery_retry = Some(now + RECOVERY_RETRY_SECS);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(RECOVERY_RETRY_SECS));
        }
    }
}

/// Whether the host should start PhotoCraft again after the window's device was lost: only when
/// what was open comes back with it. Unsaved documents return from crash recovery at launch
/// (Preferences › File Handling), so with that off a restart would show an empty window while
/// the work sits in the recovery folder; closing is the honest outcome then. With nothing unsaved
/// there is nothing to lose either way, and a window beats none.
fn restart_wanted(recover_on_launch: bool, unsaved: usize) -> bool {
    recover_on_launch || unsaved == 0
}

/// Most characters of file names given to the restarted process (a Windows command line holds
/// about 32,000; this leaves a wide margin).
const MAX_REOPEN_CHARS: usize = 8_000;

/// The files to name for the restart: as many of `clean` as fit in [`MAX_REOPEN_CHARS`], in order,
/// and how many were left out.
fn reopen_list(clean: Vec<String>) -> (Vec<String>, usize) {
    let total = clean.len();
    let mut used = 0usize;
    let reopen: Vec<String> = clean
        .into_iter()
        .take_while(|p| {
            used = used.saturating_add(p.len()).saturating_add(3);
            used <= MAX_REOPEN_CHARS
        })
        .collect();
    let left_out = total.saturating_sub(reopen.len());
    (reopen, left_out)
}

/// Ask the host (see [`crate::Services::restart_after_window_loss`]) to start PhotoCraft again
/// once this process ends (#10464). `unsaved` is how many documents were saved for recovery.
fn request_restart(app: &mut PhotocraftApp, reason: &str, unsaved: usize) {
    if app.services.restart_after_window_loss.is_none() || !restart_wanted(app.session.prefs().file_handling.recover_on_launch, unsaved) {
        return;
    }
    // The new process reads Recover on Launch from the preferences file, not from this process:
    // with unsaved work waiting in recovery, make sure the file says what memory says.
    if unsaved > 0
        && let Err(e) = crate::prefs_ui::save_preferences(app)
    {
        log::warn!("not restarting: the preferences couldn't be saved, so the restarted PhotoCraft might not recover the {unsaved} unsaved document(s): {e}");
        return;
    }
    let clean = app.session.documents().iter().filter(|d| !d.is_dirty()).filter_map(|d| d.path.clone()).filter(|p| !p.is_empty()).collect();
    let (reopen, left_out) = reopen_list(clean);
    let Some(restart) = app.services.restart_after_window_loss.as_mut() else { return };
    log::warn!(
        "the window's graphics device is gone; PhotoCraft restarts to get a new one ({unsaved} unsaved document(s) come back from recovery, {left_out} file(s) not reopened)"
    );
    restart(crate::WindowRestart { reason: reason.to_string(), reopen, left_out });
}

/// The adapter the window draws with, for the lines that report a fault: the failing call and
/// its Vulkan result aren't available (wgpu-hal drops them), so name what ran it.
fn adapter_summary(app: &PhotocraftApp) -> String {
    let info = &app.perf.gpu_info;
    let part = |s: &str| if s.is_empty() { "unknown".to_string() } else { s.to_string() };
    format!("adapter {}, backend {}, driver {}", part(&info.adapter), part(&info.backend), part(&info.driver))
}

/// Saves unsaved work for recovery after a panic in GPU work ([`photocraft_gpu::Fault::Panicked`]), once it is due
/// (`gpu_panic_recovery`), without closing: the window can still draw. A host without a crash-recovery autosave (the
/// web build) has nothing to save to and says nothing; a configured save that fails is reported once and tried again every
/// [`RECOVERY_RETRY_SECS`], up to [`PANIC_RECOVERY_ATTEMPTS`] times. The loss path owns the documents once the window's device is lost.
fn recover_after_panic(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(at) = app.gpu_panic_recovery else { return };
    let now = ctx.input(|i| i.time);
    if now < at {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64((at - now).max(0.0)));
        return;
    }
    if app.window_lost || app.services.autosave.is_none() {
        app.gpu_panic_recovery = None;
        return;
    }
    match save_for_recovery(app) {
        Ok(()) => {
            log::info!("unsaved documents saved for recovery after a panic in GPU work");
            app.gpu_panic_recovery = None;
        }
        Err(e) => {
            app.gpu_panic_attempts += 1;
            log::error!("{e} (after a panic in GPU work; attempt {} of {PANIC_RECOVERY_ATTEMPTS})", app.gpu_panic_attempts);
            // Said once, on the first failure, so the user knows to save by hand; every attempt re-queues the dirty
            // documents and waits for the writes on this thread, so they stop after a few.
            if app.gpu_panic_attempts == 1 {
                crate::notices::error(
                    app,
                    tl!("PhotoCraft could not save your unsaved work for recovery after a graphics error; save it yourself.").to_string(),
                );
            }
            if app.gpu_panic_attempts >= PANIC_RECOVERY_ATTEMPTS {
                app.gpu_panic_recovery = None;
            } else {
                app.gpu_panic_recovery = Some(now + RECOVERY_RETRY_SECS);
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(RECOVERY_RETRY_SECS));
            }
        }
    }
}

/// How many times the recovery save after a panic in GPU work is tried before it is left to the user.
pub const PANIC_RECOVERY_ATTEMPTS: u32 = 3;

/// Seconds between attempts to save unsaved work for recovery after the window's device was lost.
pub const RECOVERY_RETRY_SECS: f64 = 2.0;

/// Write every document with unsaved changes to crash recovery, whatever the autosave timer and
/// preference, and wait until the writes finished (see `Services::flush_autosaves`). `Ok` only when
/// each of them is known to be on disk.
pub(crate) fn save_for_recovery(app: &mut PhotocraftApp) -> Result<(), String> {
    // The performance report's test document is no work to recover.
    #[cfg(not(target_arch = "wasm32"))]
    crate::perf_report::cancel(app);
    let jobs: Vec<_> = app.session.documents().iter().filter(|d| d.is_dirty()).map(|d| (d.doc.clone(), d.revision, d.path.clone())).collect();
    if jobs.is_empty() {
        return Ok(());
    }
    // (document id, why) for each document not known to be saved.
    let mut failed: Vec<(u64, String)> = Vec::new();
    let Some(save) = app.services.autosave.as_mut() else { return Err("no crash-recovery autosave".into()) };
    for (doc, revision, path) in &jobs {
        if let Err(e) = save(doc, *revision, path.as_deref()) {
            failed.push((doc.id.0, format!("{}: {e}", doc.name)));
        }
    }
    // Without a flush, only a service whose `autosave` reports the finished write can confirm it.
    let outcomes = match app.services.flush_autosaves.as_mut() {
        Some(flush) => flush(),
        None if app.services.autosave_results.is_none() => Vec::new(),
        None => return Err("crash-recovery autosaves can't be waited for".into()),
    };
    let confirm = app.services.flush_autosaves.is_some();
    for (doc, revision, _) in &jobs {
        if failed.iter().any(|(id, _)| *id == doc.id.0) {
            continue;
        }
        // The writer skips to the newest queued snapshot, so a later revision confirms this one.
        let mine: Vec<_> = outcomes.iter().filter(|(id, written, _)| *id == doc.id.0 && written >= revision).collect();
        if let Some((.., Err(e))) = mine.iter().find(|(.., outcome)| outcome.is_err()) {
            failed.push((doc.id.0, format!("{}: {e}", doc.name)));
        } else if confirm && mine.is_empty() {
            failed.push((doc.id.0, format!("{}: the write wasn't confirmed", doc.name)));
        } else {
            log::info!("{} (revision {revision}) saved for recovery", doc.name);
        }
    }
    let failed: Vec<_> = failed.into_iter().map(|(_, why)| why).collect();
    if failed.is_empty() { Ok(()) } else { Err(format!("couldn't save for recovery: {}", failed.join("; "))) }
}

/// Drop the GPU canvas after `fault`: free its resources, send every view through the CPU
/// path, record why, and tell the user. Documents are untouched.
pub fn fall_back(app: &mut PhotocraftApp, fault: &photocraft_gpu::Fault) {
    if drop_canvas(app, fault) {
        queue_fallback_notice(app, fault.to_string());
    }
}

/// Everything [`fall_back`] does except telling the user, so [`check`] can rebuild the canvas
/// without showing a prompt. Returns whether there was a GPU canvas to drop.
fn drop_canvas(app: &mut PhotocraftApp, fault: &photocraft_gpu::Fault) -> bool {
    let Some(gpu) = app.gpu.take() else { return false };
    // The GPU canvas is gone (that's this error); the switch to the CPU is `render_path`'s line.
    log::error!("{fault} ({}); GPU canvas dropped", adapter_summary(app));
    gpu.release();
    app.gpu_fault = Some(fault.clone());
    // Canvas caches pointed at GPU textures: rebuild them as egui textures.
    app.canvases.clear();
    // Viewport pages lived on the GPU too: their work stops, and the CPU canvas draws instead.
    app.streams.clear();
    app.proxy_uploaded = None;
    app.prefs_rt.gpu_style = None;
    app.perf.gpu = false;
    crate::render_path::note_app(app, Some(crate::render_path::CpuReason::from_fault(fault)));
    // The CPU canvas has no GPU memory budget: GPU Memory Full no longer applies.
    app.perf.gpu_layer_fit = None;
    app.perf.gpu_info.canvas = "cpu".into();
    app.perf.gpu_info.lost = Some(fault.to_string());
    let title = if fault.is_lost() { LOST_MESSAGE } else { ERROR_MESSAGE };
    app.ui.status = tl!(title).to_string();
    app.ui.status_error = true;
    true
}

/// English diagnostics for issue reports (Copy and the control API), independent of UI language.
pub fn system_info(app: &PhotocraftApp) -> Vec<String> {
    crate::i18n::with_language(crate::i18n::Lang::EN, || system_info_ui(app))
}

/// Help › System Info's on-screen text: version, platform and the graphics state.
pub fn system_info_ui(app: &PhotocraftApp) -> Vec<String> {
    let mut v = vec![format!("PhotoCraft {}", photocraft_engine::build_info::long_version()), {
        let template = "Platform: {os} {arch}";
        crate::i18n::fmt(tl!(template), &[("os", std::env::consts::OS), ("arch", std::env::consts::ARCH)])
    }];
    v.extend(app.perf.gpu_info.lines());
    v.extend(crate::monitor_status::summary_lines(app));
    v
}

/// The `help.systemInfo` result: the same facts as JSON.
pub fn system_info_json(app: &PhotocraftApp) -> serde_json::Value {
    json!({
        "version": photocraft_engine::build_info::long_version(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "gpu": app.perf.gpu_info,
        "monitor": app.session.color().monitor_status(),
        "displays": app.session.color().display_statuses(),
        "lines": system_info(app),
    })
}

/// Marks the Switched to CPU prompt, so [`answer`] knows its result.
struct GpuFallback;

/// Whether `prompt` is the Switched to CPU prompt. It has no Cancel button, so a cancel that isn't
/// the Escape key reaches no [`answer`], and `dialogs::cancel` clears the notice itself.
pub(crate) fn is_fallback_prompt(prompt: &StandardPrompt) -> bool {
    prompt.tag_as::<GpuFallback>().is_some()
}

/// The Switched to CPU prompt for `reason`. Escape answers Cancel: this session stays on the CPU
/// and nothing is stored.
fn prompt(app: &PhotocraftApp, reason: &str) -> StandardPrompt {
    let mut prompt = StandardPrompt::custom(tl!("GPU acceleration could not continue. Your documents are unchanged.").to_string())
        .title(tl!("Switched to CPU rendering").to_string())
        .paragraph(tl!("PhotoCraft is using the CPU image compositor. The window may still use your graphics adapter.").to_string())
        .details(tl!("Details").to_string(), reason.to_owned())
        .button(PromptChoice::Proceed, tl!("Keep Using CPU").to_string())
        .tag(GpuFallback);
    if !matches!(app.gpu_fault.as_ref(), Some(photocraft_gpu::Fault::Panicked(_))) {
        let retry_line = if can_retry_now(app) {
            tl!("Retry GPU tries the graphics processor again now.")
        } else {
            tl!("Retry GPU requires a restart. Save your work first.")
        };
        prompt = prompt.paragraph(retry_line.to_string()).button(PromptChoice::Alternate, tl!("Retry GPU").to_string());
    }
    prompt
}

/// Record the recovery warning for startup and runtime failures and open its prompt.
pub fn queue_fallback_notice(app: &mut PhotocraftApp, reason: impl Into<String>) {
    let reason = reason.into();
    let prompt = prompt(app, &reason);
    // A prompt of another kind already open keeps the input; `gpu_fallback_notice` stays set for the inspector.
    let _ = app.framework.dialogs.open_unless_open(prompt);
    app.ui.gpu_fallback_notice = Some(reason);
}

/// A `PROMPTS` row: the answer of the Switched to CPU prompt. Escape stores nothing, so the next
/// launch tries the GPU again; Keep Using CPU stores the CPU mode; Retry GPU stores the GPU mode and
/// rebuilds the canvas when the device allows. A failed save reports the error and opens the prompt
/// again, since the reason is still set.
pub fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if answer.take_tag::<GpuFallback>().is_none() {
        return false;
    }
    if answer.choice == PromptChoice::Cancel {
        app.ui.gpu_fallback_notice = None;
        return true;
    }
    let retry = answer.choice == PromptChoice::Alternate;
    match choose_recovery(app, retry) {
        Ok(()) if retry => app.retry_compositor(ctx),
        Ok(()) => (),
        Err(error) => {
            crate::notices::error(app, error);
            if let Some(reason) = app.ui.gpu_fallback_notice.clone() {
                queue_fallback_notice(app, reason);
            }
        }
    }
    true
}

/// Whether Retry GPU can build a new GPU canvas now: the canvas was dropped after an error (out
/// of memory, validation) on a device that still works. After a loss, or a GPU start that
/// failed, only a restart can try the GPU again.
fn can_retry_now(app: &PhotocraftApp) -> bool {
    // A panic is a bug in the work, not the device: trying again would run into it again.
    app.gpu_render_state.is_some() && app.gpu_fault.as_ref().is_some_and(|f| !f.is_lost() && !matches!(f, photocraft_gpu::Fault::Panicked(_)))
}

/// Build a new GPU canvas on the device the dropped one used, with a fresh health flag, and send
/// the views back through it (#6577). Returns whether the canvas is active again.
fn retry_now(app: &mut PhotocraftApp) -> bool {
    let Some(rs) = app.gpu_render_state.clone() else { return false };
    app.set_wgpu(rs);
    if !app.gpu_active() {
        return false;
    }
    log::info!("GPU canvas rebuilt after {}", app.gpu_fault.as_ref().map_or_else(String::new, ToString::to_string));
    app.gpu_fault = None;
    // The CPU canvas's egui textures: rebuild every view on the GPU.
    app.canvases.clear();
    app.proxy_uploaded = None;
    crate::render_path::note_app(app, None);
    app.perf.gpu_info.lost = None;
    app.ui.status = tl!("GPU acceleration resumed.").to_string();
    app.ui.status_error = false;
    true
}

/// Store the next-launch choice without restarting or risking unsaved documents. Retry GPU after
/// an error on a working device also builds a new GPU canvas at once (see [`retry_now`]).
fn choose_recovery(app: &mut PhotocraftApp, retry: bool) -> Result<(), String> {
    // The backend the user picked (Preferences > Performance > GPU Backend) survives the choice:
    // writing "auto" would let the next launch pick a different adapter than the one that just
    // failed. An untouched preference is "auto", which stays "auto".
    let performance = app.session.prefs().performance.clone();
    app.run(
        "prefs.set",
        json!({"values": {
            "performance.renderingMode": if retry { "gpu" } else { "cpu" },
            "performance.useGpu": retry,
            "performance.gpuBackend": performance.gpu_backend.name()
        }}),
    )?;
    if let Err(e) = crate::prefs_ui::save_preferences(app) {
        // The save failed: put the preferences back, so a later save does not persist a choice
        // that was never stored.
        let _ = app.run(
            "prefs.set",
            json!({"values": {
                "performance.renderingMode": performance.rendering_mode.map(|m| m.name()),
                "performance.useGpu": performance.use_gpu,
                "performance.gpuBackend": performance.gpu_backend.name()
            }}),
        );
        return Err(e);
    }
    app.ui.gpu_fallback_notice = None;
    if retry && can_retry_now(app) && retry_now(app) {
        return Ok(());
    }
    if retry {
        crate::notices::post(
            app,
            "GPU retry scheduled",
            vec!["Save your work and restart PhotoCraft to retry GPU acceleration. CPU rendering remains active for this session.".into()],
            craft::theme::variant::Tone::Neutral,
            None,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_info_copy_and_api_stay_english_in_czech_ui() {
        if !crate::i18n::needs_catalogs() {
            return;
        }
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.perf.gpu_info.adapter = "Test GPU".into();
        app.perf.gpu_info.preference = "auto".into();
        let english = crate::i18n::with_language(crate::i18n::Lang::EN, || system_info(&app));
        crate::i18n::with_language(crate::i18n::Lang::from_code("cs").unwrap(), || {
            assert_eq!(system_info(&app), english, "clipboard diagnostics include English monitor profiles too");
            let app_ctx = app.ctx().clone();
            let result = crate::menus::invoke(&mut app, &app_ctx, "help.systemInfo", json!({})).unwrap();
            assert_eq!(result["info"]["lines"], json!(english));
            assert_eq!(crate::i18n::current().code(), "cs", "diagnostics restore the drawing language");
            let screen = system_info_ui(&app);
            let cs = crate::i18n::current();
            let adapter = crate::i18n::fmt(crate::i18n::tr(cs, "Graphics adapter: {adapter}"), &[("adapter", "Test GPU")]);
            assert!(screen.contains(&adapter), "{screen:?}");
            let profile = crate::i18n::tr(cs, "Monitor profile: {profile}").split('{').next().unwrap_or_default();
            assert!(screen.iter().any(|line| line.starts_with(profile)), "{screen:?}");
            assert!(english.iter().any(|line| line == "GPU backend preference: auto"));
        });
    }

    #[test]
    fn system_info_translates_empty_and_stored_auto_only_for_display() {
        if !crate::i18n::needs_catalogs() {
            return;
        }
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        // Hardware names are opaque even when they happen to match a lookup key.
        app.perf.gpu_info.adapter = "auto".into();
        crate::i18n::with_language(crate::i18n::Lang::from_code("cs").unwrap(), || {
            let empty = system_info_ui(&app);
            app.perf.gpu_info.preference = "auto".into();
            app.perf.gpu_info.selected = "auto".into();
            assert_eq!(system_info_ui(&app), empty);
            let cs = crate::i18n::current();
            let adapter = crate::i18n::fmt(crate::i18n::tr(cs, "Graphics adapter: {adapter}"), &[("adapter", "auto")]);
            assert!(empty.contains(&adapter), "{empty:?}");
            let preference = crate::i18n::fmt(crate::i18n::tr(cs, "GPU backend preference: {backend}"), &[("backend", crate::i18n::tr(cs, "auto"))]);
            assert!(empty.contains(&preference), "{empty:?}");
            assert_eq!(app.perf.gpu_info.preference, "auto");
            assert_eq!(app.perf.gpu_info.selected, "auto");
        });
    }

    /// #10464: the app restarts after a window device loss only when its documents come back.
    #[test]
    fn a_restart_needs_the_documents_to_come_back() {
        assert!(restart_wanted(true, 0));
        assert!(restart_wanted(true, 3), "unsaved work returns from recovery");
        assert!(restart_wanted(false, 0), "nothing to lose either way");
        assert!(!restart_wanted(false, 1), "recovery is off: the work would sit in the recovery folder");
    }

    /// #10464: the restart request names the loss and the files without unsaved changes (the
    /// unsaved ones return from recovery, so listing them would open them twice), and is only made
    /// when the host offered a way to restart.
    #[test]
    fn the_restart_request_names_the_clean_files_only() {
        let requests = std::rc::Rc::new(std::cell::RefCell::new(Vec::<crate::WindowRestart>::new()));
        let sink = requests.clone();
        let services = crate::Services { restart_after_window_loss: Some(Box::new(move |r| sink.borrow_mut().push(r))), ..Default::default() };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        // A saved document with a file, and a second one with unsaved changes.
        app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
        {
            let st = app.session.active_mut().unwrap();
            st.path = Some("C:/work/clean.psd".into());
            st.saved_revision = st.revision;
        }
        app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.session.active_mut().unwrap().path = Some("C:/work/dirty.psd".into());
        // A second saved document: a restart that kept only the first clean path would still pass
        // with one clean file.
        app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
        {
            let st = app.session.active_mut().unwrap();
            st.path = Some("C:/work/second.psd".into());
            st.saved_revision = st.revision;
        }
        let dirty: Vec<bool> = app.session.documents().iter().map(|d| d.is_dirty()).collect();
        assert_eq!(dirty, vec![false, true, false]);

        let reason = "Unexpected error variant (driver implementation is at fault)";
        request_restart(&mut app, reason, 1);
        assert_eq!(
            *requests.borrow(),
            vec![crate::WindowRestart { reason: reason.into(), reopen: vec!["C:/work/clean.psd".into(), "C:/work/second.psd".into()], left_out: 0 }]
        );

        // Recovery off with unsaved work: the work wouldn't come back, so no restart is asked for.
        app.session.prefs.edit(|p| p.file_handling.recover_on_launch = false);
        request_restart(&mut app, reason, 1);
        assert_eq!(requests.borrow().len(), 1);
        // Nothing unsaved: a restart is fine even then.
        request_restart(&mut app, reason, 0);
        assert_eq!(requests.borrow().len(), 2);

        // A host without the service: nothing happens.
        let mut bare = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        request_restart(&mut bare, reason, 0);
    }

    /// The restarted process reads Recover on Launch from the preferences file: the file is
    /// written before the restart is asked for, and a failed write means no restart (the unsaved
    /// work stays in recovery storage, as when the app just closes).
    #[test]
    fn the_preferences_are_saved_before_the_restart_is_requested() {
        let files = std::sync::Arc::new(craft::settings::testing::MemoryFiles::new());
        let mut app = launch(&files);
        let restarts = std::rc::Rc::new(std::cell::Cell::new(0));
        let sink = restarts.clone();
        app.services.restart_after_window_loss = Some(Box::new(move |_| sink.set(sink.get() + 1)));
        app.session.prefs.edit(|p| {
            p.file_handling.recover_on_launch = true;
            p.performance.use_gpu = false;
        });
        files.fail_writes(true);
        request_restart(&mut app, "lost", 2);
        assert_eq!(restarts.get(), 0, "the write failed, so the new process might not recover the work: no restart");
        assert!(launch(&files).session.prefs().performance.use_gpu, "nothing was written");
        files.fail_writes(false);
        request_restart(&mut app, "lost", 2);
        assert_eq!(restarts.get(), 1, "saved first, then the request");
        let next = launch(&files);
        assert!(next.session.prefs().file_handling.recover_on_launch && !next.session.prefs().performance.use_gpu, "the new process reads what memory says");
        // Nothing unsaved: nothing to recover, so a failing write doesn't stop the restart.
        files.fail_writes(true);
        request_restart(&mut app, "lost", 0);
        assert_eq!(restarts.get(), 2);
    }

    /// A restart names every clean file that fits on a command line, and counts the rest.
    #[test]
    fn files_that_do_not_fit_are_counted_not_dropped() {
        let (reopen, left_out) = reopen_list((0..100).map(|i| format!("C:/work/file{i}.psd")).collect());
        assert_eq!((reopen.len(), left_out), (100, 0), "more than a few dozen tabs all come back");
        assert_eq!(reopen.first().map(String::as_str), Some("C:/work/file0.psd"));
        let long = "x".repeat(1_000);
        let (reopen, left_out) = reopen_list(vec![long.clone(); 20]);
        assert_eq!(reopen.len() + left_out, 20);
        assert_eq!((reopen.len(), left_out), (7, 13));
        assert_eq!(reopen_list(Vec::new()), (Vec::new(), 0));
        // A single name longer than the whole budget is left out, not a panic.
        assert_eq!(reopen_list(vec!["y".repeat(MAX_REOPEN_CHARS + 1)]), (Vec::new(), 1));
    }

    #[test]
    fn the_adapter_is_named_in_loss_reports() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        assert_eq!(adapter_summary(&app), "adapter unknown, backend unknown, driver unknown");
        app.perf.gpu_info.adapter = "NVIDIA GeForce RTX 5070".into();
        app.perf.gpu_info.backend = "vulkan".into();
        app.perf.gpu_info.driver = "NVIDIA 616.56".into();
        assert_eq!(adapter_summary(&app), "adapter NVIDIA GeForce RTX 5070, backend vulkan, driver NVIDIA 616.56");
    }

    /// An app whose settings live in `files` (a scratch location), so a second launch reads what
    /// the first one stored.
    fn launch(files: &std::sync::Arc<craft::settings::testing::MemoryFiles>) -> Box<PhotocraftApp> {
        let scratch = std::env::temp_dir().join("photocraft-gpu-status");
        let options = craft::settings::OpenOptions::new(craft::settings::Location::Dir(scratch)).files(files.clone());
        let services = crate::Services { settings: Some(craft::settings::SettingsStore::open_with(options)), ..Default::default() };
        PhotocraftApp::new(photocraft_engine::Session::new(), services)
    }

    #[test]
    fn the_cpu_fallback_prompt_hides_retry_after_a_panic_but_keeps_it_after_device_loss() {
        use egui_kittest::{Harness, kittest::Queryable};
        use photocraft_gpu::Fault;

        crate::i18n::with_language(crate::i18n::Lang::EN, || {
            for (fault, offers_retry) in [(Fault::Panicked("upload panic".into()), false), (Fault::Lost("device lost".into()), true)] {
                let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
                let reason = fault.to_string();
                app.gpu_fault = Some(fault);
                queue_fallback_notice(&mut app, reason);
                let mut h = Harness::builder()
                    .with_size(egui::vec2(900.0, 600.0))
                    .with_context(app.ctx().clone())
                    .build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
                h.run_steps(3);
                assert!(h.query_by_label("Keep Using CPU").is_some(), "the recovery prompt is visible");
                assert_eq!(h.query_by_label("Retry GPU").is_some(), offers_retry);
                assert_eq!(h.query_by_label("Retry GPU requires a restart. Save your work first.").is_some(), offers_retry);
                assert!(h.query_by_label("Retry GPU tries the graphics processor again now.").is_none());
            }
        });
    }

    /// Closing the prompt is no choice: only Keep Using CPU turns the GPU off for later launches.
    #[test]
    fn escape_in_the_cpu_fallback_prompt_leaves_the_next_launch_on_the_gpu() {
        use egui_kittest::{Harness, kittest::Queryable};

        crate::i18n::with_language(crate::i18n::Lang::EN, || {
            for (escape, next_launch_uses_gpu) in [(true, true), (false, false)] {
                let files = std::sync::Arc::new(craft::settings::testing::MemoryFiles::new());
                let mut app = launch(&files);
                queue_fallback_notice(&mut app, "GPU start failed");
                let mut h = Harness::builder()
                    .with_size(egui::vec2(900.0, 600.0))
                    .with_context(app.ctx().clone())
                    .build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
                h.run_steps(3);
                if escape {
                    h.key_press(egui::Key::Escape);
                } else {
                    h.get_by_label("Keep Using CPU").click();
                }
                h.run_steps(3);
                assert!(!h.state().framework.dialogs.is_open::<StandardPrompt>(), "the prompt closed");
                assert!(h.state().ui.gpu_fallback_notice.is_none());
                assert_eq!(launch(&files).session.prefs().performance.use_gpu, next_launch_uses_gpu, "escape: {escape}");
            }
        });
    }

    /// `ui.dialog.cancel` ends the warning as Escape does: nothing stored, no notice left for the inspector.
    #[test]
    fn a_programmatic_cancel_of_the_cpu_fallback_prompt_clears_the_notice() {
        let files = std::sync::Arc::new(craft::settings::testing::MemoryFiles::new());
        let mut app = launch(&files);
        queue_fallback_notice(&mut app, "GPU start failed");
        let id = app.framework.dialogs.open_dialogs().first().expect("the prompt is open").id;
        let ctx = app.ctx().clone();
        crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
        assert!(!app.framework.dialogs.is_open::<StandardPrompt>(), "the prompt closed");
        assert!(app.ui.gpu_fallback_notice.is_none());
        assert!(launch(&files).session.prefs().performance.use_gpu, "the next launch tries the GPU");
    }

    #[test]
    fn failed_preference_save_keeps_recovery_warning_open() {
        let files = std::sync::Arc::new(craft::settings::testing::MemoryFiles::new());
        let mut app = launch(&files);
        files.fail_writes(true);
        queue_fallback_notice(&mut app, "GPU fault");
        assert!(app.framework.dialogs.is_open::<StandardPrompt>(), "the prompt opens with the notice");
        assert!(choose_recovery(&mut app, true).is_err());
        assert_eq!(app.ui.gpu_fallback_notice.as_deref(), Some("GPU fault"));
        assert!(app.ui.notices.is_empty());
    }

    /// A retry whose save fails leaves no pending change behind: the next save must not write
    /// the GPU mode the failed save never stored.
    #[test]
    fn failed_retry_save_restores_the_previous_preferences() {
        let files = std::sync::Arc::new(craft::settings::testing::MemoryFiles::new());
        let mut app = launch(&files);
        app.run("prefs.set", json!({"values": {"performance.useGpu": false}})).unwrap();
        let before = app.session.prefs().performance.clone();
        files.fail_writes(true);
        queue_fallback_notice(&mut app, "GPU fault");
        assert!(choose_recovery(&mut app, true).is_err());
        assert_eq!(app.session.prefs().performance.use_gpu, before.use_gpu, "the failed retry left its GPU mode behind");
        assert_eq!(app.session.prefs().performance.rendering_mode, before.rendering_mode);
        assert_eq!(app.session.prefs().performance.gpu_backend, before.gpu_backend);
    }

    /// The backend the user picked survives a retry: writing "auto" would let the next launch
    /// pick a different adapter than the one that just failed.
    #[test]
    fn retry_keeps_the_selected_gpu_backend() {
        let services = crate::Services::default();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("prefs.set", json!({"values": {"performance.gpuBackend": "gl"}})).unwrap();
        queue_fallback_notice(&mut app, "device unavailable");
        choose_recovery(&mut app, true).unwrap();
        assert_eq!(app.session.prefs().performance.gpu_backend, photocraft_engine::prefs::GpuBackend::Gl);
        assert_eq!(app.session.prefs().get("performance.renderingMode"), Some(json!("gpu")));
    }

    #[test]
    fn recovery_choices_save_next_launch_mode_without_restarting() {
        // The choice is stored, so the next launch follows it: "Keep Using CPU" keeps the app on
        // the CPU (a driver that crashes at startup must not be retried every launch).
        let files = std::sync::Arc::new(craft::settings::testing::MemoryFiles::new());
        let mut app = launch(&files);
        queue_fallback_notice(&mut app, "device unavailable");
        choose_recovery(&mut app, false).unwrap();
        assert!(!app.session.prefs().performance.use_gpu);
        assert_eq!(app.session.prefs().get("performance.renderingMode"), Some(json!("cpu")));
        assert!(app.ui.gpu_fallback_notice.is_none());
        assert!(!launch(&files).session.prefs().performance.use_gpu, "the next launch starts on the CPU");
        choose_recovery(&mut app, true).unwrap();
        assert!(app.session.prefs().performance.use_gpu);
        assert_eq!(app.session.prefs().get("performance.renderingMode"), Some(json!("gpu")));
        assert!(app.gpu.is_none());
        assert!(launch(&files).session.prefs().performance.use_gpu, "the next launch retries the GPU");
    }

    mod gpu_tests {
        use super::*;

        /// #6564: an out-of-memory error on a device that still works rebuilds the GPU canvas by itself,
        /// with no notice and the documents untouched, a few times a session; then the CPU renderer
        /// stays until Retry GPU. Other errors and a loss still fall back at once.
        #[test]
        fn out_of_memory_rebuilds_the_gpu_canvas_by_itself() {
            let _gpu = photocraft_testkit::gpu_lock();
            let rs = std::panic::catch_unwind(|| egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default()));
            let Ok(rs) = rs else {
                eprintln!("skipping: no GPU adapter");
                return;
            };
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
            app.set_wgpu(rs);
            app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
            let ctx = app.ctx().clone();
            let oom = || photocraft_gpu::Fault::Error("Out of Memory".into());
            for n in 1..=OOM_AUTO_RETRIES {
                app.gpu_health().unwrap().mark(oom());
                check(&mut app, &ctx);
                assert!(app.gpu_active(), "retry {n}: the GPU canvas is back");
                assert!(app.gpu_health().unwrap().is_ok(), "retry {n}: with a fresh health flag");
                assert_eq!(app.perf.gpu_info.canvas, "gpu");
                assert!(app.ui.gpu_fallback_notice.is_none(), "retry {n}: no recovery dialog");
                assert_eq!(app.session.documents().len(), 1);
            }
            // Past the limit the CPU renderer stays and the dialog offers Retry GPU.
            app.gpu_health().unwrap().mark(oom());
            check(&mut app, &ctx);
            assert!(!app.gpu_active() && app.ui.gpu_fallback_notice.is_some());
            assert_eq!(app.perf.gpu_info.canvas, "cpu");

            // A validation error is not retried by itself.
            let rs = egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default());
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
            app.set_wgpu(rs);
            app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
            app.gpu_health().unwrap().mark(photocraft_gpu::Fault::Error("Validation Error".into()));
            check(&mut app, &ctx);
            assert!(!app.gpu_active() && app.ui.gpu_fallback_notice.is_some());
        }

        /// The app, its render state and the log of its recording autosave.
        type UnsavedApp = (Box<PhotocraftApp>, eframe::egui_wgpu::RenderState, std::sync::Arc<std::sync::Mutex<Vec<String>>>);

        /// An app on the GPU canvas with one unsaved document and a recording crash-recovery autosave; `None` without a GPU adapter.
        fn app_with_unsaved_work() -> Option<UnsavedApp> {
            let rs = std::panic::catch_unwind(|| egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())).ok()?;
            let mut app = launch(&std::sync::Arc::new(craft::settings::testing::MemoryFiles::new()));
            app.set_wgpu(rs.clone());
            app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
            app.run("layer.new.layer", json!({})).unwrap();
            assert!(app.session.active().is_some_and(|d| d.is_dirty()), "the new layer is unsaved");
            let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            let (saves, flushes) = (log.clone(), log.clone());
            app.services.autosave = Some(Box::new(move |doc, revision, _| {
                saves.lock().unwrap().push(format!("autosave {} {revision}", doc.id.0));
                Ok(())
            }));
            // The write confirmed for each document autosaved so far, as the real service reports it.
            app.services.flush_autosaves = Some(Box::new(move || {
                let mut log = flushes.lock().unwrap();
                let done = log
                    .iter()
                    .filter_map(|l| l.strip_prefix("autosave "))
                    .filter_map(|l| l.split_once(' '))
                    .filter_map(|(id, rev)| Some((id.parse().ok()?, rev.parse().ok()?, Ok(()))))
                    .collect();
                log.push("flush".into());
                done
            }));
            Some((app, rs, log))
        }

        /// A panic inside an upload, as a bug in the CPU work around the write would raise it.
        fn panic_in_upload(app: &PhotocraftApp, message: &str) {
            let rgba = vec![255u8; 8 * 8 * 4];
            let gpu = app.gpu.as_ref().expect("a GPU canvas");
            gpu.upload_full(1, [8, 8], &rgba);
            crate::gpu_canvas::test_hooks::arm_upload_panic_with(message);
            assert!(!gpu.upload_rect(1, [0, 0], [8, 8], &rgba));
        }

        /// #13817: a panic in the work around an upload on a healthy device keeps the window open (nothing is closed
        /// for it), drops to the CPU canvas, saves unsaved work for recovery first (the CPU canvas runs the same
        /// compositor), and offers no Retry GPU. What the message says doesn't matter: only the device decides.
        #[test]
        fn a_panicking_upload_saves_unsaved_work_for_recovery_and_keeps_the_window_open() {
            let _gpu = photocraft_testkit::gpu_lock();
            for message in ["index out of bounds: the len is 4 but the index is 9", "Error in Queue::write_texture: Parent device is lost"] {
                let Some((mut app, _rs, log)) = app_with_unsaved_work() else { return eprintln!("skipping: no GPU adapter") };
                panic_in_upload(&app, message);
                let ctx = app.ctx().clone();
                check(&mut app, &ctx);
                check_window(&mut app, &ctx);
                assert!(!app.gpu_active(), "{message}: the CPU canvas draws now");
                assert!(matches!(app.gpu_fault, Some(photocraft_gpu::Fault::Panicked(_))), "{message}: {:?}", app.gpu_fault);
                let saved = log.lock().unwrap().clone();
                assert!(saved.len() == 2 && saved[0].starts_with("autosave ") && saved[1] == "flush", "{message}: saved for recovery once: {saved:?}");
                assert!(!app.window_lost() && !app.allow_close, "{message}: the window is not closed for it");
                assert!(!can_retry_now(&app), "a retry would run into the same bug");
            }
        }

        /// A panic whose text names no loss, on a device that really is lost, is a loss: the device is asked, and the
        /// recovery save and close of the loss path run, not the window-stays-open one.
        #[test]
        fn a_panic_on_a_destroyed_device_takes_the_loss_path() {
            let _gpu = photocraft_testkit::gpu_lock();
            let Some((mut app, rs, log)) = app_with_unsaved_work() else { return eprintln!("skipping: no GPU adapter") };
            // Nothing is in flight, so a poll after the destruction reports the loss at once (with work queued it waits for it).
            let _ = rs.device.poll(eframe::wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(30)) });
            let rgba = vec![255u8; 8 * 8 * 4];
            app.gpu.as_ref().expect("a GPU canvas").upload_full(1, [8, 8], &rgba);
            let _ = rs.device.poll(eframe::wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(30)) });
            // Destroyed, and not polled since: wgpu has not reported the loss to the health flag.
            rs.device.destroy();
            assert!(app.gpu.as_ref().expect("a GPU canvas").fault().is_none(), "the loss is not known yet");
            crate::gpu_canvas::test_hooks::arm_upload_panic_with("something unrelated panicked");
            assert!(!app.gpu.as_ref().expect("a GPU canvas").upload_rect(1, [0, 0], [8, 8], &rgba));
            assert!(app.gpu_health().expect("health").device_lost(), "the device was asked");
            let ctx = app.ctx().clone();
            check(&mut app, &ctx);
            check_window(&mut app, &ctx);
            assert!(app.window_lost() && app.allow_close, "the loss path saves and closes");
            assert!(!log.lock().unwrap().is_empty(), "saved for recovery");
        }

        /// The panic is kept when an error was recorded before it and another replaces that after it.
        #[test]
        fn a_panic_survives_other_faults_and_still_saves_for_recovery() {
            let _gpu = photocraft_testkit::gpu_lock();
            let Some((mut app, _rs, log)) = app_with_unsaved_work() else { return eprintln!("skipping: no GPU adapter") };
            let health = app.gpu_health().expect("health");
            // An error recorded while the work ran, the panic after it, and an out-of-memory error after that.
            health.mark(photocraft_gpu::Fault::Error("Validation Error".into()));
            health.note_panic(&"boom".to_string(), None);
            health.mark(photocraft_gpu::Fault::Error("Out of Memory".into()));
            let ctx = app.ctx().clone();
            check(&mut app, &ctx);
            assert!(matches!(app.gpu_fault, Some(photocraft_gpu::Fault::Panicked(_))), "{:?}", app.gpu_fault);
            assert_eq!(log.lock().unwrap().len(), 2, "saved for recovery");
            assert!(!can_retry_now(&app) && app.gpu_oom_retries == 0, "no retry, not even the automatic one");
        }

        /// A host without a crash-recovery autosave (the web build) has nothing to save to and says nothing.
        #[test]
        fn a_panic_without_an_autosave_service_shows_no_error() {
            let _gpu = photocraft_testkit::gpu_lock();
            let Some((mut app, _rs, log)) = app_with_unsaved_work() else { return eprintln!("skipping: no GPU adapter") };
            app.services.autosave = None;
            app.services.flush_autosaves = None;
            let notices = app.ui.notices.len();
            panic_in_upload(&app, "boom");
            let ctx = app.ctx().clone();
            check(&mut app, &ctx);
            assert!(!app.gpu_active() && app.gpu_panic_recovery.is_none(), "dropped to the CPU canvas, nothing pending");
            assert_eq!(app.ui.notices.len(), notices, "no error notice");
            assert!(log.lock().unwrap().is_empty());
        }

        /// A configured save that fails is tried again, as the loss path does, until it works.
        #[test]
        fn a_failed_recovery_save_after_a_panic_is_tried_again() {
            let _gpu = photocraft_testkit::gpu_lock();
            let Some((mut app, _rs, log)) = app_with_unsaved_work() else { return eprintln!("skipping: no GPU adapter") };
            let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let (count, saves) = (attempts.clone(), log.clone());
            app.services.autosave = Some(Box::new(move |doc, revision, _| {
                if count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    return Err("disk full".into());
                }
                saves.lock().unwrap().push(format!("autosave {} {revision}", doc.id.0));
                Ok(())
            }));
            let notices = app.ui.notices.len();
            panic_in_upload(&app, "boom");
            let ctx = app.ctx().clone();
            check(&mut app, &ctx);
            assert!(app.gpu_panic_recovery.is_some(), "the failed save is scheduled again");
            assert_eq!(app.ui.notices.len(), notices + 1, "the first failure is said once");
            assert!(!app.window_lost() && !app.allow_close);
            // Due now: the second attempt works.
            app.gpu_panic_recovery = Some(0.0);
            check(&mut app, &ctx);
            assert!(app.gpu_panic_recovery.is_none(), "saved");
            assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 2);
            assert!(log.lock().unwrap().iter().any(|l| l.starts_with("autosave ")));
        }

        /// A save that keeps failing is reported once and tried only [`PANIC_RECOVERY_ATTEMPTS`] times: each attempt
        /// re-queues every dirty document and waits for the writes on the UI thread.
        #[test]
        fn a_recovery_save_that_keeps_failing_is_reported_once_and_given_up() {
            let _gpu = photocraft_testkit::gpu_lock();
            let Some((mut app, _rs, _log)) = app_with_unsaved_work() else { return eprintln!("skipping: no GPU adapter") };
            let attempts = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
            let count = attempts.clone();
            app.services.autosave = Some(Box::new(move |_, _, _| {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Err("disk full".into())
            }));
            let notices = app.ui.notices.len();
            panic_in_upload(&app, "boom");
            let ctx = app.ctx().clone();
            check(&mut app, &ctx);
            for _ in 0..PANIC_RECOVERY_ATTEMPTS + 2 {
                if app.gpu_panic_recovery.is_some() {
                    app.gpu_panic_recovery = Some(0.0);
                }
                check(&mut app, &ctx);
            }
            assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), PANIC_RECOVERY_ATTEMPTS, "stops after the attempts");
            assert!(app.gpu_panic_recovery.is_none());
            assert_eq!(app.ui.notices.len(), notices + 1, "said once, not on every attempt");
        }

        /// A `Lost` fault recorded without a real loss (an error's text, a simulated loss) must not make a recorded
        /// panic skip its save: the device decides.
        #[test]
        fn a_panic_then_a_loss_text_on_a_healthy_device_still_saves_for_recovery() {
            let _gpu = photocraft_testkit::gpu_lock();
            let Some((mut app, _rs, log)) = app_with_unsaved_work() else { return eprintln!("skipping: no GPU adapter") };
            let health = app.gpu_health().expect("health");
            health.note_panic(&"boom".to_string(), None);
            health.mark(photocraft_gpu::Fault::Lost("simulated (the text of an uncaptured error)".into()));
            assert!(!health.device_lost());
            let ctx = app.ctx().clone();
            check(&mut app, &ctx);
            check_window(&mut app, &ctx);
            assert_eq!(log.lock().unwrap().len(), 2, "saved for recovery");
            assert!(!app.window_lost() && !app.allow_close, "the window stays open");
        }

        /// A panic inside the compositor's refresh (the CPU work and the wgpu calls in one guard) is a panic like the
        /// others: saved for recovery, the window kept, not a lost device.
        #[test]
        fn a_compositor_refresh_panic_is_saved_not_lost() {
            let _gpu = photocraft_testkit::gpu_lock();
            let Some((mut app, _rs, log)) = app_with_unsaved_work() else { return eprintln!("skipping: no GPU adapter") };
            let doc = app.session.active().expect("a document").doc.clone();
            crate::gpu_canvas::test_hooks::arm_refresh_panic_with("index out of bounds in the compositor");
            let gpu = app.gpu.as_ref().expect("a GPU canvas");
            assert!(gpu.composite(&doc, doc.bounds(), false).is_err());
            assert!(gpu.health().panicked().is_some(), "the refresh panic was recorded as a panic");
            assert!(!gpu.health().device_lost(), "and not as a lost device");
            let ctx = app.ctx().clone();
            check(&mut app, &ctx);
            check_window(&mut app, &ctx);
            assert!(matches!(app.gpu_fault, Some(photocraft_gpu::Fault::Panicked(_))), "{:?}", app.gpu_fault);
            assert_eq!(log.lock().unwrap().len(), 2, "saved for recovery");
            assert!(!app.window_lost() && !app.allow_close);
        }

        /// #6577: after a GPU error on a device that still works (out of memory, validation), Retry
        /// GPU builds a new GPU canvas at once, without a restart or closing documents. After a loss
        /// the device can't be used again, so the retry still waits for the next launch.
        #[test]
        fn retry_gpu_after_an_error_rebuilds_the_canvas_without_a_restart() {
            let _gpu = photocraft_testkit::gpu_lock();
            let rs = std::panic::catch_unwind(|| egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default()));
            let Ok(rs) = rs else {
                eprintln!("skipping: no GPU adapter");
                return;
            };
            let mut app = launch(&std::sync::Arc::new(craft::settings::testing::MemoryFiles::new()));
            app.set_wgpu(rs);
            app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
            let ctx = app.ctx().clone();
            // An error on a live device (one not retried by itself, see #6564): Retry GPU rebuilds
            // the canvas now.
            app.gpu_health().unwrap().mark(photocraft_gpu::Fault::Error("Validation Error".into()));
            check(&mut app, &ctx);
            assert!(!app.gpu_active() && app.ui.gpu_fallback_notice.is_some());
            assert!(can_retry_now(&app));
            choose_recovery(&mut app, true).unwrap();
            assert!(app.gpu_active(), "Retry GPU rebuilt the GPU canvas");
            assert!(app.gpu_health().unwrap().is_ok(), "with a fresh health flag");
            assert_eq!(app.perf.gpu_info.canvas, "gpu");
            assert_eq!((app.perf.gpu_info.lost.as_deref(), app.perf.gpu_fallback.as_deref()), (None, None));
            assert_eq!(app.ui.status, "GPU acceleration resumed.");
            assert!(app.ui.gpu_fallback_notice.is_none() && app.ui.notices.is_empty(), "no restart notice");
            assert_eq!(app.session.documents().len(), 1, "the document stayed open");
            // A loss: the device can't be reused, so the retry is scheduled for the next launch.
            app.gpu_health().unwrap().mark(photocraft_gpu::Fault::Lost("simulated".into()));
            check(&mut app, &ctx);
            assert!(!can_retry_now(&app));
            choose_recovery(&mut app, true).unwrap();
            assert!(!app.gpu_active());
            assert_eq!(app.ui.notices.len(), 1, "the restart notice");
        }
    }
}
