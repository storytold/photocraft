//! Help › Performance Report…: times PhotoCraft on the user's own computer and gives them a file to
//! share.
//!
//! A run has two parts. The engine's workloads (`photocraft_engine::perf_report`) run on a worker
//! thread behind a progress card. Then the window itself is timed: a test document opens in a tab
//! and [`STEPS`] drive it frame by frame (zooming, painting, moving a layer…) through the same
//! paths as the user's hand, while [`record`] keeps every frame's stages. The tab closes again and
//! the tool, brush and document the user had come back.
//!
//! Nothing is sent. The report names no file, document or person (see the engine module), and the
//! user saves or copies it themselves.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::dialog::{BlockingOverlay, PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::display::{Progress, Shade, Text};
use craft::ui::runtime::overlay::CloseReason;
use craft::ui::style::TypeRole;
use photocraft_doc::{DocId, Document};
use photocraft_engine::paint::BrushSettings;
use photocraft_engine::perf_report::{self as engine, workloads};
use photocraft_engine::prefs::Preferences;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::frame_stages::FrameStages;
use crate::gpu_canvas::now_ms;
use crate::state::{Tool, ToolOptions};

pub const COMMAND: &str = "help.performanceReport";

/// The window test's document: a common camera photo's size.
const DOCUMENT: (u32, u32) = (6000, 4000);
/// Frames before each step that are not kept: the canvas settles on the new tool and view.
const SETTLE: usize = 8;
/// A step ends after this long even when frames are missing, so a slow computer still gets through.
const STEP_MS: f64 = 5000.0;

/// What a run measures; the tests take less.
#[derive(Clone, Copy, Debug)]
struct Plan {
    engine: workloads::Options,
    document: (u32, u32),
    /// Frames per window step.
    frames: usize,
    /// Whether to ask at the end what to do with the report. An automation client reads it with
    /// `{"status": true}` instead, which an open dialog would refuse.
    ask: bool,
}

impl Default for Plan {
    fn default() -> Self {
        Self { engine: workloads::Options::default(), document: DOCUMENT, frames: 60, ask: true }
    }
}

impl Plan {
    fn quick() -> Self {
        Self { engine: workloads::Options::quick(), document: (640, 480), frames: 6, ask: true }
    }
}

/// The report's state in the app.
#[derive(Default)]
pub(crate) struct PerfReport {
    phase: Phase,
    /// A cancelled run's worker, which still finishes the measurement it was in.
    stopping: Option<JoinHandle<Result<Measured, String>>>,
    /// The last finished report.
    report: Option<Value>,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Engine(Box<EngineRun>),
    Window(Box<WindowRun>),
}

/// What the worker thread hands back.
struct Measured {
    engine: Value,
    document: Document,
    layer: u64,
}

/// The worker's progress, shared with the card.
#[derive(Default)]
struct Shared {
    cancel: AtomicBool,
    /// Finished workloads, all of them, and the running one's name.
    at: Mutex<(usize, usize, String)>,
}

impl workloads::Watch for Shared {
    fn step(&self, done: usize, total: usize, name: &str) {
        *self.at.lock().unwrap_or_else(PoisonError::into_inner) = (done, total, name.to_owned());
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

struct EngineRun {
    plan: Plan,
    /// The report's sections from before the run, which the run itself would change.
    environment: Value,
    app: Value,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<Result<Measured, String>>>,
}

/// What the run borrowed from the user and gives back.
struct Borrowed {
    document: Option<DocId>,
    tool: Tool,
    brush_tool: Tool,
    tool_brushes: Vec<(Tool, BrushSettings)>,
    group_tools: Vec<Tool>,
    brush: BrushSettings,
    /// The presets the brush and the other tools' brushes were picked from.
    current_preset: Option<String>,
    current_preset_occurrence: usize,
    pending_preset_entry: Option<(Option<String>, usize)>,
    tool_presets: Vec<(String, String, usize)>,
    /// What `last_brush` compares to see an unsaved brush, and a new Brush to see its first use.
    brush_revs: (u64, u64),
    /// Switching tools and documents resets some of them.
    tool_options: ToolOptions,
    /// The chosen tool preset, which another tool deselects.
    tool_preset: Option<String>,
}

struct WindowRun {
    plan: Plan,
    environment: Value,
    app: Value,
    engine: Value,
    borrowed: Borrowed,
    target: Target,
    step: usize,
    /// Frames of this step so far, the settling ones included.
    frame: usize,
    /// When this step's first kept frame started.
    since: f64,
    /// The start of the frame before, for the time between frames.
    last_start: Option<f64>,
    /// The user pressed Esc.
    stop: bool,
    /// Why this step stopped early.
    error: Option<String>,
    kept: Vec<(FrameStages, Option<f64>)>,
    rows: Vec<Value>,
}

/// The test document as the steps see it.
#[derive(Clone, Debug)]
struct Target {
    document: DocId,
    layer: u64,
    size: (f64, f64),
    /// The zoom that shows the whole document, once the canvas placed it.
    fit: f32,
    brush: BrushSettings,
}

type Act = fn(&mut PhotocraftApp, &egui::Context, &Target, usize, usize) -> Result<(), String>;

/// One thing done over and over in the window. `act` runs at the start of each kept frame with its
/// number and the number of frames; `done` once, after the last.
struct Step {
    id: &'static str,
    name: &'static str,
    /// Runs before the settling frames.
    before: fn(&mut PhotocraftApp, &Target),
    act: Act,
    done: fn(&mut PhotocraftApp, &egui::Context) -> Result<(), String>,
}

fn nothing(_: &mut PhotocraftApp, _: &Target) {}

fn ended(_: &mut PhotocraftApp, _: &egui::Context) -> Result<(), String> {
    Ok(())
}

/// `ui.pointer` with one event, as the control channel would send it.
fn pointer(app: &mut PhotocraftApp, ctx: &egui::Context, kind: &str, at: (f64, f64)) -> Result<(), String> {
    let params = json!({"events": [{"kind": kind, "x": at.0, "y": at.1}]});
    let (request, _reply) = crate::control::ControlRequest::new("ui.pointer", params);
    match crate::control::handle(app, ctx, &request) {
        craft::automation::Reply::Done(reply) if reply.get("ok").and_then(Value::as_bool) == Some(false) => {
            Err(reply.get("error").and_then(Value::as_str).unwrap_or("the canvas took no input").to_owned())
        }
        _ => Ok(()),
    }
}

/// Drags along a wave across the document, one point per frame.
fn drag(app: &mut PhotocraftApp, ctx: &egui::Context, target: &Target, frame: usize, frames: usize) -> Result<(), String> {
    let t = frame as f64 / frames.max(1) as f64;
    let at = (target.size.0 * (0.2 + 0.6 * t), target.size.1 * (0.5 + 0.2 * (t * 12.0).sin()));
    pointer(app, ctx, if frame == 0 { "down" } else { "move" }, at)
}

fn release(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    pointer(app, ctx, "up", (0.0, 0.0))
}

fn take_brush(app: &mut PhotocraftApp, brush: BrushSettings) {
    crate::tool_memory::select(app, Tool::Brush);
    crate::paint_mouse::sync_tool_brush(app);
    *app.session.tools.brush = brush;
}

fn round_brush(app: &mut PhotocraftApp, size: f32) {
    take_brush(app, BrushSettings { size, hardness: 0.0, ..BrushSettings::default() });
}

/// The test document's view.
fn view<'a>(app: &'a mut PhotocraftApp, target: &Target) -> Result<&'a mut crate::state::View, String> {
    let index = app.session.documents().iter().position(|st| st.doc.id == target.document);
    index.and_then(|i| app.ui.views.get_mut(i)).ok_or_else(|| "the test document has no view".to_owned())
}

fn look(app: &mut PhotocraftApp, target: &Target, zoom: f32, center: (f64, f64)) -> Result<(), String> {
    let view = view(app, target)?;
    view.zoom = zoom;
    view.center = [center.0 as f32, center.1 as f32];
    Ok(())
}

fn whole(app: &mut PhotocraftApp, target: &Target) {
    let _ = look(app, target, target.fit, (target.size.0 / 2.0, target.size.1 / 2.0));
}

const STEPS: &[Step] = &[
    Step { id: "window.open", name: "Show a 24 megapixel document", before: nothing, act: |_, _, _, _, _| Ok(()), done: ended },
    Step { id: "window.redraw", name: "Redraw without a change", before: whole, act: |_, _, _, _, _| Ok(()), done: ended },
    Step {
        id: "window.zoom",
        name: "Zoom",
        before: whole,
        act: |app, _, target, frame, frames| {
            let t = frame as f32 / frames.max(1) as f32;
            look(app, target, target.fit + (1.0 - target.fit) * (t * std::f32::consts::PI).sin(), (target.size.0 / 2.0, target.size.1 / 2.0))
        },
        done: ended,
    },
    Step {
        id: "window.pan",
        name: "Move the view at 100%",
        before: nothing,
        act: |app, _, target, frame, frames| {
            let t = frame as f64 / frames.max(1) as f64;
            look(app, target, 1.0, (target.size.0 * (0.25 + 0.5 * t), target.size.1 * (0.25 + 0.5 * t)))
        },
        done: ended,
    },
    Step {
        id: "window.brushSmall",
        name: "Paint, soft 20 px brush",
        before: |app, target| {
            whole(app, target);
            round_brush(app, 20.0);
        },
        act: drag,
        done: release,
    },
    Step { id: "window.brushLarge", name: "Paint, soft 300 px brush", before: |app, _| round_brush(app, 300.0), act: drag, done: release },
    Step { id: "window.brushOwn", name: "Paint, your current brush", before: |app, target| take_brush(app, target.brush.clone()), act: drag, done: release },
    Step { id: "window.moveLayer", name: "Drag a layer", before: |app, _| crate::tool_memory::select(app, Tool::Move), act: drag, done: release },
    Step {
        id: "window.opacity",
        name: "Change a layer's opacity",
        before: nothing,
        act: |app, _, target, frame, _| app.run("layer.setProps", json!({"layer": target.layer, "opacity": 0.4 + 0.05 * (frame % 10) as f64})).map(|_| ()),
        done: ended,
    },
    Step {
        id: "window.tools",
        name: "Switch tools",
        before: nothing,
        act: |app, _, _, frame, _| {
            const TOOLS: [Tool; 4] = [Tool::Move, Tool::Brush, Tool::RectMarquee, Tool::Zoom];
            if let Some(tool) = TOOLS.get(frame % TOOLS.len()) {
                crate::tool_memory::select(app, *tool);
            }
            Ok(())
        },
        done: ended,
    },
];

/// Whether a run is on: the user's keys and the crash-recovery autosave wait for it.
pub(crate) fn busy(app: &PhotocraftApp) -> bool {
    !matches!(app.perf_report.phase, Phase::Idle)
}

/// Whether the window part runs, with its test document as the active one.
pub(crate) fn times_window(app: &PhotocraftApp) -> bool {
    matches!(app.perf_report.phase, Phase::Window(_))
}

/// Why a run can't start now.
fn refusal(app: &PhotocraftApp) -> Option<&'static str> {
    if busy(app) {
        return Some("A performance report is already running.");
    }
    if app.perf_report.stopping.as_ref().is_some_and(|worker| !worker.is_finished()) {
        return Some("The cancelled performance report is still stopping. Try again in a moment.");
    }
    if app.session.recording.target.is_some() {
        return Some("Stop recording the action first, then start the performance report.");
    }
    // Each of these ends when another document becomes active.
    let open_edit = app.canvas_tools.person_stroking()
        || app.live_stroke_busy()
        || app.ui.transform.is_some()
        || app.ui.text_edit.is_some()
        || app.ui.pen.is_some()
        || app.ui.cam_transform.is_some()
        || app.distort.puppet.is_some()
        || app.distort.perspective.is_some();
    (open_edit || !app.session.jobs().is_empty() || app.dialog_open())
        .then_some("Finish the current edit, dialog or background task first, then start the performance report.")
}

/// The command: without parameters it asks first. `{"start": true}` starts at once (`"quick": true`
/// for a short check), `{"cancel": true}` stops, `{"status": true}` answers how far it is and the
/// finished report.
pub(crate) fn invoke(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let set = |key: &str| params.get(key).and_then(Value::as_bool).unwrap_or(false);
    if set("status") {
        return Ok(json!({"running": busy(app), "report": app.perf_report.report}));
    }
    if set("cancel") {
        cancel(app);
        return Ok(json!({"running": busy(app)}));
    }
    if let Some(why) = refusal(app) {
        return Err(tl!(why).to_owned());
    }
    if set("start") {
        let plan = if set("quick") { Plan::quick() } else { Plan::default() };
        start(app, Plan { ask: false, ..plan })?;
        return Ok(json!({"running": true}));
    }
    let prompt = StandardPrompt::custom(
        tl!("PhotoCraft times a fixed set of operations on a test picture, first in the background and then in this window. This usually takes less than a minute, on a slow computer up to about three. Please leave the mouse and keyboard alone until it is done; Esc stops it.").to_owned(),
    )
    .title(tl!("Performance Report").to_owned())
    .paragraph(tl!("The report holds the measured times, your processor, memory, graphics card and system version, the settings you changed, your plug-ins, and the size and layer count of open documents.").to_owned())
    .paragraph(tl!("It holds no names, file paths or pictures, and nothing is sent. You save the report and decide whether to share it.").to_owned())
    .button(PromptChoice::Proceed, tl!("Start").to_owned())
    .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
    .tag(Ask::Start);
    let dialog = app.framework.dialogs.open(prompt);
    Ok(json!({"dialog": dialog.value().to_string()}))
}

/// Which of the two prompts an answer is for.
enum Ask {
    Start,
    Finished,
}

/// A `PROMPTS` row: Start, and what to do with a finished report.
pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<Ask>() else { return false };
    let result = match (ask, answer.choice) {
        (Ask::Start, PromptChoice::Proceed) => start(app, Plan::default()),
        (Ask::Finished, PromptChoice::Proceed) => save(app),
        (Ask::Finished, PromptChoice::Alternate) => {
            if let Some(text) = text(app) {
                ctx.copy_text(text);
                app.ui.status = tl!("Performance report copied").to_owned();
            }
            Ok(())
        }
        _ => Ok(()),
    };
    if let Err(e) = result {
        crate::notices::error(app, e);
    }
    true
}

fn text(app: &PhotocraftApp) -> Option<String> {
    app.perf_report.report.as_ref().and_then(|report| serde_json::to_string_pretty(report).ok())
}

fn save(app: &mut PhotocraftApp) -> Result<(), String> {
    let text = text(app).ok_or("there is no report")?;
    let picked = app.pick_save(engine::FILE_NAME, move |app, path| {
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, text.as_bytes())?;
        app.ui.status = tl!("Performance report saved").to_owned();
        Ok(Value::Null)
    });
    match picked {
        Err(e) if e != crate::file_dialog::CANCELLED => Err(e),
        _ => Ok(()),
    }
}

/// The app's part of the report, read before the run changes it: what draws the window, how the
/// frames were so far, and the brush in use.
fn describe(app: &PhotocraftApp) -> Value {
    let brush = match (serde_json::to_value(BrushSettings::default()), serde_json::to_value(&*app.session.tools.brush)) {
        (Ok(default), Ok(brush)) => Value::Object(engine::settings::changed(&default, &brush)),
        _ => Value::Null,
    };
    json!({
        "graphics": app.perf.gpu_info,
        "drawnBy": if app.gpu_active() { "gpu" } else { "cpu" },
        // Why the open document is drawn without the graphics card, as a fixed id.
        "cpuReason": app.session.active().and_then(|st| app.render_path.current(st.doc.id.0)).map(crate::render_path::CpuReason::kind),
        "gpuBudgetMb": app.perf.gpu_budget_mb,
        "pixelsPerPoint": app.ppp,
        "windowPoints": app.ctx.input(|i| i.viewport().inner_rect).map(|r| [r.width(), r.height()]),
        "monitorPoints": app.ctx.input(|i| i.viewport().monitor_size).map(|s| [s.x, s.y]),
        "tool": format!("{:?}", app.ui.tool),
        "changedBrushSettings": brush,
        "minutesRunning": (now_ms() / 60_000.0).round(),
        "averageUiMs": app.perf.ui_ms,
        "occasionalWorkMs": app.perf.spans,
        "slowFramesBefore": app.slow_frames,
    })
}

fn measure(plan: Plan, prefs: &Preferences, shared: &Shared) -> Result<Measured, String> {
    let engine = workloads::run(prefs, &plan.engine, shared).map_err(|e| e.to_string())?;
    let (mut document, layer) = workloads::window_document(prefs, plan.document.0, plan.document.1).map_err(|e| e.to_string())?;
    document.name = tl!("Performance Report").to_owned();
    Ok(Measured { engine, document, layer })
}

fn start(app: &mut PhotocraftApp, plan: Plan) -> Result<(), String> {
    if let Some(why) = refusal(app) {
        return Err(tl!(why).to_owned());
    }
    let shared = Arc::new(Shared::default());
    let environment = engine::environment(&app.session);
    let described = describe(app);
    let prefs = app.session.prefs().clone();
    let theirs = Arc::clone(&shared);
    let worker = std::thread::Builder::new()
        .name("performance-report".into())
        .spawn(move || measure(plan, &prefs, &theirs))
        .map_err(|e| format!("couldn't start the measurement: {e}"))?;
    app.perf_report.report = None;
    app.perf_report.phase = Phase::Engine(Box::new(EngineRun { plan, environment, app: described, shared, worker: Some(worker) }));
    app.ctx.request_repaint();
    Ok(())
}

/// Stops the run, gives back what it borrowed and keeps no report. Closing the app calls it too, so
/// neither the test document nor the test's tool and brush outlive the run.
pub(crate) fn cancel(app: &mut PhotocraftApp) {
    match std::mem::take(&mut app.perf_report.phase) {
        Phase::Idle => return,
        // The worker sees it before its next measurement and ends on its own.
        Phase::Engine(mut run) => {
            run.shared.cancel.store(true, Ordering::Relaxed);
            app.perf_report.stopping = run.worker.take();
        }
        Phase::Window(run) => give_back(app, *run),
    }
    app.ui.status = tl!("Performance report cancelled").to_owned();
}

/// Keeps the user's hand out of the window test, from the raw input hook: a move or a click would
/// change what is timed. Esc stops the run; it is read here since a tool that paints takes it
/// first. The steps' own input comes in after this hook.
pub(crate) fn hold_input(app: &mut PhotocraftApp, input: &mut egui::RawInput) {
    use egui::Event;
    let Phase::Window(run) = &mut app.perf_report.phase else { return };
    input.events.retain(|event| {
        run.stop |= matches!(event, Event::Key { key: egui::Key::Escape, pressed: true, .. });
        !matches!(
            event,
            Event::PointerMoved(_)
                | Event::MouseMoved(_)
                | Event::PointerButton { .. }
                | Event::MouseWheel { .. }
                | Event::Zoom(_)
                | Event::Touch { .. }
                | Event::Text(_)
                | Event::Copy
                | Event::Cut
                | Event::Paste(_)
                | Event::PasteImage(_)
                | Event::Key { pressed: true, .. }
        )
    });
}

/// Each frame, before the UI: takes the worker's result and drives the window's steps.
pub(crate) fn tick(app: &mut PhotocraftApp, ctx: &egui::Context) {
    match &mut app.perf_report.phase {
        Phase::Idle => {}
        Phase::Engine(run) => {
            if run.worker.as_ref().is_some_and(|w| !w.is_finished()) {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            let Phase::Engine(mut run) = std::mem::take(&mut app.perf_report.phase) else { return };
            let measured = run.worker.take().map(JoinHandle::join);
            match measured {
                Some(Ok(Ok(measured))) => open_window_test(app, *run, measured),
                Some(Ok(Err(e))) => crate::notices::error(app, e),
                Some(Err(_)) | None => crate::notices::error(app, tl!("The performance report stopped because of an internal error.").to_owned()),
            }
            ctx.request_repaint();
        }
        Phase::Window(run) => {
            let document = run.target.document;
            if run.stop || app.session.active().map(|st| st.doc.id) != Some(document) {
                cancel(app);
                return;
            }
            // Taken out while a step drives the app, which it holds.
            let Phase::Window(mut run) = std::mem::take(&mut app.perf_report.phase) else { return };
            drive(app, ctx, &mut run);
            app.perf_report.phase = Phase::Window(run);
            ctx.request_repaint();
        }
    }
}

/// The Tool Presets list's key in `presets_ui.selected`.
const TOOL_PRESETS: &str = "toolPresets";

fn open_window_test(app: &mut PhotocraftApp, run: EngineRun, measured: Measured) {
    let brush = (*app.session.tools.brush).clone();
    let borrowed = Borrowed {
        document: app.session.active().map(|st| st.doc.id),
        tool: app.ui.tool,
        brush_tool: app.ui.brush_tool,
        tool_brushes: app.ui.tool_brushes.clone(),
        group_tools: app.ui.group_tools.clone(),
        brush: brush.clone(),
        current_preset: app.session.tools.current_preset.clone(),
        current_preset_occurrence: app.session.tools.current_preset_occurrence,
        pending_preset_entry: app.session.tools.pending_preset_entry.clone(),
        tool_presets: app.session.tools.tool_presets.clone(),
        brush_revs: (app.session.tools.brush_rev, app.session.tools.brush_saved_rev),
        tool_options: (*app.ui.tool_options).clone(),
        tool_preset: app.ui.presets_ui.selected.get(TOOL_PRESETS).cloned(),
    };
    let size = measured.document.bounds();
    let index = app.session.add_document(measured.document, None);
    let Some(document) = app.session.documents().get(index).map(|st| st.doc.id) else { return };
    app.session.set_active(index);
    if let Err(e) = app.run("layer.select", json!({"layer": measured.layer})) {
        log::warn!("performance report: {e}");
    }
    let target = Target { document, layer: measured.layer, size: (f64::from(size.width()), f64::from(size.height())), fit: 0.25, brush };
    app.perf_report.phase = Phase::Window(Box::new(WindowRun {
        plan: run.plan,
        environment: run.environment,
        app: run.app,
        engine: measured.engine,
        borrowed,
        target,
        step: 0,
        frame: 0,
        since: now_ms(),
        last_start: None,
        stop: false,
        error: None,
        kept: Vec::new(),
        rows: Vec::new(),
    }));
}

/// The settling frames of step `step`: none for the first, which times the document's first frames.
fn settle(step: usize) -> usize {
    if step == 0 { 0 } else { SETTLE }
}

fn drive(app: &mut PhotocraftApp, ctx: &egui::Context, run: &mut WindowRun) {
    let Some(step) = STEPS.get(run.step) else { return };
    let settle = settle(run.step);
    if run.frame == 0 {
        // The canvas has placed the document by the end of the first step.
        if run.step == 1
            && let Ok(view) = view(app, &run.target)
        {
            run.target.fit = view.zoom;
        }
        (step.before)(app, &run.target);
        app.ui.status = format!("{} ({}/{}): {}. {}", tl!("Performance Report"), run.step + 1, STEPS.len(), tl!(step.name), tl!("Esc to cancel"));
        app.ui.status_error = false;
    }
    if run.frame == settle {
        run.since = now_ms();
    }
    if run.frame >= settle
        && run.error.is_none()
        && let Err(e) = (step.act)(app, ctx, &run.target, run.frame - settle, run.plan.frames)
    {
        run.error = Some(e);
    }
}

/// Takes a finished frame's stages, from `PhotocraftApp::finish_frame`.
pub(crate) fn record(app: &mut PhotocraftApp, ctx: &egui::Context, stages: &FrameStages) {
    let Phase::Window(run) = &mut app.perf_report.phase else { return };
    let between = run.last_start.replace(stages.t).map(|last| stages.t - last);
    let settle = settle(run.step);
    if run.frame >= settle {
        // The first kept frame's distance reaches back into the settling ones.
        run.kept.push((stages.clone(), between.filter(|_| run.frame > settle)));
    }
    run.frame += 1;
    let out_of_time = run.frame > settle && now_ms() - run.since > STEP_MS;
    if run.frame < settle + run.plan.frames && !out_of_time && run.error.is_none() {
        return;
    }
    let Phase::Window(mut run) = std::mem::take(&mut app.perf_report.phase) else { return };
    if let Some(step) = STEPS.get(run.step) {
        if let Err(e) = (step.done)(app, ctx) {
            run.error.get_or_insert(e);
        }
        run.rows.push(row(step, &std::mem::take(&mut run.kept), run.error.take()));
    }
    run.step += 1;
    run.frame = 0;
    if run.step < STEPS.len() {
        app.perf_report.phase = Phase::Window(run);
    } else {
        finish(app, *run);
    }
    ctx.request_repaint();
}

/// A step's row: the work per frame, the time between frames (what the user sees, the screen's
/// refresh included), and where the work went.
fn row(step: &Step, frames: &[(FrameStages, Option<f64>)], error: Option<String>) -> Value {
    let of = |stage: fn(&FrameStages) -> Option<f64>| engine::timing(&frames.iter().filter_map(|(f, _)| stage(f)).collect::<Vec<_>>());
    let short = |stage: fn(&FrameStages) -> Option<f64>| {
        let timing = of(stage);
        json!({"p50Ms": timing["p50Ms"], "maxMs": timing["maxMs"]})
    };
    let between: Vec<f64> = frames.iter().filter_map(|(_, between)| *between).collect();
    let mut row = json!({
        "id": step.id,
        "name": step.name,
        "time": of(|f| Some(f.frame_ms)),
        "betweenFrames": engine::timing(&between),
        "framesPerSecond": (!between.is_empty()).then(|| (between.len() as f64 * 1000.0 / between.iter().sum::<f64>().max(0.001)).round()),
        "stages": {
            "input": short(|f| Some(f.input_ms)),
            "command": short(|f| Some(f.command_ms)),
            "stroke": short(|f| Some(f.stroke_ms)),
            "damage": short(|f| Some(f.damage_ms)),
            "composite": short(|f| Some(f.composite_ms)),
            "upload": short(|f| Some(f.upload_ms)),
            "interface": short(|f| Some(f.ui_ms)),
            "present": short(|f| f.present_ms),
            "gpu": short(|f| f.gpu_ms),
        },
        "drawnByCpu": frames.iter().filter(|(f, _)| f.path == "cpu").count(),
    });
    if let Some(error) = error {
        row["error"] = json!(error);
    }
    row
}

/// Closes the test document and puts the user's document, tool and brushes back.
fn give_back(app: &mut PhotocraftApp, run: WindowRun) {
    // A stroke still held ends here, not in the user's document.
    app.live_stroke = None;
    app.session.clear_live_stroke();
    app.trail = None;
    let index_of = |app: &PhotocraftApp, id: DocId| app.session.documents().iter().position(|st| st.doc.id == id);
    if let Some(index) = index_of(app, run.target.document) {
        app.session.close_and_release(index);
    }
    if let Some(index) = run.borrowed.document.and_then(|id| index_of(app, id)) {
        app.session.set_active(index);
    }
    crate::tool_memory::select(app, run.borrowed.tool);
    app.ui.brush_tool = run.borrowed.brush_tool;
    app.ui.tool_brushes = run.borrowed.tool_brushes;
    app.ui.group_tools = run.borrowed.group_tools;
    let tools = &mut app.session.tools;
    *tools.brush = run.borrowed.brush;
    tools.current_preset = run.borrowed.current_preset;
    tools.current_preset_occurrence = run.borrowed.current_preset_occurrence;
    tools.pending_preset_entry = run.borrowed.pending_preset_entry;
    tools.tool_presets = run.borrowed.tool_presets;
    (tools.brush_rev, tools.brush_saved_rev) = run.borrowed.brush_revs;
    app.sync_views();
    // After the switch back to the user's document, which resets some too.
    *app.ui.tool_options = run.borrowed.tool_options;
    if let Some(name) = run.borrowed.tool_preset {
        app.ui.presets_ui.selected.insert(TOOL_PRESETS.into(), name);
    }
}

fn finish(app: &mut PhotocraftApp, mut run: WindowRun) {
    let window = json!({
        "width": run.plan.document.0,
        "height": run.plan.document.1,
        "path": app.perf.gpu_fallback,
        "rows": std::mem::take(&mut run.rows),
    });
    let environment = std::mem::take(&mut run.environment);
    let sections = vec![("application", std::mem::take(&mut run.app)), ("engine", std::mem::take(&mut run.engine)), ("window", window)];
    let ask = run.plan.ask;
    give_back(app, run);
    let report = engine::assemble(environment, sections);
    if ask {
        summary(app, &report);
    }
    app.ui.status = tl!("Performance report ready").to_owned();
    app.perf_report.report = Some(report);
}

/// Tells the slowest rows and asks what to do with the report.
fn summary(app: &mut PhotocraftApp, report: &Value) {
    let mut prompt = StandardPrompt::custom(
        tl!("The performance report is ready. The file is plain text, so you can read it before you share it, for example in a bug report.").to_owned(),
    )
    .title(tl!("Performance Report").to_owned())
    .button(PromptChoice::Proceed, tl!("Save…").to_owned())
    .button(PromptChoice::Alternate, tl!("Copy").to_owned())
    .button(PromptChoice::Cancel, tl!("Close").to_owned())
    .tag(Ask::Finished);
    for (heading, rows) in [(tl!("Slowest operations:"), "engine"), (tl!("Slowest in the window, per frame:"), "window")] {
        let listed: Vec<String> = engine::slowest(&report[rows]["rows"], 3).iter().map(|(name, ms)| format!("{} {ms:.0} ms", tl!(name))).collect();
        prompt = prompt.paragraph(format!("{heading} {}", listed.join(", ")));
    }
    app.framework.dialogs.open(prompt);
}

/// The card over the window while the worker measures.
pub(crate) fn overlay(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let Phase::Engine(run) = &app.perf_report.phase else { return };
    let (done, total, name) = run.shared.at.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let title = tl!("Performance Report").to_owned();
    let mut open = true;
    let out = BlockingOverlay::new(title.clone()).opened(Bind::bound(&mut open)).card(true).cancel(tl!("Cancel").to_owned()).show(ui, |ui, _| {
        Text::new(title.clone()).role(TypeRole::BodyStrong).show(ui);
        Text::new(if name.is_empty() { tl!("Working…").to_owned() } else { tl!(&name).to_owned() }).shade(Shade::Muted).show(ui);
        Progress::new(done as f32 / total.max(1) as f32).label(title.clone()).sizing(Sizing::FillWidth).show(ui);
        Text::new(tl!("Esc to cancel").to_owned()).shade(Shade::Faint).show(ui);
    });
    if matches!(out.closed, Some(CloseReason::Requested | CloseReason::Escape)) {
        cancel(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft::draw::ui::crop::CropFill;
    use egui_kittest::Harness;

    fn harness() -> Harness<'static, Box<PhotocraftApp>> {
        harness_with(std::sync::mpsc::channel().1)
    }

    fn harness_with(control: std::sync::mpsc::Receiver<crate::control::ControlRequest>) -> Harness<'static, Box<PhotocraftApp>> {
        let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |cc| {
            let theme = crate::theme::AppTheme::studio();
            PhotocraftApp::setup_context(&cc.egui_ctx, theme);
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default()).with_control(control);
            app.run("file.new", json!({"width": 200, "height": 160, "background": "white", "name": "SECRET"})).unwrap();
            // Both the tool in use and the one the run paints with have a preset.
            for tool in [Tool::Brush, Tool::Eraser] {
                crate::tool_memory::select(&mut app, tool);
                crate::paint_mouse::sync_tool_brush(&mut app);
                app.session.tools.brush.size = 77.0;
                app.session.tools.current_preset = app.session.tools.presets.first().map(|p| p.name.clone());
                app.session.tools.brush_changed();
            }
            app.ui.tool_options.crop.fill = CropFill::ContentAware;
            app
        });
        h.run_steps(5);
        h
    }

    /// Runs frames until `until`, at most two minutes.
    fn run_until(h: &mut Harness<'static, Box<PhotocraftApp>>, until: impl Fn(&PhotocraftApp) -> bool) {
        let start = std::time::Instant::now();
        while !until(h.state()) {
            assert!(start.elapsed().as_secs() < 120, "the run hangs");
            h.step();
        }
    }

    fn assert_given_back(app: &PhotocraftApp) {
        assert_eq!(app.session.documents().len(), 1, "the test document is closed");
        assert_eq!(app.session.active().unwrap().doc.name, "SECRET");
        assert!(!app.session.active().unwrap().is_dirty() || app.session.active().unwrap().revision <= 1, "the user's document is untouched");
        assert_eq!(app.ui.tool_options.crop.fill, CropFill::ContentAware);
        assert_eq!((app.ui.tool, app.session.tools.brush.size), (Tool::Eraser, 77.0));
        assert_eq!(app.session.tools.current_preset, app.session.tools.presets.first().map(|p| p.name.clone()));
    }

    fn settings(h: &Harness<'static, Box<PhotocraftApp>>) -> Value {
        serde_json::to_value(h.state().session.prefs()).unwrap()
    }

    #[test]
    fn a_run_reports_every_step_and_gives_the_users_work_back() {
        let mut h = harness();
        let before = settings(&h);
        let recent = h.state().ui.brush_picker_state.recent.clone();
        assert!(!recent.is_empty(), "the user's brush is in the recent row");
        h.state_mut().session.recording.target = Some((0, 0));
        assert!(start(h.state_mut(), Plan::quick()).is_err(), "the run's commands are no steps of the user's action");
        h.state_mut().session.recording.target = None;
        h.state_mut().ui.pen = Some(Default::default());
        assert!(start(h.state_mut(), Plan::quick()).is_err(), "another document would end the unfinished path");
        h.state_mut().ui.pen = None;
        start(h.state_mut(), Plan::quick()).unwrap();
        assert!(invoke(h.state_mut(), &json!({"start": true})).is_err(), "one run at a time");
        run_until(&mut h, |app| !busy(app));
        h.run_steps(3);
        assert_eq!(settings(&h), before, "no tool or brush of the run is remembered");
        let app = h.state();
        assert_given_back(app);
        assert_eq!(app.ui.brush_picker_state.recent, recent, "no brush of the run joins the recent row");
        let report = app.perf_report.report.as_ref().expect("a report");
        let rows = report["window"]["rows"].as_array().unwrap();
        assert_eq!(rows.len(), STEPS.len());
        for row in rows {
            assert!(row.get("error").is_none(), "{row}");
            assert!(row["time"]["samples"].as_u64() > Some(0), "{row}");
        }
        let stroke = rows.iter().find(|r| r["id"] == "window.brushLarge").unwrap();
        assert!(stroke["stages"]["stroke"]["maxMs"].as_f64() > Some(0.0), "the brush painted: {stroke}");
        assert_eq!(report["environment"]["openDocuments"][0]["width"], 200);
        assert!(!report.to_string().contains("SECRET"), "no document name");
        assert!(app.dialog_open(), "the user is asked what to do with it");
    }

    #[test]
    fn stopping_in_the_window_gives_the_users_work_back_without_a_report() {
        let mut h = harness();
        let before = settings(&h);
        start(h.state_mut(), Plan::quick()).unwrap();
        // In the middle of a stroke, which a click of the user's would not end.
        run_until(&mut h, |app| matches!(&app.perf_report.phase, Phase::Window(run) if STEPS[run.step].id == "window.brushLarge" && run.frame > SETTLE + 2));
        for pressed in [true, false] {
            let modifiers = egui::Modifiers::NONE;
            h.event(egui::Event::PointerButton { pos: egui::pos2(600.0, 400.0), button: egui::PointerButton::Primary, pressed, modifiers });
            h.step();
        }
        assert!(h.state().live_stroke.is_some(), "the stroke goes on");
        let key = |pressed| egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
        let events = vec![egui::Event::Copy, egui::Event::Cut, egui::Event::Paste("text".into()), key(false)];
        let mut input = egui::RawInput { events, ..Default::default() };
        let ctx = h.ctx.clone();
        eframe::App::raw_input_hook(&mut **h.state_mut(), &ctx, &mut input);
        assert_eq!(input.events, [key(false)], "no copy, cut or paste reaches the test document");
        h.key_press(egui::Key::Escape);
        run_until(&mut h, |app| !busy(app));
        h.run_steps(3);
        assert_eq!(settings(&h), before, "no tool or brush of the run is remembered");
        assert_given_back(h.state());
        assert!(h.state().perf_report.report.is_none());
    }

    #[test]
    fn automation_cannot_edit_the_test_document() {
        let (requests, control) = std::sync::mpsc::channel();
        let mut h = harness_with(control);
        start(h.state_mut(), Plan::quick()).unwrap();
        run_until(&mut h, times_window);
        let mut ask = |method: &str, params: Value| {
            let (request, reply) = crate::control::ControlRequest::new(method, params);
            requests.send(request).unwrap();
            h.step();
            reply.try_recv().expect("a reply in the same frame")
        };
        let refused = |reply: Value| reply["ok"] == false && reply["error"].to_string().contains("performance report");
        assert!(refused(ask("engine.execute", json!({"command": "layer.duplicate"}))));
        assert!(!refused(ask("engine.execute", json!({"command": "document.inspect"}))));
        assert!(!refused(ask("ui.menu.invoke", json!({"id": COMMAND, "params": {"cancel": true}}))));
        assert!(!busy(h.state()), "the client can stop the run");
    }

    #[test]
    fn a_cancelled_worker_ends_before_the_next_run() {
        let mut h = harness();
        let plan = Plan::quick();
        start(h.state_mut(), Plan { engine: workloads::Options { size: (2400, 1800), ..plan.engine }, ..plan }).unwrap();
        cancel(h.state_mut());
        assert!(!busy(h.state()));
        assert!(start(h.state_mut(), plan).is_err(), "two workers would time each other");
        run_until(&mut h, |app| refusal(app).is_none());
        start(h.state_mut(), plan).unwrap();
        cancel(h.state_mut());
    }

    /// Closing in the middle of a run remembers the same tool and brushes as closing without one, and
    /// asks nothing about the test document.
    #[test]
    fn closing_the_app_ends_the_run_first() {
        let closed = |run: bool, before: fn(&mut PhotocraftApp)| {
            let mut h = harness();
            if run {
                start(h.state_mut(), Plan::quick()).unwrap();
                run_until(
                    &mut h,
                    |app| matches!(&app.perf_report.phase, Phase::Window(run) if STEPS[run.step].id == "window.opacity" && run.frame > SETTLE + 2),
                );
            }
            let app = h.state_mut();
            before(app);
            eframe::App::on_exit(&mut **app);
            assert_given_back(app);
            settings(&h)
        };
        let usual = closed(false, |_| ());
        assert_eq!(closed(true, |_| ()), usual);
        let asked = closed(true, |app| {
            let decision = crate::discard_ui::close_decision(app);
            assert!(matches!(decision, craft::ui::shell::embed::CloseDecision::Close), "nothing of the user's is unsaved");
        });
        assert_eq!(asked, usual);
        // The window's graphics device was lost.
        let lost = closed(true, |app| crate::gpu_status::save_for_recovery(app).expect("nothing of the user's is unsaved"));
        assert_eq!(lost, usual);
    }
}
