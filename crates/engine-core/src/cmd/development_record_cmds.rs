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

/// Where a document's history stands: the document, its current state's row id and how many states are before it.
type Spot = (DocId, Option<u64>, usize);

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
    /// Whether what runs now is no replayable step of its own: the step a paused action confirms in its dialog, which the
    /// recorded Play stands for, or a command the shell runs on another's behalf. The shell sets it.
    pub skip_steps: bool,
    /// Whether the gate installed now is only the one an action keeps that automation wrote: a person plays it.
    pub kept_gate: bool,
    /// How many recordings were started.
    started: u64,
    /// How many commands are on the stack.
    depth: usize,
    /// Whether the outermost command is a person's and is being recorded.
    by_person: bool,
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

    /// The recording the running command goes into: the one a job it starts belongs to.
    pub(crate) fn admitted(&self) -> Option<u64> {
        self.serial().filter(|_| self.by_person)
    }

    /// Appends `line`. A failed write ends the recording and is kept for [`Self::take_failure`].
    fn write(&mut self, line: &Value) {
        if let Some(recording) = &mut self.recording
            && let Err(error) = recording.write(line)
        {
            self.failure = Some(format!("{}: {error}", recording.path));
            self.recording = None;
        }
    }

    fn event(&mut self, line: &Value) {
        if self.kind() == Some(RecordKind::Events) {
            self.write(line);
        }
    }
}

fn spots(s: &Session) -> Vec<Spot> {
    let spot = |history: &photocraft_ops::History| (history.row_id(history.past_len()), history.past_len());
    let place = |(id, (row, past)): (DocId, (Option<u64>, usize))| (id, row, past);
    s.documents().iter().map(|st| place((st.doc.id, spot(&st.history)))).collect()
}

impl Session {
    fn person_runs(&self) -> bool {
        let gated = self.authorize.is_some() && !self.development.kept_gate;
        self.development.recording.is_some() && !self.development.client && !gated && self.recording.playing == 0
    }

    /// Reports the menu command or shortcut `id` a person chose, before it runs.
    pub fn record_command_event(&mut self, id: &str) {
        // The stop command writes its own event, as the last one.
        if self.person_runs() && id != STOP {
            self.development.event(&json!({"event": "command", "command": id}));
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
        let by_person = self.person_runs();
        self.begin_recorded(by_person);
    }

    /// The job a command started in recording `admitted` is applied.
    pub(crate) fn begin_recorded_job(&mut self, admitted: Option<u64>) {
        self.begin_recorded(admitted.is_some() && admitted == self.development.serial());
    }

    /// An action starts playing. Its steps are not the person's, so the recording gets the one Play and its history changes.
    pub(crate) fn begin_recorded_playback(&mut self) {
        let by_person = self.person_runs();
        self.begin_recorded(by_person);
    }

    fn begin_recorded(&mut self, by_person: bool) {
        if self.development.depth == 0 {
            self.development.steps.clear();
            self.development.by_person = by_person;
            self.development.before = if by_person { spots(self) } else { Vec::new() };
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
        if !std::mem::take(&mut self.development.by_person) {
            return;
        }
        if self.development.kind() == Some(RecordKind::Events) {
            for line in self.history_events(id, &before) {
                self.development.write(&line);
            }
        }
        for (_, step) in steps {
            self.development.write(&step);
        }
    }

    /// The states the documents moved to since `before`: each one a command added, else the one it went to.
    fn history_events(&self, id: &str, before: &[Spot]) -> Vec<Value> {
        let mut lines = Vec::new();
        for (st, now) in self.documents().iter().zip(spots(self)) {
            let (document, row, past) = now;
            let was = before.iter().find(|was| was.0 == document);
            if was == Some(&now) {
                continue;
            }
            // A step through the history adds no state, however far it goes.
            let steps = HISTORY_STEPS.contains(&id) || id.starts_with("history.");
            let first = match was {
                Some((_, was_at, was_past)) if !steps && past > *was_past && st.history.row_id(*was_past) == *was_at => was_past + 1,
                _ => past,
            };
            let names = st.history.entries();
            for index in first..=past {
                let state = if index == past { row } else { st.history.row_id(index) };
                lines.push(json!({"event": "history", "id": state, "name": names.get(index), "index": index, "document": document.0, "command": id}));
            }
        }
        lines
    }

    /// The replayable command `id` finished with `params`. Steps the journal folds into one (typing, a dragged slider)
    /// are each written, as they happen.
    pub(crate) fn note_recorded_step(&mut self, id: &str, params: &Value) {
        let played = self.recording.playing > 0 || self.recording.script_depth > 0;
        if self.development.by_person && !played && !self.development.skip_steps && !HISTORY_STEPS.contains(&id) {
            self.development.steps.push((self.journal.len(), json!({"command": id, "params": params})));
        }
    }

    /// A command the shell carried out itself (Save, Export As, a zoom) and journals now.
    pub fn record_shell_step(&mut self, id: &str, params: &Value) {
        if self.development.depth > 0 {
            self.note_recorded_step(id, params);
        } else if self.person_runs() && !self.development.skip_steps {
            self.development.write(&json!({"command": id, "params": params}));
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
    let mut path = None;
    if let Some(mut recording) = s.development.recording.take() {
        if let Err(error) = recording.finish() {
            s.development.failure = Some(format!("{}: {error}", recording.path));
        }
        path = Some(recording.path.clone());
    }
    // The shell shows the failure to the person, whoever stops the recording.
    let failure = if s.development.shell_reports_commands { s.development.failure.clone() } else { s.development.take_failure() };
    match failure {
        Some(failure) => Err(EngineError::Other(failure)),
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
        CommandSpec { id: STOP, label: "Stop Recording", menu: &[], shortcut: None, params: "{} → {path}", enabled: can_stop, run: stop, journal: false },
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
