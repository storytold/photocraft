//! File › Automate › Contact Sheet II and Create Droplet, File › Scripts › Statistics, Browse
//! and Script Events Manager, plus the session state the File-menu commands share
//! ([`FileMenuState`]).
//!
//! "Scripts" are PhotoCraft action scripts: JSON (`[[id, params], …]`, `{"steps": …}` or a
//! droplet) or a plain-text list with one `command.id {json params}` per line (`#` comments).
//! Droplets are JSON files (`.pcdroplet`) holding an action plus batch options; `photocraft-cli
//! droplet <file> <inputs…>` runs one, and on macOS a `.command` shim makes it
//! double-clickable / drop-target-able from the shell. On Linux a `.desktop` entry beside the
//! droplet takes file manager drops (#25039). On Windows a `.lnk` shortcut to the CLI
//! beside the droplet takes File Explorer drops and runs them through the CLI (#13718).
//!
//! Script events (Start Application, New / Open / Save / Close Document, Print, Export) are
//! bound in Preferences (`scriptEvents`) and fired by [`fire_event`]: the engine fires New,
//! Close, Print and Export itself; the app shell fires Start, Open and Save. A custom event (#26531) fires with the
//! command whose id it stores ([`fire_command_events`]), once for a command that runs on every ink and also when it is
//! repeated as Last Filter. A job started with Script Events off, as an automation request runs them, fires none when
//! it is applied.

use crate::actions_cmds::{Action, ActionList, ActionsExt, ActionsFile};
use crate::color_cmds::ColorExt;
use crate::preset_store::PresetStoreExt;
use photocraft_doc::{Layer, LayerContent};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::file_cmds::{file_name, import, join, list_images, list_images_tree, read_file, stem, write_file};
use crate::{EngineError, Result, Session};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// Photoshop ExtendScript / UXP script suffixes — not PhotoCraft JSON or command lists.
fn extendscript_ext(path: &str) -> Option<&str> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let dot = name.rfind('.')?;
    let ext = &name[dot + 1..];
    let lower = ext.to_ascii_lowercase();
    matches!(lower.as_str(), "js" | "jsx" | "jsxbin" | "psjs" | "ccjs").then_some(ext)
}

fn reject_extendscript(cmd: &str, path: &str) -> Result<()> {
    match extendscript_ext(path) {
        Some(_) => Err(bad(cmd, "PhotoCraft scripts are JSON or command lists (one command.id {json} per line), not Photoshop ExtendScript (.js/.jsx)")),
        None => Ok(()),
    }
}

pub use crate::state::FileMenuState;

// ---------- scripts ----------

/// Parses an action script: JSON (array of steps, `{"steps"|"action": …}`, a droplet) or one
/// `command.id {json}` per line.
pub fn parse_script(text: &str) -> Result<Vec<(String, Value)>> {
    let cmd = "file.scripts.browse";
    let t = text.trim_start_matches('\u{feff}').trim();
    if t.starts_with('[') || t.starts_with('{') {
        let v: Value = serde_json::from_str(t).map_err(|e| bad(cmd, format!("script JSON: {e}")))?;
        return parse_action(&v, cmd);
    }
    let mut out = Vec::new();
    for (n, line) in t.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let (id, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(a, b)| (a, b.trim()));
        let params = if rest.is_empty() { json!({}) } else { serde_json::from_str(rest).map_err(|e| bad(cmd, format!("line {}: {e}", n + 1)))? };
        out.push((id.to_string(), params));
    }
    Ok(out)
}

/// The steps of a JSON action: an array of steps (`[id, params]`, `{"command", "params"}` or a
/// bare id), `{"steps"|"action": …}` (a recorded action) or a droplet. `cmd` names the caller in
/// errors.
pub fn parse_action(v: &Value, cmd: &str) -> Result<Vec<(String, Value)>> {
    let steps = match v {
        Value::Array(_) => v,
        Value::Object(o) => {
            o.get("steps").or_else(|| o.get("action").and_then(|a| a.get("steps").or(Some(a)))).ok_or_else(|| bad(cmd, "an action object needs \"steps\""))?
        }
        _ => return Err(bad(cmd, "an action must be an array of steps or an object")),
    };
    parse_steps(steps, cmd)
}

/// Read a droplet's optional action dependencies in their stored order. An empty array is an
/// explicit empty scope. A missing or null value has no stored scope.
pub fn parse_called_actions(value: Option<&Value>, cmd: &str) -> Result<Option<Vec<Action>>> {
    let Some(value) = value.filter(|value| !value.is_null()) else { return Ok(None) };
    if value.as_array().is_some_and(|actions| actions.len() > 4096) {
        return Err(bad(cmd, "\"calledActions\" holds more than 4096 actions"));
    }
    serde_json::from_value(value.clone()).map(Some).map_err(|e| bad(cmd, format!("\"calledActions\": {e}")))
}

fn parse_steps(v: &Value, cmd: &str) -> Result<Vec<(String, Value)>> {
    let arr = v.as_array().ok_or_else(|| bad(cmd, "steps must be an array"))?;
    arr.iter()
        .map(|st| match st {
            Value::Array(a) if !a.is_empty() => {
                Ok((a[0].as_str().ok_or_else(|| bad(cmd, "step id must be a string"))?.to_string(), a.get(1).cloned().unwrap_or(json!({}))))
            }
            Value::Object(o) => {
                let id = o.get("command").or_else(|| o.get("id")).and_then(Value::as_str).ok_or_else(|| bad(cmd, "step needs \"command\""))?;
                Ok((id.to_string(), o.get("params").cloned().unwrap_or(json!({}))))
            }
            Value::String(id) => Ok((id.clone(), json!({}))),
            _ => Err(bad(cmd, "each step is [id, params], {\"command\", \"params\"} or an id")),
        })
        .collect()
}

fn check_known(steps: &[(String, Value)], cmd: &str) -> Result<()> {
    match steps.iter().find(|(id, _)| crate::commands::find(id).is_none()) {
        Some((id, _)) => Err(bad(cmd, format!("unknown command `{id}` in the script"))),
        None => Ok(()),
    }
}

/// Scripts nested in scripts, and steps one top-level script (with everything it calls) may run:
/// a script can name others, so a graph that calls each of the previous ones twice is exponential.
const MAX_SCRIPT_DEPTH: u8 = 16;
pub(crate) const MAX_SCRIPT_STEPS: u64 = crate::actions_cmds::MAX_PLAYBACK_STEPS;

/// Direct Batch file errors remain script results; called action failures stop later script steps.
fn run_steps(s: &mut Session, steps: &[(String, Value)]) -> Vec<Value> {
    let mut results = Vec::new();
    for (id, params) in steps {
        s.recording.script_steps = s.recording.script_steps.saturating_add(1);
        if s.recording.script_steps > MAX_SCRIPT_STEPS {
            results.push(json!({"command": id, "error": format!("the script ran more than {MAX_SCRIPT_STEPS} steps in all (scripts calling scripts)")}));
            break;
        }
        // A script's command is a new one, also when an action step runs the script (#31164).
        match s.with_stored_values(false, |s| s.execute(id, params.clone())) {
            Ok(r) => {
                // Direct Batch calls report file errors successfully to scripts, but running out of
                // script steps, a cancel or a failed error log stops it. Called actions still fail it.
                let failure = if id == "file.automate.batch" { crate::actions_cmds::batch_stop(&r) } else { crate::actions_cmds::nested_failure(id, &r) };
                match failure {
                    Some(error) => {
                        results.push(json!({"command": id, "result": r, "error": error}));
                        break;
                    }
                    None => results.push(json!({"command": id, "result": r})),
                }
            }
            Err(e) => {
                results.push(json!({"command": id, "error": e.to_string()}));
                break;
            }
        }
    }
    results
}

/// File › Scripts › Browse…: run a script file on the session.
fn browse(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.scripts.browse";
    if let Some(path) = p.get("path").and_then(Value::as_str) {
        reject_extendscript(cmd, path)?;
    }
    if let Some(name) = p.get("name").and_then(Value::as_str) {
        reject_extendscript(cmd, name)?;
    }
    let steps = match (p.get("path").and_then(Value::as_str), p.get("script").and_then(Value::as_str), p.get("steps")) {
        (Some(path), _, _) => parse_script(&String::from_utf8_lossy(&read_file(path)?))?,
        (_, Some(text), _) => parse_script(text)?,
        (_, _, Some(v)) => parse_steps(v, cmd)?,
        _ => return Err(bad(cmd, "give \"path\" (a script file), \"script\" (its text) or \"steps\"")),
    };
    check_known(&steps, cmd)?;
    if s.recording.script_depth >= MAX_SCRIPT_DEPTH {
        return Err(bad(cmd, format!("scripts are nested more than {MAX_SCRIPT_DEPTH} deep")));
    }
    if s.recording.script_depth == 0 {
        s.recording.script_steps = 0;
    }
    s.recording.script_depth += 1;
    // A script file run while an action records is one Browse… step naming the file (#13849): what its commands
    // journal is no step of the action, so playback runs the file once. Recording itself stays on, so an action the
    // script moves is still the one recorded into. A script given as text or steps keeps recording the commands it
    // runs (#3057).
    let file_run = (p.get("path").and_then(Value::as_str).is_some() && s.recording.target.is_some()).then(|| {
        s.recording.script_files.push((s.journal.len(), None));
        s.recording.script_files.len() - 1
    });
    let results = run_steps(s, &steps);
    // A recording the script stopped (or started over) has emptied the list.
    if let Some(range) = file_run.and_then(|at| s.recording.script_files.get_mut(at)) {
        range.1 = Some(s.journal.len());
    }
    s.recording.script_depth -= 1;
    let ok = results.iter().all(|r| r.get("error").is_none());
    Ok(json!({"steps": steps.len(), "ok": ok, "results": results}))
}

// ---------- Script Events Manager ----------

/// Events a script can be bound to (Photoshop's Script Events Manager list).
pub const EVENTS: [(&str, &str); 8] = [
    ("startApplication", "Start Application"),
    ("newDocument", "New Document"),
    ("openDocument", "Open Document"),
    ("saveDocument", "Save Document"),
    ("closeDocument", "Close Document"),
    ("print", "Print Document"),
    ("export", "Export Document"),
    ("everything", "Everything"),
];

pub use crate::prefs::{CustomScriptEvent, ScriptBinding, ScriptEvents};

/// What "Add an Event..." answers for an empty Event Name and an empty Descriptive Label (#26531).
pub const NO_EVENT_NAME: &str = "Please enter an event name.";
pub const NO_EVENT_LABEL: &str = "Please enter a descriptive label.";
/// What it answers for a Descriptive Label the Event list already stores (a built-in event, a custom one or the
/// "Add an Event..." entry): two entries with one stored event could not be told apart.
pub const EVENT_LABEL_TAKEN: &str = "An event with this descriptive label already exists.";
/// The value of the Event list's "Add an Event..." entry: never an event, so no custom event may store it.
pub const ADD_EVENT_ENTRY: &str = "__addEvent";

/// Whether "Add an Event..." accepts `name` and `label` (both trimmed) next to the events of `ev`: the message to show
/// when it does not. The name is asked for first, then the label, as the reference application asks.
pub fn check_custom_event(ev: &ScriptEvents, name: &str, label: &str) -> std::result::Result<(), &'static str> {
    if name.is_empty() {
        Err(NO_EVENT_NAME)
    } else if label.is_empty() {
        Err(NO_EVENT_LABEL)
    } else if label == ADD_EVENT_ENTRY || event_list(ev).iter().any(|(id, _)| id == label) {
        Err(EVENT_LABEL_TAKEN)
    } else {
        Ok(())
    }
}

/// The event list as the dialog shows it: the built-in events, then the custom ones in the order they were added
/// (#26531). Each entry is `(stored event, shown name)`: a custom event shows its Event Name and stores its
/// Descriptive Label, as the reference application does.
pub fn event_list(ev: &ScriptEvents) -> Vec<(String, String)> {
    let builtin = EVENTS.iter().map(|(id, label)| ((*id).to_owned(), (*label).to_owned()));
    builtin.chain(ev.custom.iter().map(|c| (c.label.clone(), c.name.clone()))).collect()
}

fn script_events(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.scripts.scriptEventsManager";
    let mut ev = s.prefs().script_events.clone();
    if let Some(b) = p.get("enabled").and_then(Value::as_bool) {
        ev.enabled = b;
    }
    if p.get("removeAll").and_then(Value::as_bool) == Some(true) {
        ev.bindings.clear();
    }
    if let Some(i) = crate::commands::int(p, "remove").filter(|v| *v >= 0) {
        if (i as usize) >= ev.bindings.len() {
            return Err(bad(cmd, format!("no binding {i}")));
        }
        ev.bindings.remove(i as usize);
    }
    // "Add an Event..." (#26531): kept in preferences, so it is listed from the next open on. Remove All keeps it.
    if let Some(a) = p.get("addEvent") {
        let field = |key: &str| a.get(key).and_then(Value::as_str).map(str::trim).unwrap_or_default().to_owned();
        let (name, label) = (field("name"), field("label"));
        check_custom_event(&ev, &name, &label).map_err(|message| bad(cmd, message))?;
        ev.custom.push(CustomScriptEvent { name, label });
    }
    // The dialog's flat form: "event" + "script" at the top level means add.
    let flat = p
        .get("event")
        .and_then(Value::as_str)
        .filter(|_| p.get("script").and_then(Value::as_str).is_some_and(|v| !v.is_empty()))
        .map(|e| json!({"event": e, "script": p["script"], "name": p.get("name").cloned().unwrap_or(Value::Null)}));
    if let Some(a) = p.get("add").cloned().or(flat).as_ref() {
        let event = a.get("event").and_then(Value::as_str).ok_or_else(|| bad(cmd, "add needs \"event\""))?;
        let known = event_list(&ev);
        if !known.iter().any(|(id, _)| id == event) {
            let ids: Vec<&str> = known.iter().map(|(id, _)| id.as_str()).collect();
            return Err(bad(cmd, format!("unknown event `{event}` ({})", ids.join("|"))));
        }
        let script = a.get("script").and_then(Value::as_str).map(str::to_string);
        let steps = a.get("steps").cloned();
        if script.is_none() && steps.is_none() {
            return Err(bad(cmd, "add needs \"script\" (a file) or \"steps\" (an action)"));
        }
        let action = steps.as_ref().map(|st| parse_steps(st, cmd)).transpose()?;
        if let Some(action) = &action {
            check_known(action, cmd)?;
        }
        // The name is only a label: the same event running the same script or action is the same binding.
        // As in `fire_event`, an action runs in place of a script, however its steps are written.
        let same = |b: &ScriptBinding| match (&action, &b.steps) {
            (Some(action), Some(st)) => parse_steps(st, cmd).is_ok_and(|other| other == *action),
            (None, None) => b.script.as_ref().zip(script.as_ref()).is_some_and(|(a, b)| crate::file_cmds::same_file(a, b)),
            _ => false,
        };
        if ev.bindings.iter().any(|b| b.event == event && same(b)) {
            return Err(EngineError::Other("Error: Notifier already installed".into()));
        }
        let name = a
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| script.as_deref().map(file_name).unwrap_or_else(|| "Action".into()));
        ev.bindings.push(ScriptBinding { event: event.into(), script, steps, name });
        if a.get("enable").and_then(Value::as_bool).unwrap_or(true) {
            ev.enabled = true;
        }
    }
    let changed = ev != s.prefs().script_events;
    if changed {
        s.edit_prefs(|pr| pr.script_events = ev.clone());
    }
    let events: Vec<Value> = event_list(&ev).into_iter().map(|(id, label)| json!({"id": id, "label": label})).collect();
    Ok(json!({"enabled": ev.enabled, "bindings": ev.bindings, "events": events, "custom": ev.custom}))
}

/// The bindings [`fire_events`] runs for `events`: none while Script Events are off or held back
/// ([`hold_events`]).
fn bindings_for(s: &Session, events: &[&str]) -> Vec<ScriptBinding> {
    let ev = &s.prefs().script_events;
    if !ev.enabled || s.file_menu.events_held {
        return Vec::new();
    }
    ev.bindings.iter().filter(|b| events.contains(&b.event.as_str()) || b.event == "everything").cloned().collect()
}

/// Whether Script Events are off or held back now: a job started then runs no script when it is applied.
pub(crate) fn events_off(s: &Session) -> bool {
    s.file_menu.events_held || !s.prefs().script_events.enabled
}

/// Runs `f` with Script Events held back: the commands it runs fire none. The commands of `f` that fire their events
/// at their end do so after it, once.
pub(crate) fn hold_events<R>(s: &mut Session, f: impl FnOnce(&mut Session) -> R) -> R {
    let held = std::mem::replace(&mut s.file_menu.events_held, true);
    let result = f(s);
    s.file_menu.events_held = held;
    result
}

/// Whether [`fire_event`] would run a script for `event` now. A shell that holds the document still while it shows it
/// (the comparison with the opened image) asks before it fires an event whose scripts can edit.
pub fn event_has_scripts(s: &Session, event: &str) -> bool {
    !s.file_menu.firing && !bindings_for(s, &[event]).is_empty()
}

/// Runs the scripts bound to `event` (when Script Events are enabled). Returns how many ran.
pub fn fire_event(s: &mut Session, event: &str) -> usize {
    fire_events(s, &[event])
}

/// [`fire_event`] for the event `command` fires itself as its last step (Print, the exports), on the document it
/// worked on. The command's custom event (#26531) fires here with it, so its bindings get the same document and
/// an Everything binding runs once; the note keeps [`after_command`] from firing the custom event again.
pub(crate) fn fire_command_event(s: &mut Session, event: &str, command: &str) -> usize {
    // A command a binding runs fires nothing and leaves the note of the command that fired the binding alone.
    if s.file_menu.firing {
        return 0;
    }
    let custom = s.prefs().script_events.custom.iter().any(|c| c.label == command).then_some(command);
    let events: Vec<&str> = std::iter::once(event).chain(custom).collect();
    let ran = fire_events(s, &events);
    // Noted after the bindings ran: the commands they ran went through `after_command` too.
    s.file_menu.events_fired = true;
    ran
}

/// For a command that has no document left to fire its events on (a print whose document was closed while it
/// ran, a job applied after its document was closed): the end of the command fires none, so its custom event
/// does not run on the document that happens to be active.
pub(crate) fn skip_command_event(s: &mut Session) {
    if !s.file_menu.firing {
        s.file_menu.events_fired = true;
    }
}

/// [`fire_event`] for one command that is several events at once (a built-in event and a custom one naming the same
/// command): each binding runs once, an Everything binding included.
fn fire_events(s: &mut Session, events: &[&str]) -> usize {
    if s.file_menu.firing {
        return 0;
    }
    let jobs = bindings_for(s, events);
    if jobs.is_empty() {
        return 0;
    }
    // An event outside any script starts its own step count, as a script run does: the count of earlier events
    // must not use up the steps of this one. Inside a script it stays on the script's count.
    if s.recording.script_depth == 0 {
        s.recording.script_steps = 0;
    }
    s.file_menu.firing = true;
    for b in &jobs {
        // An Everything binding is logged under the first event of the command.
        let event = events.iter().copied().find(|event| *event == b.event).or(events.first().copied()).unwrap_or_default();
        let steps = match (&b.steps, &b.script) {
            (Some(st), _) => parse_steps(st, "scriptEvent"),
            (None, Some(path)) => read_file(path).and_then(|bytes| parse_script(&String::from_utf8_lossy(&bytes))),
            _ => Ok(Vec::new()),
        };
        let entry = match steps {
            Ok(steps) => json!({"event": event, "binding": b.name, "results": run_steps(s, &steps)}),
            Err(e) => json!({"event": event, "binding": b.name, "error": e.to_string()}),
        };
        s.file_menu.event_log.push(entry);
    }
    let n = s.file_menu.event_log.len();
    if n > 32 {
        s.file_menu.event_log.drain(..n - 32);
    }
    s.file_menu.firing = false;
    jobs.len()
}

/// Called by `Session::execute` after every successful command: keeps layer-based slices on
/// their layers and fires the engine-side script events.
pub(crate) fn after_command(s: &mut Session, id: &str) {
    crate::slice_cmds::refresh(s);
    fire_command_events(s, id);
}

/// The script events command `id` fires when it is done: its built-in event (#26531: a command of the registry
/// only) and its custom event, and those of the commands it ran on behalf of (Last Filter runs as the filter it
/// repeats). The bindings of all of them run once, an Everything binding included.
///
/// Also called for a command a before-command hook completed ([`crate::jobs`], Undo of a floating piece): it
/// is a command that ran. A command that was refused or failed fires nothing.
pub(crate) fn fire_command_events(s: &mut Session, id: &str) {
    // A command a binding runs fires nothing and leaves the note of the command that fired the binding alone.
    if s.file_menu.firing {
        return;
    }
    // Taken for every command, so a note never outlives the command that made it. A command that fired its
    // events itself is done.
    if std::mem::take(&mut s.file_menu.events_fired) {
        return;
    }
    let events = command_events(s, id);
    if !events.is_empty() {
        let events: Vec<&str> = events.iter().map(String::as_str).collect();
        fire_events(s, &events);
    }
}

/// The commands that `id` now runs on behalf of (`FileMenuState::requested`): the one that was asked for, and the
/// one that one was run for in turn.
pub(crate) fn asked_for(s: &Session, id: &str) -> Vec<String> {
    let mut commands = vec![id.to_owned()];
    let mut at = 0;
    while let Some(command) = commands.get(at).cloned() {
        for (asked, runs) in &s.file_menu.requested {
            if *runs == command && !commands.contains(asked) {
                commands.push(asked.clone());
            }
        }
        at += 1;
    }
    commands.remove(0);
    commands
}

/// The events command `id` stands for, as [`fire_command_events`] fires them.
fn command_events(s: &Session, id: &str) -> Vec<String> {
    let mut events: Vec<String> = Vec::new();
    for command in std::iter::once(id.to_owned()).chain(asked_for(s, id)) {
        let command = command.as_str();
        let builtin = match command {
            // A document a script makes is not the user's New Document.
            "file.new" if s.recording.script_depth > 0 => None,
            "file.new" => Some("newDocument"),
            "file.close" | "file.closeAll" | "file.closeOthers" => Some("closeDocument"),
            _ => None,
        };
        // A custom event (#26531) fires when the command its stored event names runs, also when that command is a
        // built-in event too. Only a command of the registry is one: the app shell's open and save jobs carry the
        // ids `file.open` and `file.save` for every open and save it does (Save As, Save a Copy and an automation
        // save too), so they are not the command the user ran, and the shell reports them itself
        // ([`document_opened`], [`document_saved`]).
        let custom = (crate::commands::find(command).is_some() && s.prefs().script_events.custom.iter().any(|c| c.label == command)).then_some(command);
        for event in builtin.into_iter().chain(custom) {
            if !events.iter().any(|known| known == event) {
                events.push(event.to_owned());
            }
        }
    }
    events
}

/// Whether running command `id` would fire a script now, with the events [`fire_command_events`] fires for it (its
/// built-in and custom events, and those of the command it repeats). A shell that holds the document still while it
/// shows it (the comparison with the opened image) asks before it runs a command whose scripts can edit.
pub fn command_has_scripts(s: &Session, id: &str) -> bool {
    if s.file_menu.firing {
        return false;
    }
    let mut events = command_events(s, id);
    // Last Filter runs as the filter it repeats.
    if let Some((repeated, _)) = crate::registry::hooks().redirect.iter().find_map(|redirect| redirect(s, id, &Value::Null)) {
        for event in command_events(s, &repeated) {
            if !events.contains(&event) {
                events.push(event);
            }
        }
    }
    let events: Vec<&str> = events.iter().map(String::as_str).collect();
    !events.is_empty() && !bindings_for(s, &events).is_empty()
}

/// App shell hooks for the events only it sees.
pub fn document_opened(s: &mut Session) {
    fire_event(s, "openDocument");
}

/// After the shell saved document `doc`: Save Document scripts and Image Assets.
/// The script runs first and may close or reorder tabs, so asset generation resolves the saved
/// document's identity again: a script that closed a different tab must not skip its assets, and
/// one that closed the saved document must not generate a replacement tab's (#11121).
pub fn document_saved(s: &mut Session, doc: photocraft_doc::DocId) -> Option<Value> {
    fire_event(s, "saveDocument");
    let index = s.documents().iter().position(|st| st.doc.id == doc)?;
    crate::web_cmds::on_saved(s, index)
}

// ---------- Create Droplet ----------

/// Resolve the enabled steps of the saved action chosen for a droplet: by name, refused when a
/// given `set` does not hold it, else by name or index.
pub(crate) fn named_action_steps(s: &Session, p: &Value, cmd: &str) -> Result<Vec<(String, Value)>> {
    crate::actions_cmds::refuse_deleted(p, "action", cmd)?;
    let index = match p.get("set").filter(|v| !v.is_null()) {
        Some(set) => {
            let set = set.as_str().ok_or_else(|| bad(cmd, "\"set\" must be a string"))?;
            let name = p.get("action").and_then(Value::as_str).ok_or_else(|| bad(cmd, "a set needs a named action"))?;
            s.actions()
                .list
                .actions()
                .iter()
                .position(|a| a.name == name && a.set.as_deref() == Some(set))
                .ok_or_else(|| bad(cmd, format!("no action named `{name}` in set `{set}`")))?
        }
        None => crate::actions_cmds::resolve(s.actions().list.actions(), p, cmd)?,
    };
    let action = s.actions().list.action(index).ok_or_else(|| bad(cmd, "the selected action no longer exists"))?;
    Ok(action.enabled_steps().map(|(_, step)| (step.command.clone(), step.params.clone())).collect())
}

/// The Play options of Create Droplet, in the dialog's order: Override Action "Open" Commands,
/// Include All Subfolders, Suppress File Open Options Dialogs, Suppress Color Profile Warnings.
const DROPLET_PLAY_OPTIONS: [&str; 4] = ["overrideOpen", "includeSubfolders", "suppressOpenOptions", "suppressWarnings"];

/// Save the chosen action's enabled steps and dependencies as a runnable droplet.
fn create_droplet(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.automate.createDroplet";
    let path = p.get("path").and_then(Value::as_str).filter(|v| !v.is_empty()).ok_or_else(|| bad(cmd, "missing \"path\" (where to save the droplet)"))?;
    let mut steps = match p.get("steps").or_else(|| p.get("action").filter(|v| v.is_array())) {
        Some(steps) => parse_steps(steps, cmd)?,
        None => named_action_steps(s, p, cmd)?,
    };
    // As in batch, the droplet's output folder replaces recorded saves, which are kept to mark the
    // result, and view steps don't apply.
    steps.retain(|(id, _)| crate::file_cmds::batch_keeps_step(id));
    let commands: Vec<_> = steps.iter().filter(|(id, _)| !crate::file_cmds::batch_save_point(id)).cloned().collect();
    check_known(&commands, cmd)?;
    // Play Action steps need their actions when the droplet runs on its own (#2794). Not under
    // `actions`: the CLI reads that key as an action set.
    let called = crate::actions_cmds::called_actions(s.actions().list.actions(), &mut steps);
    // The extension is taken as it is spelled: Browse can pick an existing `Photo.PCDROPLET`.
    let lower = path.to_ascii_lowercase();
    let path = if lower.ends_with(".pcdroplet") || lower.ends_with(".json") { path.to_string() } else { format!("{path}.pcdroplet") };
    let name = p.get("name").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| stem(&path));
    let steps_json: Vec<Value> = steps.iter().map(|(id, pr)| json!([id, pr])).collect();
    let mut options = serde_json::Map::new();
    // The Create Droplet Destination (#13711): the form's choice rides with the droplet and
    // `run_droplet` acts on it. A call that names no destination stores no key, so droplets
    // written by earlier builds, and by API calls without the choice, keep running as Folder.
    let dest_choice = match p.get("destination").filter(|v| !v.is_null()) {
        None => None,
        Some(Value::String(value)) if matches!(value.as_str(), "none" | "folder" | "saveAndClose") => {
            options.insert("destination".into(), json!(value.as_str()));
            Some(value.as_str())
        }
        Some(_) => return Err(bad(cmd, "\"destination\" must be \"none\", \"folder\" or \"saveAndClose\"")),
    };
    // `overrideSaveAs` is the form's Override Action "Save As" Commands tick, stored as the issue
    // asks. The hosted form answers the untouched box with false, so only a ticked box is stored:
    // an off box must mean exactly today's run, which stored no such key. `run_droplet` does not
    // act on either state (not measured for droplet runs, see #13711).
    if p.get("overrideSaveAs").and_then(Value::as_bool) == Some(true) {
        options.insert("overrideSaveAs".into(), json!(true));
    }
    for k in ["output", "format", "quality", "suffix"] {
        // "output" rides only with a folder droplet (#13711 review): neither a none nor a
        // saveAndClose run ever reads a folder, and a stored destination of none or saveAndClose
        // only exists in droplets written by this code, so leaving the key out keeps behaviour.
        if k == "output" && matches!(dest_choice, Some("none" | "saveAndClose")) {
            continue;
        }
        if let Some(v) = p.get(k) {
            options.insert(k.into(), v.clone());
        }
    }
    // The launcher choice travels with the droplet. A run has to know whether the `.command` name
    // next to this file belongs to the droplet before it may write its error log there, and the file
    // itself cannot say: the droplet's own earlier log can be sitting at that very path (#15869
    // review). Only a choice that was given is stored, so a droplet saved without the key keeps the
    // options it had before and takes this command's own default.
    if let Some(shim @ Value::Bool(_)) = p.get("shim") {
        options.insert("shim".into(), shim.clone());
    }
    // The Errors dropdown (#13713): the choice becomes the policy Batch already reads, so a droplet
    // saved without it keeps today's behaviour (go on after a failure, write no log).
    match p.get("errors") {
        None | Some(Value::Null) => {}
        Some(Value::String(mode)) => match mode.as_str() {
            "stop" => {
                options.insert("stopOnError".into(), json!(true));
            }
            "log" => {
                options.insert("stopOnError".into(), json!(false));
                // Type-checked where it is stored, the way Batch's own policy parse reads it: a run
                // takes the saved value with `as_str`, so a number saved here would later write no
                // log and report no error. `null` stays "not given", as elsewhere in this command.
                match p.get("errorLog") {
                    None | Some(Value::Null) => {}
                    Some(path @ Value::String(_)) => {
                        options.insert("errorLog".into(), path.clone());
                    }
                    Some(_) => return Err(bad(cmd, "\"errorLog\" must be a file path string")),
                }
            }
            other => return Err(bad(cmd, format!("\"errors\" is \"stop\" or \"log\", not `{other}`"))),
        },
        Some(_) => return Err(bad(cmd, "\"errors\" must be \"stop\" or \"log\"")),
    }
    // The dialog's Play checkboxes are saved with the droplet, which hands them to each run.
    for k in DROPLET_PLAY_OPTIONS {
        match p.get(k) {
            None | Some(Value::Null) => {}
            Some(Value::Bool(on)) => {
                options.insert(k.into(), json!(on));
            }
            Some(_) => return Err(bad(cmd, format!("\"{k}\" must be true or false"))),
        }
    }
    let mut droplet = json!({"photocraftDroplet": 1, "name": name, "action": {"name": name, "steps": steps_json}, "options": options});
    if !called.is_empty() {
        droplet["calledActions"] = json!(called);
    }
    let text = serde_json::to_string_pretty(&droplet).unwrap_or_default();
    write_file(&path, text.as_bytes())?;
    // A none droplet writes no shim (#13711 review): its shim calls `photocraft-cli droplet`, and
    // a headless run of a none droplet is always refused - a launcher built from it could only
    // ever print that refusal.
    let asked = p.get("shim").and_then(Value::as_bool);
    let shim = dest_choice != Some("none") && asked.unwrap_or(cfg!(unix) || cfg!(windows));
    let mut out = json!({"path": path, "shim": null, "steps": steps.len()});
    if shim {
        match write_shim(&path) {
            Ok((shim_path, warning)) => {
                out["shim"] = json!(shim_path);
                // Written, but for a CLI that was not found (#25039): the launcher works only once one
                // is installed, and the answer says so.
                if let Some(warning) = warning {
                    out["shimWarning"] = json!(warning);
                }
            }
            Err(e) if asked.is_none() => {
                // The droplet itself is saved; a launcher nobody asked for by name that could not
                // be written (no photocraft-cli.exe found on Windows) is reported, not failed on.
                out["shimWarning"] = json!(format!("the droplet was saved, but no drop launcher was written: {e}"));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(out)
}

/// The droplet path as the launcher names it: canonicalised, so a droplet reached through two
/// spellings gets one launcher.
#[cfg(not(windows))]
fn canonical_droplet(droplet: &str) -> String {
    std::fs::canonicalize(droplet).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| droplet.to_string())
}

/// The launcher that belongs to a canonicalised droplet path, next to it: the `.command` script on
/// macOS, the `.desktop` entry on other Unix systems (#25039). `create_droplet` writes it
/// (`write_shim`); a run needs the same name to keep its error log off it.
#[cfg(not(windows))]
fn launcher_for(canonical_droplet: &str) -> String {
    format!("{}.{LAUNCHER_SUFFIX}", canonical_droplet.trim_end_matches(".pcdroplet").trim_end_matches(".json"))
}

/// The suffix of [`launcher_for`]'s name.
#[cfg(not(windows))]
const LAUNCHER_SUFFIX: &str = if cfg!(target_os = "macos") { "command" } else { "desktop" };

/// The launcher name `create_droplet` gives the droplet at `droplet`: the `.command` script on
/// macOS, the `.desktop` entry on other Unix systems.
#[cfg(not(windows))]
fn droplet_launcher(droplet: &str) -> String {
    launcher_for(&canonical_droplet(droplet))
}

/// The launcher name `create_droplet` gives the droplet at `droplet`: on Windows the `.lnk` shortcut
/// named after the droplet's full file name (`write_windows_shortcut`).
#[cfg(windows)]
fn droplet_launcher(droplet: &str) -> String {
    let abs = std::path::absolute(droplet).map_or_else(|_| droplet.to_string(), |abs| abs.to_string_lossy().into_owned());
    format!("{abs}.lnk")
}

/// Does this droplet have a launcher of its own, by its own record: the `"shim"` choice saved with it,
/// or `create_droplet`'s default where the key is absent (written on Unix and Windows). A file at
/// the launcher path proves nothing - it may be the log an earlier run of this very droplet left there
/// (#15869 review).
fn launcher_expected(options: &Value) -> bool {
    options.get("shim").and_then(Value::as_bool).unwrap_or(cfg!(unix) || cfg!(windows))
}

/// The launchers of a droplet that is about to run, when the droplet's record says it has one AND the
/// file at a launcher name really is a launcher (see [`is_a_launcher`]). A droplet that was told not
/// to generate a launcher keeps the `.command` name free for the log its Errors row chose, and a
/// droplet whose launcher was deleted can log there too: the protection is for the launcher, not for
/// whatever file happens to carry the name - once a run has logged there, the next run of the same
/// droplet has to update that log rather than read it as a launcher (#15869 review, third round).
/// On Linux this also covers the `.command` script that builds before #25039 wrote there, so a droplet
/// made by one of them keeps that launcher too.
fn launchers_of_droplet(droplet: &str, options: &Value) -> Vec<String> {
    if !launcher_expected(options) {
        return Vec::new();
    }
    std::iter::once(droplet_launcher(droplet)).chain(legacy_launcher(droplet)).filter(|name| is_a_launcher(name)).collect()
}

/// The `.command` script that builds before #25039 wrote beside a Linux droplet.
#[cfg(all(unix, not(target_os = "macos")))]
fn legacy_launcher(droplet: &str) -> Option<String> {
    Some(format!("{}.command", canonical_droplet(droplet).trim_end_matches(".pcdroplet").trim_end_matches(".json")))
}

/// Elsewhere the launcher kept its name.
#[cfg(not(all(unix, not(target_os = "macos"))))]
fn legacy_launcher(_: &str) -> Option<String> {
    None
}

/// The first 20 bytes of every Shell Link (`.lnk`): its header size, then LinkCLSID
/// 00021401-0000-0000-C000-000000000046 (`shell_link` writes them).
const SHELL_LINK_HEADER: [u8; 20] = [0x4C, 0, 0, 0, 0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// What `write_shim` puts on the second line of every launcher it writes, and what a run looks for
/// before it protects a `.command` name. The writer and the reader name the same line so they cannot
/// drift apart.
const SHIM_MARKER: &str = "# PhotoCraft droplet: runs the action on the files given (or dropped).";

/// Is the file at this path a launcher? A launcher announces itself: `write_shim`'s marker line, or the
/// `#!` first line that a launcher from an earlier build, or one a person wrote by hand, always
/// carries, or on Windows the Shell Link header `write_windows_shortcut` starts with. A droplet's own
/// log at that name announces nothing of the kind - it is UTF-16 big-endian
/// with a `FE FF` BOM (see `file_cmds::encode_droplet_error_log`) - so a run reading its own earlier
/// log updates it instead of protecting it. A missing file, or one that cannot be read, is no launcher
/// either.
fn is_a_launcher(path: &str) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    // Only the head of the file matters: a launcher announces itself on its first two lines, and a
    // log of an earlier run can be long.
    let mut head = [0u8; 512];
    let Ok(kept) = std::io::Read::read(&mut file, &mut head) else { return false };
    if head[..kept].starts_with(&SHELL_LINK_HEADER) {
        return true;
    }
    let head = String::from_utf8_lossy(&head[..kept]);
    head.contains(SHIM_MARKER) || head.lines().next().is_some_and(|line| line.starts_with("#!"))
}

/// A tiny shell script next to the droplet: drop files on it (or pass them) to run the droplet.
#[cfg(target_os = "macos")]
fn write_shim(droplet: &str) -> Result<(String, Option<String>)> {
    let abs = canonical_droplet(droplet);
    let shim = launcher_for(&abs);
    // Single quotes keep shell expansions inert; embedded quotes need to end the
    // quoted segment, emit a literal quote, then resume it.
    let quoted_abs = format!("'{}'", abs.replace('\'', "'\\''"));
    let body = format!(
        r#"#!/bin/sh
{SHIM_MARKER}
if [ -n "${{PHOTOCRAFT_CLI:-}}" ]; then
  cli="$PHOTOCRAFT_CLI"
elif [ -x /Applications/PhotoCraft.app/Contents/MacOS/photocraft-cli ]; then
  cli=/Applications/PhotoCraft.app/Contents/MacOS/photocraft-cli
elif [ -x "$HOME/Applications/PhotoCraft.app/Contents/MacOS/photocraft-cli" ]; then
  cli="$HOME/Applications/PhotoCraft.app/Contents/MacOS/photocraft-cli"
else
  cli=photocraft-cli
fi
exec "$cli" droplet {quoted_abs} "$@"
"#
    );
    crate::file_cmds::write_file(&shim, body.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The shim only has to run as the user who created it; 0o755 would also let every other
        // local account read and execute it.
        let _ = std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o700));
    }
    Ok((shim, None))
}

/// Linux (and other Unix desktops) launcher for the droplet (#25039): a desktop entry
/// `<name>.desktop` beside it. File managers start an application entry with the files dropped on it
/// in place of its `%F`, which a plain shell script never received. The entry calls the CLI that
/// [`unix_cli`] finds when the droplet is written; with none found it calls `photocraft-cli` from
/// PATH and the answer warns that the launcher needs one installed. Executable, so file managers
/// that ask before starting an entry from an ordinary folder can treat it as a trusted launcher.
#[cfg(all(unix, not(target_os = "macos")))]
fn write_shim(droplet: &str) -> Result<(String, Option<String>)> {
    let var = |key: &str| std::env::var_os(key);
    let exe = std::env::current_exe().ok();
    let (cli, warning) = match unix_cli(&var, exe.as_deref().and_then(std::path::Path::parent)) {
        Some(cli) => (cli, None),
        None => (
            UnixCli { argv: vec!["photocraft-cli".into()], forward_files: false },
            Some("the drop launcher was written, but photocraft-cli was not found beside this program or on PATH; the launcher works once photocraft-cli is on PATH, or set PHOTOCRAFT_CLI to its path and create the droplet again".to_string()),
        ),
    };
    let shim = write_desktop_launcher(droplet, &cli)?;
    Ok((shim, warning))
}

/// The command line a Linux droplet launcher starts: `argv`, then `droplet <droplet>` and the dropped
/// files. `forward_files` puts the files between `@@` marks, so `flatpak run --file-forwarding`
/// hands the dropped files into the sandbox.
#[cfg(all(unix, not(target_os = "macos")))]
struct UnixCli {
    argv: Vec<String>,
    forward_files: bool,
}

/// The CLI a Linux droplet launcher starts, the first that exists of: `PHOTOCRAFT_CLI`; inside a
/// Flatpak, this app's own `photocraft-cli` through `flatpak run` (a path inside the sandbox means
/// nothing to the file manager); the running AppImage, whose `--cli` starts the CLI it carries (the
/// program's own folder is a mount that ends with the app); `photocraft-cli` beside the running
/// program `beside` (the deb and rpm packages and the release archive have both); then PATH. The
/// nightly archive carries only the app, so it finds none of these. A candidate counts only when it is
/// an executable file, and it is kept as an absolute path: the file manager starts the entry from a
/// folder of its own, where a relative PATH entry names another file or none (#25039 review).
#[cfg(all(unix, not(target_os = "macos")))]
fn unix_cli(var: &dyn Fn(&str) -> Option<std::ffi::OsString>, beside: Option<&std::path::Path>) -> Option<UnixCli> {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    const EXE: &str = "photocraft-cli";
    let set = |key: &str| var(key).filter(|value| !value.is_empty());
    let file = |path: PathBuf| {
        let runs = std::fs::metadata(&path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0);
        runs.then(|| std::path::absolute(&path).ok()).flatten().map(|abs| abs.to_string_lossy().into_owned())
    };
    let plain = |path: String| UnixCli { argv: vec![path], forward_files: false };
    if let Some(cli) = set("PHOTOCRAFT_CLI").map(PathBuf::from).and_then(file) {
        return Some(plain(cli));
    }
    if let Some(id) = set("FLATPAK_ID") {
        let mut argv: Vec<String> = ["flatpak", "run", "--command=photocraft-cli", "--file-forwarding"].map(String::from).into();
        argv.push(id.to_string_lossy().into_owned());
        return Some(UnixCli { argv, forward_files: true });
    }
    if let Some(image) = set("APPIMAGE").map(PathBuf::from).and_then(file) {
        return Some(UnixCli { argv: vec![image, "--cli".into()], forward_files: false });
    }
    let path = set("PATH");
    let mut candidates: Vec<PathBuf> = beside.map(|dir| dir.join(EXE)).into_iter().collect();
    candidates.extend(path.iter().flat_map(std::env::split_paths).map(|dir| dir.join(EXE)));
    candidates.into_iter().find_map(file).map(plain)
}

/// Writes the desktop entry of [`write_shim`] for `cli` and answers its path. The marker line comes
/// first, before the group (a comment is allowed there), so a run knows the file as a launcher.
#[cfg(all(unix, not(target_os = "macos")))]
fn write_desktop_launcher(droplet: &str, cli: &UnixCli) -> Result<String> {
    use std::os::unix::fs::PermissionsExt;
    let abs = canonical_droplet(droplet);
    let shim = launcher_for(&abs);
    let name = stem(&abs);
    let mut exec: Vec<String> = cli.argv.iter().map(|arg| exec_arg(arg)).collect();
    exec.push("droplet".into());
    exec.push(exec_arg(&abs));
    if cli.forward_files {
        exec.extend(["@@".into(), "%F".into(), "@@".into()]);
    } else {
        exec.push("%F".into());
    }
    let body = format!(
        "{SHIM_MARKER}\n[Desktop Entry]\nType=Application\nName={}\nIcon=ai.storyteller.photocraft\nExec={}\nTerminal=false\n",
        desktop_value(&name),
        exec.join(" ")
    );
    crate::file_cmds::write_file(&shim, body.as_bytes())?;
    // Only the user who created it has to start it; 0o755 would also let every other local account
    // read and execute it.
    let _ = std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o700));
    Ok(shim)
}

/// One argument of a desktop entry's `Exec` key, by the Desktop Entry specification: in double
/// quotes, with `"`, `` ` ``, `$` and `\` escaped by a backslash and `%` doubled, then written as a
/// string value (see [`desktop_value`]). The file manager hands the program the argument unchanged.
#[cfg(all(unix, not(target_os = "macos")))]
fn exec_arg(arg: &str) -> String {
    let mut quoted = String::from('"');
    for c in arg.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                quoted.push('\\');
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    desktop_value(&quoted)
}

/// A desktop entry string value: a backslash doubled and the line breaks and tab escaped, so the
/// value stays on its one line.
#[cfg(all(unix, not(target_os = "macos")))]
fn desktop_value(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t")
}

/// Windows launcher for the droplet (#13718): a shortcut `<droplet file name>.lnk` beside it that
/// starts `photocraft-cli.exe droplet "<droplet>"`. File Explorer hands the files and folders
/// dropped on a shortcut to the program it points at, after the shortcut's own arguments, with no
/// cmd.exe in between. Explorer quotes only the dropped paths that hold a space, so a `.cmd`
/// launcher let cmd.exe split a dropped `a&calc&b.png` and run `calc`, and eat the `^` of `x^y.png`;
/// through the shortcut both reach the CLI unchanged. The full droplet file name in the shortcut's
/// name keeps `a.json` and `a.pcdroplet` in one folder apart. The CLI is the one [`windows_cli`]
/// finds when the droplet is written; with none found no shortcut is written and the answer says
/// so.
#[cfg(windows)]
fn write_shim(droplet: &str) -> Result<(String, Option<String>)> {
    let var = |key: &str| std::env::var_os(key);
    let exe = std::env::current_exe().ok();
    let cli = windows_cli(&var, exe.as_deref().and_then(std::path::Path::parent)).ok_or_else(|| {
        EngineError::Other("photocraft-cli.exe was not found beside this program, in the install folders or on PATH; set PHOTOCRAFT_CLI to its path".into())
    })?;
    write_windows_shortcut(droplet, &cli).map(|link| (link, None))
}

/// Writes the shortcut of [`write_shim`] for the CLI at `cli` and answers its path.
#[cfg(windows)]
fn write_windows_shortcut(droplet: &str, cli: &std::path::Path) -> Result<String> {
    // `absolute`, not `canonicalize`: the shortcut's arguments carry the plain `C:\…` form, never
    // the `\?\` one. A Windows path holds no `"`, so the quoted argument cannot be ended early.
    let abs = std::path::absolute(droplet).map_err(|e| EngineError::Other(format!("{droplet}: {e}")))?;
    let abs = abs.to_string_lossy();
    let link = format!("{abs}.lnk");
    let bytes = shell_link(&cli.to_string_lossy(), &format!("droplet \"{abs}\""))
        .ok_or_else(|| EngineError::Other(format!("the path of photocraft-cli.exe is too long for a shortcut: {}", cli.display())))?;
    write_file(&link, &bytes)?;
    Ok(link)
}

/// The `photocraft-cli.exe` a droplet shortcut starts, the first that exists of: `PHOTOCRAFT_CLI`,
/// the folder of the running program `beside` (an installed app has both exes side by side), the
/// per-user install folder (`%LOCALAPPDATA%\Programs\ArtCraft\PhotoCraft`), the per-machine ones
/// (`%ProgramFiles%` and `%ProgramFiles(x86)%`, each with `ArtCraft\PhotoCraft`; the 64-bit MSI's
/// default machine folder is the x86 one, `packaging/windows/install-policy.wxi`), then PATH. The
/// installer does not add its folder to PATH, so PATH alone misses a default install.
#[cfg(windows)]
fn windows_cli(var: &dyn Fn(&str) -> Option<std::ffi::OsString>, beside: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    const EXE: &str = "photocraft-cli.exe";
    let set = |key: &str| var(key).filter(|value| !value.is_empty());
    let install = |key: &str, sub: &str| set(key).map(|root| PathBuf::from(root).join(sub).join(EXE));
    let path = set("PATH");
    let mut candidates: Vec<PathBuf> = set("PHOTOCRAFT_CLI").map(PathBuf::from).into_iter().collect();
    candidates.extend(beside.map(|dir| dir.join(EXE)));
    candidates.extend(install("LOCALAPPDATA", r"Programs\ArtCraft\PhotoCraft"));
    candidates.extend(install("ProgramFiles", r"ArtCraft\PhotoCraft"));
    candidates.extend(install("ProgramFiles(x86)", r"ArtCraft\PhotoCraft"));
    candidates.extend(path.iter().flat_map(std::env::split_paths).map(|dir| dir.join(EXE)));
    candidates.into_iter().find(|candidate| candidate.is_file())
}

/// A Shell Link (`.lnk`, the MS-SHLLINK format) that starts `target` with `args`: the header, the
/// arguments as UTF-16 string data and the target in an environment-variable block, a form the
/// shell resolves without an item-id list or link info. `None` when `target` does not fit the
/// block's 260 UTF-16 units or `args` the string data's count.
#[cfg(windows)]
fn shell_link(target: &str, args: &str) -> Option<Vec<u8>> {
    const HAS_ARGUMENTS: u32 = 0x20;
    const IS_UNICODE: u32 = 0x80;
    const HAS_EXP_STRING: u32 = 0x200;
    const SHOW_NORMAL: u32 = 1;
    const TARGET_UNITS: usize = 260;
    let target_units: Vec<u16> = target.encode_utf16().collect();
    let arg_units: Vec<u16> = args.encode_utf16().collect();
    if target_units.len() >= TARGET_UNITS {
        return None;
    }
    let arg_count = u16::try_from(arg_units.len()).ok()?;
    let mut out = Vec::with_capacity(0x4C + 2 + 2 * arg_units.len() + 0x314 + 4);
    // ShellLinkHeader: its size, LinkCLSID 00021401-0000-0000-C000-000000000046, the flags, then
    // file attributes, three file times, file size and icon index (all zero), the show command,
    // and hot key and reserved fields (zero).
    out.extend(0x4Cu32.to_le_bytes());
    out.extend([0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
    out.extend((HAS_ARGUMENTS | IS_UNICODE | HAS_EXP_STRING).to_le_bytes());
    out.extend([0u8; 4 + 3 * 8 + 4 + 4]);
    out.extend(SHOW_NORMAL.to_le_bytes());
    out.extend([0u8; 2 + 2 + 4 + 4]);
    // COMMAND_LINE_ARGUMENTS: a count of UTF-16 units, then the units.
    out.extend(arg_count.to_le_bytes());
    out.extend(arg_units.iter().flat_map(|unit| unit.to_le_bytes()));
    // EnvironmentVariableDataBlock: size, signature, the target in 260 ANSI bytes (ASCII here, any
    // other character as `?`; the shell reads the UTF-16 copy) and in 260 UTF-16 units.
    out.extend(0x314u32.to_le_bytes());
    out.extend(0xA000_0001u32.to_le_bytes());
    let mut ansi = [0u8; TARGET_UNITS];
    for (slot, c) in ansi.iter_mut().zip(target.chars()) {
        *slot = if c.is_ascii() { u8::try_from(c).unwrap_or(b'?') } else { b'?' };
    }
    out.extend(ansi);
    let mut wide = [0u16; TARGET_UNITS];
    wide[..target_units.len()].copy_from_slice(&target_units);
    out.extend(wide.iter().flat_map(|unit| unit.to_le_bytes()));
    // TerminalBlock.
    out.extend(0u32.to_le_bytes());
    Some(out)
}
#[cfg(target_arch = "wasm32")]
fn write_shim(_: &str) -> Result<(String, Option<String>)> {
    Err(EngineError::Other("no file system on the web".into()))
}

#[derive(Default)]
struct DropletExportNoticeSources(bool);

/// The Batch invocation made by a Folder droplet can add source paths to its export notices.
pub(crate) fn take_droplet_export_notice_sources(s: &mut Session) -> bool {
    s.slot_mut::<DropletExportNoticeSources>().is_ok_and(|slot| std::mem::take(&mut slot.0))
}

/// Runs a droplet file on inputs (files and/or folders).
fn run_droplet(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.automate.runDroplet";
    // Checked before the droplet file is read, so a droplet that runs itself stops at the limit.
    crate::file_cmds::check_batch_depth(s, cmd)?;
    let path = p.get("droplet").or_else(|| p.get("path")).and_then(Value::as_str).ok_or_else(|| bad(cmd, "missing \"droplet\""))?;
    let v: Value = serde_json::from_slice(&read_file(path)?).map_err(|e| bad(cmd, format!("{path}: {e}")))?;
    if v.get("photocraftDroplet").is_none() {
        return Err(bad(cmd, format!("{path} is not a PhotoCraft droplet")));
    }
    let steps = v.get("action").and_then(|a| a.get("steps")).cloned().ok_or_else(|| bad(cmd, "droplet has no action"))?;
    let opts = v.get("options").cloned().unwrap_or(json!({}));
    // Where the run writes (the Create Droplet Destination dropdown, #13711), stored with the
    // droplet. A droplet written before the change names no destination: it runs as Folder, which
    // is exactly what it does today.
    let destination = match opts.get("destination") {
        None | Some(Value::Null) => "folder",
        Some(Value::String(value)) if matches!(value.as_str(), "none" | "folder" | "saveAndClose") => value.as_str(),
        Some(_) => return Err(bad(cmd, "the droplet's \"destination\" must be \"none\", \"folder\" or \"saveAndClose\"")),
    };
    if destination == "saveAndClose" && p.get("output").is_some_and(|value| !value.is_null()) {
        return Err(bad(cmd, "Save and Close writes to the input files. Omit the output folder (--out in the CLI)."));
    }
    // A droplet saved before Include All Subfolders existed has no key and lists a folder's own images.
    let include_subfolders = match opts.get("includeSubfolders") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(bad(cmd, format!("{path}: \"includeSubfolders\" must be true or false"))),
    };
    let mut output = p.get("output").or_else(|| opts.get("output")).and_then(Value::as_str).map(str::to_string);
    // Without a chosen output the results go next to the first input.
    let default_output = |first: &str| {
        let first = std::path::Path::new(first);
        join(&first.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(), "droplet-output")
    };
    let mut inputs: Vec<String> = Vec::new();
    let raw: Vec<String> = match p.get("input").or_else(|| p.get("files")) {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Some(Value::String(one)) => vec![one.clone()],
        _ => return Err(bad(cmd, "missing \"input\" (files or folders)")),
    };
    for i in raw {
        if std::path::Path::new(&i).is_dir() {
            // The subfolder walk doesn't go into the output folder below a dropped one, so a rerun
            // doesn't take its results as inputs: the chosen one, else the first input's default,
            // else this folder's own `droplet-output`, which then becomes the output. A dropped
            // folder is taken as given, as without the walk (and as Batch takes an input folder
            // that is also its output).
            let skip = output.clone().or_else(|| inputs.first().map(|first| default_output(first))).unwrap_or_else(|| join(&i, "droplet-output"));
            let found = folder_images(&i, include_subfolders, &skip, cmd)?;
            if include_subfolders && output.is_none() && !found.is_empty() {
                output = Some(skip);
            }
            inputs.extend(found)
        } else if crate::file_cmds::openable_name(&i) {
            inputs.push(i)
        }
    }
    if inputs.is_empty() {
        return Err(bad(cmd, "no input images"));
    }
    // A droplet that logs errors writes the log itself, so its frame lines say Droplet (#13713).
    // Batch is deliberately not given `errorLog`: its own log rules (#13665) stay untouched.
    let error_log = opts.get("errorLog").and_then(Value::as_str).filter(|path| !path.trim().is_empty()).map(str::to_string);
    // Destination None never reaches Batch (#13711): it keeps the opened documents here and writes
    // nothing but the error log, and a headless run of it is refused - see `run_droplet_open`. The
    // Errors choice applies to it as to the other destinations.
    if destination == "none" {
        let stop_on_error = opts.get("stopOnError").and_then(Value::as_bool).unwrap_or(false);
        let mut result = run_droplet_open(s, cmd, path, &steps, &inputs, v.get("calledActions"), stop_on_error)?;
        if let Some(log) = error_log {
            write_droplet_log(&mut result, &log, &inputs, &[], path, &opts);
        }
        return Ok(result);
    }
    let mut bp = json!({"steps": steps, "input": inputs, "format": opts.get("format").cloned().unwrap_or(json!("same"))});
    let output = if destination == "saveAndClose" {
        // Batch's Save and Close (#13659) uses each source's own format and path. A stored output
        // folder has no effect, and an explicit output folder was refused before finding inputs.
        bp["destination"] = json!("saveAndClose");
        Value::Null
    } else {
        // The folder the call or the droplet chose, else the one the Include All Subfolders walk
        // settled on above, else next to the first input.
        let output = output.unwrap_or_else(|| default_output(&inputs[0]));
        bp["output"] = json!(&output);
        json!(output)
    };
    if let Some(name) = v.get("action").and_then(|action| action.get("name")).or_else(|| v.get("name")) {
        bp["action"] = name.clone();
    }
    // Override Open is saved with the droplet: a recorded Open then reads each dropped input, and the
    // two Suppress options open the inputs as Batch does with them; Include All Subfolders was applied
    // above, where the dropped folders became files. The Errors dropdown's stopOnError goes with them,
    // so a droplet stops or goes on as saved (#13713). The stored Override "Save As" tick is not passed
    // on: its effect during a droplet run is not measured (#13711), so the run keeps today's Batch
    // behaviour exactly.
    for key in ["quality", "overrideOpen", "stopOnError", "suppressOpenOptions", "suppressWarnings"] {
        if let Some(value) = opts.get(key) {
            bp[key] = value.clone();
        }
    }
    if let Some(called) = v.get("calledActions") {
        bp["calledActions"] = called.clone();
    }
    let prior = std::mem::replace(&mut s.slot_or_default_mut::<DropletExportNoticeSources>().0, destination == "folder");
    let batch = s.execute("file.automate.batch", bp);
    s.slot_or_default_mut::<DropletExportNoticeSources>().0 = prior;
    let r = batch?;
    let mut result = json!({"droplet": path, "output": output, "files": r["files"], "errors": r["errors"]});
    for key in ["stopped", "skipped"] {
        if let Some(value) = r.get(key) {
            result[key] = value.clone();
        }
    }
    if let Some(notices) = r.get("notices") {
        result["notices"] = notices.clone();
    }
    if let Some(log) = error_log {
        let names = |key: &str| -> Vec<String> {
            r.get(key).and_then(Value::as_array).map(|list| list.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
        };
        // The results the run returned in `files` are not enough: an entry that failed has a
        // planned output Batch still protected its log against, and Batch reports that plan in
        // `plannedOutputs` so the guard can use it too (#13713 review).
        let outputs: Vec<String> = names("files").into_iter().chain(names("plannedOutputs")).collect();
        write_droplet_log(&mut result, &log, &inputs, &outputs, path, &opts);
    }
    Ok(result)
}

/// Writes a droplet's own error log (#13713) from the run's `errors`, or says in `errorLogError` why
/// it could not. The log may never replace a file of its own run: the same rule Batch applies to its
/// log (#13665), checked against the dropped inputs, the run's outputs (written or planned) and the
/// droplet being run. The droplet file is in neither of the first two lists: a dropped folder only
/// contributes images and Batch never writes a result under the droplet's name, so a droplet saved
/// with its log aimed at its own file replaced its definition and the next run of it could no
/// longer be read (#13713 review).
/// The `.command` launcher saved next to the droplet is protected too: it is no image, no result and
/// not the definition, so a log aimed at it wrote UTF-16 log bytes over the shell script and the next
/// launch had no script to run (#15869 review). Whether the droplet has one comes from its own record
/// and the file's own first lines, see [`launchers_of_droplet`].
fn write_droplet_log(result: &mut Value, log: &str, inputs: &[String], outputs: &[String], droplet: &str, options: &Value) {
    let none = Vec::new();
    let entries = crate::file_cmds::error_log_entries(result.get("errors").and_then(Value::as_array).unwrap_or(&none));
    let bytes = crate::file_cmds::encode_droplet_error_log(entries.iter().map(|(file, error)| (file.as_str(), error.as_str())));
    let launchers = launchers_of_droplet(droplet, options);
    let mut protected = inputs.iter().chain(outputs).chain(&launchers).map(String::as_str).chain(std::iter::once(droplet));
    if protected.any(|file| crate::file_cmds::same_destination(log, file)) {
        result["errorLogError"] = json!(crate::file_cmds::ERROR_LOG_CONFLICT);
    } else if let Err(error) = write_file(log, &bytes) {
        result["errorLogError"] = json!(error.to_string());
    }
}

/// Destination None of the Create Droplet dialog (#13711), run in the app: each input opens as a
/// document of this session, the action's steps play on it, and nothing is written - the tab stays
/// open and changed, its last History state the action's step. Only the running app can keep those
/// tabs: the desktop and web shells attach a preset store to their session once it loads
/// (`crate::preset_store`), the headless sessions (`photocraft-cli droplet`, MCP, tests) never do,
/// and there the run is refused with an error naming the app instead of opening documents nobody
/// will see. (The shells attach the store a few frames into startup; a droplet drop or a menu run
/// is a user action after that, and an early refusal says so rather than guessing.)
fn run_droplet_open(s: &mut Session, cmd: &str, path: &str, steps: &Value, inputs: &[String], called: Option<&Value>, stop_on_error: bool) -> Result<Value> {
    if s.preset_store().is_none() {
        return Err(EngineError::Other(format!(
            "{cmd}: this droplet's Destination is None, which leaves the opened documents in the app: run it in the app, or give the droplet a Folder or Save and Close"
        )));
    }
    // The steps are parsed and filtered first, before any of the caller's state changes: a stored
    // droplet whose steps do not parse is refused here, and the run has installed nothing and
    // raised nothing yet (#13711 review, automate_cmds.rs:573). The steps are exactly the ones
    // Batch's folder run keeps (its retained-steps rule, quickExport included): view steps go,
    // recorded saves are skipped - they mark a destination None has none of, write nothing, and
    // leave the document changed, as Batch with no destination does.
    let steps: Vec<(String, Value)> =
        parse_steps(steps, cmd)?.into_iter().filter(|(id, _)| crate::file_cmds::batch_keeps_step(id) && id != "file.export.quickExport").collect();
    // The droplet plays from the actions it captured (#2794's rule): install them for this run, as
    // the folder path forwards `calledActions` to Batch, so a Play Action step cannot fall back to
    // - or play a wrong same-named action of - the app's live list.
    let embedded = parse_called_actions(called, cmd)?.map(|actions| ActionList::from_file(ActionsFile::new(actions, Vec::new())));
    let previous_called = std::mem::replace(&mut s.actions_mut().called, embedded);
    // The folder run nests through Batch's own scratch sessions, each raised `batch_depth`; this
    // run plays in the caller's session, so it raises the depth itself and hands it back - a
    // droplet that runs droplets stops at `MAX_BATCH_DEPTH` with the shared error text instead of
    // opening one document per level until the stack or memory runs out (#13711 review HIGH-1).
    let previous_depth = s.recording.batch_depth;
    s.recording.batch_depth = previous_depth.saturating_add(1);
    let mut errors = Vec::new();
    let mut stopped = None;
    for (index, input) in inputs.iter().enumerate() {
        let ran = (|| -> Result<()> {
            // The shared open core, as File > Open and Batch's scratch run use it: import options,
            // Raw Defaults resolution, the Color Settings policy and the read-only source mark -
            // not a bare import (#13711 review MEDIUM-3).
            crate::file_cmds::open_bytes_as(s, &file_name(input), &read_file(input)?, None, Some(input.clone()))?;
            for (id, params) in &steps {
                if crate::file_cmds::batch_save_point(id) {
                    continue;
                }
                // A droplet run inside a script charges each step to the script's total, as Batch does.
                if s.recording.script_depth > 0 {
                    if s.recording.script_steps >= MAX_SCRIPT_STEPS {
                        return Err(EngineError::Other(format!("the script ran more than {MAX_SCRIPT_STEPS} steps in all (scripts calling scripts)")));
                    }
                    s.recording.script_steps += 1;
                }
                let params = crate::actions_cmds::playback_params(s, id, params)?;
                let response = s.with_stored_values(true, |s| s.execute(id, params))?;
                // A nested batch, droplet or played action that hit the nesting or shared playback
                // limit fails this input too, instead of letting it pass as processed - Batch's own
                // step-loop promotion, mirrored so the stop reaches the outermost answer.
                if let Some(limit) = crate::actions_cmds::limit_stop(&response) {
                    return Err(EngineError::BatchLimit(limit));
                }
                if let Some(error) = crate::actions_cmds::nested_failure(id, &response) {
                    return Err(EngineError::Other(error));
                }
            }
            Ok(())
        })();
        if let Err(error) = ran {
            errors.push(open_run_failure(input, &error));
            // Stop for Errors (#13713): the run ends at the first failing input, and the inputs
            // not reached are reported as Batch reports them.
            if stop_on_error {
                stopped = Some((input.clone(), inputs.get(index + 1..).unwrap_or_default().to_vec()));
                break;
            }
        }
    }
    s.recording.batch_depth = previous_depth;
    s.actions_mut().called = previous_called;
    let mut result = json!({"droplet": path, "output": null, "files": [], "errors": errors});
    if let Some((at, skipped)) = stopped {
        result["stopped"] = json!(at);
        result["skipped"] = json!(skipped);
    }
    Ok(result)
}

/// The `errors` entry of a Destination None input that failed. A limit stop carries the mark
/// Batch's FileFailure puts on it, so the next enclosing run (and its parent through `limit_stop`)
/// promotes it instead of swallowing it.
fn open_run_failure(input: &str, error: &EngineError) -> Value {
    let mut entry = json!({"file": input, "error": error.to_string()});
    if matches!(error, EngineError::BatchLimit(_)) {
        entry["limit"] = json!(true);
    }
    entry
}

/// The images a dropped folder contributes: its own, sorted by name, or with Include All
/// Subfolders also every subfolder's, depth first as Batch walks them, without going into the
/// subfolder `skip` (the output). Results land flat in the output folder, so a later image
/// replaces an earlier one of the same name.
fn folder_images(dir: &str, include_subfolders: bool, skip: &str, cmd: &str) -> Result<Vec<String>> {
    if !include_subfolders {
        return list_images(dir);
    }
    Ok(crate::file_cmds::list_images_tree(dir, skip, cmd)?.into_iter().map(|input| input.path).collect())
}

// ---------- Statistics ----------

fn statistics(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.scripts.statistics";
    let mode = p.get("mode").or_else(|| p.get("stackMode")).and_then(Value::as_str).unwrap_or("mean");
    let sm = photocraft_doc::StackMode::ALL
        .into_iter()
        .find(|m| m.id().eq_ignore_ascii_case(mode))
        .ok_or_else(|| bad(cmd, format!("unknown stack mode `{mode}`")))?;
    let input = p.get("input").or_else(|| p.get("paths")).cloned().ok_or_else(|| bad(cmd, "missing \"input\" (files or a folder)"))?;
    let align = p.get("align").and_then(Value::as_bool).unwrap_or(false);
    let r = s.execute("file.scripts.loadFilesIntoStack", json!({"paths": input, "align": align, "createSmartObject": true}))?;
    let n = r["layers"].as_u64().unwrap_or(0);
    let id = s.active().and_then(|d| d.doc.layers.first().map(|l| l.id)).ok_or(EngineError::NoDocument)?;
    s.select_layer(id)?;
    s.execute(&format!("layer.smartObjects.stackMode.{}", sm.id()), json!({"layer": id.0}))?;
    Ok(json!({"document": s.active_index(), "layer": id.0, "images": n, "mode": sm.id()}))
}

// ---------- Contact Sheet II ----------

fn units_px(v: f64, unit: &str, res: f64) -> f64 {
    match unit {
        "cm" => v * res / 2.54,
        "mm" => v * res / 25.4,
        "px" | "pixels" => v,
        _ => v * res,
    }
}

/// Contact Sheet II's images, one list per run of sheets. A folder `input` lists its own images by
/// name and, with `includeSubfolders` (default on), then each subfolder's depth first, each level
/// by name, bounded as Batch's walk is ([`list_images_tree`]: depth and file limits, a folder
/// reached twice through a link walked once). `groupByFolder` (default off) makes each folder
/// that has images its own list, so it starts on a new sheet. An array `input` is one list in its
/// own order, whatever the two flags say.
fn contact_sheet_sources(p: &Value, cmd: &str) -> Result<Vec<Vec<String>>> {
    let flag = |key: &str, default: bool| match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, format!("\"{key}\" must be true or false"))),
    };
    let subfolders = flag("includeSubfolders", true)?;
    let by_folder = flag("groupByFolder", false)?;
    match p.get("input").or_else(|| p.get("files")) {
        Some(Value::Array(a)) => Ok(vec![a.iter().filter_map(Value::as_str).map(str::to_string).collect()]),
        Some(Value::String(dir)) if subfolders => {
            let tree = list_images_tree(dir, "", cmd)?;
            let paths = |run: &[crate::file_cmds::BatchInput]| run.iter().map(|i| i.path.clone()).collect::<Vec<_>>();
            // The walk lists each folder's files together, so a folder is one run of `rel_dir`.
            Ok(if by_folder { tree.chunk_by(|a, b| a.rel_dir == b.rel_dir).map(paths).collect() } else { vec![paths(&tree)] })
        }
        Some(Value::String(dir)) => Ok(vec![list_images(dir)?]),
        _ => Err(bad(cmd, "missing \"input\" (a folder or an array of files)")),
    }
}

/// Contact Sheet II's command.
pub const CONTACT_SHEET: &str = "file.automate.contactSheetII";
/// Contact Sheet II's page width and height in pixels, as the reference holds them (#13691).
pub const CONTACT_SHEET_SIZE_PX: std::ops::RangeInclusive<f64> = 100.0..=29_000.0;
/// Contact Sheet II's resolution in pixels/inch (#13691).
pub const CONTACT_SHEET_PPI: std::ops::RangeInclusive<f64> = 35.0..=1_200.0;
/// Contact Sheet II's columns and rows (#13691).
pub const CONTACT_SHEET_GRID: std::ops::RangeInclusive<f64> = 1.0..=100.0;
/// Contact Sheet II's caption size in points (#13690).
pub const CONTACT_SHEET_FONT_PT: std::ops::RangeInclusive<f64> = 4.0..=72.0;

/// A Contact Sheet II sheet's thumbnail profile, pixel format and conversion options.
type SheetSpace = (std::sync::Arc<craft_cms::Profile>, photocraft_color::PixelFormat, craft_cms::TransformOptions);

/// Starts Contact Sheet II's sheet number `page`: a white document of `size` pixels at `res` ppi, active.
/// Returns the profile the thumbnails are converted into, the sheet's pixel format and the colour
/// intent and black point compensation read once the sheet exists (a New Document script event may
/// change them while it is made).
fn contact_sheet_new(s: &mut Session, page: usize, size: [u32; 2], mode: &str, depth: i64, res: f64) -> Result<SheetSpace> {
    let name = format!("ContactSheet-{page:03}");
    // The resolution goes to `file.new`, so the sheet's Recent card shows it too.
    s.execute("file.new", json!({"width": size[0], "height": size[1], "mode": mode, "depth": depth, "background": "white", "name": name, "resolution": res}))?;
    let sheet = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let fmt = sheet.pixel_format();
    // Thumbnails go into the profile the sheet is read in (#13703).
    s.color().await_untagged(sheet);
    let to = s.color().document_profile(sheet);
    let opts = craft_cms::TransformOptions { intent: s.color().settings.intent(), bpc: s.color().settings.bpc, ..Default::default() };
    Ok((to, fmt, opts))
}

/// Ends the active Contact Sheet II sheet: with `flatten`, flattens it into one normal layer.
fn contact_sheet_finish(s: &mut Session, flatten: bool) -> Result<()> {
    if flatten {
        s.execute("layer.flattenImage", json!({}))?;
        // The reference ends a flattened sheet with a normal layer, not a Background (#13702).
        s.edit("Make Layer", |doc, active| {
            let l = doc.background_mut().ok_or(EngineError::Other("the flattened sheet has no Background layer".into()))?;
            crate::extra_cmds::unlock_background(l);
            l.name = "Contact Sheet II".into();
            *active = Some(l.id);
            Ok(())
        })?;
    }
    Ok(())
}

/// Whether Contact Sheet II runs as a job that a cancel stops. A script bound to New Document sees each sheet as it is made,
/// and an action that makes one history state joins the steps of its documents: those sheets are made in the session itself.
pub fn contact_sheet_stoppable(s: &Session) -> bool {
    !event_has_scripts(s, "newDocument") && s.action_history.is_none()
}

/// Contact Sheet II as a background job (#30910): the sheets are made in a session of the worker's own, set up as `s` is,
/// and become `s`'s documents when the run ends, also one that failed or was cancelled on the way.
fn contact_sheet(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = CONTACT_SHEET;
    let groups = contact_sheet_sources(p, cmd)?;
    if groups.iter().all(Vec::is_empty) {
        return Err(bad(cmd, "no images to place"));
    }
    if !contact_sheet_stoppable(s) {
        return contact_sheet_run(s, p, &groups, &crate::jobs::JobCtx::default());
    }
    let p = p.clone();
    let (prefs, color, tools, authorize) = (s.prefs.clone(), s.color().settings.clone(), s.tools.clone(), s.authorize);
    let work = move |ctx: &crate::jobs::JobCtx| {
        let mut sheets = Session::new();
        sheets.prefs = prefs;
        sheets.color_mut().settings = color;
        sheets.tools = tools;
        sheets.authorize = authorize;
        sheets.file_menu.firing = true;
        // The sheets are all it reads and makes, so unreadable pixels of another open document are no matter.
        ctx.checks_items();
        let reply = contact_sheet_run(&mut sheets, &p, &groups, ctx);
        let made: Vec<crate::DocState> = std::mem::take(&mut sheets.docs).into_iter().map(craft_tracked::Tracked::into_inner).collect();
        made.iter().try_for_each(|sheet| sheet.doc.scratch_health()).map_err(EngineError::Other)?;
        Ok((made, reply, ctx.clone()))
    };
    crate::jobs::run_apart(s, "Contact Sheet II", work, |s, (made, reply, ctx)| {
        let documents: Vec<usize> = made.into_iter().map(|sheet| contact_sheet_add(s, sheet)).collect();
        let mut reply = reply?;
        // Also one that came while the last sheet was being made.
        if ctx.cancelled() {
            reply["cancelled"] = json!(true);
        }
        // A cancel can leave the last sheet without an image: it was made by this run and counts as unsaved like the others.
        if reply.get("cancelled").is_some() {
            for index in &documents {
                if let Some(st) = s.docs.get_mut(*index) {
                    st.saved_revision = 0;
                }
            }
        }
        reply["documents"] = json!(documents);
        Ok(reply)
    })
}

/// Adds a sheet another session made, with its history; returns its index.
fn contact_sheet_add(s: &mut Session, mut sheet: crate::DocState) -> usize {
    let index = s.add_unsaved_document(photocraft_doc::Document::clone(&sheet.doc));
    if let Some(added) = s.active_mut() {
        // A document opened meanwhile can have the sheet's number: the sheet takes another one, and its history with it.
        let id = added.doc.id;
        if sheet.doc.id != id {
            std::sync::Arc::make_mut(sheet.doc_mut()).id = id;
            sheet.history.renumber_document(id);
            for snapshot in sheet.snapshots_mut() {
                std::sync::Arc::make_mut(&mut snapshot.doc).id = id;
            }
        }
        *added = sheet;
    }
    index
}

/// Whether to stop before image `next` (from 0) of `total`: the run was cancelled. Else reports the image as the progress.
fn contact_sheet_stops(ctx: &crate::jobs::JobCtx, next: usize, total: usize) -> bool {
    let stops = ctx.cancelled();
    if !stops {
        ctx.progress(next as f32 / total as f32, &format!("{} / {total}", next + 1));
    }
    stops
}

/// Makes the sheets for `groups` in `s`. A cancel of `ctx` stops before the next image; the sheets made so far stay.
fn contact_sheet_run(s: &mut Session, p: &Value, groups: &[Vec<String>], ctx: &crate::jobs::JobCtx) -> Result<Value> {
    let cmd = CONTACT_SHEET;
    let unit = p.get("units").and_then(Value::as_str).unwrap_or("inches");
    // The reference's ranges (#13691): a number past one, zero and negative ones included, takes the closest end; a
    // missing or non-finite one the default.
    let finite = |k: &str, d: f64| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(d);
    let [(size_lo, size_hi), (ppi_lo, ppi_hi), (grid_lo, grid_hi)] = [CONTACT_SHEET_SIZE_PX, CONTACT_SHEET_PPI, CONTACT_SHEET_GRID].map(|r| r.into_inner());
    let res = finite("resolution", 300.0).clamp(ppi_lo, ppi_hi);
    let pw = units_px(finite("width", 8.0), unit, res).round().clamp(size_lo, size_hi) as u32;
    let ph = units_px(finite("height", 10.0), unit, res).round().clamp(size_lo, size_hi) as u32;
    let cols = finite("columns", 5.0).round().clamp(grid_lo, grid_hi) as u32;
    let rows = finite("rows", 6.0).round().clamp(grid_lo, grid_hi) as u32;
    let auto = p.get("autoSpacing").and_then(Value::as_bool).unwrap_or(true);
    let across = p.get("placeAcrossFirst").and_then(Value::as_bool).unwrap_or(true);
    let rotate = p.get("rotateForBestFit").and_then(Value::as_bool).unwrap_or(false);
    let caption = p.get("caption").and_then(Value::as_bool).unwrap_or(true);
    let font = p.get("font").and_then(Value::as_str).unwrap_or(photocraft_text::fonts::DEFAULT_FAMILY).to_string();
    // The caption size is held to 4..72 pt as the reference's field holds it (#13690), zero and negative sizes
    // included; a fraction stays as typed.
    let (pt_lo, pt_hi) = CONTACT_SHEET_FONT_PT.into_inner();
    let font_pt = finite("fontSize", 12.0).clamp(pt_lo, pt_hi);
    let font_style = match p.get("fontStyle") {
        None | Some(Value::Null) => None,
        Some(Value::String(style)) => Some(style.clone()),
        Some(_) => return Err(bad(cmd, "\"fontStyle\" must be a style name")),
    };
    let flatten = p.get("flatten").and_then(Value::as_bool).unwrap_or(true);
    let mode = p.get("mode").and_then(Value::as_str).unwrap_or("rgb").to_string();
    let depth = crate::commands::int(p, "depth").unwrap_or(8);
    let caption_px = if caption { font_pt * res / 72.0 * 1.1 } else { 0.0 };
    // Cells split the page with no outer margin, in whole points: the reference's 2400 px / 5 columns
    // at 300 ppi (115.2 pt) is measured as a 479 px (115 pt) pitch (#13699). Exact cells are used
    // when whole points would drift the last image box's centre out of its exact page / n cell; the
    // box is centred in the cell above `below` (the caption strip).
    let pt = res / 72.0;
    let cell = |len: u32, n: u32, below: f64| {
        let exact = f64::from(len) / f64::from(n);
        let whole = (exact / pt + 1e-6).floor() * pt;
        (if f64::from(n - 1) * (exact - whole) < (whole - below) / 2.0 { whole } else { exact }).max(1.0)
    };
    let (cell_w, cell_h) = (cell(pw, cols, 0.0), cell(ph, rows, caption_px));
    // Each image box is inset by half the spacing on every side; auto-spacing uses 1 % of the shorter cell side.
    let auto_inset = cell_w.min(cell_h) * 0.01;
    // The inset leaves the box at least 1 px above `below`, so a wide spacing cannot push the caption out of the cell.
    let inset = |key: &str, cell: f64, below: f64| {
        let manual = if auto { None } else { p.get(key).and_then(Value::as_f64).map(|v| units_px(v, unit, res) / 2.0) };
        manual.unwrap_or(auto_inset).clamp(0.0, ((cell - below - 1.0) / 2.0).max(0.0))
    };
    let (ix, iy) = (inset("horizontal", cell_w, 0.0), inset("vertical", cell_h, caption_px));
    let box_w = (cell_w - 2.0 * ix).max(1.0);
    let box_h = (cell_h - 2.0 * iy - caption_px).max(1.0);
    let per_page = (cols * rows) as usize;
    let mut docs = Vec::new();
    let mut placed = 0usize;
    let mut errors = Vec::new();
    let mut caption_warnings = Vec::new();
    // The open sheet's profile, pixel format and conversion options, and how many images it holds. A file that
    // cannot be read uses up no cell: the sheet and the cell are taken only once a file has been read, so
    // the next image takes the cell and unreadable files alone never start a sheet. A full sheet
    // continues on the next one; with `groupByFolder` each folder also starts one.
    let mut open: Option<SheetSpace> = None;
    let mut on_sheet = 0usize;
    let total = groups.iter().map(Vec::len).sum();
    let mut next = 0usize;
    'sheets: for group in groups {
        if ctx.cancelled() {
            break;
        }
        if open.take().is_some() {
            contact_sheet_finish(s, flatten)?;
        }
        // With several lists (one per folder) each one that has files starts its own sheet, readable or not.
        if groups.len() > 1 && !group.is_empty() {
            open = Some(contact_sheet_new(s, docs.len() + 1, [pw, ph], &mode, depth, res)?);
            docs.push(s.active_index().ok_or(EngineError::NoDocument)?);
            on_sheet = 0;
        }
        for path in group {
            if contact_sheet_stops(ctx, next, total) {
                break 'sheets;
            }
            next += 1;
            let source = read_file(path).and_then(|bytes| import(&file_name(path), &bytes));
            let src = match source {
                Ok(src) => src,
                Err(e) => {
                    errors.push(json!({"file": path, "error": e.to_string()}));
                    continue;
                }
            };
            if open.is_none() || on_sheet == per_page {
                if open.take().is_some() {
                    contact_sheet_finish(s, flatten)?;
                }
                open = Some(contact_sheet_new(s, docs.len() + 1, [pw, ph], &mode, depth, res)?);
                docs.push(s.active_index().ok_or(EngineError::NoDocument)?);
                on_sheet = 0;
            }
            let Some((to, fmt, opts)) = open.clone() else { return Err(EngineError::NoDocument) };
            let k = on_sheet as u32;
            let (c, r) = if across { (k % cols, k / cols) } else { (k / rows, k % rows) };
            let x0 = f64::from(c) * cell_w + ix;
            let y0 = f64::from(r) * cell_h + iy;
            let label = stem(path);
            let caption_layout = if caption {
                let baseline = y0 + box_h + caption_px * 0.72;
                let filename = file_name(path);
                let mut text = json!({"x": x0 + box_w / 2.0, "y": baseline, "text": filename, "font": font, "size": font_pt, "align": "center", "color": [0.0, 0.0, 0.0], "name": filename});
                if let Some(style) = &font_style {
                    text["fontStyle"] = json!(style);
                }
                // Only the default 12 pt, single-line case was measured (#13700). Other sizes
                // and names that would wrap keep the existing point anchor and layout.
                let paragraph = if font_pt == 12.0 {
                    let mut paragraph = text.clone();
                    paragraph["box"] = json!([x0, y0 + box_h, box_w, 16.0 * res / 72.0]);
                    let layer = crate::type_cmds::new_text_layer(s, &paragraph, "type.create")?;
                    let layout = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).layout(&layer, res as f32);
                    (layout.lines.len() == 1 && !layout.overflows(&layer.text) && layout.bounds().is_some_and(|b| f64::from(b[2] - b[0]) <= box_w))
                        .then(|| (paragraph, photocraft_text::render::ink_bounds(&layout)))
                } else {
                    None
                };
                if let Some((paragraph, ink)) = paragraph {
                    Some((paragraph, y0 + box_h, ink))
                } else {
                    let layer = crate::type_cmds::new_text_layer(s, &text, "type.create")?;
                    let layout = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).layout(&layer, res as f32);
                    Some((text, baseline, photocraft_text::render::ink_bounds(&layout)))
                }
            } else {
                None
            };
            let row_top = (f64::from(r) * cell_h).ceil() as i32;
            let row_bottom = (f64::from(r + 1) * cell_h).floor();
            let ink_limit = caption_layout.as_ref().and_then(|(_, _, ink)| {
                let [_, top, _, bottom] = (*ink)?;
                Some((row_bottom - (bottom - top)).floor() as i32)
            });
            let thumb = (|| -> Result<(photocraft_doc::Surface, i32, i32)> {
                let mut src = src;
                crate::file_cmds::tag_exr_colorspace(s, &file_name(path), &mut src);
                // As File › Open: an untagged file is in the working space of its mode. The
                // built-in profile is the fallback when the file's own profile cannot be linked.
                let embedded = src.icc_profile.take();
                let builtin = crate::color_cmds::composite_profile(&src);
                src.icc_profile = embedded;
                // As File › Open: an untagged RGB file whose EXIF ColorSpace says sRGB is sRGB,
                // unless Ignore EXIF Profile Tag is set.
                let exif_srgb = crate::color_cmds::mode_space(src.mode) == craft_cms::ColorSpace::Rgb
                    && !s.prefs().file_handling.ignore_exif_profile_tag
                    && src.icc_profile.is_none()
                    && src.metadata.exif.as_deref().and_then(|e| photocraft_codecs::exif_color_space(e)) == Some(photocraft_codecs::EXIF_COLOR_SPACE_SRGB);
                if exif_srgb {
                    src.icc_profile = Some(craft_cms::Builtin::Srgb.profile().to_bytes());
                }
                let own = src
                    .icc_profile
                    .as_ref()
                    .and_then(|b| crate::color_cmds::profile_from_bytes(b).ok())
                    .filter(|p| p.color_space == crate::color_cmds::mode_space(src.mode));
                let off = s.color().settings.policy(src.mode) == crate::color_cmds::Policy::Off;
                s.color().await_working(None, src.mode);
                let working = s.color().working(src.mode);
                match own {
                    // Off discards a profile other than the working one; 32-bit linear files keep theirs.
                    Some(own) if off && !own.same_colors(&working) => {
                        let linear = src.depth == photocraft_color::SampleType::F32
                            && (own.same_colors(craft_cms::Builtin::LinearSrgb.profile()) || own.same_colors(craft_cms::builtin::linear_gray()));
                        if !linear {
                            src.icc_profile = None;
                        }
                    }
                    None if !off => src.icc_profile = Some(working.to_bytes()),
                    _ => {}
                }
                let mut t = Session::new();
                t.add_document(src, None);
                let (w, h) = t.active().map(|d| (f64::from(d.doc.size.width), f64::from(d.doc.size.height))).unwrap_or((1.0, 1.0));
                let fit = |w: f64, h: f64| (box_w / w).min(box_h / h);
                if rotate && fit(h, w) > fit(w, h) * 1.001 {
                    t.execute("image.imageRotation.90cw", json!({}))?;
                }
                let (w, h) = t.active().map(|d| (f64::from(d.doc.size.width), f64::from(d.doc.size.height))).unwrap_or((1.0, 1.0));
                let k = fit(w, h);
                let size = |scale: f64, height: f64| ((w * scale).round().min(box_w.floor()).max(1.0), (h * scale).round().min(height.floor()).max(1.0));
                let (mut tw, mut th) = size(k, box_h);
                let mut oy = (y0 + (box_h - th) / 2.0).round() as i32;
                if let Some(limit) = ink_limit.filter(|limit| oy + th as i32 > *limit) {
                    // Only re-fit when the caption needs more room, starting inside the row.
                    let inset_start = (y0.round() as i32).max(row_top);
                    let first = if limit > inset_start { inset_start } else { row_top };
                    let room = f64::from(limit - first).min(box_h);
                    if room >= 1.0 {
                        (tw, th) = size((box_w / w).min(room / h), room);
                        oy = first + ((room - th) / 2.0).floor() as i32;
                    }
                }
                t.execute("image.imageSize", json!({"width": tw, "height": th, "resample": "bicubic"}))?;
                let d = &t.active().ok_or(EngineError::NoDocument)?.doc;
                let buf = photocraft_compose::flatten(d);
                let ox = (x0 + (box_w - tw) / 2.0).round() as i32;
                let n = fmt.channels();
                let convert = |from: &craft_cms::Profile| -> Result<Vec<f32>> {
                    let t = craft_cms::cached(from, &to, opts).map_err(crate::color_cmds::cms_err)?;
                    let mut data = vec![0.0f32; buf.px.len() * n];
                    t.convert_f32(buf.px.as_flattened(), 4, &mut data, n, true).map_err(crate::color_cmds::cms_err)?;
                    Ok(data)
                };
                let data = convert(&s.color().composite_profile(d)).or_else(|_| convert(&builtin))?;
                let mut surf = photocraft_doc::Surface::new(fmt);
                surf.write_region(photocraft_geom::Rect::new(ox, oy, ox + tw as i32, oy + th as i32), &data);
                Ok((surf, oy, oy + th as i32))
            })();
            let (surf, image_top, image_bottom) = match thumb {
                Ok(s) => s,
                Err(e) => {
                    errors.push(json!({"file": path, "error": e.to_string()}));
                    continue;
                }
            };
            s.edit("Contact Sheet", |doc, active| {
                let mut l = Layer::new(label.clone(), LayerContent::Raster(surf));
                if !flatten {
                    // Black outside this image's existing cell. Round outward so fractional
                    // placement never clips a thumbnail's edge; store only the clipped cell,
                    // not a full-sheet mask allocation for every image (#13701).
                    let cell = photocraft_geom::Rect::new(
                        x0.floor() as i32,
                        (y0.floor() as i32).min(image_top),
                        (x0 + cell_w).ceil() as i32,
                        (y0 + box_h).ceil() as i32,
                    )
                    .intersect(&doc.bounds());
                    let mut mask = photocraft_doc::LayerMask::hide_all();
                    mask.surface = photocraft_doc::Surface::new(photocraft_color::PixelFormat::GRAY8.with_sample(fmt.sample));
                    mask.surface.fill_rect(cell, &[1.0]);
                    l.mask = Some(mask);
                }
                *active = Some(l.id);
                doc.layers.push(l);
                Ok(())
            })?;
            placed += 1;
            on_sheet += 1;
            if let Some((mut text, anchor, ink)) = caption_layout {
                if let Some([_, top, _, bottom]) = ink {
                    let lowest = f64::from(image_bottom) - top;
                    let highest = row_bottom - bottom;
                    if lowest > highest {
                        caption_warnings.push(json!({"file": path, "reason": "captionDoesNotFitRow"}));
                        continue;
                    }
                    let y = anchor.clamp(lowest, highest);
                    if let Some(b) = text.get_mut("box") {
                        b[1] = json!(y);
                    } else {
                        text["y"] = json!(y);
                    }
                }
                s.execute("type.create", text)?;
            }
        }
    }
    if open.take().is_some() {
        contact_sheet_finish(s, flatten)?;
    }
    let cancelled = ctx.cancelled();
    if docs.is_empty() && !cancelled {
        // Only unreadable files still give one white sheet.
        contact_sheet_new(s, 1, [pw, ph], &mode, depth, res)?;
        docs.push(s.active_index().ok_or(EngineError::NoDocument)?);
        contact_sheet_finish(s, flatten)?;
    }
    let mut reply = json!({"documents": docs, "pages": docs.len(), "images": placed, "errors": errors, "width": pw, "height": ph});
    if !caption_warnings.is_empty() {
        reply["captionWarnings"] = json!(caption_warnings);
    }
    if cancelled {
        reply["cancelled"] = json!(true);
    }
    Ok(reply)
}

pub fn specs() -> Vec<CommandSpec> {
    macro_rules! spec {
        ($id:expr, $label:expr, $menu:expr, $params:expr, $enabled:expr, $run:expr) => {
            CommandSpec { id: $id, label: $label, menu: $menu, shortcut: None, params: $params, enabled: $enabled, journal: true, run: $run }
        };
    }
    let native = crate::file_cmds::native;
    vec![
        spec!(
            "file.automate.contactSheetII",
            "Contact Sheet II…",
            &["File", "Automate"],
            r##"{"input":folder|[paths],"units":"inches|cm|mm|pixels"="inches","width":8,"height":10,"resolution":ppi=300,"mode":"rgb|gray|cmyk|lab"="rgb","depth":8|16=8,"columns":5,"rows":6,"placeAcrossFirst":bool=true,"autoSpacing":bool=true,"horizontal":units?,"vertical":units?,"rotateForBestFit":bool=false,"caption":bool=true (file name as caption),"font":family?,"fontStyle":style? (the family's face for the captions; none: the style type.create starts with, the regular face),"fontSize":4..72 pt=12,"flatten":bool=true,"includeSubfolders":bool=true (a folder input also takes its subfolders' images, depth first after its own),"groupByFolder":bool=false (with includeSubfolders: each folder starts a new sheet)} → {documents, pages, images, errors: [{file, error}], captionWarnings?: [{file, reason: "captionDoesNotFitRow"}], cancelled?: true (stopped before the next image: images is how many were placed, and the sheets made so far stay open)}"##,
            native,
            contact_sheet
        ),
        spec!(
            "file.automate.createDroplet",
            "Create Droplet…",
            &["File", "Automate"],
            r##"{"path":str (.pcdroplet),"steps":[[id,params]…]?,"action":name|index|[steps]? (used only when steps is absent; named actions exclude disabled steps),"set":str? (with a named action: that set's action of the name),"name":str?,"destination":"none|folder|saveAndClose"? (#13711, stored with the droplet; an omitted destination stores no key and the droplet runs as folder, as before),"output":folder? (stored only with a folder destination),"format":"same|png|jpg|…"?,"quality":0..12?,"overrideOpen":bool?,"includeSubfolders":bool?,"suppressOpenOptions":bool?,"suppressWarnings":bool? (the Play options, saved in the droplet and used by each run),"overrideSaveAs":bool? (the form's Override Action "Save As" Commands tick, stored; a run does not act on it yet),"errors":"stop|log"? (saved with the droplet as Batch's stopOnError and errorLog: stop ends a run at the first failing file, log goes on and writes the file),"errorLog":path? (with errors "log": the log the run writes; blank or absent writes none),"shim":bool=true on Unix and Windows (macOS writes <name>.command, Linux a <name>.desktop entry that takes dropped files, Windows a <droplet file name>.lnk shortcut, all calling `photocraft-cli droplet`; a none droplet gets no shim - its headless run is refused; a choice that was given is saved with the droplet, so a later run knows to keep its errorLog off that launcher)} → {path, shim, shimWarning?} (shimWarning: a launcher not asked for by "shim" could not be written, e.g. no photocraft-cli.exe found, or a Linux launcher was written but found no photocraft-cli to call; the actions its Play Action and Conditional steps call are saved in the droplet)"##,
            native,
            create_droplet
        ),
        spec!(
            "file.automate.runDroplet",
            "Run Droplet",
            &[],
            r##"{"droplet":path,"input":[files or folders],"output":folder? (default: droplet's, else <input folder>/droplet-output)} → {files, errors, notices?, stopped?, skipped? (with the droplet's stopOnError), errorLogError?} (an input whose output name was already written in the run goes to errors; the droplet's stored "destination" (#13711): folder and a stored or absent output write copies there as before, saveAndClose overwrites each input in its own format and takes no output, none opens each input in the running app, keeps it changed and writes nothing - refused in a headless session, where no app stays open; a folder gives its own images, or with the droplet's includeSubfolders also its subfolders' depth first, written flat into output, a later one replacing an earlier one of the same name; a droplet saved with errorLog writes its own log with Start Droplet / End Droplet, with every destination, refused through errorLogError when the path names a dropped input, the droplet file, the .command launcher saved with it or any output this run planned, including one whose entry failed)"##,
            native,
            run_droplet
        ),
        spec!(
            "file.scripts.statistics",
            "Statistics…",
            &["File", "Scripts"],
            r##"{"mode":"mean|median|maximum|minimum|range|summation|variance|standardDeviation|skewness|kurtosis|entropy"="mean","input":folder|[paths],"paths":folder|[paths]? (older name for input),"align":bool=false (Auto-Align first)} → new document with one stack-mode smart object"##,
            native,
            statistics
        ),
        spec!(
            "file.scripts.browse",
            "Browse…",
            &["File", "Scripts"],
            r##"{"path":script file | "script":text | "steps":[[id,params]…]} (JSON action, or one `command.id {json}` per line) → {steps, ok, results}"##,
            |_| Ok(()),
            browse
        ),
        spec!(
            "file.scripts.scriptEventsManager",
            "Script Events Manager…",
            &["File", "Scripts"],
            r##"{"enabled":bool?,"addEvent":{"name":str,"label":str}?,"add":{"event":"startApplication|newDocument|openDocument|saveDocument|closeDocument|print|export|everything|<custom label>","script":path?|"steps":[…]?,"name":str?}?,"remove":index?,"removeAll":bool?} → {enabled, bindings, events, custom}"##,
            |_| Ok(()),
            script_events
        ),
    ]
}

#[cfg(test)]
#[path = "droplet_destination_tests.rs"]
mod droplet_destination_tests;
#[cfg(test)]
#[path = "droplet_errors_tests.rs"]
mod droplet_errors_tests;
#[cfg(test)]
#[path = "droplet_linux_launcher_tests.rs"]
mod droplet_linux_launcher_tests;
#[cfg(test)]
#[path = "droplet_play_options_tests.rs"]
mod droplet_play_options_tests;
#[cfg(test)]
#[path = "droplet_skip_non_images_tests.rs"]
mod droplet_skip_non_images_tests;
#[cfg(test)]
#[path = "droplet_windows_shim_tests.rs"]
mod droplet_windows_shim_tests;
#[cfg(test)]
#[path = "automate_cmds/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "automate_cmds/contact_sheet_caption_tests.rs"]
mod contact_sheet_caption_tests;

#[cfg(test)]
#[path = "automate_cmds/contact_sheet_subfolders_tests.rs"]
mod contact_sheet_subfolders_tests;

#[cfg(test)]
#[path = "automate_cmds/contact_sheet_masks_tests.rs"]
mod contact_sheet_masks_tests;

#[cfg(test)]
#[path = "automate_cmds/contact_sheet_flatten_tests.rs"]
mod contact_sheet_flatten_tests;

#[cfg(test)]
#[path = "automate_cmds/contact_sheet_geometry_tests.rs"]
mod contact_sheet_geometry_tests;

#[cfg(test)]
#[path = "automate_cmds/contact_sheet_gray_tests.rs"]
mod contact_sheet_gray_tests;

#[cfg(test)]
#[path = "automate_cmds/contact_sheet_ranges_tests.rs"]
mod contact_sheet_ranges_tests;

#[cfg(test)]
#[path = "automate_cmds/contact_sheet_failed_file_cell_tests.rs"]
mod contact_sheet_failed_file_cell_tests;

#[cfg(test)]
#[path = "automate_cmds/contact_sheet_cancel_tests.rs"]
mod contact_sheet_cancel_tests;

#[cfg(test)]
#[path = "automate_cmds/contact_sheet_caption_font_tests.rs"]
mod contact_sheet_caption_font_tests;

#[cfg(test)]
#[path = "automate_cmds/browse_record_step_tests.rs"]
mod browse_record_step_tests;

#[cfg(test)]
#[path = "automate_cmds/duplicate_binding_tests.rs"]
mod duplicate_binding_tests;

#[cfg(test)]
#[path = "automate_cmds/script_made_doc_tests.rs"]
mod script_made_doc_tests;

#[cfg(test)]
#[path = "automate_cmds/custom_event_tests.rs"]
mod custom_event_tests;
