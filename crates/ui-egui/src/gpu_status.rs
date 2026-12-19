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
        if fault.is_out_of_memory() && app.gpu_oom_retries < OOM_AUTO_RETRIES && can_retry_now(app) {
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
/// the documents. If a write fails (a full disk, say) the app stays open with the documents in
/// memory and tries again every [`RECOVERY_RETRY_SECS`]: closing would lose them.
pub fn check_window(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some((device, health)) = app.window_device.as_ref() else { return };
    // A loss while the app sat idle or the PC slept is noticed here, before the next frame.
    health.probe(device);
    if !health.device_lost() {
        return;
    }
    ctx.graphics_mut(|g| *g = Default::default());
    let now = ctx.input(|i| i.time);
    if !app.window_lost {
        app.window_lost = true;
        let reason = health.fault().map_or_else(|| "GPU device lost".to_string(), |f| f.to_string());
        log::error!("{reason}: the window can't be drawn any more; saving unsaved documents for recovery and closing");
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
            app.window_recovery_retry = None;
            app.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        Err(e) => {
            log::error!("{e}; keeping the documents open and trying again in {RECOVERY_RETRY_SECS} s");
            app.window_recovery_retry = Some(now + RECOVERY_RETRY_SECS);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(RECOVERY_RETRY_SECS));
        }
    }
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
fn save_for_recovery(app: &mut PhotocraftApp) -> Result<(), String> {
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
    log::error!("{fault}; GPU canvas dropped");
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

/// What the GPU memory budgets were computed from (#9010, #9331): physical memory, the card's own
/// memory, Preferences › Performance › Memory Usage and GPU Memory, and the results.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BudgetInputs {
    /// Physical memory in bytes (`None`: unknown, 16 GB assumed).
    pub ram: Option<u64>,
    /// The card's own memory in bytes (`None`: not reported, as for integrated GPUs, and discrete
    /// cards the platform doesn't report, such as NVIDIA on Linux; the budgets then come from
    /// system memory).
    pub vram: Option<u64>,
    /// Whether the adapter is a discrete card (`GpuInfo::device_type`), so an unreported `vram`
    /// isn't described as shared memory.
    pub discrete: bool,
    /// Memory Usage, bytes.
    pub memory_usage: u64,
    /// GPU Memory, bytes (0: follow Memory Usage).
    pub gpu_memory: u64,
    /// The compositor's layer budget in bytes (0 before the first GPU refresh).
    pub gpu_budget: u64,
    /// The display texture budget the open documents share, in bytes (`None` without a GPU
    /// canvas).
    pub canvas_budget: Option<u64>,
}

impl BudgetInputs {
    pub fn of(app: &PhotocraftApp) -> Self {
        let performance = &app.session.prefs().performance;
        Self {
            ram: crate::gpu_canvas::physical_memory(),
            vram: app.perf.gpu_info.video_memory_mb.map(|mb| mb.saturating_mul(1 << 20)),
            discrete: app.perf.gpu_info.device_type == "discreteGpu",
            memory_usage: u64::from(performance.memory_usage_mb).saturating_mul(1 << 20),
            gpu_memory: u64::from(performance.gpu_memory_mb).saturating_mul(1 << 20),
            gpu_budget: app.perf.gpu_budget_mb.saturating_mul(1 << 20),
            canvas_budget: app.gpu.as_ref().map(crate::gpu_canvas::GpuCanvas::canvas_budget),
        }
    }
}

/// The budget inputs and results, one per line (System Info and the log), in the current UI
/// language.
pub fn budget_lines(b: &BudgetInputs) -> Vec<String> {
    budget_lines_with(b, true)
}

/// [`budget_lines`] without the Memory Usage and GPU Memory preferences, for Preferences ›
/// Performance, whose own rows show them.
pub fn budget_lines_beside_prefs(b: &BudgetInputs) -> Vec<String> {
    budget_lines_with(b, false)
}

fn budget_lines_with(b: &BudgetInputs, prefs: bool) -> Vec<String> {
    let size = crate::chrome_ui::fmt_bytes;
    let mut v = vec![match b.ram {
        Some(ram) => crate::i18n::fmt(tl!("System memory: {size}"), &[("size", &size(ram))]),
        None => tl!("System memory: unknown (16 GB assumed)").to_string(),
    }];
    // A card that reports its memory has a "Graphics memory" line already ([`GpuInfo::lines`]).
    if b.vram.is_none() {
        v.push(
            if b.discrete {
                tl!("Graphics memory: not reported (budgeted from system memory)")
            } else {
                tl!("Graphics memory: not reported (shares system memory)")
            }
            .to_string(),
        );
    }
    if prefs {
        v.push(crate::i18n::fmt(tl!("Memory Usage: {size}"), &[("size", &size(b.memory_usage))]));
        v.push(if b.gpu_memory > 0 {
            crate::i18n::fmt(tl!("GPU Memory: {size}"), &[("size", &size(b.gpu_memory))])
        } else {
            tl!("GPU Memory: automatic (from Memory Usage)").to_string()
        });
    }
    if b.gpu_budget > 0 {
        v.push(crate::i18n::fmt(tl!("GPU memory budget: {budget}"), &[("budget", &size(b.gpu_budget))]));
    }
    if let Some(c) = b.canvas_budget {
        v.push(crate::i18n::fmt(tl!("Canvas texture budget: {size}"), &[("size", &size(c))]));
    }
    v
}

/// The adapter report in the current UI language: version, platform, the adapter and why, the
/// other adapters, the budget inputs and the monitor profiles.
fn adapter_report_ui(app: &PhotocraftApp) -> Vec<String> {
    let mut v = vec![format!("PhotoCraft {}", photocraft_engine::build_info::long_version()), {
        let template = "Platform: {os} {arch}";
        crate::i18n::fmt(tl!(template), &[("os", std::env::consts::OS), ("arch", std::env::consts::ARCH)])
    }];
    v.extend(app.perf.gpu_info.lines());
    v.extend(budget_lines(&BudgetInputs::of(app)));
    v.extend(crate::monitor_status::summary_lines(app));
    v
}

/// The adapter report, the render path and its history, and the slow frames; history entries
/// name their documents with `names`.
fn report(app: &PhotocraftApp, names: bool) -> Vec<String> {
    let mut v = adapter_report_ui(app);
    v.extend(crate::render_path::report_lines(app, names));
    v.extend(crate::frame_stages::report_lines(&app.slow_frames));
    v
}

/// Help › System Info's on-screen report, in the current UI language, documents by name.
pub fn diagnostics_report_ui(app: &PhotocraftApp) -> Vec<String> {
    report(app, true)
}

/// The diagnostics report in English, whatever the UI language: the one source for Help › System
/// Info ▸ Copy, `help.systemInfo`, Help › Report an Issue and the log. It is pasted into public
/// issues, so documents are `document {id}` and the home folder is `~` (a monitor profile's path
/// in its reason names the user).
pub fn diagnostics_report(app: &PhotocraftApp) -> Vec<String> {
    let home = home();
    crate::i18n::with_language(crate::i18n::Lang::EN, || report(app, false)).iter().map(|l| without_home(l, home.as_deref())).collect()
}

/// The adapter part of [`diagnostics_report`] as one English log line, the home folder as `~`.
pub fn adapter_report_line(app: &PhotocraftApp) -> String {
    let lines = crate::i18n::with_language(crate::i18n::Lang::EN, || adapter_report_ui(app));
    without_home(&format!("adapter report: {}", lines.join("; ").replace(['\n', '\r'], " ")), home().as_deref())
}

fn home() -> Option<String> {
    std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).ok()
}

/// `text` with each path inside `home` starting at `~` instead. `/` and `\` match each other, and
/// a Windows-style home (a `\` or a drive letter) also matches in any ASCII case.
fn without_home(text: &str, home: Option<&str>) -> String {
    let Some(home) = home.map(|h| h.trim_end_matches(['/', '\\'])).filter(|h| !h.is_empty()) else { return text.to_string() };
    let windows = home.contains('\\') || home.as_bytes().get(1) == Some(&b':');
    let is_sep = |b: u8| b == b'/' || b == b'\\';
    let same = |a: u8, b: u8| a == b || (is_sep(a) && is_sep(b)) || (windows && a.eq_ignore_ascii_case(&b));
    let (t, h) = (text.as_bytes(), home.as_bytes());
    let (mut out, mut kept, mut i) = (String::with_capacity(text.len()), 0, 0);
    // Only ASCII bytes match loosely, so a match starts and ends on a char boundary.
    while i + h.len() < t.len() {
        if is_sep(t[i + h.len()]) && t[i..i + h.len()].iter().zip(h).all(|(&a, &b)| same(a, b)) {
            out.push_str(&text[kept..i]);
            out.push('~');
            i += h.len();
            kept = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&text[kept..]);
    out
}

/// Log the adapter report once at `info`: at startup, once the window's adapter is known, and
/// when Retry GPU rebuilds the canvas.
pub fn log_adapter_report(app: &PhotocraftApp) {
    log::info!("{}", adapter_report_line(app));
}

/// English diagnostics for issue reports (Copy and the control API): [`diagnostics_report`].
pub fn system_info(app: &PhotocraftApp) -> Vec<String> {
    diagnostics_report(app)
}

/// Help › System Info's on-screen text: [`diagnostics_report_ui`].
pub fn system_info_ui(app: &PhotocraftApp) -> Vec<String> {
    diagnostics_report_ui(app)
}

/// The `help.systemInfo` result: the same facts as JSON, plus the report's parts as data.
pub fn system_info_json(app: &PhotocraftApp) -> serde_json::Value {
    let b = BudgetInputs::of(app);
    json!({
        "version": photocraft_engine::build_info::long_version(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "gpu": app.perf.gpu_info,
        "monitor": app.session.color().monitor_status(),
        "displays": app.session.color().display_statuses(),
        "lines": system_info(app),
        "diagnostics": {
            "budget": {
                "ramBytes": b.ram,
                "vramBytes": b.vram,
                "memoryUsageBytes": b.memory_usage,
                "gpuMemoryBytes": b.gpu_memory,
                "gpuBudgetBytes": b.gpu_budget,
                "canvasBudgetBytes": b.canvas_budget,
            },
            "renderPath": crate::render_path::inspect(app),
            "slowFrames": app.slow_frames,
        },
    })
}

/// Marks the Switched to CPU prompt, so [`answer`] knows its result.
struct GpuFallback;

/// The Switched to CPU prompt for `reason`. Escape keeps the CPU.
fn prompt(app: &PhotocraftApp, reason: &str) -> StandardPrompt {
    let mut prompt = StandardPrompt::custom(tl!("GPU acceleration could not continue. Your documents are unchanged.").to_string())
        .title(tl!("Switched to CPU rendering").to_string())
        .paragraph(tl!("PhotoCraft is using the CPU image compositor. The window may still use your graphics adapter.").to_string())
        .details(tl!("Details").to_string(), reason.to_owned())
        .button(PromptChoice::Proceed, tl!("Keep Using CPU").to_string())
        .escape(PromptChoice::Proceed)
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

/// A `PROMPTS` row: the answer of the Switched to CPU prompt. Keep Using CPU (and Escape) stores
/// the CPU mode; Retry GPU stores the GPU mode and rebuilds the canvas when the device allows. A
/// failed save reports the error and opens the prompt again, since the reason is still set.
pub fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if answer.take_tag::<GpuFallback>().is_none() {
        return false;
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
    log_adapter_report(app);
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
            // The report's newer parts are English in the copy and the API too.
            for part in ["System memory: ", "Memory Usage: ", "Render path: GPU", "Slow frames (over 50 ms): 0"] {
                assert!(english.iter().any(|line| line.starts_with(part)), "{part}: {english:?}");
            }
            assert!(result["info"]["diagnostics"]["budget"].is_object(), "{result}");
        });
    }

    fn en<T>(f: impl FnOnce() -> T) -> T {
        crate::i18n::with_language(crate::i18n::Lang::EN, f)
    }

    #[test]
    fn diagnostics_report_names_the_budget_inputs() {
        const G: u64 = 1 << 30;
        // An integrated GPU (#9010): no memory of its own, GPU Memory following Memory Usage.
        let shared =
            BudgetInputs { ram: Some(16 * G), vram: None, discrete: false, memory_usage: 8 * G, gpu_memory: 0, gpu_budget: 2 * G, canvas_budget: Some(4 * G) };
        assert_eq!(
            en(|| budget_lines(&shared)),
            [
                "System memory: 16.0G",
                "Graphics memory: not reported (shares system memory)",
                "Memory Usage: 8.0G",
                "GPU Memory: automatic (from Memory Usage)",
                "GPU memory budget: 2.0G",
                "Canvas texture budget: 4.0G",
            ]
        );
        // A discrete card names its memory in the adapter lines; a fixed GPU Memory; nothing
        // computed yet, and no GPU canvas.
        let card = BudgetInputs { ram: None, vram: Some(8 * G), discrete: true, memory_usage: 4 * G, gpu_memory: G, gpu_budget: 0, canvas_budget: None };
        assert_eq!(en(|| budget_lines(&card)), ["System memory: unknown (16 GB assumed)", "Memory Usage: 4.0G", "GPU Memory: 1.0G"]);
        // Preferences › Performance shows Memory Usage and GPU Memory as rows: not again.
        assert_eq!(en(|| budget_lines_beside_prefs(&card)), ["System memory: unknown (16 GB assumed)"]);
        // A discrete card the platform doesn't report (NVIDIA on Linux) doesn't share system
        // memory: its budgets are only taken from it.
        let unreported = BudgetInputs { vram: None, ..card };
        assert_eq!(en(|| budget_lines(&unreported))[1], "Graphics memory: not reported (budgeted from system memory)");
        // The app's report carries them, from the preferences and the computed budget.
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.perf.gpu_budget_mb = 512;
        let report = diagnostics_report(&app);
        let b = BudgetInputs::of(&app);
        assert_eq!(b.gpu_budget, 512 << 20);
        for line in en(|| budget_lines(&b)) {
            assert!(report.contains(&line), "{line}: {report:?}");
        }
        assert!(report.iter().any(|l| l == "GPU memory budget: 512.0M"), "{report:?}");
        let json = system_info_json(&app);
        assert_eq!(json["diagnostics"]["budget"]["gpuBudgetBytes"], 512u64 << 20);
        assert_eq!(json["diagnostics"]["budget"]["memoryUsageBytes"], b.memory_usage);
    }

    #[test]
    fn diagnostics_report_lists_other_adapters_and_why_picked() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let info = &mut app.perf.gpu_info;
        info.adapter = "Intel UHD".into();
        info.selected = "auto".into();
        info.adapters = vec!["NVIDIA RTX".into(), "Intel UHD".into(), "Microsoft Basic Render Driver".into()];
        let report = diagnostics_report(&app);
        assert!(report.iter().any(|l| l == "Why this adapter: the automatic choice"), "{report:?}");
        assert!(report.iter().any(|l| l == "Other graphics adapters: NVIDIA RTX, Microsoft Basic Render Driver"), "{report:?}");
        // Picked by Preferences › Performance › Graphics Adapter: the request names it.
        app.perf.gpu_info.requested_adapter = Some("intel uhd".into());
        assert!(diagnostics_report(&app).iter().any(|l| l == "Why this adapter: the Graphics Adapter preference (\"intel uhd\")"));
        // Picked by PHOTOCRAFT_GPU_ADAPTER for this launch: the override, not the preference.
        app.perf.gpu_info.requested_adapter_env = true;
        let report = diagnostics_report(&app);
        assert!(report.iter().any(|l| l == "Why this adapter: the PHOTOCRAFT_GPU_ADAPTER environment override (\"intel uhd\")"), "{report:?}");
        app.perf.gpu_info.requested_adapter_env = false;
        // A request this adapter doesn't match isn't the reason (a missed one is a fallback note);
        // the automatic choice within a chosen backend says so.
        app.perf.gpu_info.requested_adapter = Some("nvidia".into());
        app.perf.gpu_info.selected = "vulkan".into();
        assert!(diagnostics_report(&app).iter().any(|l| l == "Why this adapter: the automatic choice, vulkan only"));
        app.perf.gpu_info.requested_adapter = None;
        assert_eq!(serde_json::to_value(&app.perf.gpu_info).unwrap()["requestedAdapter"], serde_json::Value::Null);
        // A startup note explains the pick instead (gpu_startup's note lands in `fallback`).
        let note = "Intel graphics on Windows: using DirectX 12 (the Intel Vulkan driver is known to crash)";
        app.perf.gpu_info.fallback = Some(note.into());
        app.perf.gpu_info.selected = "dx12".into();
        let report = diagnostics_report(&app);
        assert!(report.contains(&format!("Fallback: {note}")), "{report:?}");
        assert!(report.iter().all(|l| !l.starts_with("Why this adapter")), "{report:?}");
        assert!(report.iter().any(|l| l == "Selected at launch: dx12"), "{report:?}");
        // A backend note beside a request the adapter matched (`WGPU_BACKEND` on Linux): both.
        let note = "WGPU_BACKEND=vulkan overrides the backend";
        app.perf.gpu_info.fallback = Some(note.into());
        app.perf.gpu_info.selected = "env".into();
        app.perf.gpu_info.requested_adapter = Some("intel".into());
        let report = diagnostics_report(&app);
        assert!(report.contains(&format!("Fallback: {note}")), "{report:?}");
        assert!(report.iter().any(|l| l == "Why this adapter: the Graphics Adapter preference (\"intel\")"), "{report:?}");
        app.perf.gpu_info.requested_adapter = None;
        // The only adapter: nothing else to pick.
        app.perf.gpu_info.adapters = vec!["Intel UHD".into()];
        assert!(diagnostics_report(&app).iter().any(|l| l == "Other graphics adapters: none"));
    }

    #[test]
    fn diagnostics_report_includes_fallback_history_and_slow_frames() {
        use crate::render_path::{CpuReason, Path, note};
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let blending = photocraft_gpu::Unsupported::named("Advanced Blending on ", "Layer 1", " (composited on the CPU)");
        note(&mut app, 7, Path::Cpu(CpuReason::Unsupported(blending)));
        note(&mut app, 7, Path::Gpu { full: true });
        let mut slow = crate::frame_stages::FrameStages::default();
        slow.refresh("full", 24_000_000, 80.0, 2.0);
        app.slow_frames.finish(slow, crate::gpu_canvas::now_ms(), false, None);
        let report = diagnostics_report(&app);
        let at = |p: &str| report.iter().position(|l| l.contains(p)).unwrap_or_else(|| panic!("{p}: {report:?}"));
        assert!(report.iter().any(|l| l == "Render path: GPU"), "{report:?}");
        assert!(report.iter().any(|l| l == "Render path changes: 2"), "{report:?}");
        // Newest first: back on the GPU, then why it left.
        assert!(at("document 7: back on the GPU") < at("document 7: CPU (unsupported: Advanced Blending on `…` (composited on the CPU))"));
        assert!(report.iter().any(|l| l == "Slow frames (over 50 ms): 1"), "{report:?}");
        assert!(at("slow frame: 82.0 ms on the cpu path") > at("Slow frames (over 50 ms): 1"));
        // A current reason names its kind and detail.
        note(&mut app, 0, Path::Cpu(CpuReason::ViewTransform));
        assert!(diagnostics_report(&app).iter().any(|l| l.starts_with("Render path: CPU (viewTransform: ")));
        let json = system_info_json(&app);
        assert_eq!(json["diagnostics"]["slowFrames"].as_array().map(Vec::len), Some(1));
        assert_eq!(json["diagnostics"]["renderPath"]["history"].as_array().map(Vec::len), Some(3));
    }

    #[test]
    fn copied_report_keeps_the_home_folder_and_document_names_out() {
        use crate::render_path::{CpuReason, Path, note};
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let Some(home) = home().filter(|h| h.trim_end_matches(['/', '\\']).len() > 1) else { return };
        let profile = format!("{}/Profiles/Mine.icc", home.trim_end_matches(['/', '\\']));
        // A display read before, then a re-read that fails on a profile in the home folder.
        let display =
            photocraft_engine::display_color::Display { id: 1, name: "Display".into(), frame: [0.0, 0.0, 800.0, 600.0], profile_name: None, icc: None };
        app.session.color_mut().set_displays(Ok(vec![display]));
        app.session.color_mut().set_displays(Err(format!("cannot read profile `{profile}`: not found")));
        app.run("file.new", json!({"width": 8, "height": 8, "name": "Jane_Smith_wedding_proofs.psd"})).unwrap();
        let doc = app.session.active().unwrap().doc.id.0;
        // The layer's name is the user's: a backtick and other punctuation in it must not let any
        // of it through.
        let layer = "Jane`s retouch, v2 (final)";
        let blending = photocraft_gpu::Unsupported::named("Advanced Blending on ", layer, " (composited on the CPU)");
        let on_screen_reason = format!("Advanced Blending on `{layer}` (composited on the CPU)");
        assert_eq!(blending.0, on_screen_reason);
        note(&mut app, doc, Path::Cpu(CpuReason::Unsupported(blending)));
        note(&mut app, doc, Path::Cpu(CpuReason::ViewTransform));
        let copied = diagnostics_report(&app).join("\n");
        assert!(copied.contains("cannot read profile `~/Profiles/Mine.icc`"), "{copied}");
        assert!(!copied.contains(&profile) && !copied.contains("Jane_Smith"), "{copied}");
        for part in ["Jane", "s retouch", "v2 (final)"] {
            assert!(!copied.contains(part), "{part}: {copied}");
        }
        assert!(copied.contains(&format!("document {doc}: CPU (viewTransform: ")), "{copied}");
        // A reason's quoted layer name is left out of the copy too.
        assert!(copied.contains(&format!("document {doc}: CPU (unsupported: Advanced Blending on `…` (composited on the CPU))")), "{copied}");
        // Help › System Info on screen still names the document and the layer.
        let on_screen = diagnostics_report_ui(&app);
        assert!(on_screen.iter().any(|l| l.contains("Jane_Smith_wedding_proofs.psd: CPU (")), "{on_screen:?}");
        assert!(on_screen.iter().any(|l| l.contains(&on_screen_reason)), "{on_screen:?}");
    }

    #[test]
    fn adapter_report_log_line_is_one_line() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.perf.gpu_info.adapter = "Test GPU".into();
        app.perf.gpu_info.driver = "Driver 1\nbuild 2".into();
        // English in every build; Czech too when the craft-i18n catalogs are embedded (`from_code` is None without them).
        let czech = crate::i18n::Lang::from_code("cs");
        for lang in std::iter::once(crate::i18n::Lang::EN).chain(czech) {
            crate::i18n::with_language(lang, || {
                let line = adapter_report_line(&app);
                assert!(!line.contains('\n') && !line.contains('\r'), "{line}");
                assert!(line.starts_with("adapter report: PhotoCraft "), "{line}");
                for part in ["Graphics adapter: Test GPU", "Driver: Driver 1 build 2", "System memory: ", "Memory Usage: "] {
                    assert!(line.contains(part), "{part}: {line}");
                }
                // The adapter part of the report, not the render path or the slow frames.
                assert!(!line.contains("Render path"), "{line}");
            });
        }
    }

    #[test]
    fn adapter_report_log_line_keeps_the_home_folder_out() {
        let reason = "cannot read profile `/home/ann/Profiles/Mine.icc`: not found; /home/annex/x.icc";
        assert_eq!(without_home(reason, Some("/home/ann/")), "cannot read profile `~/Profiles/Mine.icc`: not found; /home/annex/x.icc");
        assert_eq!(without_home(r"C:\Users\Ann\p.icc", Some(r"C:\Users\Ann")), r"~\p.icc");
        assert_eq!(without_home("cannot read profile `C:/Users/Ann/p.icc`", Some(r"C:\Users\Ann")), "cannot read profile `~/p.icc`");
        assert_eq!(without_home(r"c:\users\ann\p.icc; C:\Users\Annex\x.icc", Some(r"C:\Users\Ann")), r"~\p.icc; C:\Users\Annex\x.icc");
        assert_eq!(without_home("/home/Ann/p.icc", Some("/home/ann")), "/home/Ann/p.icc", "a Unix home stays case-sensitive");
        assert_eq!(without_home(reason, Some("/")), reason, "a root home redacts nothing");
        assert_eq!(without_home(reason, None), reason);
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
