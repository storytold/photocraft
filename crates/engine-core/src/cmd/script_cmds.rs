//! File › Scripts: running a JavaScript file (`.js`, `.jsx`).
//!
//! The engine reads and checks what a run needs ([`resolve`]: the script's name and text). It
//! runs nothing: a run needs a script host and an interface for its dialogs, which the app has
//! and the engine does not. The app handles `file.scripts.run` itself; reaching the engine's own
//! handler (the CLI, an engine without the app) is an error that says so, never a success that
//! ran nothing.

use serde_json::Value;

use crate::commands::CommandSpec;
use crate::file_cmds::{extension, file_name, read_file_limited};
use crate::{EngineError, Result, Session};

/// The command that runs a script.
pub const RUN: &str = "file.scripts.run";

/// Largest script a run reads.
pub const MAX_SCRIPT_BYTES: usize = 16 << 20;

/// Why a script can't run here.
pub const NEEDS_THE_APP: &str = "running a JavaScript script needs the PhotoCraft app; it was not run";

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// Whether `name` is a script the app runs: `.js` or `.jsx`. Compiled `.jsxbin` and UXP
/// scripts (`.psjs`, `.ccjs`) are refused with a reason.
///
/// # Errors
/// Why `name` is not a script the app runs.
pub fn runnable(cmd: &str, name: &str) -> Result<()> {
    match extension(name).as_deref() {
        Some("js" | "jsx") => Ok(()),
        Some("jsxbin") => Err(bad(cmd, "compiled ExtendScript (.jsxbin) can't be run; load the .jsx it was made from")),
        Some(ext @ ("psjs" | "ccjs")) => Err(bad(cmd, format!("UXP scripts (.{ext}) are not supported; PhotoCraft runs .js and .jsx scripts"))),
        _ => Err(bad(cmd, format!("{name} is not a script (.js or .jsx)"))),
    }
}

/// The most text of a script an action keeps as a step: a longer one runs but isn't recorded.
pub const MAX_RECORDED_SOURCE: usize = 256 << 10;

/// The most scripts File › Scripts lists from its scripts folder.
pub const MAX_FOLDER_SCRIPTS: usize = 200;

/// The scripts File › Scripts lists from the folder `dir`: its `.js` and `.jsx` files (not
/// hidden ones or folders), each by its name without the extension, in name order, at most
/// [`MAX_FOLDER_SCRIPTS`]. A folder that is missing or can't be read lists none.
pub fn folder_scripts(dir: &std::path::Path) -> Vec<(String, std::path::PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut scripts: Vec<(String, std::path::PathBuf)> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let name = path.file_name()?.to_str()?;
            let stem = path.file_stem()?.to_str()?;
            (!name.starts_with('.') && runnable("file.scripts.run", name).is_ok() && path.is_file()).then(|| (stem.to_owned(), path.clone()))
        })
        .collect();
    scripts.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.1.cmp(&b.1)));
    scripts.truncate(MAX_FOLDER_SCRIPTS);
    scripts
}

/// The text of the script file at `path`: at most [`MAX_SCRIPT_BYTES`], UTF-8, without a
/// byte-order mark.
///
/// # Errors
/// The file can't be read, is too large, or is not UTF-8 text.
pub fn read_script(cmd: &str, path: &str) -> Result<String> {
    // A larger file is refused before it is read.
    let bytes = read_file_limited(path, MAX_SCRIPT_BYTES as u64).map_err(|e| match e.kind() {
        std::io::ErrorKind::FileTooLarge | std::io::ErrorKind::OutOfMemory => {
            bad(cmd, format!("{} is larger than {} MiB", file_name(path), MAX_SCRIPT_BYTES >> 20))
        }
        _ => EngineError::Other(format!("{path}: {e}")),
    })?;
    // ExtendScript files are often saved with a byte-order mark.
    let text = String::from_utf8(bytes).map_err(|_| bad(cmd, format!("{} is not UTF-8 text", file_name(path))))?;
    Ok(text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text))
}

/// What a run of the script `p` names needs: its name and text. `p` is `{"path"}` (a `.js` or
/// `.jsx` file) or `{"name", "source"}` (a script's text, as the web gets it).
///
/// # Errors
/// The parameters name no script, or the script can't be read.
pub fn resolve(p: &Value) -> Result<(String, String)> {
    let cmd = RUN;
    match (p.get("path").and_then(Value::as_str), p.get("source").and_then(Value::as_str)) {
        (Some(path), None) => {
            runnable(cmd, path)?;
            Ok((file_name(path), read_script(cmd, path)?))
        }
        (None, Some(source)) => {
            let name = p.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "a script's text needs its \"name\""))?;
            runnable(cmd, name)?;
            if source.len() > MAX_SCRIPT_BYTES {
                return Err(bad(cmd, format!("a script can be at most {} MiB", MAX_SCRIPT_BYTES >> 20)));
            }
            Ok((file_name(name), source.trim_start_matches('\u{feff}').to_owned()))
        }
        _ => Err(bad(cmd, "give \"path\" (a .js or .jsx file), or \"name\" and \"source\"")),
    }
}

/// `file.scripts.run` where the app did not take it: the script is checked, and the run refused.
fn run(_: &mut Session, p: &Value) -> Result<Value> {
    resolve(p)?;
    Err(EngineError::Other(NEEDS_THE_APP.into()))
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: RUN,
        label: "Run Script",
        menu: &[],
        shortcut: None,
        params: r#"{"path":str? (a .js or .jsx file),"name":str? (with source),"source":str?} (path, or name with source) → {script, running} (the app starts the run; without the app this is an error)"#,
        enabled: always,
        // Recorded into actions as a step. Only the app journals it, through
        // `Session::journal_app_command` once its run started: this handler always refuses.
        journal: true,
        run,
    }]
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// Record an action holding one run of a script, as the app records it.
    fn recorded(s: &mut crate::Session, action: &str) -> Value {
        s.execute("actions.record", json!({"name": action})).unwrap();
        s.journal_app_command("file.scripts.run", json!({"name": "a.js", "source": "1"}));
        s.execute("actions.stop", json!({})).unwrap();
        s.execute("actions.get", json!({"action": action})).unwrap()["steps"].clone()
    }

    /// Played without the app (the command line, an agent's headless engine), a script step
    /// fails with its reason: the action doesn't end as if it had run.
    #[test]
    fn a_script_step_played_without_the_app_fails_with_its_reason() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        recorded(&mut s, "Run A");
        let played = s.execute("actions.play", json!({"action": "Run A"}));
        let text = match &played {
            Ok(v) => v.to_string(),
            Err(e) => e.to_string(),
        };
        assert!(text.contains(super::NEEDS_THE_APP), "{text}");
        assert!(played.is_err() || played.as_ref().is_ok_and(|v| v.get("failed").is_some()), "{text}");
    }

    /// The `.atn` format has no script step: Save Actions refuses an action that holds one and
    /// names the step, and `"skipUnsupported": true` leaves it out of the file. Either way the
    /// script step stays PhotoCraft's: the action keeps it, with the script it runs.
    #[test]
    fn an_atn_save_keeps_the_script_step_for_photocraft() {
        let mut s = crate::session();
        let steps = recorded(&mut s, "Run A");
        assert_eq!(steps[0][0], "file.scripts.run");
        let e = s.execute("actions.save", json!({})).unwrap_err().to_string();
        assert!(e.contains("Run A") && e.contains("file.scripts.run") && e.contains("skipUnsupported"), "{e}");
        let saved = s.execute("actions.save", json!({"skipUnsupported": true})).unwrap();
        assert_eq!(saved["skipped"][0]["id"], "file.scripts.run", "{saved}");
        let bytes = photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap();
        let loaded = crate::cmd::atn_cmds::import(&bytes).unwrap();
        assert!(loaded.actions.iter().flat_map(|a| &a.steps).all(|step| step.command != "file.scripts.run"), "{:?}", loaded.actions);
        let kept = s.execute("actions.get", json!({"action": "Run A"})).unwrap()["steps"].clone();
        assert_eq!(kept, steps, "the action keeps its script step");
    }

    /// File › Scripts lists a folder's scripts by name, in name order, leaving out what isn't
    /// one it runs: other files, hidden files and folders.
    #[test]
    fn a_scripts_folder_lists_its_scripts_by_name() {
        let dir = std::env::temp_dir().join(format!("pc-scripts-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Sub.jsx")).unwrap();
        for name in ["b Tidy.jsx", "a export.JS", "notes.txt", ".hidden.jsx", "old.jsxbin"] {
            std::fs::write(dir.join(name), "1").unwrap();
        }
        let listed: Vec<String> = super::folder_scripts(&dir).into_iter().map(|(name, _)| name).collect();
        assert_eq!(listed, ["a export", "b Tidy"]);
        assert!(super::folder_scripts(&dir.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    #[test]
    fn a_script_is_read_without_its_byte_order_mark() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hello.jsx");
        std::fs::write(&path, "\u{feff}alert(1)").unwrap();
        let (name, source) = resolve(&json!({"path": path.to_str().unwrap()})).unwrap();
        assert_eq!((name.as_str(), source.as_str()), ("hello.jsx", "alert(1)"));
        assert_eq!(resolve(&json!({"name": "x.js", "source": "\u{feff}1"})).unwrap(), ("x.js".to_owned(), "1".to_owned()));
    }

    #[test]
    fn what_is_not_a_runnable_script_is_refused_with_its_reason() {
        for (p, why) in [
            (json!({}), "give"),
            (json!({"path": "/x/actions.json"}), "not a script"),
            (json!({"path": "/x/compiled.jsxbin"}), "jsxbin"),
            (json!({"path": "/x/uxp.psjs"}), "UXP"),
            (json!({"source": "1"}), "needs its \"name\""),
            (json!({"name": "x.js", "source": "x".repeat(MAX_SCRIPT_BYTES + 1)}), "at most"),
        ] {
            let e = resolve(&p).unwrap_err().to_string();
            assert!(e.contains(why), "{p}: {e}");
        }
    }

    /// Without the app nothing runs the script: the command says so instead of reporting a run.
    #[test]
    fn the_engine_alone_refuses_to_run_a_script() {
        let mut s = crate::session();
        let e = s.execute("file.scripts.run", json!({"name": "x.js", "source": "alert(1)"})).unwrap_err().to_string();
        assert!(e.contains(NEEDS_THE_APP), "{e}");
    }
}
