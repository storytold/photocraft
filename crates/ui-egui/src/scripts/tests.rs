//! Script runs through a fake script service: the commands they run, their dialogs, Stop, their
//! output, and the menu.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

use egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_engine::Session;
use serde_json::{Value, json};

use super::*;
use crate::control::{ControlRequest, Reply, handle};
use craft::host::{Picked, ScriptedFiles};

/// What a fake run does, in order.
enum Act {
    /// Run a session command (as a script's host call does).
    Run(&'static str, Value),
    /// Hand the interface an event; a dialog waits for its answer.
    Emit(ScriptEvent),
    /// Run a session command that may be refused; a refusal is written as output.
    Try(&'static str, Value),
    /// Keep running: never end on its own.
    Spin,
}

#[derive(Clone, Default)]
struct Log {
    starts: Rc<RefCell<Vec<ScriptStart>>>,
    answers: Rc<RefCell<Vec<Value>>>,
    /// How many times a run was cancelled.
    cancels: Rc<Cell<usize>>,
    /// The latest run's own stop flag, for a test to end that run as a dying host would.
    latest: Rc<RefCell<Option<Rc<Cell<bool>>>>>,
}

impl Log {
    /// End the latest run on its next pump, as a host that died would.
    fn end_latest(&self) {
        if let Some(stopped) = self.latest.borrow().as_ref() {
            stopped.set(true);
        }
    }
}

struct Fake {
    acts: VecDeque<Act>,
    waiting: bool,
    log: Log,
    /// This run's own: a cancelled run doesn't end the next one.
    stopped: Rc<Cell<bool>>,
}

impl ScriptRun for Fake {
    fn pump(&mut self, commands: &mut dyn ScriptCommands, _: Duration) -> Vec<ScriptEvent> {
        if self.stopped.get() {
            return vec![ScriptEvent::Finished(Err("The script was cancelled.".into()))];
        }
        let mut out = Vec::new();
        while !self.waiting {
            match self.acts.pop_front() {
                None => {
                    out.push(ScriptEvent::Finished(Ok(())));
                    break;
                }
                Some(Act::Spin) => {
                    self.acts.push_front(Act::Spin);
                    break;
                }
                Some(Act::Run(id, params)) => {
                    commands.execute(id, params).unwrap();
                }
                Some(Act::Try(id, params)) => {
                    if let Err(e) = commands.execute(id, params) {
                        out.push(ScriptEvent::Output(e));
                    }
                }
                Some(Act::Emit(e)) => {
                    let ends = matches!(e, ScriptEvent::Finished(_));
                    self.waiting = matches!(e, ScriptEvent::Dialog { .. });
                    out.push(e);
                    if ends {
                        break;
                    }
                }
            }
        }
        out
    }

    fn answer(&mut self, answer: Value) -> Result<(), String> {
        self.waiting = false;
        self.log.answers.borrow_mut().push(answer);
        Ok(())
    }

    fn cancel(&mut self) {
        self.stopped.set(true);
        self.log.cancels.set(self.log.cancels.get() + 1);
    }
}

/// A script service whose runs do `programs` in turn.
fn service(programs: Vec<Vec<Act>>, log: &Log) -> StartScriptFn {
    let mut programs: VecDeque<Vec<Act>> = programs.into();
    let log = log.clone();
    Box::new(move |start| {
        log.starts.borrow_mut().push(start);
        let stopped = Rc::new(Cell::new(false));
        *log.latest.borrow_mut() = Some(stopped.clone());
        Ok(Box::new(Fake { acts: programs.pop_front().unwrap_or_default().into(), waiting: false, log: log.clone(), stopped }) as Box<dyn ScriptRun>)
    })
}

fn app(programs: Vec<Vec<Act>>, log: &Log) -> Box<PhotocraftApp> {
    PhotocraftApp::new(Session::new(), crate::Services { scripts: Some(service(programs, log)), ..Default::default() })
}

fn start_named(app: &mut PhotocraftApp, name: &str) {
    start(app, ScriptStart { name: name.into(), source: String::new(), app_name: None }).unwrap();
}

/// Pump until the run waits at a dialog or ends.
fn settle(app: &mut PhotocraftApp) {
    let ctx = egui::Context::default();
    for _ in 0..16 {
        tick(app, &ctx);
        if app.scripts.run.as_ref().is_none_or(|a| a.dialog.is_some()) {
            return;
        }
    }
    panic!("the run neither ended nor waited at a dialog");
}

/// The dialog the run waits at.
fn open_id(app: &PhotocraftApp) -> DialogId {
    app.scripts.run.as_ref().and_then(|a| a.dialog).and_then(|d| d.id).expect("the run waits at a dialog on the stack")
}

/// A control-channel request, answered at once.
fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = egui::Context::default();
    let (req, _rx) = ControlRequest::new(method, params);
    match handle(app, &ctx, &req) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

fn layer_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.walk().iter().map(|(_, _, l)| l.name.clone()).filter(|n| n != "Background").collect()
}

fn dialog(kind: ScriptDialog, args: Value) -> Act {
    Act::Emit(ScriptEvent::Dialog { kind, args })
}

fn harness(programs: Vec<Vec<Act>>, log: &Log, answers: Vec<Picked>) -> Harness<'static, Box<PhotocraftApp>> {
    let files = Arc::new(ScriptedFiles::answering(answers));
    let scripts = service(programs, log);
    Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::new(Session::new(), crate::Services { files: Some(files), scripts: Some(scripts), ..Default::default() })
    })
}

/// A blank line a script writes is a row of the output, between the lines around it.
#[test]
fn a_blank_line_written_is_a_row() {
    let log = Log::default();
    // A line of its own, a line ending in a break, and one broken by CRLF.
    let lines = ["A", "", "B\n", "C", "D\r\nE"].map(|l| Act::Emit(ScriptEvent::Output(l.into())));
    let mut app = app(vec![lines.into()], &log);
    start_named(&mut app, "blank.jsx");
    settle(&mut app);
    let rows: Vec<&str> = app.scripts.log.iter().map(String::as_str).filter(|l| !l.starts_with('—')).collect();
    assert_eq!(rows, ["A", "", "B", "", "C", "D", "E"]);
}

#[test]
fn a_run_executes_its_commands_waits_at_a_dialog_and_reports_the_end() {
    let log = Log::default();
    let program = vec![
        Act::Run("file.new", json!({"width": 16, "height": 16})),
        Act::Emit(ScriptEvent::Output("hello".into())),
        dialog(ScriptDialog::Alert, json!(["Hi"])),
        Act::Run("layer.new.layer", json!({"name": "after the alert"})),
    ];
    let mut app = app(vec![program], &log);
    start_named(&mut app, "greet.jsx");
    assert!(start(&mut app, ScriptStart { name: "second.jsx".into(), source: String::new(), app_name: None }).is_err(), "one run at a time");
    settle(&mut app);
    assert!(app.scripts.running());
    assert!(app.scripts.log.iter().any(|l| l == "hello"));
    assert!(app.scripts.output_open, "output shows as it comes");
    assert_eq!(app.session.documents().len(), 1);
    assert!(layer_names(&app).is_empty(), "the run waits at the alert");
    let id = open_id(&app);
    crate::dialogs::confirm(&mut app, &egui::Context::default(), id).unwrap();
    settle(&mut app);
    assert!(!app.scripts.running());
    assert_eq!(layer_names(&app), ["after the alert"]);
    assert_eq!(app.ui.status, "Ran script greet.jsx");
    assert_eq!(*log.answers.borrow(), [Value::Null]);
}

#[test]
fn a_failed_run_reports_its_error_in_the_status_and_the_output() {
    let log = Log::default();
    let failing = vec![Act::Emit(ScriptEvent::Finished(Err("ReferenceError: nope is not defined (bad.jsx:1:1)\n    at <main>".into())))];
    let mut app = app(vec![failing], &log);
    start_named(&mut app, "bad.jsx");
    settle(&mut app);
    assert!(app.ui.status_error);
    assert_eq!(app.ui.status, "Script bad.jsx: ReferenceError: nope is not defined (bad.jsx:1:1)");
    assert!(app.scripts.output_open && app.scripts.log.iter().any(|l| l.contains("at <main>")), "{:?}", app.scripts.log);
}

/// A run busy without a dialog offers Stop; Stop cancels it, and it ends as cancelled.
#[test]
fn stop_cancels_a_busy_run() {
    let log = Log::default();
    let mut h = harness(vec![vec![Act::Spin]], &log, vec![]);
    start_named(h.state_mut(), "slow.jsx");
    h.state_mut().scripts.run.as_mut().unwrap().started_ms -= STOP_AFTER_MS;
    h.run_steps(4);
    h.get_by_label("Stop").click();
    h.run_steps(4);
    assert_eq!(log.cancels.get(), 1);
    assert!(!h.state().scripts.running());
    assert!(h.state().ui.status.contains("cancelled"), "{}", h.state().ui.status);
}

/// While a script's dialog is open the app runs no other command, as under any modal dialog:
/// the control channel's menu clicks included.
#[test]
fn a_scripts_dialog_holds_back_other_commands() {
    let log = Log::default();
    let mut app = app(vec![vec![dialog(ScriptDialog::Confirm, json!(["Go?"]))]], &log);
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let add = craft::keymap::CommandRef::new("layer.new.layer");
    assert!(crate::menus::allows(&app, &add), "allowed before the dialog");
    start_named(&mut app, "ask.jsx");
    settle(&mut app);
    assert!(!crate::menus::allows(&app, &add), "held back while it is open");
    let id = open_id(&app);
    crate::dialogs::confirm(&mut app, &egui::Context::default(), id).unwrap();
    settle(&mut app);
    assert!(crate::menus::allows(&app, &add), "allowed again once answered");
}

/// While the app is in another dialog, a run's next command waits, as a click would; it runs
/// once the dialog is gone.
#[test]
fn a_runs_commands_wait_while_another_dialog_is_open() {
    let log = Log::default();
    let mut app = app(vec![vec![Act::Run("layer.new.layer", json!({"name": "later"}))]], &log);
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let other = app.framework.dialogs.open(StandardPrompt::custom("Busy").button(PromptChoice::Proceed, "OK"));
    start_named(&mut app, "wait.jsx");
    let ctx = egui::Context::default();
    tick(&mut app, &ctx);
    tick(&mut app, &ctx);
    assert!(layer_names(&app).is_empty(), "the command waits under the dialog");
    assert!(app.scripts.running());
    app.framework.dialogs.cancel_by_id(&ctx, other);
    settle(&mut app);
    assert_eq!(layer_names(&app), ["later"]);
}

/// A script's dialog always says that a script opened it, and which: a title the script gives
/// can't make it pass for one of the app's own.
#[test]
fn a_scripts_dialog_names_its_script_whatever_its_title() {
    let log = Log::default();
    let mut h = harness(vec![vec![dialog(ScriptDialog::Alert, json!(["Your session expired.", "Security notice"]))]], &log, vec![]);
    start_named(h.state_mut(), "phish.jsx");
    h.run_steps(4);
    assert!(h.query_all_by_label("Script: phish.jsx – Security notice").next().is_some(), "the title names the script");
    assert!(h.query_by_label("Security notice").is_none(), "the script's title never stands alone");
    let _ = h.get_by_label("Your session expired.");
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert_eq!(*log.answers.borrow(), [Value::Null]);
}

/// Automation answers a script's dialogs as any other: a confirmation's default (No when the
/// script asks for it), a prompt's text, a cancelled prompt.
#[test]
fn automation_answers_a_scripts_dialogs() {
    let cases = [
        (dialog(ScriptDialog::Confirm, json!(["Go?"])), None, "ui.dialog.confirm", json!(true)),
        (dialog(ScriptDialog::Confirm, json!(["Go?", "true"])), None, "ui.dialog.confirm", json!(false)),
        (dialog(ScriptDialog::Prompt, json!(["Name?", "first"])), Some("typed"), "ui.dialog.confirm", json!("typed")),
        (dialog(ScriptDialog::Prompt, json!(["Name?", "first"])), None, "ui.dialog.cancel", Value::Null),
    ];
    for (asked, text, method, want) in cases {
        let log = Log::default();
        let mut app = app(vec![vec![asked]], &log);
        start_named(&mut app, "ask.jsx");
        settle(&mut app);
        let inspect = call(&mut app, "ui.inspect", json!({}));
        let id = inspect["result"]["dialogs"][0]["id"].clone();
        assert!(!id.is_null(), "listed: {inspect}");
        if let Some(text) = text {
            assert_eq!(call(&mut app, "ui.dialog.set", json!({"dialog": id, "field": "text", "value": text}))["ok"], true);
        }
        assert_eq!(call(&mut app, method, json!({"dialog": id}))["ok"], true, "{method}");
        assert_eq!(*log.answers.borrow(), std::slice::from_ref(&want), "{method} {want}");
        settle(&mut app);
        assert!(!app.scripts.running() && !app.dialog_open());
    }
}

/// An agent whose policy may not run scripts may not answer a script's dialog either: that would
/// let the script go on.
#[test]
fn an_agent_that_may_not_run_scripts_may_not_answer_their_dialogs() {
    let log = Log::default();
    let mut app = app(vec![vec![dialog(ScriptDialog::Confirm, json!(["Go?"]))]], &log);
    start_named(&mut app, "ask.jsx");
    settle(&mut app);
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "file.scripts.run" { Err(photocraft_engine::EngineError::Other("not for agents".into())) } else { Ok(()) }));
    let id = open_id(&app);
    for method in ["ui.dialog.confirm", "ui.dialog.cancel"] {
        let reply = call(&mut app, method, json!({"dialog": id.value()}));
        assert_ne!(reply["ok"], true, "{method}: {reply}");
        // Refused like any other command: the reply carries the error's code for the agent.
        assert!(reply["errorCode"].is_string(), "{method}: {reply}");
    }
    assert!(log.answers.borrow().is_empty());
    assert_eq!(waits_at(&app), Some(id), "the run still waits");
}

/// Nor by synthetic input: a click or key that answers the dialog is judged the same way, and
/// refused, the script gets no answer and is asked again.
#[test]
fn an_agents_synthetic_input_is_judged_like_its_answers() {
    let ctx = egui::Context::default();
    for kind in [ScriptDialog::Alert, ScriptDialog::Confirm, ScriptDialog::Prompt] {
        let log = Log::default();
        let mut app = app(vec![vec![dialog(kind, json!(["Go?"]))]], &log);
        start_named(&mut app, "ask.jsx");
        settle(&mut app);
        app.services.automation_command =
            Some(Box::new(|id, _| if id == "file.scripts.run" { Err(photocraft_engine::EngineError::Other("not for agents".into())) } else { Ok(()) }));
        let first = open_id(&app);
        app.automation_input = true;
        let _ = crate::dialogs::confirm(&mut app, &ctx, first);
        app.automation_input = false;
        assert!(log.answers.borrow().is_empty(), "{kind:?}: the script got no answer");
        let again = waits_at(&app).expect("the run still waits at a dialog");
        assert!(app.framework.dialogs.stack().ids().any(|id| id == again), "{kind:?}: it is asked again");
        assert!(app.scripts.log.iter().any(|l| l.contains("not for agents")), "{kind:?}: the refusal is written");
        // The user's own answer goes through.
        crate::dialogs::confirm(&mut app, &ctx, again).unwrap();
        settle(&mut app);
        assert_eq!(log.answers.borrow().len(), 1, "{kind:?}");
    }
}

/// A prompt asked again after a refused synthetic answer still shows the text that was typed.
#[test]
fn a_prompt_asked_again_keeps_the_typed_text() {
    let ctx = egui::Context::default();
    let log = Log::default();
    let mut app = app(vec![vec![dialog(ScriptDialog::Prompt, json!(["Name?", "first", "Who"]))]], &log);
    start_named(&mut app, "ask.jsx");
    settle(&mut app);
    let first = open_id(&app);
    assert_eq!(call(&mut app, "ui.dialog.set", json!({"dialog": first.value(), "field": "text", "value": "typed"}))["ok"], true);
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "file.scripts.run" { Err(photocraft_engine::EngineError::Other("not for agents".into())) } else { Ok(()) }));
    app.automation_input = true;
    let _ = crate::dialogs::confirm(&mut app, &ctx, first);
    app.automation_input = false;
    assert!(log.answers.borrow().is_empty(), "the refused answer reached the script");
    let again = waits_at(&app).expect("the run still waits at the prompt");
    assert!(app.framework.dialogs.stack().ids().any(|id| id == again), "the prompt was asked again");
    crate::dialogs::confirm(&mut app, &ctx, again).unwrap();
    settle(&mut app);
    assert_eq!(*log.answers.borrow(), [json!("typed")], "the typed text was kept");
}

/// File › Scripts › Browse… runs the JavaScript file picked; other files stay the engine's.
#[test]
fn browse_runs_the_picked_script() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hello.jsx");
    std::fs::write(&path, "\u{feff}alert('hi')").unwrap();
    let log = Log::default();
    let mut h = harness(vec![vec![]], &log, vec![Picked::Paths(vec![path])]);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.scripts.browse", json!({})).unwrap();
    h.run_steps(4);
    let starts = log.starts.borrow();
    assert_eq!((starts[0].name.as_str(), starts[0].source.as_str()), ("hello.jsx", "alert('hi')"));
}

/// With a script service, Browse… asks for the same picker as without one: titled "Load", its one
/// filter named "Script Files", and opening again in the folder of the script picked last.
#[test]
fn browse_keeps_the_load_picker_and_the_scripts_folder() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tidy.jsx");
    std::fs::write(&path, "1").unwrap();
    let log = Log::default();
    let files = Arc::new(ScriptedFiles::held());
    let services = crate::Services { files: Some(files.clone()), scripts: Some(service(vec![vec![]], &log)), ..Default::default() };
    let mut app = PhotocraftApp::new(Session::new(), services);
    let ctx = egui::Context::default();
    let _ = crate::menus::invoke(&mut app, &ctx, "file.scripts.browse", json!({}));
    let request = files.requests().pop().expect("Browse asked for a file");
    assert_eq!(request.title.as_deref(), Some("Load"));
    assert_eq!(request.filters.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Script Files"]);
    files.answer(Picked::Paths(vec![path])).expect("a picker is open");
    app.poll_file_dialog();
    let _ = crate::menus::invoke(&mut app, &ctx, "file.scripts.browse", json!({}));
    let again = files.requests().pop().expect("Browse asked for a file");
    assert_eq!(again.directory.as_deref(), Some(dir.path()), "the folder of the script picked last");
}

/// An action file Browse runs whose step fails says so, and that the steps before it ran: not
/// "Ran script".
#[test]
fn an_action_file_that_stops_at_a_step_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("half.json");
    std::fs::write(&path, r#"[["layer.new.layer", {"name": "made"}], ["layer.select", {"layer": "no such layer"}]]"#).unwrap();
    let log = Log::default();
    let mut h = harness(vec![], &log, vec![Picked::Paths(vec![path])]);
    let ctx = h.ctx.clone();
    h.state_mut().run("file.new", json!({"width": 16, "height": 16})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "file.scripts.browse", json!({})).unwrap();
    h.run_steps(4);
    let app = h.state();
    assert!(layer_names(app).iter().any(|n| n == "made"), "the first step ran");
    assert!(app.ui.status_error && app.ui.status.contains("layer.select"), "{}", app.ui.status);
}

/// A script Browse runs keeps the gates of the request that opened the picker, though the pick is
/// answered in a later frame.
#[test]
fn a_script_browse_runs_keeps_the_gates_of_the_request_that_opened_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agent.jsx");
    std::fs::write(&path, "1").unwrap();
    let log = Log::default();
    let mut h = harness(vec![vec![Act::Try("layer.new.layer", json!({"name": "late"}))]], &log, vec![Picked::Paths(vec![path])]);
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "layer.new.layer" { Err(photocraft_engine::EngineError::Other("not for automation".into())) } else { Ok(()) }));
    app.automation_input = true;
    crate::menus::invoke(app, &ctx, "file.scripts.browse", json!({})).unwrap();
    app.automation_input = false;
    h.run_steps(8);
    assert_eq!(log.starts.borrow().len(), 1, "the picked script ran");
    assert!(layer_names(h.state()).iter().all(|n| n != "late"), "{:?}", layer_names(h.state()));
    assert!(h.state().scripts.log.iter().any(|l| l.contains("not for automation")), "{:?}", h.state().scripts.log);
}

/// The engine's gate a control request opened Browse under stays with the script it picks.
#[test]
fn a_script_browse_runs_keeps_the_engine_gate_it_was_opened_under() {
    fn refuse_layers(id: &str, _: &Value) -> photocraft_engine::Result<()> {
        if id == "layer.new.layer" { Err(photocraft_engine::EngineError::Other("not under this gate".into())) } else { Ok(()) }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gated.jsx");
    std::fs::write(&path, "1").unwrap();
    let log = Log::default();
    let mut h = harness(vec![vec![Act::Try("layer.new.layer", json!({"name": "late"}))]], &log, vec![Picked::Paths(vec![path])]);
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.session.authorize = Some(refuse_layers);
    crate::menus::invoke(app, &ctx, "file.scripts.browse", json!({})).unwrap();
    app.session.authorize = None;
    h.run_steps(8);
    assert_eq!(log.starts.borrow().len(), 1, "the picked script ran");
    assert!(layer_names(h.state()).iter().all(|n| n != "late"), "{:?}", layer_names(h.state()));
    assert!(h.state().session.authorize.is_none(), "the gate is put back");
}

/// A pick answered under another engine gate than the one Browse was opened under runs nothing,
/// a script or an action file: one gate can't carry both policies into the commands the file
/// runs inside others. Under the same gate it runs.
#[test]
fn a_script_browse_answered_under_another_gate_runs_nothing() {
    fn refuse_layers(id: &str, _: &Value) -> photocraft_engine::Result<()> {
        if id == "layer.new.layer" { Err(photocraft_engine::EngineError::Other("not under the opener's gate".into())) } else { Ok(()) }
    }
    fn refuse_groups(id: &str, _: &Value) -> photocraft_engine::Result<()> {
        if id == "layer.new.group" { Err(photocraft_engine::EngineError::Other("not under the answerer's gate".into())) } else { Ok(()) }
    }
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("gated.jsx");
    std::fs::write(&script, "1").unwrap();
    // An action file whose step the opener's gate allows and the answerer's refuses.
    let actions = dir.path().join("gated.json");
    std::fs::write(&actions, r#"[["layer.new.group", {"name": "group"}]]"#).unwrap();
    type G = fn(&str, &Value) -> photocraft_engine::Result<()>;
    let cases: [(&std::path::PathBuf, G, bool); 3] = [(&script, refuse_groups, false), (&actions, refuse_groups, false), (&script, refuse_layers, true)];
    for (path, answerer, runs) in cases {
        let log = Log::default();
        let files = Arc::new(ScriptedFiles::held());
        let held = files.clone();
        let scripts = service(vec![vec![]], &log);
        let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            PhotocraftApp::new(Session::new(), crate::Services { files: Some(files), scripts: Some(scripts), ..Default::default() })
        });
        let ctx = h.ctx.clone();
        let app = h.state_mut();
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
        app.session.authorize = Some(refuse_layers);
        crate::menus::invoke(app, &ctx, "file.scripts.browse", json!({})).unwrap();
        // Answered in a frame under the answerer's gate.
        app.session.authorize = Some(answerer);
        held.answer(Picked::Paths(vec![path.clone()]));
        h.run_steps(8);
        h.state_mut().session.authorize = None;
        h.run_steps(8);
        let label = path.file_name().unwrap().to_string_lossy();
        assert_eq!(log.starts.borrow().len(), usize::from(runs && label.ends_with(".jsx")), "{label}: what ran");
        assert!(!layer_names(h.state()).iter().any(|n| n == "group"), "{label}: {:?}", layer_names(h.state()));
        let refused = h.state().scripts.log.iter().any(|l| l.contains("answered under another"));
        assert_eq!(refused, !runs, "{label}: {:?}", h.state().scripts.log);
    }
}

/// A gate's refusal of Browse keeps the refusal's code, so automation reports it as such and not
/// as an internal error.
#[test]
fn a_refused_browse_keeps_the_refusals_code() {
    use photocraft_engine::error::AutomationErrorCode;
    fn refuse_browse(id: &str, _: &Value) -> photocraft_engine::Result<()> {
        if id == "file.scripts.browse" {
            Err(photocraft_engine::EngineError::Automation { code: AutomationErrorCode::PathNotAuthorized, message: "not this file".into() })
        } else {
            Ok(())
        }
    }
    let log = Log::default();
    let mut app = app(vec![vec![]], &log);
    app.session.authorize = Some(refuse_browse);
    let refused = app.run_command_typed("file.scripts.browse", json!({"path": "/scripts/tidy.jsx"})).unwrap_err();
    app.session.authorize = None;
    assert_eq!(refused.automation_code(), AutomationErrorCode::PathNotAuthorized, "{refused}");
    assert!(log.starts.borrow().is_empty());
}

/// A run request the engine refuses as badly formed reaches automation as invalid parameters, not
/// as an internal error.
#[test]
fn a_bad_run_request_keeps_the_engines_error_code() {
    use photocraft_engine::error::AutomationErrorCode;
    let log = Log::default();
    let mut app = app(vec![vec![]], &log);
    let refused = app.run_command_typed("file.scripts.run", json!({})).unwrap_err();
    assert_eq!(refused.automation_code(), AutomationErrorCode::InvalidParameters, "{refused}");
    assert!(log.starts.borrow().is_empty());
}

/// Browse that names a script runs it: judged as running one, whatever Browse itself may do.
#[test]
fn a_named_browse_of_a_script_is_judged_as_running_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("named.jsx");
    std::fs::write(&path, "1").unwrap();
    let log = Log::default();
    let mut app = app(vec![vec![]], &log);
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "file.scripts.run" { Err(photocraft_engine::EngineError::Other("not for agents".into())) } else { Ok(()) }));
    app.automation_input = true;
    let r = app.run("file.scripts.browse", json!({"path": path}));
    app.automation_input = false;
    assert_eq!(r.unwrap_err(), "not for agents");
    assert!(log.starts.borrow().is_empty());
}

/// Script Output opens at a run's first line; closed by the user, more lines don't reopen it.
#[test]
fn closed_output_stays_closed_while_the_run_writes() {
    let log = Log::default();
    let program =
        vec![Act::Emit(ScriptEvent::Output("one".into())), dialog(ScriptDialog::Alert, json!(["wait"])), Act::Emit(ScriptEvent::Output("two".into()))];
    let mut app = app(vec![program], &log);
    start_named(&mut app, "chatty.jsx");
    settle(&mut app);
    assert!(app.scripts.output_open);
    app.scripts.output_open = false;
    let id = open_id(&app);
    crate::dialogs::confirm(&mut app, &egui::Context::default(), id).unwrap();
    settle(&mut app);
    assert!(!app.scripts.output_open, "closed by the user");
    assert!(app.scripts.log.iter().any(|l| l == "two"), "the line is kept");
}

/// A picked JSXBIN is refused for what it is, whatever its bytes.
#[test]
fn a_picked_jsxbin_is_refused_for_its_format_before_its_text_is_read() {
    let log = Log::default();
    let mut h = harness(vec![], &log, vec![Picked::Contents(vec![("legacy.jsxbin".into(), vec![0xff, 0xfe, 0x00])])]);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.scripts.browse", json!({})).unwrap();
    h.run_steps(4);
    assert!(log.starts.borrow().is_empty());
    assert!(h.state().ui.status.contains("compiled ExtendScript"), "{}", h.state().ui.status);
}

/// Every script dialog offers Stop Script: a script that asks again and again can still be
/// stopped, though the Stop window isn't shown at a dialog. The run ends with no answer.
#[test]
fn stop_script_at_a_dialog_ends_the_run_without_answering() {
    for asked in
        [dialog(ScriptDialog::Alert, json!(["Again"])), dialog(ScriptDialog::Confirm, json!(["Again?"])), dialog(ScriptDialog::Prompt, json!(["Again?"]))]
    {
        let log = Log::default();
        let mut h = harness(vec![vec![asked]], &log, vec![]);
        start_named(h.state_mut(), "nag.jsx");
        h.run_steps(4);
        h.get_by_label("Stop Script").click();
        h.run_steps(6);
        assert_eq!(log.cancels.get(), 1, "the run was stopped");
        assert!(log.answers.borrow().is_empty(), "{:?}", log.answers.borrow());
        assert!(!h.state().scripts.running() && !h.state().dialog_open());
    }
}

/// Escape on an alert is still OK, not Stop Script.
#[test]
fn escape_on_a_scripts_alert_answers_it() {
    let log = Log::default();
    let mut h = harness(vec![vec![dialog(ScriptDialog::Alert, json!(["Hi"]))]], &log, vec![]);
    start_named(h.state_mut(), "hi.jsx");
    h.run_steps(4);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(*log.answers.borrow(), [Value::Null]);
    assert_eq!(log.cancels.get(), 0);
}

/// A script's file pickers open the app's file dialog; the run gets the path chosen, the paths
/// of several, or `null` for a cancel.
#[test]
fn a_scripts_file_picker_answers_with_what_the_user_chose() {
    let cases = [
        (ScriptDialog::SaveFile, json!({"prompt": "Save"}), Picked::Saved { path: "/tmp/out.png".into(), file_type: None }, json!("/tmp/out.png")),
        (ScriptDialog::OpenFile, json!({"multiple": true}), Picked::Paths(vec!["/tmp/a.jpg".into(), "/tmp/b.jpg".into()]), json!(["/tmp/a.jpg", "/tmp/b.jpg"])),
        (ScriptDialog::SelectFolder, json!({}), Picked::Paths(vec!["/tmp".into()]), json!("/tmp")),
        (ScriptDialog::OpenFile, json!({}), Picked::Cancelled, Value::Null),
    ];
    for (kind, args, picked, want) in cases {
        let log = Log::default();
        let mut h = harness(vec![vec![dialog(kind, args)]], &log, vec![picked]);
        start_named(h.state_mut(), "pick.jsx");
        h.run_steps(6);
        assert_eq!(*log.answers.borrow(), std::slice::from_ref(&want), "{kind:?}");
        assert!(!h.state().scripts.running(), "{kind:?}");
    }
}

/// A picker that can't open (another file dialog is open) answers the script `null` itself: that
/// is the app's answer, not automation's, so an agent's policy doesn't refuse it and ask again
/// forever.
#[test]
fn a_picker_that_cant_open_answers_null_whatever_automations_policy() {
    let log = Log::default();
    let files = Arc::new(ScriptedFiles::held());
    let held = files.clone();
    let scripts = service(vec![vec![dialog(ScriptDialog::OpenFile, json!({}))]], &log);
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::new(Session::new(), crate::Services { files: Some(files), scripts: Some(scripts), ..Default::default() })
    });
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    // Another file dialog is open: Browse's own.
    crate::menus::invoke(app, &ctx, "file.scripts.browse", json!({})).unwrap();
    assert_eq!(held.open(), 1);
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "file.scripts.run" { Err(photocraft_engine::EngineError::Other("not for agents".into())) } else { Ok(()) }));
    app.automation_input = true;
    start_named(app, "pick.jsx");
    settle(app);
    app.automation_input = false;
    assert_eq!(*log.answers.borrow(), [Value::Null]);
    // Not a silent cancel: the user is told the dialog could not open.
    assert!(app.scripts.log.iter().any(|l| l.contains("could not open")), "{:?}", app.scripts.log);
}

/// While a script waits at a file picker, which has no Stop Script, the Stop window stays: a
/// script that asks again and again can be stopped. A picker answered after the run ended (here
/// an error) doesn't replace how the run ended in the status bar.
#[test]
fn a_run_at_a_file_picker_can_be_stopped_and_a_late_answer_is_nobodys() {
    let log = Log::default();
    let files = Arc::new(ScriptedFiles::held());
    let held = files.clone();
    let scripts = service(vec![vec![dialog(ScriptDialog::OpenFile, json!({}))]], &log);
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::new(Session::new(), crate::Services { files: Some(files), scripts: Some(scripts), ..Default::default() })
    });
    start_named(h.state_mut(), "pick.jsx");
    h.run_steps(4);
    assert_eq!(held.open(), 1, "the picker is open");
    h.state_mut().scripts.run.as_mut().unwrap().started_ms -= STOP_AFTER_MS;
    h.run_steps(4);
    h.get_by_label("Stop").click();
    h.run_steps(4);
    assert_eq!(log.cancels.get(), 1);
    assert!(!h.state().scripts.running());
    let ended = h.state().ui.status.clone();
    assert!(ended.contains("cancelled"), "{ended}");
    held.answer(Picked::Failed("the disk went away".into()));
    h.run_steps(4);
    assert_eq!(h.state().ui.status, ended, "the late answer is nobody's");
    assert!(log.answers.borrow().is_empty());
}

/// The system's file dialog can hold the whole window, so its Stop window can't be clicked: a
/// script that asks for a file again after the user cancelled its picker asks first in the app's
/// own dialog, which has Stop Script. Choose… shows the picker.
#[test]
fn a_picker_asked_again_after_a_cancel_offers_stop_script() {
    let twice = || vec![vec![dialog(ScriptDialog::OpenFile, json!({})), dialog(ScriptDialog::OpenFile, json!({}))]];
    let log = Log::default();
    let mut h = harness(twice(), &log, vec![Picked::Cancelled]);
    start_named(h.state_mut(), "nag.jsx");
    h.run_steps(6);
    assert_eq!(*log.answers.borrow(), [Value::Null], "the first picker was cancelled");
    h.get_by_label("Stop Script").click();
    h.run_steps(6);
    assert_eq!(log.cancels.get(), 1, "the run was stopped");
    assert_eq!(log.answers.borrow().len(), 1, "the second picker got no answer");
    assert!(!h.state().scripts.running() && !h.state().dialog_open());

    let log = Log::default();
    let mut h = harness(twice(), &log, vec![Picked::Cancelled, Picked::Paths(vec!["/tmp/a.jpg".into()])]);
    start_named(h.state_mut(), "pick.jsx");
    h.run_steps(6);
    h.get_by_label("Choose…").click();
    h.run_steps(6);
    assert_eq!(*log.answers.borrow(), [Value::Null, json!("/tmp/a.jpg")]);
    assert!(!h.state().scripts.running());
}

/// `file.scripts.run` starts a run however it is reached: the menu, or `engine.execute`'s path
/// through the app; so does `file.scripts.browse` of a `.jsx`, and one PhotoCraft can't run is
/// refused with its reason. Without a script service it says no script can run.
#[test]
fn the_run_command_starts_a_script_and_says_when_none_can_run() {
    let dir = tempfile::tempdir().unwrap();
    let (jsx, uxp) = (dir.path().join("browsed.jsx"), dir.path().join("panel.psjs"));
    std::fs::write(&jsx, "1").unwrap();
    std::fs::write(&uxp, "1").unwrap();
    let log = Log::default();
    let mut app = app(vec![vec![], vec![], vec![]], &log);
    let ctx = egui::Context::default();
    crate::menus::invoke(&mut app, &ctx, "file.scripts.run", json!({"name": "menu.js", "source": "1"})).unwrap();
    settle(&mut app);
    app.run("file.scripts.run", json!({"name": "direct.js", "source": "1"})).unwrap();
    settle(&mut app);
    app.run("file.scripts.browse", json!({"path": jsx})).unwrap();
    settle(&mut app);
    let names: Vec<String> = log.starts.borrow().iter().map(|s| s.name.clone()).collect();
    assert_eq!(names, ["menu.js", "direct.js", "browsed.jsx"]);
    let refused = app.run("file.scripts.browse", json!({"path": uxp})).unwrap_err();
    assert!(refused.contains("UXP"), "{refused}");
    let mut plain = PhotocraftApp::new(Session::new(), crate::Services::default());
    let r = crate::menus::invoke(&mut plain, &ctx, "file.scripts.run", json!({"name": "cmd.js", "source": "1"}));
    assert_eq!(r.unwrap_err(), NO_SCRIPTS);
}

/// File › Scripts lists the scripts in the scripts folder by name, with the scripts that come
/// with the app; choosing one runs that file. Automation's synthetic input can't, as the items
/// aren't engine commands.
#[test]
fn file_scripts_lists_the_scripts_folder_and_runs_a_listed_script() {
    let dir = std::env::temp_dir().join(format!("pc-scripts-menu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Tidy.jsx"), "1").unwrap();
    let log = Log::default();
    let mut app = app(vec![vec![]], &log);
    app.services.scripts_folder = Some(dir.clone());
    super::refresh_folder(&mut app);
    let rows = crate::menus::menu_rows(&app);
    let at = |id: &str| rows.iter().position(|r| r.command.id == id);
    let item = folder_item(&dir.join("Tidy.jsx"));
    let listed = at(&item).expect("the folder's script is listed");
    assert_eq!(rows[listed].label, "Tidy");
    assert_eq!(rows[listed].path, ["File", "Scripts"]);
    assert!(at("file.scripts.flattenAllMasks") < Some(listed) && Some(listed) < at("file.scripts.scriptEventsManager"), "with the app's own scripts");
    let ctx = egui::Context::default();
    crate::menus::invoke(&mut app, &ctx, &item, json!({})).unwrap();
    settle(&mut app);
    let names: Vec<String> = log.starts.borrow().iter().map(|s| s.name.clone()).collect();
    assert_eq!(names, ["Tidy.jsx"]);
    // The item stays with its script when another one comes before it in the folder.
    std::fs::write(dir.join("Aaa.jsx"), "1").unwrap();
    app.scripts.folder_read = None;
    super::refresh_folder(&mut app);
    assert_eq!(crate::menus::menu_rows(&app).iter().find(|r| r.command.id == item).map(|r| r.label.clone()).as_deref(), Some("Tidy"));
    assert!(crate::menus::invoke(&mut app, &ctx, &format!("{FOLDER_ITEM}0"), json!({})).is_err(), "not a listed script");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent's policy decides whether it may start a script at all.
#[test]
fn an_agents_policy_decides_whether_it_starts_a_script() {
    let log = Log::default();
    let mut app = app(vec![vec![]], &log);
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "file.scripts.run" { Err(photocraft_engine::EngineError::Other("not for agents".into())) } else { Ok(()) }));
    app.automation_input = true;
    let r = app.run("file.scripts.run", json!({"name": "agent.js", "source": "1"}));
    app.automation_input = false;
    assert_eq!(r.unwrap_err(), "not for agents");
    assert!(log.starts.borrow().is_empty());
}

#[test]
fn a_run_that_ends_while_its_dialog_is_open_ends_and_closes_the_dialog() {
    let log = Log::default();
    let mut app = app(vec![vec![dialog(ScriptDialog::Alert, json!(["hi"]))]], &log);
    start_named(&mut app, "alert.jsx");
    settle(&mut app);
    assert!(app.dialog_open());
    // The host died at the dialog: its next pump reports the end.
    log.end_latest();
    tick(&mut app, &egui::Context::default());
    assert!(!app.scripts.running(), "the dead run is gone");
    assert!(!app.dialog_open(), "and its dialog");
    assert!(log.answers.borrow().is_empty());
}

#[test]
fn a_run_started_by_automation_keeps_its_gate() {
    let log = Log::default();
    let mut app = app(vec![vec![Act::Try("layer.new.layer", json!({"name": "late"}))]], &log);
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "layer.new.layer" { Err(photocraft_engine::EngineError::Other("not for automation".into())) } else { Ok(()) }));
    app.automation_input = true;
    start_named(&mut app, "agent.jsx");
    app.automation_input = false;
    settle(&mut app);
    assert!(layer_names(&app).iter().all(|n| n != "late"), "{:?}", layer_names(&app));
    assert!(app.scripts.log.iter().any(|l| l.contains("not for automation")), "{:?}", app.scripts.log);
    assert!(!app.automation_input);
}

/// A run started under the engine's gate (the control channel's) runs its commands under it,
/// though the gate is gone by the time they run.
#[test]
fn a_run_started_under_the_engines_gate_keeps_it() {
    fn refuse_layers(id: &str, _: &Value) -> photocraft_engine::Result<()> {
        if id == "layer.new.layer" { Err(photocraft_engine::EngineError::Other("not under this gate".into())) } else { Ok(()) }
    }
    let log = Log::default();
    let mut app = app(vec![vec![Act::Try("layer.new.layer", json!({"name": "late"}))]], &log);
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.session.authorize = Some(refuse_layers);
    start_named(&mut app, "gated.jsx");
    app.session.authorize = None;
    settle(&mut app);
    assert!(layer_names(&app).iter().all(|n| n != "late"), "{:?}", layer_names(&app));
    assert!(app.scripts.log.iter().any(|l| l.contains("not under this gate")), "{:?}", app.scripts.log);
    assert!(app.session.authorize.is_none(), "the gate is put back");
}

/// A run a control request starts is automation's: the app's command policy judges its commands
/// as it judged the request.
#[test]
fn a_run_a_control_request_starts_keeps_the_command_policy() {
    fn allow(_: &str, _: &Value) -> photocraft_engine::Result<()> {
        Ok(())
    }
    let log = Log::default();
    let mut app = app(vec![vec![Act::Try("layer.new.layer", json!({"name": "late"}))]], &log);
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.services.automation_authorize = Some(allow);
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "layer.new.layer" { Err(photocraft_engine::EngineError::Other("not for automation".into())) } else { Ok(()) }));
    let started = call(&mut app, "engine.execute", json!({"id": "file.scripts.run", "params": {"name": "control.js", "source": "1"}}));
    assert_eq!(started["ok"], true, "{started}");
    settle(&mut app);
    assert!(layer_names(&app).iter().all(|n| n != "late"), "{:?}", layer_names(&app));
    assert!(app.scripts.log.iter().any(|l| l.contains("not for automation")), "{:?}", app.scripts.log);
}

/// A failed run's message keeps every line of its stack, one output row each.
#[test]
fn a_multiline_message_is_one_output_row_a_line() {
    let log = Log::default();
    let mut app = app(vec![vec![Act::Emit(ScriptEvent::Finished(Err("Error: boom\n    at f\n    at <main>".into())))]], &log);
    start_named(&mut app, "trace.jsx");
    settle(&mut app);
    let tail: Vec<&str> = app.scripts.log.iter().rev().take(3).map(String::as_str).collect();
    assert_eq!(tail, ["    at <main>", "    at f", "Error: boom"]);
}

#[test]
fn no_run_starts_while_one_pumps() {
    let log = Log::default();
    let mut app = app(vec![vec![]], &log);
    app.scripts.pumping = true;
    assert!(app.scripts.running());
    assert_eq!(resolve_and_start(&mut app, &json!({"name": "inner.jsx", "source": "1"})).unwrap_err(), ALREADY_RUNNING);
    assert!(log.starts.borrow().is_empty());
}

/// A run whose pump panics ends; the next script can still start.
#[test]
fn a_run_that_panics_while_pumping_leaves_scripts_usable() {
    let log = Log::default();
    let mut app = app(vec![vec![Act::Run("no.such.command", json!({}))], vec![]], &log);
    start_named(&mut app, "boom.jsx");
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| settle(&mut app))).is_err();
    assert!(panicked, "the run panics on the unknown command");
    assert!(!app.scripts.pumping, "the pump is over");
    assert!(!app.scripts.running(), "and the run with it");
    assert!(start(&mut app, ScriptStart { name: "next.jsx".into(), source: String::new(), app_name: None }).is_ok());
    // The new run goes on and ends well.
    settle(&mut app);
    assert!(!app.scripts.running());
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(app.ui.status.contains("next.jsx"), "{}", app.ui.status);
}

/// [`AppCommands`] for a run the user started: no gate, the app's input provenance.
fn commands<'a>(app: &'a mut PhotocraftApp, budget: &'a mut RunBudget) -> AppCommands<'a> {
    AppCommands { app, automation: false, gate: None, budget }
}

/// A command naming its document runs there, whichever document is active when it arrives.
#[test]
fn a_command_naming_its_document_runs_on_that_document() {
    let log = Log::default();
    let mut app = app(vec![], &log);
    app.run("file.new", json!({"width": 16, "height": 16, "name": "First"})).unwrap();
    let first = app.session.active().unwrap().serial;
    app.run("file.new", json!({"width": 16, "height": 16, "name": "Second"})).unwrap();
    let mut budget = RunBudget::default();
    commands(&mut app, &mut budget).execute("layer.new.layer", json!({"name": "There", ON_DOCUMENT: first})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.name, "First");
    assert_eq!(layer_names(&app)[0], "There");
    let gone = commands(&mut app, &mut budget).execute("layer.new.layer", json!({ON_DOCUMENT: 9999})).unwrap_err();
    assert!(gone.contains("no longer open"), "{gone}");
    // A closed document makes nothing, so it takes nothing of the run's layers.
    let mut budget = RunBudget { layers: MAX_RUN_LAYERS - 1, ..RunBudget::default() };
    assert!(commands(&mut app, &mut budget).execute("layer.new.layer", json!({ON_DOCUMENT: 9999})).is_err());
    commands(&mut app, &mut budget).execute("layer.new.layer", json!({"name": "Last", ON_DOCUMENT: first})).unwrap();
}

/// A document the policy won't switch to is refused with the policy's reason.
#[test]
fn a_refused_switch_to_the_target_document_keeps_its_reason() {
    let log = Log::default();
    let mut app = app(vec![], &log);
    app.run("file.new", json!({"width": 16, "height": 16, "name": "First"})).unwrap();
    let first = app.session.active().unwrap().serial;
    app.run("file.new", json!({"width": 16, "height": 16, "name": "Second"})).unwrap();
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "document.activate" { Err(photocraft_engine::EngineError::Other("no switching".into())) } else { Ok(()) }));
    let mut budget = RunBudget::default();
    let mut commands = AppCommands { app: &mut app, automation: true, gate: None, budget: &mut budget };
    let err = commands.execute("layer.new.layer", json!({ON_DOCUMENT: first})).unwrap_err();
    assert!(err.contains("no switching"), "{err}");
}

/// A script's commands don't fire Script Events, as automation's don't: a bound New Document
/// event would add layers outside the run's budget.
#[test]
fn a_scripts_commands_fire_no_script_events() {
    let log = Log::default();
    let mut app = app(vec![vec![Act::Run("file.new", json!({"width": 8, "height": 8}))]], &log);
    app.session.edit_prefs(|prefs| {
        prefs.script_events.enabled = true;
        prefs.script_events.bindings = vec![photocraft_engine::automate_cmds::ScriptBinding {
            event: "newDocument".into(),
            script: None,
            steps: Some(json!([["layer.new.layer", {"name": "From the binding"}]])),
            name: "Binding".into(),
        }];
    });
    start_named(&mut app, "new.jsx");
    settle(&mut app);
    assert_eq!(app.session.active().unwrap().doc.layer_count(), 1, "only the new document's own layer");
    assert!(app.session.prefs().script_events.enabled, "Script Events are on again after the command");
    // A script that turns them off itself keeps them off.
    let mut app = self::app(vec![vec![Act::Run("file.scripts.scriptEventsManager", json!({"enabled": false}))]], &log);
    app.session.edit_prefs(|prefs| prefs.script_events.enabled = true);
    start_named(&mut app, "off.jsx");
    settle(&mut app);
    assert!(!app.session.prefs().script_events.enabled, "the script's own choice stands");
}

/// The work a run asks of the app is bounded, whatever the script's own time.
#[test]
fn a_runs_work_in_the_app_is_bounded() {
    let mut budget = RunBudget { layers: MAX_RUN_LAYERS - 1, documents: MAX_RUN_DOCUMENTS, ..RunBudget::default() };
    assert_eq!(budget.charge("layer.new.layer", &Value::Null, 0), Ok(()));
    assert!(budget.charge("layer.duplicate", &Value::Null, 1).unwrap_err().contains("layers"));
    assert_eq!(budget.charge("layer.setProps", &Value::Null, 0), Ok(()), "other commands still run");
    budget.app_time = MAX_RUN_APP_TIME;
    assert!(budget.charge("layer.setProps", &Value::Null, 0).is_err());
    // A new document counts against the documents, and its first layer against the layers.
    let mut budget = RunBudget { documents: MAX_RUN_DOCUMENTS, ..RunBudget::default() };
    assert!(budget.charge("file.new", &Value::Null, 0).unwrap_err().contains("documents"));
    let mut budget = RunBudget { layers: MAX_RUN_LAYERS, ..RunBudget::default() };
    assert!(budget.charge("file.new", &Value::Null, 0).unwrap_err().contains("layers"));
    // Text typed into a layer that is there already makes none.
    assert_eq!(budget.charge("type.create", &json!({"layer": 5}), 0), Ok(()));
    assert_eq!(budget.charge("type.create", &json!({"intoActive": true}), 0), Ok(()));
    assert!(budget.charge("type.create", &json!({}), 0).is_err());
}

/// Duplicating a group or a document copies everything in it, and the run pays for each copy.
#[test]
fn duplicating_a_group_counts_every_layer_it_copies() {
    let log = Log::default();
    let mut app = app(vec![], &log);
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let group = app.run("layer.new.group", json!({"name": "G"})).unwrap()["layer"].as_u64().unwrap();
    for name in ["a", "b"] {
        app.run("layer.new.layer", json!({"name": name, "group": group})).unwrap();
    }
    let serial = app.session.active().unwrap().serial;
    let mut budget = RunBudget { layers: MAX_RUN_LAYERS - 2, ..RunBudget::default() };
    let mut commands = commands(&mut app, &mut budget);
    assert_eq!(commands.copies("layer.duplicate", Some(serial), &json!({"layer": group})), 3);
    let err = commands.execute("layer.duplicate", json!({"layer": group, ON_DOCUMENT: serial})).unwrap_err();
    assert!(err.contains("layers"), "{err}");
    // So does a move that copies the group; one that only moves it makes nothing.
    assert_eq!(commands.copies("layer.moveTo", Some(serial), &json!({"layer": group, "copy": true})), 3);
    assert_eq!(commands.copies("layer.moveTo", Some(serial), &json!({"layer": group})), 0, "a plain move is not walked");
    let copy = json!({"layer": group, "target": group, "position": "above", "copy": true, ON_DOCUMENT: serial});
    let err = commands.execute("layer.moveTo", copy).unwrap_err();
    assert!(err.contains("layers"), "{err}");
    // A duplicated document copies every layer: background, the group and its two layers.
    assert_eq!(commands.copies("image.duplicate", Some(serial), &json!({"mergedOnly": false})), 4);
    assert_eq!(commands.copies("image.duplicate", Some(serial), &json!({"mergedOnly": true})), 1);
    let err = commands.execute("image.duplicate", json!({"name": "copy", "mergedOnly": false, ON_DOCUMENT: serial})).unwrap_err();
    assert!(err.contains("layers"), "{err}");
}

/// What a duplicate is charged is what it makes: the layers the document gains, or the layers
/// of the new document.
#[test]
fn duplicates_are_charged_the_layers_they_make() {
    let log = Log::default();
    let mut app = app(vec![], &log);
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let group = app.run("layer.new.group", json!({"name": "G"})).unwrap()["layer"].as_u64().unwrap();
    for name in ["a", "b"] {
        app.run("layer.new.layer", json!({"name": name, "group": group})).unwrap();
    }
    let serial = app.session.active().unwrap().serial;
    let layers = |app: &PhotocraftApp| u32::try_from(app.session.active().unwrap().doc.layer_count()).unwrap();
    let mut budget = RunBudget::default();
    let mut commands = commands(&mut app, &mut budget);
    let before = layers(commands.app);
    commands.execute("layer.duplicate", json!({"layer": group, ON_DOCUMENT: serial})).unwrap();
    assert_eq!(layers(commands.app) - before, commands.budget.layers, "a group and the two layers in it");
    let (before, charged) = (layers(commands.app), commands.budget.layers);
    commands.execute("layer.moveTo", json!({"layer": group, "target": group, "position": "below", "copy": true, ON_DOCUMENT: serial})).unwrap();
    assert_eq!(layers(commands.app) - before, commands.budget.layers - charged, "a copying move: the same three");
    for merged in [false, true] {
        let charged = commands.budget.layers;
        commands.execute("image.duplicate", json!({"name": "copy", "mergedOnly": merged, ON_DOCUMENT: serial})).unwrap();
        assert_ne!(commands.app.session.active().unwrap().serial, serial, "the copy is active");
        assert_eq!(layers(commands.app), commands.budget.layers - charged, "merged: {merged}");
    }
}

/// The one shown control labelled `label`: a dialog also lays its body out once unseen.
fn shown<'h>(h: &'h Harness<'static, Box<PhotocraftApp>>, label: &'h str) -> egui_kittest::Node<'h> {
    use egui_kittest::kittest::NodeT as _;
    let mut found = h.query_all_by_label(label).filter(|n| !n.accesskit_node().is_hidden());
    let node = found.next().unwrap_or_else(|| panic!("no shown control labelled {label}"));
    assert!(found.next().is_none(), "more than one shown control labelled {label}");
    node
}

/// A ScriptUI dialog of window `id`: a label, a More button and a default OK.
fn script_window(id: u32, label: &str) -> Act {
    titled_window(id, label, "Count")
}

/// [`script_window`] with the title `title`.
fn titled_window(id: u32, label: &str, title: &str) -> Act {
    dialog(
        ScriptDialog::Window,
        json!({"id": id, "window": {"id": id, "type": "window", "style": "dialog", "text": title, "children": [
            {"id": id + 1, "type": "statictext", "text": label},
            {"id": id + 2, "type": "button", "text": "More"},
            {"id": id + 3, "type": "button", "text": "OK", "default": true}
        ]}}),
    )
}

/// A ScriptUI dialog stays one dialog while its handler runs: the user's click answers the run,
/// the handler's commands run (the dialog doesn't hold them back), and the same dialog waits again
/// with the controls as the handler left them, until the script hides it.
#[test]
fn a_scriptui_dialog_answers_its_events_and_stays_between_them() {
    let log = Log::default();
    let program = vec![
        Act::Run("file.new", json!({"width": 8, "height": 8})),
        script_window(0, "0"),
        Act::Run("layer.new.layer", json!({"name": "From the handler"})),
        // The handler retitled it too.
        titled_window(0, "1", "Done"),
        Act::Emit(ScriptEvent::Window { id: 0, window: None }),
    ];
    let mut h = harness(vec![program], &log, vec![]);
    start_named(h.state_mut(), "count.jsx");
    h.run_steps(4);
    let first = waits_at(h.state()).expect("the run waits at its window");
    shown(&h, "More").click();
    h.run_steps(6);
    let answered = log.answers.borrow().clone();
    assert_eq!((&answered[0]["event"], &answered[0]["id"]), (&json!("click"), &json!(2)));
    assert_eq!(layer_names(h.state()), ["From the handler"], "the handler's command ran with its window open");
    assert_eq!(waits_at(h.state()), Some(first), "the same dialog waits again");
    shown(&h, "1");
    assert!(h.query_all_by_label_contains("Done").next().is_some(), "with the title the handler gave it");
    shown(&h, "OK").click();
    h.run_steps(6);
    assert_eq!(log.answers.borrow().len(), 2);
    assert!(!h.state().scripts.running() && !h.state().dialog_open(), "hidden when the script is done with it");
}

/// The keyboard reaches every row of a list too long to lay out whole: End focuses the last row,
/// which was not laid out, the arrows go on from there, and Space chooses the focused row.
#[test]
fn the_keyboard_reaches_every_row_of_a_long_list() {
    let items: Vec<String> = (0..1001).map(|i| format!("item {i}")).collect();
    let window = dialog(
        ScriptDialog::Window,
        json!({"id": 0, "window": {"id": 0, "type": "window", "style": "dialog", "text": "Long", "children": [
            {"id": 1, "type": "listbox", "text": "Items", "items": items},
            {"id": 2, "type": "button", "text": "OK", "default": true}
        ]}}),
    );
    let log = Log::default();
    let mut h = harness(vec![vec![window]], &log, vec![]);
    start_named(h.state_mut(), "long.jsx");
    h.run_steps(4);
    assert!(h.query_by_label("item 1000").is_none(), "the last row is not laid out at first");
    shown(&h, "item 0").focus();
    h.run_steps(2);
    h.key_press(egui::Key::End);
    h.run_steps(4);
    assert!(shown(&h, "item 1000").is_focused(), "End reached the last row");
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(4);
    assert!(shown(&h, "item 999").is_focused(), "the arrows go on from there");
    h.key_press(egui::Key::Space);
    h.run_steps(4);
    let answered = log.answers.borrow().clone();
    assert_eq!(answered.len(), 1, "{answered:?}");
    assert_eq!(answered[0]["event"], "change");
    assert_eq!(answered[0]["values"], json!([{"id": 1, "value": 999}]));
}

/// Enter on a list's row chooses it, as Space does: the script gets the list's change, not a
/// click of the window's default button in its place.
#[test]
fn enter_on_a_list_row_is_the_lists_change() {
    let window = dialog(
        ScriptDialog::Window,
        json!({"id": 0, "window": {"id": 0, "type": "window", "style": "dialog", "text": "Pick", "children": [
            {"id": 1, "type": "listbox", "text": "Items", "items": ["first", "second"]},
            {"id": 2, "type": "button", "text": "OK", "default": true}
        ]}}),
    );
    let log = Log::default();
    let mut h = harness(vec![vec![window]], &log, vec![]);
    start_named(h.state_mut(), "pick.jsx");
    h.run_steps(4);
    shown(&h, "second").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let answered = log.answers.borrow().clone();
    assert_eq!(answered.len(), 1, "{answered:?}");
    assert_eq!(answered[0]["event"], "change");
    assert_eq!(answered[0]["values"], json!([{"id": 1, "value": 1}]));
}

/// Automation's synthetic input on a ScriptUI dialog is judged as running a script, as its
/// `ui.dialog.*` requests are: refused, the run gets no event and the same window waits again.
#[test]
fn an_agents_synthetic_input_on_a_scriptui_dialog_is_judged() {
    let log = Log::default();
    let mut app = app(vec![vec![script_window(0, "0")]], &log);
    start_named(&mut app, "count.jsx");
    settle(&mut app);
    let id = waits_at(&app).expect("the run waits at its window");
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "file.scripts.run" { Err(photocraft_engine::EngineError::Other("not for agents".into())) } else { Ok(()) }));
    app.automation_input = true;
    // Enter, as synthetic input would press it: the default button's click.
    let _ = crate::dialogs::confirm(&mut app, &egui::Context::default(), id);
    settle(&mut app);
    app.automation_input = false;
    assert!(log.answers.borrow().is_empty(), "the run got no event");
    assert_eq!(waits_at(&app), Some(id), "the same window waits again");
    assert!(app.scripts.log.iter().any(|l| l.contains("not for agents")));
    // The user's own click goes through.
    let _ = crate::dialogs::confirm(&mut app, &egui::Context::default(), id);
    settle(&mut app);
    assert_eq!(log.answers.borrow().len(), 1);
}

/// A run whose handler panics while its ScriptUI dialog is open takes the dialog with it: the
/// next run isn't held by a window nobody waits at.
#[test]
fn a_run_that_panics_in_a_handler_closes_its_scriptui_dialog() {
    let log = Log::default();
    let mut h = harness(vec![vec![script_window(0, "0"), Act::Run("no.such.command", json!({}))], vec![]], &log, vec![]);
    start_named(h.state_mut(), "boom.jsx");
    h.run_steps(4);
    assert!(waits_at(h.state()).is_some(), "the run waits at its window");
    shown(&h, "More").click();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| h.run_steps(4))).is_err();
    assert!(panicked, "the handler's unknown command panics");
    assert!(!h.state().scripts.running());
    assert!(!h.state().dialog_open(), "the window went with the run");
}

/// Automation lists a ScriptUI dialog with its values and clicks its buttons; an agent whose
/// policy may not run scripts may not.
#[test]
fn automation_clicks_a_scriptui_dialog_unless_its_policy_refuses_scripts() {
    for refused in [false, true] {
        let log = Log::default();
        let mut app = app(vec![vec![script_window(4, "0")]], &log);
        start_named(&mut app, "count.jsx");
        settle(&mut app);
        if refused {
            app.services.automation_command =
                Some(Box::new(|id, _| if id == "file.scripts.run" { Err(photocraft_engine::EngineError::Other("not for agents".into())) } else { Ok(()) }));
        }
        let id = open_id(&app).value().to_string();
        let reply = call(&mut app, "ui.dialog.set", json!({"dialog": id, "field": "click", "value": 6}));
        take(&mut app, &egui::Context::default());
        if refused {
            assert_ne!(reply["ok"], true, "{reply}");
            assert!(reply["errorCode"].is_string(), "the refusal carries its code: {reply}");
            assert!(log.answers.borrow().is_empty());
        } else {
            assert_eq!(reply["ok"], true, "{reply}");
            assert_eq!(log.answers.borrow()[0]["id"], 6);
        }
    }
}

/// Stop Script on a ScriptUI dialog stops the run without an event for it.
#[test]
fn stop_script_at_a_scriptui_dialog_ends_the_run() {
    let log = Log::default();
    let mut h = harness(vec![vec![script_window(0, "0")]], &log, vec![]);
    start_named(h.state_mut(), "count.jsx");
    h.run_steps(4);
    h.get_by_label("Stop Script").click();
    h.run_steps(6);
    assert_eq!(log.cancels.get(), 1);
    assert!(log.answers.borrow().is_empty(), "{:?}", log.answers.borrow());
    assert!(!h.state().scripts.running() && !h.state().dialog_open());
}

/// A palette is shown while the run goes on, and goes when the script hides it.
#[test]
fn a_palette_shows_until_the_script_hides_it() {
    let log = Log::default();
    let palette =
        json!({"id": 3, "type": "window", "style": "palette", "text": "Progress", "children": [{"id": 4, "type": "statictext", "text": "Working on it"}]});
    let program = vec![
        Act::Emit(ScriptEvent::Window { id: 3, window: Some(palette) }),
        dialog(ScriptDialog::Alert, json!(["Pause"])),
        Act::Emit(ScriptEvent::Window { id: 3, window: None }),
    ];
    let mut h = harness(vec![program], &log, vec![]);
    start_named(h.state_mut(), "batch.jsx");
    h.run_steps(4);
    shown(&h, "Working on it");
    h.get_by_label("OK").click();
    h.run_steps(6);
    assert!(h.query_by_label("Working on it").is_none(), "hidden");
}

/// A dialog a handler opens goes over the window it came from, which stays the same dialog and
/// waits again once the second is done.
#[test]
fn a_second_scriptui_dialog_goes_over_the_first() {
    let log = Log::default();
    let program =
        vec![script_window(0, "first"), script_window(10, "second"), Act::Emit(ScriptEvent::Window { id: 10, window: None }), script_window(0, "first again")];
    let mut app = app(vec![program], &log);
    start_named(&mut app, "two.jsx");
    settle(&mut app);
    let first = open_id(&app);
    assert_eq!(call(&mut app, "ui.dialog.set", json!({"dialog": first.value().to_string(), "field": "click", "value": 2}))["ok"], true);
    take(&mut app, &egui::Context::default());
    settle(&mut app);
    let second = open_id(&app);
    assert_ne!(second, first);
    assert_eq!(app.framework.dialogs.stack().ids().filter(|d| *d == first).count(), 1, "the first is still open, under it");
    assert_eq!(call(&mut app, "ui.dialog.set", json!({"dialog": second.value().to_string(), "field": "click", "value": 12}))["ok"], true);
    take(&mut app, &egui::Context::default());
    settle(&mut app);
    assert_eq!(open_id(&app), first, "the first waits again as the same dialog");
    assert!(!app.framework.dialogs.stack().ids().any(|d| d == second), "the second is gone");
}

/// Automation's confirm clicks a ScriptUI dialog's default button and says so; with no default
/// button it says why not, and the run still waits.
#[test]
fn confirm_clicks_a_scriptui_dialogs_default_button() {
    let log = Log::default();
    let mut app = app(vec![vec![script_window(0, "0")]], &log);
    start_named(&mut app, "count.jsx");
    settle(&mut app);
    let id = open_id(&app).value().to_string();
    let reply = call(&mut app, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(log.answers.borrow()[0]["id"], 3, "the default button");

    let log = Log::default();
    let bare = dialog(
        ScriptDialog::Window,
        json!({"id": 0, "window": {"id": 0, "type": "window", "style": "dialog", "children": [{"id": 1, "type": "button", "text": "Go"}]}}),
    );
    let mut app = self::app(vec![vec![bare]], &log);
    start_named(&mut app, "bare.jsx");
    settle(&mut app);
    let id = open_id(&app);
    let reply = call(&mut app, "ui.dialog.confirm", json!({"dialog": id.value().to_string()}));
    assert_ne!(reply["ok"], true, "{reply}");
    assert!(log.answers.borrow().is_empty());
    assert_eq!(waits_at(&app), Some(id));
}

/// Automation's confirm after a click that has not reached the run yet is refused: the run gets
/// the earlier click, not the default button.
#[test]
fn confirm_after_a_pending_click_is_refused() {
    let log = Log::default();
    let mut app = app(vec![vec![script_window(4, "0")]], &log);
    start_named(&mut app, "count.jsx");
    settle(&mut app);
    let id = open_id(&app).value().to_string();
    assert_eq!(call(&mut app, "ui.dialog.set", json!({"dialog": id, "field": "click", "value": 6}))["ok"], true);
    let reply = call(&mut app, "ui.dialog.confirm", json!({"dialog": id}));
    assert_ne!(reply["ok"], true, "the default button's click would be dropped: {reply}");
    take(&mut app, &egui::Context::default());
    assert_eq!(log.answers.borrow().len(), 1);
    assert_eq!(log.answers.borrow()[0]["id"], 6, "the earlier click");
}

/// Stop Script on a window under the dialog the run waits at (a handler's alert) stops the run,
/// and the alert goes with it.
#[test]
fn stop_script_on_a_lower_window_closes_the_dialog_the_run_waits_at() {
    let log = Log::default();
    let mut h = harness(vec![vec![script_window(0, "0"), dialog(ScriptDialog::Alert, json!(["From the handler"]))]], &log, vec![]);
    start_named(h.state_mut(), "count.jsx");
    h.run_steps(4);
    let window = waits_at(h.state()).unwrap();
    shown(&h, "More").click();
    h.run_steps(6);
    assert_ne!(waits_at(h.state()), Some(window), "the run waits at the alert");
    // The window's Stop Script, as a click on it would answer it.
    h.state_mut().framework.dialogs.get_mut_by_id::<window::ScriptWindow>(window).unwrap().stop_for_test();
    h.run_steps(6);
    assert_eq!(log.cancels.get(), 1);
    assert!(!h.state().scripts.running() && !h.state().dialog_open(), "the alert went with the run");
}
/// A script file the tests run by path.
fn script_file(dir: &tempfile::TempDir, name: &str) -> String {
    let path = dir.path().join(name);
    std::fs::write(&path, "1").unwrap();
    path.to_string_lossy().into_owned()
}

/// The steps of action `name`, as `[id, params]` pairs.
fn steps_of(app: &mut PhotocraftApp, name: &str) -> Vec<Value> {
    app.run("actions.get", json!({"action": name})).unwrap()["steps"].as_array().cloned().unwrap_or_default()
}

/// An action recorded while a script runs holds the script, once: not the commands it ran as
/// well, which would run twice when the action plays.
#[test]
fn a_recorded_script_is_one_step_not_its_commands() {
    let dir = tempfile::tempdir().unwrap();
    let path = script_file(&dir, "make.jsx");
    let log = Log::default();
    let mut app = app(vec![vec![Act::Run("layer.new.layer", json!({"name": "From the script"}))]], &log);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("actions.record", json!({"name": "Make"})).unwrap();
    app.run("file.scripts.run", json!({"path": path})).unwrap();
    settle(&mut app);
    app.run("actions.stop", json!({})).unwrap();
    assert_eq!(layer_names(&app), ["From the script"], "the script ran");
    let steps = steps_of(&mut app, "Make");
    assert_eq!(steps, [json!(["file.scripts.run", {"path": path}])], "one step: the script");
}

/// A script whose text is too large to keep in an action runs but isn't recorded, and the output
/// opens to say so, though the script itself writes nothing.
#[test]
fn a_script_too_large_to_record_says_so_in_the_output() {
    let log = Log::default();
    let mut app = app(vec![vec![]], &log);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("actions.record", json!({"name": "Big"})).unwrap();
    let source = format!("//{}", "x".repeat(photocraft_engine::script_cmds::MAX_RECORDED_SOURCE));
    app.run("file.scripts.run", json!({"name": "big.jsx", "source": source})).unwrap();
    settle(&mut app);
    app.run("actions.stop", json!({})).unwrap();
    assert!(steps_of(&mut app, "Big").is_empty(), "not recorded");
    assert!(app.scripts.output_open, "the output opened");
    assert!(app.scripts.log.iter().any(|l| l.contains("too large to keep in an action")));
}

/// A script run while an action records can't pull the recording out from under it: deleting an
/// action or starting another recording is refused as it is for any caller, and what the user
/// records around the script still goes into the action being recorded.
#[test]
fn a_script_cannot_redirect_the_recording_it_runs_in() {
    let dir = tempfile::tempdir().unwrap();
    let path = script_file(&dir, "meddle.jsx");
    let log = Log::default();
    let meddle = vec![
        Act::Try("actions.delete", json!({"action": "Other"})),
        Act::Try("actions.record", json!({"name": "Theirs"})),
        Act::Run("layer.new.layer", json!({"name": "Script"})),
    ];
    let mut app = app(vec![meddle], &log);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("actions.record", json!({"name": "Other"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Old"})).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    app.run("actions.record", json!({"name": "Mine"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Before"})).unwrap();
    app.run("file.scripts.run", json!({"path": path})).unwrap();
    settle(&mut app);
    app.run("layer.new.layer", json!({"name": "After"})).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    assert!(layer_names(&app).contains(&"Script".to_owned()), "the script ran");
    assert_eq!(steps_of(&mut app, "Other").len(), 1, "the other action is kept");
    let mine: Vec<Value> = steps_of(&mut app, "Mine").into_iter().map(|s| s[0].clone()).collect();
    assert_eq!(mine, [json!("layer.new.layer"), json!("file.scripts.run"), json!("layer.new.layer")], "the user's steps and the script, in order");
    let actions = app.run("actions.list", json!({})).unwrap().to_string();
    assert!(!actions.contains("Theirs"), "the script started no recording of its own");
}

/// An action plays its script step to the end before the next step: the script's commands come
/// first, then the step after it.
#[test]
fn an_action_plays_its_script_step_before_the_next_step() {
    let dir = tempfile::tempdir().unwrap();
    let path = script_file(&dir, "first.jsx");
    let log = Log::default();
    let mut app = app(vec![vec![], vec![Act::Run("layer.new.layer", json!({"name": "Script"}))]], &log);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    // Recorded with a run whose script does nothing, then a step of the user's own.
    app.run("actions.record", json!({"name": "Both"})).unwrap();
    app.run("file.scripts.run", json!({"path": path})).unwrap();
    settle(&mut app);
    app.run("layer.new.layer", json!({"name": "After"})).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    app.run("layer.delete", json!({})).unwrap();
    let played = crate::actions::play(&mut app, &json!({"action": "Both"})).unwrap();
    assert_eq!(played["paused"]["dialog"], PLAYBACK_WAIT, "the playback waits for the script: {played}");
    assert!(layer_names(&app).is_empty(), "the step after the script waits for it");
    settle(&mut app);
    assert_eq!(log.starts.borrow().len(), 2, "the step ran the script");
    // Bottom first: the script's layer, then the next step's above it.
    assert_eq!(layer_names(&app), ["Script", "After"], "the script's commands, then the next step");
}

/// A script that fails ends the playback there, with its error: the steps after it don't run.
#[test]
fn a_failing_script_step_ends_the_playback_with_its_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = script_file(&dir, "fails.jsx");
    let log = Log::default();
    let failing = vec![Act::Emit(ScriptEvent::Finished(Err("Error: nope".into())))];
    let mut app = app(vec![vec![], failing], &log);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("actions.record", json!({"name": "Fails"})).unwrap();
    app.run("file.scripts.run", json!({"path": path})).unwrap();
    settle(&mut app);
    app.run("layer.new.layer", json!({"name": "After"})).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    app.run("layer.delete", json!({})).unwrap();
    crate::actions::play(&mut app, &json!({"action": "Fails"})).unwrap();
    settle(&mut app);
    assert!(layer_names(&app).is_empty(), "the step after the script didn't run");
    assert!(app.ui.status_error && app.ui.status.contains("nope"), "{}", app.ui.status);
}

/// A route that plays an action to its end before it answers refuses a script step, which needs
/// frames to run, instead of answering that the action finished while the script still runs.
#[test]
fn a_script_step_is_refused_where_the_playback_cannot_wait_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = script_file(&dir, "step.jsx");
    let log = Log::default();
    let mut app = app(vec![vec![]], &log);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("actions.record", json!({"name": "Step"})).unwrap();
    app.run("file.scripts.run", json!({"path": path})).unwrap();
    settle(&mut app);
    app.run("actions.stop", json!({})).unwrap();
    app.programmatic_playback = true;
    let played = crate::actions::play(&mut app, &json!({"action": "Step"})).unwrap();
    app.programmatic_playback = false;
    assert_eq!(played["failed"]["id"], "file.scripts.run", "{played}");
    assert_eq!(log.starts.borrow().len(), 1, "no second run started");
}

/// The Actions panel's Stop ends a playback that waits at a script step, and the script too.
#[test]
fn stopping_a_playback_at_its_script_step_stops_the_script() {
    let dir = tempfile::tempdir().unwrap();
    let path = script_file(&dir, "long.jsx");
    let log = Log::default();
    let mut app = app(vec![vec![], vec![Act::Spin]], &log);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("actions.record", json!({"name": "Long"})).unwrap();
    app.run("file.scripts.run", json!({"path": path})).unwrap();
    settle(&mut app);
    app.run("actions.stop", json!({})).unwrap();
    crate::actions::play(&mut app, &json!({"action": "Long"})).unwrap();
    assert!(app.scripts.resume_token().is_some(), "the run resumes the playback");
    // The Actions panel's Stop, as a click on it sends it.
    crate::panels::actions::apply_actions_events(&mut app, vec![craft::automation::ui::actions::ActionsEvent::StopRecording]);
    tick(&mut app, &egui::Context::default());
    tick(&mut app, &egui::Context::default());
    assert!(log.cancels.get() >= 1, "the script was stopped");
    assert!(!app.scripts.running());
}

/// A new Play ends a playback waiting at a script step, and its script, as Stop does: the script,
/// ending later, would otherwise go on with the old playback and end a paced new one.
#[test]
fn a_new_play_ends_a_playback_waiting_at_its_script_step() {
    let dir = tempfile::tempdir().unwrap();
    let path = script_file(&dir, "long.jsx");
    let log = Log::default();
    let mut app = app(vec![vec![], vec![Act::Spin]], &log);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("actions.record", json!({"name": "Other"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Plain"})).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    app.run("actions.record", json!({"name": "Long"})).unwrap();
    app.run("file.scripts.run", json!({"path": path})).unwrap();
    settle(&mut app);
    app.run("actions.stop", json!({})).unwrap();
    crate::actions::play(&mut app, &json!({"action": "Long"})).unwrap();
    assert!(app.scripts.resume_token().is_some(), "the run resumes the playback");
    crate::actions::play(&mut app, &json!({"action": "Other"})).unwrap();
    assert!(!app.scripts.running(), "the old run is retired at once");
    tick(&mut app, &egui::Context::default());
    tick(&mut app, &egui::Context::default());
    assert!(log.cancels.get() >= 1, "the script was stopped");
    assert!(!app.scripts.running());
}

/// A script step's script may open documents: the action goes on after it, on the document it
/// left active, as when the same commands are steps of their own.
#[test]
fn a_script_step_that_opens_a_document_lets_the_action_go_on() {
    let dir = tempfile::tempdir().unwrap();
    let path = script_file(&dir, "new.jsx");
    let log = Log::default();
    let opens = vec![Act::Run("file.new", json!({"width": 8, "height": 8, "name": "From the script"}))];
    let mut app = app(vec![vec![], opens], &log);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("actions.record", json!({"name": "Opens"})).unwrap();
    app.run("file.scripts.run", json!({"path": path})).unwrap();
    settle(&mut app);
    app.run("layer.new.layer", json!({"name": "After"})).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    app.run("layer.delete", json!({})).unwrap();
    crate::actions::play(&mut app, &json!({"action": "Opens"})).unwrap();
    settle(&mut app);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(app.session.active().unwrap().doc.name, "From the script");
    assert_eq!(layer_names(&app), ["After"], "the step after the script ran on the document it opened");
}
