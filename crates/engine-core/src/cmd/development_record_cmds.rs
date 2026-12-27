//! Plugins › Development's two recordings to a JSON file: the commands a person runs (#29389), or every event the app
//! reports (#29391): commands by id, history changes, alerts, and the replayable commands with their settings.
//!
//! The file is a JSON array written as things happen, one object per line:
//!
//! - `{"command": id, "params": {…}}`: a replayable command, in the shape `photocraft-cli run` reads.
//! - `{"event": "command", "command": id}`: a menu command or shortcut, also when the command then fails.
//! - `{"event": "history", "id", "name", "index", "document", "command"}`: the history state the document is now at.
//! - `{"event": "alert", "state": "open" | "close", "message", "title"?}`.
//!
//! The recording belongs to the session, not to a document. What automation, scripts and played actions run is left out.

use std::io::{Seek, SeekFrom, Write};

use photocraft_doc::DocId;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// Starts the recording of the commands a person runs.
pub const RECORD_COMMANDS: &str = "plugin.development.recordCommands";
/// Starts the recording of every event.
pub const RECORD_EVENTS: &str = "plugin.development.recordEvents";
/// Ends the running recording.
pub const STOP: &str = "plugin.development.stopRecording";

/// The history steps: their history event says where they went, and none of them is a command to replay.
const HISTORY_STEPS: [&str; 7] =
    ["edit.undo", "edit.redo", "edit.toggleLastState", "history.undo", "history.redo", "history.stepBackward", "history.stepForward"];

/// Which of the two recordings runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecordKind {
    Commands,
    Events,
}

/// The start of the file: the array opens.
const OPENING: &[u8] = b"[\n";

/// The open file of a recording. Dropping it (the app quits) still ends the array, so the file stays valid JSON.
struct Recording {
    kind: RecordKind,
    /// Which recording of the session it is: a job that outlives its recording is not written to the next one.
    serial: u64,
    path: String,
    file: std::fs::File,
    /// The bytes up to the last whole line.
    len: u64,
    closed: bool,
}

impl Recording {
    /// Opens `path`. What an existing file holds is cut off only once the start of the new content is written.
    fn start(kind: RecordKind, serial: u64, path: &str) -> std::io::Result<Self> {
        let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(path)?;
        file.write_all(OPENING)?;
        let len = OPENING.len() as u64;
        file.set_len(len)?;
        Ok(Self { kind, serial, path: path.into(), file, len, closed: false })
    }

    fn write(&mut self, line: &Value) -> std::io::Result<()> {
        let comma = if self.len > OPENING.len() as u64 { ",\n" } else { "" };
        let text = format!("{comma}{line}");
        if let Err(error) = self.file.write_all(text.as_bytes()) {
            // Take back a line that was written in part, so that the array can still end.
            let _ = self.file.set_len(self.len).and_then(|()| self.file.seek(SeekFrom::Start(self.len)));
            return Err(error);
        }
        self.len += text.len() as u64;
        Ok(())
    }

    fn finish(&mut self) -> std::io::Result<()> {
        if std::mem::replace(&mut self.closed, true) { Ok(()) } else { self.file.write_all(b"\n]") }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// Where a document's history stands: the document, its current state's id and every state that is there or can come back.
type Spot = (DocId, Option<u64>, Vec<u64>);

/// Whose the replayable steps are that run now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Steps {
    /// The person's own, each a line of the recording.
    #[default]
    Own,
    /// What the shell runs on another command's behalf: only its history changes are written.
    Hidden,
    /// The step a paused action confirms in its dialog: the recorded Play stands for it, and moves the history.
    Played,
}

/// What a recording takes of a person's outermost command; a job it starts keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Admitted {
    /// The recording it goes into.
    serial: u64,
    steps: Steps,
}

/// A replayable command that is written once it has ended ([`Session::hold_shell_step`]).
#[derive(Clone, Debug)]
pub struct HeldStep {
    serial: u64,
    line: Value,
}

/// The session's recording to a JSON file, idle until one starts.
#[derive(Default)]
pub struct DevelopmentRecorder {
    recording: Option<Recording>,
    /// Why the recording ended by itself, until it is shown.
    failure: Option<String>,
    /// Whether an automation client is behind what runs now. The shell sets it; a session with a gate is a client's anyway.
    pub client: bool,
    /// Whether the shell reports the menu commands itself ([`Session::record_command_event`]), so the dispatcher doesn't.
    pub shell_reports_commands: bool,
    /// Whose steps run now. The shell sets it.
    pub steps_are: Steps,
    /// Whether the gate installed now is only the one an action keeps that automation wrote: a person plays it.
    pub kept_gate: bool,
    /// How many recordings were started.
    started: u64,
    /// How many commands are on the stack.
    depth: usize,
    /// What is recorded of the outermost command, when a person runs it.
    admitted: Option<Admitted>,
    /// The event of a command that is about to be offered to the shell's command sources: written before the first line
    /// it causes, or once a source has run it.
    offered: Option<Value>,
    /// Every open document's place before the outermost command.
    before: Vec<Spot>,
    /// The replayable commands of the outermost command, each with the journal's length when it finished; written once
    /// the history events are.
    steps: Vec<(usize, Value)>,
}

impl DevelopmentRecorder {
    /// The running recording.
    pub fn kind(&self) -> Option<RecordKind> {
        self.recording.as_ref().map(|recording| recording.kind)
    }

    /// The error that ended the recording, once.
    pub fn take_failure(&mut self) -> Option<String> {
        self.failure.take()
    }

    /// Ends the running recording: the app quits, on macOS without dropping the session.
    pub fn end(&mut self) {
        self.recording = None;
    }

    /// The number of the running recording, which tells it from an earlier one.
    pub fn serial(&self) -> Option<u64> {
        self.recording.as_ref().map(|recording| recording.serial)
    }

    /// What a job the running command starts is recorded as.
    pub(crate) fn admitted(&self) -> Option<Admitted> {
        self.admitted.filter(|admitted| Some(admitted.serial) == self.serial())
    }

    /// Appends `line`. A failed write ends the recording and is kept for [`Self::take_failure`].
    fn write(&mut self, line: &Value) {
        if let Some(offered) = self.offered.take() {
            self.write(&offered);
        }
        if let Some(recording) = &mut self.recording
            && let Err(error) = recording.write(line)
        {
            let error = format!("{}: {error}", recording.path);
            self.fail(error);
            self.recording = None;
        }
    }

    /// Keeps `error` for [`Self::take_failure`], after one that was not told yet.
    fn fail(&mut self, error: String) {
        self.failure = Some(match self.failure.take() {
            Some(earlier) => format!("{earlier}; {error}"),
            None => error,
        });
    }

    fn event(&mut self, line: &Value) {
        if self.kind() == Some(RecordKind::Events) {
            self.write(line);
        }
    }
}

fn spots(s: &Session) -> Vec<Spot> {
    let current = |history: &photocraft_ops::History| history.row_id(history.past_len());
    s.documents().iter().map(|st| (st.doc.id, current(&st.history), st.history.kept_ids().collect())).collect()
}

impl Session {
    fn person_runs(&self) -> bool {
        let gated = self.authorize.is_some() && !self.development.kept_gate;
        let nested = self.recording.playing > 0 || self.recording.script_depth > 0;
        self.development.recording.is_some() && !self.development.client && !gated && !nested
    }

    /// What a recording takes of a command that starts now: nothing unless a person runs it.
    fn admit_recorded(&self) -> Option<Admitted> {
        let steps = self.development.steps_are;
        self.development.serial().filter(|_| self.person_runs()).map(|serial| Admitted { serial, steps })
    }

    /// Reports the menu command or shortcut `id` a person chose, before it runs.
    pub fn record_command_event(&mut self, id: &str) {
        // A command source that hands the command on: the one that runs is reported.
        self.development.offered = None;
        // The stop command writes its own event, as the last one.
        if self.person_runs() && id != STOP {
            self.development.event(&json!({"event": "command", "command": id}));
        }
    }

    /// [`Self::record_command_event`] for a command it is not known yet whether a command source runs: the event is
    /// written before what the command causes, or by [`Self::settle_command_event`].
    pub fn offer_command_event(&mut self, id: &str) {
        let recorded = self.person_runs() && self.development.kind() == Some(RecordKind::Events);
        self.development.offered = recorded.then(|| json!({"event": "command", "command": id}));
    }

    /// Whether a command source `ran` the command offered last; one that nobody took is reported where it runs.
    pub fn settle_command_event(&mut self, ran: bool) {
        if let Some(offered) = self.development.offered.take()
            && ran
        {
            self.development.write(&offered);
        }
    }

    /// Reports an alert opening, or closing after it was reported open. Whether it was recorded: an alert of a client,
    /// a script or a playing action isn't.
    pub fn record_alert_event(&mut self, open: bool, title: Option<&str>, message: &str) -> bool {
        if open && !(self.development.kind() == Some(RecordKind::Events) && self.person_runs()) {
            return false;
        }
        let mut line = json!({"event": "alert", "state": if open { "open" } else { "close" }, "message": message});
        if let Some(title) = title {
            line["title"] = json!(title);
        }
        self.development.event(&line);
        true
    }

    /// A command starts.
    pub(crate) fn begin_recorded_command(&mut self, id: &str) {
        if self.development.depth == 0 && !self.development.shell_reports_commands {
            self.record_command_event(id);
        }
        self.begin_recorded_run();
    }

    /// The job a command started is applied: `admitted` is what was recorded of the command.
    pub(crate) fn begin_recorded_job(&mut self, admitted: Option<Admitted>) {
        let admitted = admitted.filter(|admitted| Some(admitted.serial) == self.development.serial());
        self.begin_recorded(admitted);
    }

    /// Something that changes documents outside a command of its own starts: an action's playback, whose steps are not
    /// the person's, a file the shell opens, a batch that goes on. It gets its history changes.
    pub(crate) fn begin_recorded_run(&mut self) {
        let admitted = self.admit_recorded();
        self.begin_recorded(admitted);
    }

    fn begin_recorded(&mut self, admitted: Option<Admitted>) {
        if self.development.depth == 0 {
            self.development.steps.clear();
            self.development.admitted = admitted;
            self.development.before = if admitted.is_some() { spots(self) } else { Vec::new() };
        }
        self.development.depth += 1;
    }

    /// Takes the journal back to `len` entries, and with it what a recording holds back of the commands after them: a
    /// command stands for the ones it ran itself, and one that was taken back is no step.
    pub fn rewind_journal(&mut self, len: usize) {
        self.journal.truncate(len);
        self.development.steps.retain(|(at, _)| *at < len);
    }

    /// The command ended, whatever came of it: after the outermost one, its history changes and then its steps are written.
    pub(crate) fn end_recorded_command(&mut self, id: &str) {
        self.development.depth = self.development.depth.saturating_sub(1);
        if self.development.depth > 0 {
            return;
        }
        let steps = std::mem::take(&mut self.development.steps);
        let before = std::mem::take(&mut self.development.before);
        let Some(admitted) = self.development.admitted.take().filter(|admitted| Some(admitted.serial) == self.development.serial()) else { return };
        let id = if admitted.steps == Steps::Played { "actions.play" } else { id };
        if self.development.kind() == Some(RecordKind::Events) {
            for line in self.history_events(id, &before) {
                self.development.write(&line);
            }
        }
        for (_, step) in steps {
            self.development.write(&step);
        }
    }

    /// The states the documents moved to since `before`: each one the command added, and the one it went to.
    fn history_events(&self, id: &str, before: &[Spot]) -> Vec<Value> {
        let mut lines = Vec::new();
        for st in self.documents() {
            let (document, history) = (st.doc.id, &st.history);
            let past = history.past_len();
            let was = before.iter().find(|was| was.0 == document);
            if was.is_some_and(|(_, at, _)| *at == history.row_id(past)) {
                continue;
            }
            // By id, not by place: old states drop off the list, and a non-linear history keeps the later ones in it.
            let added = |state: &u64| was.is_none_or(|(_, _, kept)| !kept.contains(state));
            let names = history.entries().into_iter().chain(history.redo_labels().map(str::to_owned));
            let mut current = None;
            for (index, (name, state)) in names.zip(history.row_ids()).enumerate() {
                let line = json!({"event": "history", "id": state, "name": name, "index": index, "document": document.0, "command": id});
                if index == past {
                    current = Some(line);
                } else if added(&state) {
                    lines.push(line);
                }
            }
            lines.extend(current);
        }
        lines
    }

    /// The replayable command `id` finished with `params`. Steps the journal folds into one (typing, a dragged slider)
    /// are each written, as they happen.
    pub(crate) fn note_recorded_step(&mut self, id: &str, params: &Value) {
        let played = self.recording.playing > 0 || self.recording.script_depth > 0;
        let own = self.development.admitted.is_some_and(|admitted| admitted.steps == Steps::Own);
        if own && !played && !HISTORY_STEPS.contains(&id) {
            self.development.steps.push((self.journal.len(), json!({"command": id, "params": params})));
        }
    }

    /// A command the shell carried out itself (Save, Export As, a zoom) and journals now.
    pub fn record_shell_step(&mut self, id: &str, params: &Value) {
        if self.development.depth > 0 {
            self.note_recorded_step(id, params);
        } else if self.person_runs() && self.development.steps_are == Steps::Own {
            self.development.write(&json!({"command": id, "params": params}));
        }
    }

    /// The step [`Self::record_shell_step`] would write now, for a command that has not ended: an action's Play that waits.
    pub fn hold_shell_step(&self, id: &str, params: &Value) -> Option<HeldStep> {
        let admitted = self.admit_recorded().filter(|admitted| admitted.steps == Steps::Own)?;
        Some(HeldStep { serial: admitted.serial, line: json!({"command": id, "params": params}) })
    }

    /// The command of `held` ended.
    pub fn record_held_step(&mut self, held: &HeldStep) {
        if self.development.serial() == Some(held.serial) {
            self.development.write(&held.line);
        }
    }
}

fn can_start(s: &Session) -> std::result::Result<(), String> {
    if cfg!(target_arch = "wasm32") {
        return Err("recording to a file needs the desktop app".into());
    }
    if s.development.recording.is_some() { Err("a recording is already running; stop it first".into()) } else { Ok(()) }
}

fn can_stop(s: &Session) -> std::result::Result<(), String> {
    if s.development.recording.is_some() || s.development.failure.is_some() { Ok(()) } else { Err("no recording is running".into()) }
}

fn start(s: &mut Session, id: &str, kind: RecordKind, params: &Value) -> Result<Value> {
    let path = params.get("path").and_then(Value::as_str).filter(|path| !path.trim().is_empty());
    let path = path.ok_or_else(|| EngineError::BadParams { cmd: id.into(), msg: "`path` must name the JSON file to write".into() })?;
    let recording = Recording::start(kind, s.development.started + 1, path).map_err(|error| EngineError::Other(format!("{path}: {error}")))?;
    s.development.started += 1;
    s.development.recording = Some(recording);
    Ok(json!({"path": path}))
}

fn stop(s: &mut Session, _: &Value) -> Result<Value> {
    if s.person_runs() {
        s.development.event(&json!({"event": "command", "command": STOP}));
    }
    let ended = s.development.recording.take().map(|mut recording| (recording.finish(), recording.path.clone()));
    let (failed, path) = match ended {
        Some((Ok(()), path)) => (false, path),
        Some((Err(error), path)) => {
            s.development.fail(format!("{path}: {error}"));
            (true, path)
        }
        None => (true, String::new()),
    };
    // The shell shows the failure to the person, whoever stops the recording.
    let failure = if s.development.shell_reports_commands { s.development.failure.clone() } else { s.development.take_failure() };
    match failure {
        Some(failure) if failed => Err(EngineError::Other(failure)),
        // An earlier recording ended by itself, and nobody was told.
        Some(earlier) => Ok(json!({"path": path, "warning": earlier})),
        None => Ok(json!({"path": path})),
    }
}

/// The recording command specs.
pub fn specs() -> Vec<CommandSpec> {
    const PATH: &str = r##"{"path":text} (the JSON file to write, replaced when it exists; native only) → {path}"##;
    const MENU: &[&str] = &["Plugins", "Development"];
    vec![
        CommandSpec {
            id: RECORD_EVENTS,
            label: "Record Events to File…",
            menu: MENU,
            shortcut: None,
            params: PATH,
            enabled: can_start,
            run: |s, p| start(s, RECORD_EVENTS, RecordKind::Events, p),
            journal: false,
        },
        CommandSpec {
            id: RECORD_COMMANDS,
            label: "Record Commands to File…",
            menu: MENU,
            shortcut: None,
            params: PATH,
            enabled: can_start,
            run: |s, p| start(s, RECORD_COMMANDS, RecordKind::Commands, p),
            journal: false,
        },
        CommandSpec {
            id: STOP,
            label: "Stop Recording",
            menu: &[],
            shortcut: None,
            params: "{} → {path, warning?} (`warning`: why an earlier recording ended by itself)",
            enabled: can_stop,
            run: stop,
            journal: false,
        },
    ]
}

#[cfg(test)]
impl Session {
    /// Replaces the running recording's file with one that refuses writes.
    pub(crate) fn break_development_recording(&mut self, read_only: std::fs::File) {
        if let Some(recording) = &mut self.development.recording {
            recording.file = read_only;
        }
    }
}
