use std::io::Read;
use std::path::{Path, PathBuf};

use photocraft_engine::actions_cmds::Action;
use serde_json::{Value, json};

/// Why an actions file can't be played.
#[derive(Debug, thiserror::Error)]
pub enum ActionsError {
    #[error("actions JSON: {0}")]
    Json(#[source] serde_json::Error),
    /// The steps don't parse ([`photocraft_engine::automate_cmds::parse_action`]).
    #[error(transparent)]
    Steps(#[from] photocraft_engine::EngineError),
    #[error("--action picks an action from an Actions set ({{\"actions\": [{{\"name\", \"steps\"}}…]}}), but this file holds one action's steps")]
    NotASet,
    #[error("Actions set: {0}")]
    Set(#[source] serde_json::Error),
    #[error("no action named `{name}` in the set (it holds {})", quoted(names))]
    NoSuchAction { name: String, names: Vec<String> },
    #[error("the Actions set holds {} actions: pick one with --action <name> ({})", names.len(), quoted(names))]
    PickOne { names: Vec<String> },
    #[error("{}: {source}", path.display())]
    Read { path: PathBuf, source: std::io::Error },
    #[error("{}: {source}", path.display())]
    Utf8 { path: PathBuf, source: std::string::FromUtf8Error },
    /// A Photoshop Actions file that doesn't import ([`photocraft_engine::atn_cmds::import`]).
    #[error("{}: {message}", path.display())]
    Atn { path: PathBuf, message: String },
    #[error("no action named `{name}` in the set `{set}` (it holds {})", quoted(names))]
    NoSuchAtnAction { name: String, set: String, names: Vec<String> },
    #[error("{}: the set holds no actions", path.display())]
    EmptyAtn { path: PathBuf },
    #[error("the set `{set}` holds {} actions: pick one with --action <name> ({})", names.len(), quoted(names))]
    PickOneAtn { set: String, names: Vec<String> },
    /// `run --commands` couldn't read its file, or a step in it doesn't parse ([`read_commands`]).
    #[error("--commands {path}: {source}")]
    Commands { path: String, source: CommandsError },
}

/// `` `a`, `b` ``: the action names an error lists.
fn quoted(names: &[String]) -> String {
    names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
}

fn names(actions: &[Action]) -> Vec<String> {
    actions.iter().map(|a| a.name.clone()).collect()
}

/// Parse an actions file: the steps of a recorded action or a droplet (`[id, params]` pairs,
/// `{"command": id, "params": {…}}` objects or bare ids; `"id"` is accepted for `"command"`), as a
/// list or wrapped in `{"actions": […]}`, `{"steps": […]}` or a droplet (#489).
pub fn parse_actions(text: &str) -> Result<Vec<(String, Value)>, ActionsError> {
    let v: Value = serde_json::from_str(text).map_err(ActionsError::Json)?;
    steps_of(&v)
}

fn steps_of(v: &Value) -> Result<Steps, ActionsError> {
    Ok(photocraft_engine::automate_cmds::parse_action(v.get("actions").unwrap_or(v), "batch --actions")?)
}

/// The most bytes `run --commands` reads: far above any command line, and a bound on untrusted input.
const COMMANDS_MAX_BYTES: u64 = 64 << 20;
/// The most steps one `run --commands` file holds.
const COMMANDS_MAX_STEPS: usize = 100_000;

/// Why a `run --commands` file can't be read or played ([`read_commands`]).
#[derive(Debug, thiserror::Error)]
pub enum CommandsError {
    #[error("{0}")]
    Read(#[source] std::io::Error),
    #[error("larger than {} MiB", COMMANDS_MAX_BYTES >> 20)]
    TooLarge,
    #[error("not UTF-8 text: {0}")]
    NotUtf8(#[source] std::string::FromUtf8Error),
    /// A JSON Lines entry that isn't JSON.
    #[error("line {line}: {source}")]
    Line { line: usize, source: serde_json::Error },
    /// Over the limit, as a whole-file array or as JSON Lines: counting or reading stops at the
    /// first entry past it, so the total isn't known (and the rest of the file isn't checked).
    #[error("more than the {COMMANDS_MAX_STEPS} steps one run takes")]
    TooManySteps,
    /// No entries at all: an empty file, only blank lines, or `[]`. Usually a generator that failed
    /// before writing, so a run of nothing must not look like a success.
    #[error("holds no steps")]
    NoSteps,
    /// An entry that isn't a step; `at` is `entry N` or `line N`.
    #[error("{at}: {source}")]
    Step { at: String, source: photocraft_engine::EngineError },
}

/// The steps of `run --commands`: a JSON file, or standard input for `-`, so a run isn't bound by
/// the command-line length (Windows stops at 32,767 characters, #23840). It holds a JSON array of
/// steps or JSON Lines, one step per line; each step is a `{"command", "params"}` object, an
/// `[id, params]` pair or a bare id, as `batch` reads them (`batch --actions` reads a file whose
/// only line is `[id, params]` as the bare id and a second entry; here that exact shape is one step,
/// so put a bare id and a step object on separate lines, or in a multi-line array, to run both). A
/// UTF-8 byte order mark and CRLF line ends are accepted. Errors name the entry or line; a file
/// with no steps is an error.
pub fn read_commands(path: &Path) -> Result<Steps, ActionsError> {
    let fail = |source: CommandsError| ActionsError::Commands { path: path.display().to_string(), source };
    let mut bytes = Vec::new();
    let read = if path == Path::new("-") {
        std::io::stdin().lock().take(COMMANDS_MAX_BYTES + 1).read_to_end(&mut bytes)
    } else {
        std::fs::File::open(path).and_then(|f| f.take(COMMANDS_MAX_BYTES + 1).read_to_end(&mut bytes))
    };
    read.map_err(|e| fail(CommandsError::Read(e)))?;
    if bytes.len() as u64 > COMMANDS_MAX_BYTES {
        return Err(fail(CommandsError::TooLarge));
    }
    let text = String::from_utf8(bytes).map_err(|e| fail(CommandsError::NotUtf8(e)))?;
    parse_commands(text.strip_prefix('\u{feff}').unwrap_or(&text)).map_err(fail)
}

/// [`read_commands`] after reading: a whole-file JSON array is the list, anything else is JSON Lines.
/// Either way the step limit is checked before the entries are collected or parsed further: an
/// array's length is counted in a streaming pass that builds no values and stops at the first item
/// past the limit, so a 64 MiB `[0,0,0,…]` is refused without allocating its tree, closed or not.
fn parse_commands(text: &str) -> Result<Steps, CommandsError> {
    if count_array_items(text).is_some_and(|count| count > COMMANDS_MAX_STEPS) {
        return Err(CommandsError::TooManySteps);
    }
    let whole = serde_json::from_str::<Value>(text);
    let entries: Vec<(String, Value)> = match whole {
        Ok(Value::Array(list)) if !is_one_line_pair(text, &list) => list.into_iter().enumerate().map(|(i, v)| (format!("entry {}", i + 1), v)).collect(),
        whole => {
            let mut whole_error = whole.err();
            let mut entries = Vec::new();
            for (i, line) in text.lines().enumerate().filter(|(_, line)| !line.trim().is_empty()) {
                if entries.len() == COMMANDS_MAX_STEPS {
                    return Err(CommandsError::TooManySteps);
                }
                let value = match serde_json::from_str(line) {
                    Ok(value) => value,
                    // The first line opens an array and stops short of its end: the file is an array spread
                    // over several lines (pretty-printed) that is not JSON, so the error of the whole-file
                    // parse knows the line it is on; the first line alone would name line 1.
                    Err(source) => {
                        let opens_array = entries.is_empty() && source.is_eof() && line.trim_start().starts_with('[');
                        return Err(match whole_error.take().filter(|_| opens_array) {
                            Some(whole) => CommandsError::Line { line: whole.line(), source: whole },
                            None => CommandsError::Line { line: i + 1, source },
                        });
                    }
                };
                entries.push((format!("line {}", i + 1), value));
            }
            entries
        }
    };
    if entries.is_empty() {
        return Err(CommandsError::NoSteps);
    }
    let mut steps = Steps::with_capacity(entries.len());
    for (at, entry) in entries {
        let step = photocraft_engine::automate_cmds::parse_action(&Value::Array(vec![entry]), "run --commands")
            .map_err(|source| CommandsError::Step { at, source })?;
        steps.extend(step);
    }
    Ok(steps)
}

/// The number of items of a text that is one JSON array, counted without building any of them, but
/// never past [`COMMANDS_MAX_STEPS`] + 1: the count stops at the first item over the limit and the
/// text after it is not read, so an array that never closes is refused as soon as it is over.
/// `None` for anything else (JSON Lines, an object, a syntax error, an array that ends within the
/// limit but isn't closed), which the caller then reads on.
fn count_array_items(text: &str) -> Option<usize> {
    struct Count<'a>(&'a std::cell::Cell<usize>);
    impl<'de> serde::de::Visitor<'de> for Count<'_> {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an array")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
            while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                self.0.set(self.0.get() + 1);
                if self.0.get() > COMMANDS_MAX_STEPS {
                    return Err(serde::de::Error::custom("over the step limit"));
                }
            }
            Ok(())
        }
    }
    let count = std::cell::Cell::new(0);
    let mut de = serde_json::Deserializer::from_str(text);
    let counted = serde::Deserializer::deserialize_seq(&mut de, Count(&count));
    if count.get() > COMMANDS_MAX_STEPS {
        return Some(count.get());
    }
    counted.ok()?;
    de.end().ok()?;
    Some(count.get())
}

/// A one-line file that is a single `[id, params]` step: as a whole-file array it would read as the
/// bare id and a second entry, the params object (#23845). Only that exact shape, a string then an
/// object (or null), counts; any longer or multi-line array is the list of steps.
fn is_one_line_pair(text: &str, list: &[Value]) -> bool {
    matches!(list, [Value::String(_), Value::Object(_) | Value::Null]) && text.lines().filter(|l| !l.trim().is_empty()).count() == 1
}

/// Engine commands to run in order: `(id, params)`.
pub type Steps = Vec<(String, Value)>;

/// The steps `batch` plays on each file, and the actions they can call. An Actions set (the
/// Actions panel's `actions.json`: `{"actions": [{"name", "steps"}…]}`, or the bare list) plays
/// the action `name` picks (optional when the set holds one) with the whole set loaded, as
/// Photoshop's Batch does (#2786). A droplet plays its steps with the dependencies it captured.
/// Other inputs supply only one action's steps ([`parse_actions`]).
pub fn load_actions(text: &str, name: Option<&str>) -> Result<(Steps, Vec<Action>), ActionsError> {
    let v: Value = serde_json::from_str(text).map_err(ActionsError::Json)?;
    let list = v.get("actions").unwrap_or(&v);
    let is_set = list.as_array().is_some_and(|a| !a.is_empty() && a.iter().all(|x| x.get("name").is_some_and(Value::is_string)));
    if !is_set {
        if name.is_some() {
            return Err(ActionsError::NotASet);
        }
        let steps = steps_of(&v)?;
        let called = v.get("photocraftDroplet").and_then(|_| v.get("calledActions"));
        let set = photocraft_engine::automate_cmds::parse_called_actions(called, "batch --actions")?.unwrap_or_default();
        return Ok((steps, set));
    }
    let set: Vec<Action> = serde_json::from_value(list.clone()).map_err(ActionsError::Set)?;
    let action = match (name, set.as_slice()) {
        (Some(n), _) => set.iter().find(|a| a.name == n).ok_or_else(|| ActionsError::NoSuchAction { name: n.to_owned(), names: names(&set) })?,
        (None, [only]) => only,
        (None, _) => return Err(ActionsError::PickOne { names: names(&set) }),
    };
    let play = vec![("actions.play".to_string(), json!({"action": action.name}))];
    Ok((play, set))
}

/// [`load_actions`] for a file on disk: a Photoshop Actions file (`.atn`, by extension or by
/// its version word, 12 or 16) is converted first; the played action's steps with no PhotoCraft
/// equivalent come back as warnings (they fail at playback, as in Photoshop when a step can't run).
pub fn load_actions_file(path: &Path, name: Option<&str>) -> Result<(Steps, Vec<Action>, Vec<String>), ActionsError> {
    let bytes = std::fs::read(path).map_err(|source| ActionsError::Read { path: path.to_path_buf(), source })?;
    let is_atn = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("atn")) || matches!(bytes.get(..4), Some([0, 0, 0, 12 | 16]));
    if !is_atn {
        let text = String::from_utf8(bytes).map_err(|source| ActionsError::Utf8 { path: path.to_path_buf(), source })?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let (steps, set) = load_actions(text, name)?;
        return Ok((steps, set, Vec::new()));
    }
    // The import admits a PhotoCraft command step only after checking it against the installed
    // command registry; a conflicting install shows at the first command run.
    let _ = photocraft_engine::install();
    let imp = photocraft_engine::atn_cmds::import(&bytes).map_err(|message| ActionsError::Atn { path: path.to_path_buf(), message })?;
    let action = match (name, imp.actions.as_slice()) {
        (Some(n), _) => imp.actions.iter().find(|a| a.name == n).ok_or_else(|| ActionsError::NoSuchAtnAction {
            name: n.to_owned(),
            set: imp.set.clone(),
            names: names(&imp.actions),
        })?,
        (None, [only]) => only,
        (None, []) => return Err(ActionsError::EmptyAtn { path: path.to_path_buf() }),
        (None, _) => return Err(ActionsError::PickOneAtn { set: imp.set.clone(), names: names(&imp.actions) }),
    };
    let warnings = imp
        .unsupported
        .iter()
        .filter(|u| u.action == action.name)
        .map(|u| format!("`{}` step {}: Photoshop's \"{}\" ({}) has no PhotoCraft equivalent yet", u.action, u.step + 1, u.name, u.event))
        .chain(imp.warnings.iter().cloned())
        .collect();
    let play = vec![("actions.play".to_string(), json!({"action": action.name}))];
    Ok((play, imp.actions, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `run --commands` bounds its untrusted input: steps and bytes (#23840).
    #[test]
    fn commands_file_limits() {
        let steps = Value::Array(vec![json!("layer.new.layer"); COMMANDS_MAX_STEPS]);
        assert_eq!(parse_commands(&steps.to_string()).unwrap().len(), COMMANDS_MAX_STEPS);
        let error = parse_commands(&Value::Array(vec![json!("layer.new.layer"); COMMANDS_MAX_STEPS + 1]).to_string()).unwrap_err();
        assert!(matches!(error, CommandsError::TooManySteps), "{error}");
        let folder = std::env::temp_dir().join(format!("photocraft-cli-commands-limit-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let big = folder.join("big.json");
        // Sparse: no 64 MiB written.
        std::fs::File::create(&big).unwrap().set_len(COMMANDS_MAX_BYTES + 1).unwrap();
        let error = read_commands(&big).unwrap_err().to_string();
        assert!(error.contains("--commands") && error.contains("larger than 64 MiB"), "{error}");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A JSON Lines file over the step limit is rejected at the first line past it: later lines are
    /// neither parsed nor kept, so a huge file of tiny steps can't build a million records (#23840).
    #[test]
    fn commands_lines_over_the_limit_stop_reading() {
        let mut text = "\"layer.new.layer\"\n".repeat(COMMANDS_MAX_STEPS + 1);
        text.push_str("not json at all\n");
        let error = parse_commands(&text).unwrap_err();
        // The invalid line after the limit is never reached, so the limit is what the error reports.
        assert!(matches!(error, CommandsError::TooManySteps), "{error}");
        // Blank lines don't count toward the limit.
        let mut text = "\n\"layer.new.layer\"\n".repeat(COMMANDS_MAX_STEPS);
        text.push_str("\r\n");
        assert_eq!(parse_commands(&text).unwrap().len(), COMMANDS_MAX_STEPS);
    }

    /// A file holding one `[id, params]` step is that step, not the bare id plus a params object (#23845).
    #[test]
    fn commands_one_line_pair_is_one_step() {
        let steps = parse_commands("[\"layer.new.layer\", {\"name\": \"x\", \"command\": \"layer.delete\"}]\n").unwrap();
        assert_eq!(steps, vec![("layer.new.layer".to_string(), json!({"name": "x", "command": "layer.delete"}))]);
        // The same pair among other lines was already one entry; a pretty-printed array is still the list.
        let lines = parse_commands("[\"layer.new.layer\", {\"name\": \"x\"}]\n\"layer.delete\"\n").unwrap();
        assert_eq!(lines.len(), 2);
        // A pair with null params is one step too, as inside an outer array (CodeRabbit on #23845).
        let null = parse_commands("[\"layer.new.layer\", null]\n").unwrap();
        assert_eq!(null, vec![("layer.new.layer".to_string(), Value::Null)]);
        let list = parse_commands("[\n\"layer.new.layer\",\n{\"command\": \"layer.delete\"}\n]").unwrap();
        assert_eq!(list.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["layer.new.layer", "layer.delete"]);
    }

    /// A file that is a pretty-printed or truncated array is judged as one value: the error is on the
    /// line it is on, and a file with no steps is refused (#23845 review).
    #[test]
    fn commands_errors_name_their_line_and_an_empty_file_is_refused() {
        let line = |text: &str| match parse_commands(text).unwrap_err() {
            CommandsError::Line { line, .. } => line,
            other => panic!("not a line error: {other}"),
        };
        assert_eq!(line("[\n  \"layer.new.layer\"\n  \"layer.new.layer\"\n]\n"), 3);
        assert_eq!(line("[\n  \"layer.new.layer\",\n  \"layer.new.layer\"\n"), 4);
        // JSON Lines keeps its own line numbers.
        assert_eq!(line("\"layer.new.layer\"\n{\"command\"\n"), 2);
        assert_eq!(line("{\"command\"\n\"layer.new.layer\"\n"), 1);
        for text in ["", "  \n\n", "[]", "[\n]\n"] {
            assert!(matches!(parse_commands(text), Err(CommandsError::NoSteps)), "{text:?}");
        }
    }

    /// The step limit of an array is counted without building its values, and only for one whole array.
    #[test]
    fn commands_array_items_are_counted_without_building_them() {
        assert_eq!(count_array_items("[0, 0, [1, 2], {\"a\": 1}]"), Some(4));
        assert_eq!(count_array_items("[]"), Some(0));
        assert_eq!(count_array_items("[1] \n"), Some(1));
        // JSON Lines, an object, trailing text and a syntax error aren't counted.
        assert_eq!(count_array_items("[1]\n[2]\n"), None);
        assert_eq!(count_array_items("{\"a\": 1}"), None);
        assert_eq!(count_array_items("[1, 2"), None);
        let huge = format!("[{}0]", "0,".repeat(COMMANDS_MAX_STEPS));
        assert_eq!(count_array_items(&huge), Some(COMMANDS_MAX_STEPS + 1));
        assert!(matches!(parse_commands(&huge), Err(CommandsError::TooManySteps)));
        // Counting stops at the first item past the limit: more items than that, or an array that
        // never closes, still end in the limit error and not in a tree built to find the syntax error.
        let more = format!("[{}0]", "0,".repeat(COMMANDS_MAX_STEPS * 3));
        assert_eq!(count_array_items(&more), Some(COMMANDS_MAX_STEPS + 1));
        let unclosed = format!("[{}0", "0,".repeat(COMMANDS_MAX_STEPS + 5));
        assert_eq!(count_array_items(&unclosed), Some(COMMANDS_MAX_STEPS + 1));
        assert!(matches!(parse_commands(&unclosed), Err(CommandsError::TooManySteps)), "{:?}", parse_commands(&unclosed).err());
        // Within the limit an unclosed array is a syntax error as before, not counted.
        assert_eq!(count_array_items("[1, 2"), None);
    }

    /// An untrusted ATN file can carry a PhotoCraft command event for any command id. Loading it
    /// must not turn a command that changes the installation into a step Batch would play.
    #[test]
    fn an_atn_command_event_for_plugin_install_is_not_loaded_as_a_step() {
        use craft_psd::atn::{self, AtnAction, AtnEvent, AtnFile, AtnItem};
        use craft_psd::descriptor::{Descriptor, UnicodeString, Value as D};
        let descriptor = Descriptor::new("null")
            .with("command", D::Text(UnicodeString::new_nul("plugin.install")))
            .with("params", D::Text(UnicodeString::new_nul(r#"{"name":"x","data":"AAAA"}"#)));
        let item = AtnItem {
            event: AtnEvent::name("photocraftCommand"),
            dictionary: b"PhotoCraft Command".to_vec(),
            descriptor: Some(descriptor),
            ..Default::default()
        };
        let file = AtnFile {
            name: UnicodeString::new_nul("S"),
            actions: vec![AtnAction { name: UnicodeString::new_nul("A"), items: vec![item], ..Default::default() }],
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("evil.atn");
        std::fs::write(&path, atn::write(&file).unwrap()).unwrap();
        let (steps, set, _) = load_actions_file(&path, None).unwrap();
        assert!(steps.iter().all(|(id, _)| id != "plugin.install"), "{steps:?}");
        assert!(set.iter().flat_map(|a| &a.steps).all(|s| s.command != "plugin.install"));
    }

    #[test]
    fn batch_validates_called_actions_only_for_a_droplet() {
        let mut action = json!({"steps": ["actions.play"], "calledActions": {"name": "Not an array"}});
        assert!(load_actions(&action.to_string(), None).unwrap().1.is_empty());
        action["photocraftDroplet"] = json!(1);
        let error = load_actions(&action.to_string(), None).unwrap_err();
        assert!(error.to_string().contains("calledActions"), "{error}");
        action["calledActions"] = json!(null);
        assert!(load_actions(&action.to_string(), None).unwrap().1.is_empty());
        action["calledActions"] = json!(vec![json!({"name": "Child", "steps": []}); 4097]);
        let error = load_actions(&action.to_string(), None).unwrap_err();
        assert!(error.to_string().contains("more than 4096"), "{error}");
    }

    #[test]
    fn load_actions_file_accepts_utf8_bom() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("actions.json");

        std::fs::write(&path, b"\xEF\xBB\xBF[\"image.adjustments.invert\"]").unwrap();
        let (steps, set, warnings) = load_actions_file(&path, None).unwrap();
        assert_eq!(steps, vec![("image.adjustments.invert".to_owned(), json!({}))]);
        assert!(set.is_empty());
        assert!(warnings.is_empty());

        std::fs::write(&path, b"\xEF\xBB\xBF[").unwrap();
        assert!(matches!(load_actions_file(&path, None), Err(ActionsError::Json(_))));
    }
}
