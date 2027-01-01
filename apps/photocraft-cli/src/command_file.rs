//! Preflight command files before opening a connection; never retry a dispatched command.
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use photocraft_automation::{AutomationError, BridgeClient, security};
use serde_json::{Value, json};

use crate::{
    CliError, Result,
    args::RunArgs,
    output::{JsonStyle, print_json},
};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_LINES: usize = 4096;
const MAX_LINE_BYTES: usize = 256 * 1024;
const MAX_DEPTH: usize = 64;
const MAX_CAPTURES: usize = 256;

struct Step {
    line: usize,
    command: String,
    params: Value,
    save_as: Option<String>,
}

fn at(line: usize, cause: impl std::fmt::Display) -> CliError {
    CliError::Other(format!("script line {line}: {cause}"))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn reference(text: &str) -> Result<Option<(&str, &str)>> {
    if !text.starts_with('$') || text.starts_with("$$") {
        return Ok(None);
    }
    let tail = text.strip_prefix('$').ok_or_else(|| CliError::Other("invalid capture reference".into()))?;
    let (name, pointer) = tail.find('/').map_or((tail, ""), |i| tail.split_at(i));
    if !valid_name(name) {
        return Err(CliError::Other("capture references need $name or $name/JSON-pointer; use $$ for a literal dollar".into()));
    }
    let mut chars = pointer.chars();
    while let Some(c) = chars.next() {
        if c == '~' && !matches!(chars.next(), Some('0' | '1')) {
            return Err(CliError::Other("JSON pointer escapes must be ~0 or ~1".into()));
        }
    }
    Ok(Some((name, pointer)))
}

/// Captures are JSON data, not templates: check their depth without interpreting dollar strings.
fn check_capture_depth(value: &Value, depth: usize) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(CliError::Other(format!("params exceed nesting limit {MAX_DEPTH}")));
    }
    match value {
        Value::Array(values) => {
            for value in values {
                check_capture_depth(value, depth + 1)?;
            }
        }
        Value::Object(values) => {
            for value in values.values() {
                check_capture_depth(value, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Walk both during preflight and execution, preserving the referenced JSON type.
fn template(value: &Value, captures: &HashMap<String, Value>, resolve: bool, depth: usize, budget: &mut usize) -> Result<Value> {
    if depth > MAX_DEPTH {
        return Err(CliError::Other(format!("params exceed nesting limit {MAX_DEPTH}")));
    }
    let result = match value {
        Value::String(text) => {
            if let Some((name, pointer)) = reference(text)? {
                let captured = captures.get(name).ok_or_else(|| CliError::Other(format!("undefined or forward capture ${name}")))?;
                if resolve {
                    let found = captured.pointer(pointer).ok_or_else(|| CliError::Other(format!("JSON pointer does not exist in capture ${name}")))?;
                    check_capture_depth(found, depth)?;
                    // Account before cloning, including repeatedly substituted large captures.
                    let size = serde_json::to_vec(found).map_err(|_| CliError::Other("cannot encode capture".into()))?.len();
                    *budget = budget.checked_sub(size).ok_or_else(|| CliError::Other("resolved params exceed 8 MiB budget".into()))?;
                    found.clone()
                } else {
                    value.clone()
                }
            } else if resolve && text.starts_with("$$") {
                Value::String(text.strip_prefix('$').unwrap_or(text).to_owned())
            } else {
                value.clone()
            }
        }
        Value::Array(values) => Value::Array(values.iter().map(|v| template(v, captures, resolve, depth + 1, budget)).collect::<Result<_, _>>()?),
        Value::Object(values) => {
            Value::Object(values.iter().map(|(k, v)| Ok((k.clone(), template(v, captures, resolve, depth + 1, budget)?))).collect::<Result<_>>()?)
        }
        _ => value.clone(),
    };
    Ok(result)
}

fn load(path: &Path) -> Result<Vec<Step>> {
    let file = File::open(path).map_err(|e| CliError::Other(format!("cannot open command file: {e}")))?;
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes).map_err(|e| CliError::Other(format!("cannot read command file: {e}")))?;
    if bytes.len() > MAX_BYTES {
        return Err(CliError::Other("command file exceeds 8 MiB budget".into()));
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| CliError::Other("command file must be UTF-8".into()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut steps = Vec::new();
    let mut captures = HashMap::new();
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        if number > MAX_LINES {
            return Err(at(number, "command file exceeds 4096 lines"));
        }
        if line.len() > MAX_LINE_BYTES {
            return Err(at(number, "line exceeds 256 KiB budget"));
        }
        let value: Value = serde_json::from_str(line).map_err(|e| at(number, format!("invalid JSON ({:?}, column {})", e.classify(), e.column())))?;
        let object = value.as_object().ok_or_else(|| at(number, "expected a command object"))?;
        if object.keys().any(|k| !matches!(k.as_str(), "command" | "params" | "saveAs")) {
            return Err(at(number, "only command, params and saveAs fields are allowed"));
        }
        let command =
            object.get("command").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or_else(|| at(number, "command must be a nonempty string"))?;
        let params = object.get("params").cloned().unwrap_or_else(|| json!({}));
        if !params.is_object() {
            return Err(at(number, "params must be an object"));
        }
        let mut budget = MAX_BYTES;
        template(&params, &captures, false, 0, &mut budget).map_err(|e| at(number, e))?;
        let save_as = match object.get("saveAs") {
            None => None,
            Some(Value::String(name)) if valid_name(name) => Some(name.clone()),
            _ => return Err(at(number, "saveAs must be a name of 1–64 ASCII letters, digits or underscores")),
        };
        if let Some(name) = &save_as {
            if captures.contains_key(name) {
                return Err(at(number, format!("duplicate capture ${name}")));
            }
            if captures.len() >= MAX_CAPTURES {
                return Err(at(number, "capture limit is 256"));
            }
            captures.insert(name.clone(), Value::Null);
        }
        steps.push(Step { line: number, command: command.to_owned(), params, save_as });
    }
    if steps.is_empty() {
        return Err(CliError::Other("command file is empty".into()));
    }
    Ok(steps)
}

pub(super) fn run(args: &RunArgs, out: &mut dyn Write) -> Result {
    // This synchronous entrypoint borrows a writer; reject async hosts before creating or
    // dropping a nested runtime, either of which could panic in that context.
    if tokio::runtime::Handle::try_current().is_ok() {
        return Err(CliError::Other(
            "remote command files cannot run inside a Tokio runtime; call the synchronous CLI from a dedicated thread without a Tokio runtime".into(),
        ));
    }
    let port = args.control.filter(|port| *port != 0).ok_or_else(|| CliError::Other("--control must be a port from 1 to 65535".into()))?;
    let path = args.file.as_deref().ok_or_else(|| CliError::Other("remote run needs exactly one <script.jsonl>".into()))?;
    let steps = load(path)?;
    let supplied = std::env::var("PHOTOCRAFT_CONTROL_TOKEN").ok().filter(|value| !value.trim().is_empty());
    let token_file =
        args.control_token_file.clone().or_else(|| std::env::var_os("PHOTOCRAFT_CONTROL_TOKEN_FILE").filter(|value| !value.is_empty()).map(PathBuf::from));
    if supplied.is_none() && token_file.is_none() {
        return Err(CliError::Other(
            "remote run needs the app's control token: give --control-token-file (or --token-file), PHOTOCRAFT_CONTROL_TOKEN or PHOTOCRAFT_CONTROL_TOKEN_FILE"
                .into(),
        ));
    }
    let token = security::client_token(supplied.as_deref(), token_file.as_deref())?;
    let client = BridgeClient::new(format!("127.0.0.1:{port}"), token)?;
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let mut captures = HashMap::new();
        // The captured results of the whole script share one budget; substitution is per command.
        let mut remaining = MAX_BYTES;
        for step in steps {
            let mut budget = MAX_BYTES;
            let params = template(&step.params, &captures, true, 0, &mut budget).map_err(|e| at(step.line, e))?;
            let result = execute(&client, &step.command, params).await.map_err(|e| step_error(step.line, e))?;
            // Local `run` stops a direct Batch only for a cancellation, an exhausted script limit or
            // a failed error log; per-file errors are in its result and the list goes on.
            let failure = if step.command == "file.automate.batch" {
                photocraft_engine::actions_cmds::batch_stop(&result)
            } else {
                photocraft_engine::actions_cmds::nested_failure(&step.command, &result).or_else(|| save_images_stop(&step.command, &result))
            };
            let mut stop = failure.map(|message| format!("command reported a failure: {message}"));
            if stop.is_none()
                && let Some(name) = &step.save_as
            {
                let size = serde_json::to_vec(&result).map_err(|e| at(step.line, e))?.len();
                match remaining.checked_sub(size) {
                    Some(left) => {
                        remaining = left;
                        captures.insert(name.clone(), result.clone());
                    }
                    None => stop = Some("captured results exceed 8 MiB budget".into()),
                }
            }
            // The command ran: print its result before any stop, so what it did stays visible.
            print_json(out, &json!({"command": step.command, "result": result}), JsonStyle::Compact)?;
            if let Some(reason) = stop {
                return Err(at(
                    step.line,
                    format!("{reason}; the command on this line completed and its result is printed above, so inspect state before rerunning"),
                ));
            }
        }
        Ok(())
    })
}

/// A failed call as a local error. The server's text can echo request data, so it is never copied:
/// the transport's own diagnostics are kept.
fn local_text(error: &AutomationError) -> String {
    match error {
        AutomationError::App(_) | AutomationError::ReportedApp { .. } => "the app refused the request".to_owned(),
        other => other.to_string(),
    }
}

fn step_error(line: usize, error: AutomationError) -> CliError {
    match error {
        // No command was sent, so no line is at fault.
        AutomationError::AuthRefused(_) => CliError::Other(
            "control authentication was refused: check that --control-token-file (or PHOTOCRAFT_CONTROL_TOKEN / PHOTOCRAFT_CONTROL_TOKEN_FILE) holds the app's control token; no command was sent"
                .into(),
        ),
        // A refused command, such as a cancelled job, may still have applied part of its work.
        AutomationError::App(_) | AutomationError::ReportedApp { .. } => at(line, "server rejected command; it may have applied part of its work, so inspect state before rerunning (server error text is not shown)"),
        other => at(line, other),
    }
}

/// The commands whose cancelled job keeps what it finished, as the engine's job list does for them:
/// Batch and RAW Develop's Save Images.
fn reports_partial(command: &str) -> bool {
    command == "file.automate.batch" || command == photocraft_engine::file_cmds::RAW_SAVE_IMAGES
}

/// The partial result of a cancelled Batch or Save Images job: only a result the engine marked
/// `cancelled: true` counts, so a cancellation without one stays an error.
fn cancelled_partial_result(command: &str, entry: &Value) -> Option<Value> {
    let result = entry.get("result")?;
    (reports_partial(command) && result.get("cancelled").and_then(Value::as_bool) == Some(true)).then(|| result.clone())
}

/// What stops the script after a command that ran: a cancelled Save Images stops it as a cancelled
/// Batch does, since the files it did write are in its result.
fn save_images_stop(command: &str, result: &Value) -> Option<String> {
    (command == photocraft_engine::file_cmds::RAW_SAVE_IMAGES && result.get("cancelled").and_then(Value::as_bool) == Some(true))
        .then(|| "Save Images was cancelled".to_owned())
}

/// Run one command through `engine.execute`. The reply deadline of a single call is below the
/// app's own, so a registered command starts as a job and its result is polled: a long filter
/// then does not end the script with an uncertain outcome. The start is sent once, never retried.
async fn execute(client: &BridgeClient, command: &str, params: Value) -> Result<Value, AutomationError> {
    // A UI command can start a job without naming it in its reply: the app waits on those.
    if photocraft_engine::commands::find(command).is_none() {
        return client.call("engine.execute", json!({"command": command, "params": params})).await;
    }
    let started = client.call("engine.execute", json!({"command": command, "params": params, "wait": false})).await?;
    let pending = started.get("pending").and_then(Value::as_bool) == Some(true);
    let Some(job) = started.get("job").and_then(Value::as_u64).filter(|_| pending) else {
        return Ok(started);
    };
    let mut delay = Duration::from_millis(10);
    loop {
        let listed = client.call_read("jobs.list", json!({})).await.map_err(|error| {
            AutomationError::Bridge(format!(
                "lost track of job {job} ({command}): {}; it may still be running and apply its result: check the app's job list before rerunning",
                local_text(&error)
            ))
        })?;
        let entry = listed.get("jobs").and_then(Value::as_array).and_then(|jobs| jobs.iter().find(|j| j.get("id").and_then(Value::as_u64) == Some(job)));
        let Some(entry) = entry else {
            return Err(AutomationError::Bridge(format!(
                "job {job} ({command}) ended but the app's job list no longer shows it (it keeps the last few); inspect the document for its result"
            )));
        };
        match entry.get("state").and_then(Value::as_str) {
            Some("running") => {}
            Some("done") => return Ok(entry.get("result").cloned().unwrap_or(Value::Null)),
            Some("failed") => return Err(AutomationError::App("job failed".into())),
            // A cancelled Batch or Save Images keeps the list of files it already wrote: hand that
            // result back so it is printed and the script stops on it. Every other cancellation is
            // an error.
            Some("cancelled") => {
                return match cancelled_partial_result(command, entry) {
                    Some(result) => Ok(result),
                    None => Err(AutomationError::App("job cancelled".into())),
                };
            }
            _ => return Err(AutomationError::Bridge(format!("job {job} ({command}) has an unknown state; check the app's job list before rerunning"))),
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_batch_marked_cancelled_returns_its_partial_result() {
        let partial = json!({"files": ["a.png"], "cancelled": true});
        let entry = json!({"id": 7, "state": "cancelled", "result": partial});
        assert_eq!(cancelled_partial_result("file.automate.batch", &entry), Some(partial.clone()));
        assert_eq!(cancelled_partial_result("filter.blur.gaussianBlur", &entry), None);
        assert_eq!(cancelled_partial_result("file.automate.batch", &json!({"state": "cancelled"})), None);
        assert_eq!(cancelled_partial_result("file.automate.batch", &json!({"result": {"files": ["a.png"]}})), None);
        assert_eq!(cancelled_partial_result("file.automate.batch", &json!({"result": {"cancelled": false}})), None);
    }

    #[test]
    fn a_save_images_marked_cancelled_returns_its_partial_result() {
        let partial = json!({"files": ["a.jpg"], "cancelled": true});
        let entry = json!({"id": 7, "state": "cancelled", "result": partial});
        assert_eq!(cancelled_partial_result("file.rawSaveImages", &entry), Some(partial));
        assert_eq!(cancelled_partial_result("file.rawSaveImages", &json!({"result": {"files": ["a.jpg"]}})), None);
        assert_eq!(cancelled_partial_result("file.rawSaveImages", &json!({"result": {"cancelled": false}})), None);
    }

    #[test]
    fn a_cancelled_save_images_result_stops_the_script() {
        let cancelled = json!({"files": ["a.png"], "cancelled": true});
        assert_eq!(save_images_stop("file.rawSaveImages", &cancelled).as_deref(), Some("Save Images was cancelled"));
        assert_eq!(save_images_stop("file.rawSaveImages", &json!({"files": ["a.png"]})), None);
        assert_eq!(save_images_stop("filter.blur.gaussianBlur", &cancelled), None);
    }

    /// Some Windows editors and shells start every UTF-8 file with a byte order mark.
    #[test]
    fn a_byte_order_mark_is_accepted_only_at_the_start_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("script.jsonl");
        std::fs::write(&path, "\u{feff}{\"command\":\"first\"}\r\n{\"command\":\"second\"}\r\n").unwrap();
        let steps = load(&path).unwrap();
        assert_eq!(steps.iter().map(|step| (step.line, step.command.as_str())).collect::<Vec<_>>(), [(1, "first"), (2, "second")]);

        std::fs::write(&path, "{\"command\":\"first\"}\n\u{feff}{\"command\":\"second\"}\n").unwrap();
        let error = load(&path).err().unwrap().to_string();
        assert!(error.contains("line 2"), "{error}");
    }

    #[test]
    fn substituted_values_are_budgeted_before_cloning() {
        let captures = HashMap::from([("big".to_owned(), json!("long result"))]);
        assert!(template(&json!({"x":"$big"}), &captures, true, 0, &mut 2).is_err());
    }

    #[test]
    fn captured_subtrees_obey_the_insertion_depth() {
        for value in [json!({"literal": "$customer"}), json!(["$customer"])] {
            let captures = HashMap::from([("saved".to_owned(), value.clone())]);
            let mut budget = MAX_BYTES;
            assert_eq!(template(&json!("$saved"), &captures, true, MAX_DEPTH - 1, &mut budget).unwrap(), value);
            assert!(template(&json!("$saved"), &captures, true, MAX_DEPTH, &mut budget).is_err());
        }
    }

    #[test]
    fn deeply_nested_params_are_refused() {
        let mut params = json!(0);
        for _ in 0..MAX_DEPTH + 1 {
            params = json!([params]);
        }
        assert!(template(&params, &HashMap::new(), false, 0, &mut MAX_BYTES.clone()).is_err());
    }
}
