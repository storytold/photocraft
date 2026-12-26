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

use std::io::Write;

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

/// The open file of a recording. Dropping it (the app quits) still ends the array, so the file stays valid JSON.
struct Recording {
    kind: RecordKind,
    path: String,
    file: std::fs::File,
    any: bool,
}

impl Recording {
    fn write(&mut self, line: &Value) -> std::io::Result<()> {
        let comma = if self.any { ",\n" } else { "" };
        self.any = true;
        self.file.write_all(format!("{comma}{line}").as_bytes())
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.file.write_all(b"\n]");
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
    /// The commands on the stack: for each, how many of `steps` were there when it started.
    levels: Vec<usize>,
    /// Whether the outermost command is a person's and is being recorded.
    by_person: bool,
    before: Option<Spot>,
    /// The replayable commands of the outermost command, written once its history event is.
    steps: Vec<Value>,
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

    pub(crate) fn by_person(&self) -> bool {
        self.by_person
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

    /// A replayable command stands for the ones it ran itself, as in the journal.
    pub(crate) fn drop_nested_steps(&mut self) {
        if let Some(from) = self.levels.last() {
            self.steps.truncate(*from);
        }
    }
}

fn spot(s: &Session) -> Option<Spot> {
    let st = s.active()?;
    let past = st.history.past_len();
    Some((st.doc.id, st.history.row_id(past), past))
}

impl Session {
    fn person_runs(&self) -> bool {
        self.development.recording.is_some() && !self.development.client && self.authorize.is_none() && self.recording.playing == 0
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

    /// A command starts. `admitted` is given for a finished job: whether a person's recorded command started it.
    pub(crate) fn begin_recorded_command(&mut self, id: &str, admitted: Option<bool>) {
        if self.development.levels.is_empty() {
            self.development.steps.clear();
            self.development.by_person = self.development.recording.is_some() && admitted.unwrap_or_else(|| self.person_runs());
            self.development.before = if self.development.by_person { spot(self) } else { None };
            if admitted.is_none() && !self.development.shell_reports_commands {
                self.record_command_event(id);
            }
        }
        let from = self.development.steps.len();
        self.development.levels.push(from);
    }

    /// An action starts playing. Its steps are not the person's, so the recording gets the one Play and its history change.
    pub(crate) fn begin_recorded_playback(&mut self) {
        let by_person = self.person_runs();
        self.begin_recorded_command("actions.play", Some(by_person));
    }

    /// The command ended, whatever came of it: after the outermost one, its history change and then its steps are written.
    pub(crate) fn end_recorded_command(&mut self, id: &str) {
        self.development.levels.pop();
        if !self.development.levels.is_empty() {
            return;
        }
        let steps = std::mem::take(&mut self.development.steps);
        if !std::mem::take(&mut self.development.by_person) {
            return;
        }
        let before = self.development.before.take();
        if let (Some(before), Some(now)) = (before, spot(self))
            && before != now
            && before.0 == now.0
            && self.development.kind() == Some(RecordKind::Events)
            && let Some(st) = self.active()
        {
            let name = st.history.entries().pop();
            let line = json!({"event": "history", "id": now.1, "name": name, "index": now.2, "document": now.0.0, "command": id});
            self.development.write(&line);
        }
        for step in steps {
            self.development.write(&step);
        }
    }

    /// The replayable command `id` finished with `params`, as the journal has it.
    pub(crate) fn note_recorded_step(&mut self, id: &str, params: &Value) {
        if !self.development.by_person || self.recording.playing > 0 || self.recording.script_depth > 0 || HISTORY_STEPS.contains(&id) {
            return;
        }
        self.development.steps.push(json!({"command": id, "params": params}));
    }

    /// A command the shell carried out itself (Save, Export As, a zoom) and journals now.
    pub(crate) fn note_shell_step(&mut self, id: &str, params: &Value) {
        if !self.development.levels.is_empty() {
            self.note_recorded_step(id, params);
        } else if self.person_runs() {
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
    let failed = |error: std::io::Error| EngineError::Other(format!("{path}: {error}"));
    let mut file = std::fs::File::create(path).map_err(failed)?;
    file.write_all(b"[\n").map_err(failed)?;
    s.development.failure = None;
    s.development.recording = Some(Recording { kind, path: path.into(), file, any: false });
    Ok(json!({"path": path}))
}

fn stop(s: &mut Session, _: &Value) -> Result<Value> {
    s.development.event(&json!({"event": "command", "command": STOP}));
    let path = s.development.recording.take().map(|recording| recording.path.clone());
    match s.development.take_failure() {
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
