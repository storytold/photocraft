//! File › Scripts › Scripts Manager: the JavaScript files (`.js`, `.jsx`) the user loaded, with
//! their tags, kept in the preferences (`scripts.entries`).
//!
//! The engine keeps the list and resolves what a run of a listed script needs
//! ([`crate::script_cmds::resolve_in`]: its name and text, and the `app.name` its first tag sets).
//! Running it is the app's, as for any script.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::file_cmds::file_name;
use crate::script_cmds::{read_script, runnable};
use crate::{EngineError, Result, Session};

/// Scripts the list may hold.
pub const MAX_SCRIPTS: usize = 256;
/// Tags one script may have.
pub const MAX_TAGS: usize = 16;
/// Characters one tag may have.
pub const MAX_TAG_CHARS: usize = 64;
/// Largest script text kept in the preferences, for a script loaded without a path (the web).
/// The preferences are one browser storage item there (a few MB in all), so these stay small.
pub const MAX_STORED_SOURCE: usize = 256 << 10;
/// Largest total of the script texts the list keeps.
pub const MAX_STORED_TOTAL: usize = 512 << 10;
/// Longest name or path a listed script may have, in bytes.
pub const MAX_NAME_BYTES: usize = 4096;

/// One loaded script.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LoadedScript {
    /// Shown in the list: the file name.
    pub name: String,
    /// The file, read again for every run (desktop).
    pub path: Option<String>,
    /// The text, for a script loaded without a path (the web).
    pub source: Option<String>,
    /// The first sets `app.name` for runs from the list.
    pub tags: Vec<String>,
}

/// Why `entries` is past the limits Load keeps the list to, for a preference set that would put
/// it there.
pub fn over_limits(entries: &[LoadedScript]) -> Option<String> {
    if entries.len() > MAX_SCRIPTS {
        return Some(format!("the list can hold at most {MAX_SCRIPTS} scripts"));
    }
    if let Some(why) = entries.iter().find_map(entry_over_limits) {
        return Some(why);
    }
    // A text is known by its name: two of one name would be one row in the window.
    if let Some(e) =
        entries.iter().enumerate().find(|(i, e)| e.path.is_none() && entries[..*i].iter().any(|o| o.path.is_none() && o.name == e.name)).map(|(_, e)| e)
    {
        return Some(format!("two listed scripts kept as text share the name \"{}\"", e.name));
    }
    let texts = || entries.iter().filter_map(|e| e.source.as_deref());
    if texts().any(|t| t.len() > MAX_STORED_SOURCE) {
        return Some(format!("a script kept in the list can be at most {} KiB", MAX_STORED_SOURCE >> 10));
    }
    if texts().map(str::len).sum::<usize>() > MAX_STORED_TOTAL {
        return Some(format!("the list can keep at most {} KiB of script text", MAX_STORED_TOTAL >> 10));
    }
    None
}

/// Why one listed script is past the limits a loaded one keeps to: its name, path and tags.
fn entry_over_limits(e: &LoadedScript) -> Option<String> {
    if e.name.len() > MAX_NAME_BYTES || e.path.as_ref().is_some_and(|p| p.len() > MAX_NAME_BYTES) {
        return Some(format!("a listed script's name or path can be at most {MAX_NAME_BYTES} bytes"));
    }
    if e.path.is_none() && e.source.is_none() {
        return Some("a listed script needs its file or its text".to_owned());
    }
    if e.tags.len() > MAX_TAGS || e.tags.iter().any(|t| t.chars().count() > MAX_TAG_CHARS) {
        return Some(format!("a script can have at most {MAX_TAGS} tags of at most {MAX_TAG_CHARS} characters"));
    }
    None
}

/// `entries` cut to those limits, in order: a saved list past them (from another build, or edited
/// by hand) loads with the scripts that fit.
pub(crate) fn within_limits(mut entries: Vec<LoadedScript>) -> Vec<LoadedScript> {
    let mut kept = 0;
    // An entry with neither a file nor a text can't run, and holds no name from one that can.
    entries.retain(|e| entry_over_limits(e).is_none());
    // The first text of a name that fits is kept, as a load would replace it ([`over_limits`]);
    // a later one of that name is dropped without counting toward the total.
    let mut names = std::collections::HashSet::new();
    entries.retain(|e| {
        if e.path.is_none() && names.contains(&e.name) {
            return false;
        }
        let text = e.source.as_deref().map_or(0, str::len);
        let fits = text <= MAX_STORED_SOURCE && kept + text <= MAX_STORED_TOTAL;
        if fits {
            kept += text;
            if e.path.is_none() {
                names.insert(e.name.clone());
            }
        }
        fits
    });
    entries.truncate(MAX_SCRIPTS);
    entries
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// Tags from a list or a comma-separated text: trimmed, without empty or repeated ones.
///
/// # Errors
/// A tag that isn't text, or more or longer tags than a script may have.
pub fn tags_from(cmd: &str, v: &Value) -> Result<Vec<String>> {
    let raw: Vec<String> = match v {
        Value::String(s) => s.split(',').map(str::to_owned).collect(),
        Value::Array(a) => a.iter().map(|t| t.as_str().map(str::to_owned).ok_or_else(|| bad(cmd, "tags must be text"))).collect::<Result<_>>()?,
        Value::Null => Vec::new(),
        _ => return Err(bad(cmd, "tags are a list or comma-separated text")),
    };
    let mut tags: Vec<String> = Vec::new();
    for t in raw {
        let t = t.trim();
        if t.is_empty() || tags.iter().any(|have| have == t) {
            continue;
        }
        if t.chars().count() > MAX_TAG_CHARS {
            return Err(bad(cmd, format!("a tag can have at most {MAX_TAG_CHARS} characters")));
        }
        if tags.len() == MAX_TAGS {
            return Err(bad(cmd, format!("a script can have at most {MAX_TAGS} tags")));
        }
        tags.push(t.to_owned());
    }
    Ok(tags)
}

/// The listed script `p` names by its `index`.
///
/// # Errors
/// `index` is missing, or names no script in the list.
pub(crate) fn index(cmd: &str, s: &Session, p: &Value) -> Result<usize> {
    let i = crate::commands::int(p, "index").ok_or_else(|| bad(cmd, "give \"index\" (a script in the list)"))?;
    usize::try_from(i).ok().filter(|i| *i < s.prefs().scripts.entries.len()).ok_or_else(|| bad(cmd, format!("no script {i} in the list")))
}

/// What a run of listed script `i` needs: its name, its text (a file is read again for every
/// run) and the `app.name` its first tag sets.
pub(crate) fn listed_run(cmd: &str, s: &Session, i: usize) -> Result<(String, String, Option<String>)> {
    let e = s.prefs().scripts.entries.get(i).cloned().ok_or_else(|| bad(cmd, format!("no script {i} in the list")))?;
    // As Load checks it: a list set some other way runs only what Load would have listed.
    runnable(cmd, e.path.as_deref().unwrap_or(&e.name))?;
    let source = match (&e.path, &e.source) {
        (Some(path), _) => read_script(cmd, path)?,
        (None, Some(text)) => text.clone(),
        (None, None) => return Err(bad(cmd, "the listed script has neither a file nor a text")),
    };
    Ok((e.name, source, e.tags.into_iter().next()))
}

/// The step a recording keeps for a run of listed script `index`: its file, or its name and text,
/// so the action runs that script wherever it plays, whatever the list holds by then. Tags stay
/// out: they are the list's, and a step runs with the app's own `app.name`. `None` for a run by
/// path or text, which already names its script.
pub(crate) fn recorded_run(s: &Session, p: &Value) -> Option<Value> {
    p.get("index")?;
    let e = s.prefs().scripts.entries.get(index("file.scripts.run", s, p).ok()?)?;
    match (&e.path, &e.source) {
        (Some(path), _) => Some(json!({ "path": path })),
        (None, Some(source)) => Some(json!({ "name": e.name, "source": source })),
        (None, None) => None,
    }
}

/// The list as the commands report it (without stored texts).
fn listing(s: &Session) -> Value {
    let entries: Vec<Value> = s
        .prefs()
        .scripts
        .entries
        .iter()
        .enumerate()
        .map(|(i, e)| json!({"index": i, "name": e.name, "path": e.path, "tags": e.tags, "stored": e.source.is_some()}))
        .collect();
    json!({ "scripts": entries })
}

/// `file.scripts.manager`: the list (the app also opens the Scripts Manager).
fn manager(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(listing(s))
}

/// `file.scripts.load`: add a script file (`path`), or a script's text (`name` and `source`).
fn load(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.scripts.load";
    let tags = tags_from(cmd, p.get("tags").unwrap_or(&Value::Null))?;
    let entry = match (p.get("path").and_then(Value::as_str), p.get("source").and_then(Value::as_str)) {
        (Some(path), None) => {
            if path.is_empty() || path.len() > MAX_NAME_BYTES {
                return Err(bad(cmd, format!("the path must be 1 to {MAX_NAME_BYTES} bytes")));
            }
            runnable(cmd, path)?;
            // A script that can't be read is refused now rather than at its first run.
            read_script(cmd, path)?;
            LoadedScript { name: file_name(path), path: Some(path.to_owned()), source: None, tags }
        }
        (None, Some(source)) => {
            let name = p.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "a script's text needs its \"name\""))?;
            if name.len() > MAX_NAME_BYTES {
                return Err(bad(cmd, format!("a script's name can be at most {MAX_NAME_BYTES} bytes")));
            }
            runnable(cmd, name)?;
            let source = source.trim_start_matches('\u{feff}');
            if source.len() > MAX_STORED_SOURCE {
                return Err(bad(cmd, format!("a script kept in the list can be at most {} KiB; load it from a file", MAX_STORED_SOURCE >> 10)));
            }
            // The text of the same name it replaces (the first) doesn't count.
            let same = file_name(name);
            let entries = &s.prefs().scripts.entries;
            let replaced = entries.iter().position(|e| e.path.is_none() && e.name == same);
            let kept: usize = entries.iter().enumerate().filter(|(i, _)| Some(*i) != replaced).filter_map(|(_, e)| e.source.as_ref()).map(String::len).sum();
            if kept + source.len() > MAX_STORED_TOTAL {
                return Err(bad(
                    cmd,
                    format!("the list can keep at most {} KiB of script text; remove a script or run this one with Browse…", MAX_STORED_TOTAL >> 10),
                ));
            }
            LoadedScript { name: file_name(name), path: None, source: Some(source.to_owned()), tags }
        }
        _ => return Err(bad(cmd, "give \"path\" (a .js or .jsx file), or \"name\" and \"source\"")),
    };
    // Loading a file again keeps its place and its tags, unless new ones are given. A text is
    // known by its name (it has no path): one of the same name is replaced by the new text, so
    // two rows never share a name and the window can't run one for the other.
    let existing = match &entry.path {
        Some(path) => s.prefs().scripts.entries.iter().position(|e| e.path.as_ref() == Some(path)),
        None => s.prefs().scripts.entries.iter().position(|e| e.path.is_none() && e.name == entry.name),
    };
    let at = match existing {
        Some(i) => {
            let tags = p.get("tags").is_some();
            s.edit_prefs(|pr| {
                if let Some(e) = pr.scripts.entries.get_mut(i) {
                    if tags {
                        e.tags = entry.tags.clone();
                    }
                    if entry.source.is_some() {
                        e.source = entry.source.clone();
                    }
                }
            });
            i
        }
        None => {
            if s.prefs().scripts.entries.len() >= MAX_SCRIPTS {
                return Err(bad(cmd, format!("the list can hold at most {MAX_SCRIPTS} scripts")));
            }
            s.edit_prefs(|pr| pr.scripts.entries.push(entry));
            s.prefs().scripts.entries.len() - 1
        }
    };
    let mut out = listing(s);
    out["index"] = json!(at);
    Ok(out)
}

/// `file.scripts.remove`: take a script off the list (the file stays).
fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let i = index("file.scripts.remove", s, p)?;
    s.edit_prefs(|pr| {
        if i < pr.scripts.entries.len() {
            pr.scripts.entries.remove(i);
        }
    });
    Ok(listing(s))
}

/// `file.scripts.setTags`: replace a listed script's tags.
fn set_tags(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.scripts.setTags";
    let i = index(cmd, s, p)?;
    let tags = tags_from(cmd, p.get("tags").unwrap_or(&Value::Null))?;
    s.edit_prefs(|pr| {
        if let Some(e) = pr.scripts.entries.get_mut(i) {
            e.tags = tags;
        }
    });
    Ok(listing(s))
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

pub fn specs() -> Vec<CommandSpec> {
    macro_rules! spec {
        ($id:expr, $label:expr, $menu:expr, $params:expr, $run:expr) => {
            CommandSpec { id: $id, label: $label, menu: $menu, shortcut: None, params: $params, enabled: always, journal: false, run: $run }
        };
    }
    vec![
        spec!(
            "file.scripts.manager",
            "Scripts Manager…",
            &["File", "Scripts"],
            r#"{} → {scripts: [{index, name, path, tags, stored}]} (the app also opens the Scripts Manager)"#,
            manager
        ),
        spec!(
            "file.scripts.load",
            "Load Script",
            &[],
            r#"{"path":str? (a .js or .jsx file),"name":str? (with source, instead of path),"source":str? (at most 256 KiB; 512 KiB for all texts kept),"tags":[str]|str? ("a, b")} → {scripts, index} (a file already listed keeps its place)"#,
            load
        ),
        spec!("file.scripts.remove", "Remove Script", &[], r#"{"index": int} → {scripts}"#, remove),
        spec!(
            "file.scripts.setTags",
            "Set Script Tags",
            &[],
            r#"{"index": int, "tags": [str] | "a, b"} → {scripts} (the first tag is app.name for runs of the listed script)"#,
            set_tags
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        crate::session()
    }

    /// Record an action holding one run of listed script 0, as the app records it.
    fn recorded(s: &mut Session, action: &str) -> Value {
        s.execute("actions.record", json!({"name": action})).unwrap();
        s.journal_app_command("file.scripts.run", json!({"index": 0}));
        s.execute("actions.stop", json!({})).unwrap();
        s.execute("actions.get", json!({"action": action})).unwrap()["steps"].clone()
    }

    /// A recorded run of a listed script names the script, so the action runs it whatever the
    /// list holds later; its tags stay out of the step.
    #[test]
    fn a_recorded_run_of_a_listed_script_keeps_the_script_not_its_place() {
        let mut s = session();
        s.execute("file.scripts.load", json!({"name": "second.js", "source": "2", "tags": "T"})).unwrap();
        let steps = recorded(&mut s, "Second");
        assert_eq!(steps[0][0], "file.scripts.run");
        assert_eq!(steps[0][1], json!({"name": "second.js", "source": "2"}), "the step names the script, not index 0, and no tag");
    }

    /// Played without the app (the command line, an agent's headless engine), a script step
    /// fails with its reason: the action doesn't end as if it had run.
    #[test]
    fn a_script_step_played_without_the_app_fails_with_its_reason() {
        let mut s = session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute("file.scripts.load", json!({"name": "a.js", "source": "1"})).unwrap();
        recorded(&mut s, "Run A");
        let played = s.execute("actions.play", json!({"action": "Run A"}));
        let text = match &played {
            Ok(v) => v.to_string(),
            Err(e) => e.to_string(),
        };
        assert!(text.contains(crate::script_cmds::NEEDS_THE_APP), "{text}");
        assert!(played.is_err() || played.as_ref().is_ok_and(|v| v.get("failed").is_some()), "{text}");
    }

    /// A Photoshop `.atn` file has no PhotoCraft script step: Save Actions refuses an action
    /// holding one and names the step, rather than writing a file that silently lacks it, and
    /// `skipUnsupported` leaves it out on request.
    #[test]
    fn an_atn_save_names_the_script_step_it_cannot_write() {
        let mut s = session();
        s.execute("file.scripts.load", json!({"name": "a.js", "source": "1"})).unwrap();
        recorded(&mut s, "Run A");
        let err = s.execute("actions.save", json!({})).unwrap_err().to_string();
        assert!(err.contains("file.scripts.run") && err.contains("skipUnsupported"), "{err}");
        let saved = s.execute("actions.save", json!({"skipUnsupported": true})).unwrap();
        assert_eq!(saved["skipped"][0]["id"], "file.scripts.run", "{saved}");
    }

    #[test]
    fn tags_are_trimmed_deduplicated_and_bounded() {
        assert_eq!(tags_from("t", &json!(" Photoshop, PS ,,Photoshop")).unwrap(), ["Photoshop", "PS"]);
        assert_eq!(tags_from("t", &json!(["a", " b "])).unwrap(), ["a", "b"]);
        assert!(tags_from("t", &json!([1])).is_err());
        assert!(tags_from("t", &json!("x".repeat(MAX_TAG_CHARS + 1))).is_err());
        let many: Vec<String> = (0..=MAX_TAGS).map(|i| i.to_string()).collect();
        assert!(tags_from("t", &json!(many)).is_err());
        assert!(tags_from("t", &json!({"a": 1})).is_err());
    }

    #[test]
    fn a_stored_script_loads_resolves_with_its_first_tag_and_is_removed() {
        let mut s = session();
        let r = s.execute("file.scripts.load", json!({"name": "hello.jsx", "source": "\u{feff}alert(app.name)", "tags": "Photoshop, Other"})).unwrap();
        assert_eq!(r["index"], 0);
        assert_eq!(r["scripts"][0], json!({"index": 0, "name": "hello.jsx", "path": null, "tags": ["Photoshop", "Other"], "stored": true}));
        let run = crate::script_cmds::resolve_in(&s, &json!({"index": 0})).unwrap();
        assert_eq!(run, ("hello.jsx".to_owned(), "alert(app.name)".to_owned(), Some("Photoshop".to_owned())));
        s.execute("file.scripts.setTags", json!({"index": 0, "tags": []})).unwrap();
        assert_eq!(crate::script_cmds::resolve_in(&s, &json!({"index": 0})).unwrap().2, None, "no tag, no app.name");
        assert_eq!(s.execute("file.scripts.remove", json!({"index": 0})).unwrap(), json!({"scripts": []}));
        assert!(s.prefs().scripts.entries.is_empty());
    }

    /// A script's text is known by its name: loading another text of that name replaces it in
    /// its place, so no two rows share a name (the window would run the first for either).
    #[test]
    fn a_text_of_a_listed_name_replaces_it() {
        let mut s = session();
        s.execute("file.scripts.load", json!({"name": "a.jsx", "source": "first", "tags": "One"})).unwrap();
        s.execute("file.scripts.load", json!({"name": "b.jsx", "source": "other"})).unwrap();
        let r = s.execute("file.scripts.load", json!({"name": "a.jsx", "source": "second"})).unwrap();
        assert_eq!(r["index"], 0, "in its place");
        assert_eq!(r["scripts"].as_array().map(Vec::len), Some(2), "one row per name");
        let run = crate::script_cmds::resolve_in(&s, &json!({"index": 0})).unwrap();
        assert_eq!(run, ("a.jsx".to_owned(), "second".to_owned(), Some("One".to_owned())), "the new text, the tags kept");
    }

    /// A preference set can't list two texts of one name either, and a saved list holding two
    /// loads with the first.
    #[test]
    fn two_texts_of_one_name_are_refused_from_a_preference_set_and_cut_on_load() {
        let mut s = session();
        let two = json!([{"name": "a.jsx", "source": "1"}, {"name": "a.jsx", "source": "2"}]);
        assert!(s.execute("prefs.set", json!({"path": "scripts.entries", "value": two})).is_err());
        let kept = within_limits(serde_json::from_value(two).unwrap());
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].source.as_deref(), Some("1"));
        // A text too long to keep doesn't take its name from a later one that fits.
        let long = "x".repeat(MAX_STORED_SOURCE + 1);
        let kept = within_limits(serde_json::from_value(json!([{"name": "a.jsx", "source": long}, {"name": "a.jsx", "source": "2"}])).unwrap());
        assert_eq!(kept.iter().map(|e| e.source.as_deref()).collect::<Vec<_>>(), [Some("2")]);
        // Nor does an entry with no text at all, which a preference set refuses.
        let bare = json!([{"name": "b.jsx"}]);
        assert!(s.execute("prefs.set", json!({"path": "scripts.entries", "value": bare})).is_err());
        let kept = within_limits(serde_json::from_value(json!([{"name": "a.jsx"}, {"name": "a.jsx", "source": "2"}])).unwrap());
        assert_eq!(kept.iter().map(|e| e.source.as_deref()).collect::<Vec<_>>(), [Some("2")]);
    }

    /// A script listed some other way than Load (a preferences file) runs only if Load would have
    /// listed it.
    #[test]
    fn a_listed_script_load_would_refuse_does_not_run() {
        let mut s = session();
        s.execute("prefs.set", json!({"path": "scripts.entries", "value": [{"name": "c.jsxbin", "source": "1"}, {"name": "x", "path": "/x/notes.txt"}]}))
            .unwrap();
        for i in 0..2 {
            assert!(crate::script_cmds::resolve_in(&s, &json!({"index": i})).is_err(), "{i}");
        }
    }

    /// The engine alone can't run a listed script either: it says so, after checking the index.
    #[test]
    fn a_run_of_a_listed_script_without_the_app_is_refused_with_its_reason() {
        let mut s = session();
        s.execute("file.scripts.load", json!({"name": "a.js", "source": "1"})).unwrap();
        let err = s.execute("file.scripts.run", json!({"index": 0})).unwrap_err().to_string();
        assert!(err.contains(crate::script_cmds::NEEDS_THE_APP), "{err}");
        let err = s.execute("file.scripts.run", json!({"index": 1})).unwrap_err().to_string();
        assert!(err.contains("no script 1"), "{err}");
    }

    #[test]
    fn bad_params_are_errors() {
        let mut s = session();
        for (id, p) in [
            ("file.scripts.load", json!({})),
            ("file.scripts.load", json!({"path": ""})),
            ("file.scripts.load", json!({"path": "/x/actions.json"})),
            ("file.scripts.load", json!({"path": "/x/compiled.jsxbin"})),
            ("file.scripts.load", json!({"path": "/x/plugin.psjs"})),
            ("file.scripts.load", json!({"path": "/x/a.js", "source": "1"})),
            ("file.scripts.load", json!({"source": "1"})),
            ("file.scripts.load", json!({"name": "big.js", "source": "x".repeat(MAX_STORED_SOURCE + 1)})),
            ("file.scripts.load", json!({"name": "a.js", "source": "1", "tags": 5})),
            ("file.scripts.remove", json!({"index": 0})),
            ("file.scripts.remove", json!({"index": -1})),
            ("file.scripts.setTags", json!({"index": 3, "tags": "a"})),
            ("file.scripts.run", json!({"index": "0"})),
        ] {
            assert!(s.execute(id, p.clone()).is_err(), "{id} {p}");
        }
    }

    #[test]
    fn a_script_file_over_the_limit_is_refused_before_it_is_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("huge.jsx");
        std::fs::File::create(&path).unwrap().set_len(crate::script_cmds::MAX_SCRIPT_BYTES as u64 + 1).unwrap();
        let err = session().execute("file.scripts.load", json!({ "path": path.to_string_lossy() })).unwrap_err().to_string();
        assert!(err.contains("larger than"), "{err}");
    }

    #[test]
    fn the_list_is_bounded() {
        let mut s = session();
        for i in 0..MAX_SCRIPTS {
            s.execute("file.scripts.load", json!({"name": format!("{i}.js"), "source": "1"})).unwrap();
        }
        assert!(s.execute("file.scripts.load", json!({"name": "one-more.js", "source": "1"})).is_err());
    }

    #[test]
    fn the_texts_the_list_keeps_are_bounded_in_total() {
        let mut s = session();
        let text = "x".repeat(MAX_STORED_SOURCE);
        for i in 0..MAX_STORED_TOTAL / MAX_STORED_SOURCE {
            s.execute("file.scripts.load", json!({"name": format!("{i}.js"), "source": text})).unwrap();
        }
        let err = s.execute("file.scripts.load", json!({"name": "more.js", "source": "1"})).unwrap_err().to_string();
        assert!(err.contains("512 KiB"), "{err}");
        s.execute("file.scripts.remove", json!({"index": 0})).unwrap();
        s.execute("file.scripts.load", json!({"name": "more.js", "source": "1"})).unwrap();
    }

    /// The list's limits hold for every way into the preferences, not only for Load: setting
    /// the list is refused past them, and a saved list past them loads cut to what fits.
    #[test]
    fn the_lists_limits_hold_where_the_preferences_take_it() {
        let entry = |i: usize, source: &str| json!({"name": format!("{i}.js"), "source": source});
        let too_long = vec![entry(0, &"x".repeat(MAX_STORED_SOURCE + 1))];
        let too_much: Vec<Value> = (0..=MAX_STORED_TOTAL / MAX_STORED_SOURCE).map(|i| entry(i, &"x".repeat(MAX_STORED_SOURCE))).collect();
        let too_many: Vec<Value> = (0..=MAX_SCRIPTS).map(|i| entry(i, "1")).collect();
        let many_tags: Vec<String> = (0..=MAX_TAGS).map(|i| i.to_string()).collect();
        let too_many_tags = vec![json!({"name": "a.js", "source": "1", "tags": many_tags})];
        let too_long_tag = vec![json!({"name": "a.js", "source": "1", "tags": ["x".repeat(MAX_TAG_CHARS + 1)]})];
        let too_long_path = vec![json!({"name": "a.js", "path": format!("/{}.js", "x".repeat(MAX_NAME_BYTES))})];
        for entries in [too_long, too_much, too_many, too_many_tags, too_long_tag, too_long_path] {
            let mut prefs = crate::prefs::Preferences::default();
            assert!(prefs.set("scripts.entries", json!(entries)).is_err(), "set past the limits");
            assert!(prefs.set("scripts", json!({"entries": entries})).is_err(), "set past the limits");
            assert!(prefs.scripts.entries.is_empty(), "a refused set keeps the list");
            let saved: crate::prefs::Preferences = serde_json::from_value(json!({"scripts": {"entries": entries}})).unwrap();
            let kept = &saved.scripts.entries;
            assert!(kept.len() < entries.len(), "a saved list past the limits loads cut");
            assert!(over_limits(kept).is_none());
        }
        let mut prefs = crate::prefs::Preferences::default();
        prefs.set("scripts.entries", json!([entry(0, "1")])).unwrap();
        assert_eq!(prefs.scripts.entries.len(), 1, "a list within the limits is set");
    }

    #[test]
    fn a_script_file_is_read_for_every_run_and_loading_it_again_keeps_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tool.jsx");
        std::fs::write(&path, "1").unwrap();
        let path = path.to_string_lossy().into_owned();
        let mut s = session();
        s.execute("file.scripts.load", json!({"path": path, "tags": ["Tagged"]})).unwrap();
        std::fs::write(&path, "2").unwrap();
        assert_eq!(crate::script_cmds::resolve_in(&s, &json!({"index": 0})).unwrap().1, "2");
        let again = s.execute("file.scripts.load", json!({"path": path})).unwrap();
        assert_eq!((again["index"].as_u64(), again["scripts"][0]["tags"].clone()), (Some(0), json!(["Tagged"])));
        assert_eq!(crate::script_cmds::resolve_in(&s, &json!({"path": path})).unwrap().2, None, "a run by path has no tag");
        std::fs::write(&path, [0xFF, 0xFE, 0x00]).unwrap();
        assert!(crate::script_cmds::resolve_in(&s, &json!({"index": 0})).is_err(), "not UTF-8");
    }
}
