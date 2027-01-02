use photocraft_engine::actions_cmds::ActionsExt;
use std::io::Write;
use std::path::{Path, PathBuf};

use photocraft_automation::Headless;
use photocraft_engine::actions_cmds::{Action, ActionList, ActionsFile};
use photocraft_io::ExportOptions;
use serde_json::json;

use crate::{
    CliError, Result,
    actions::load_batch_actions_file,
    args::{BatchArgs, DropletArgs},
    output::{warn_all, warn_dedup},
};

/// Whether `a` and `b` name the same existing folder, however they are spelt (relative, with a
/// trailing separator, through a symbolic link).
fn same_dir(a: &Path, b: &Path) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

pub(crate) fn is_input(p: &Path) -> bool {
    p.is_file() && p.file_name().is_some_and(|name| photocraft_engine::file_cmds::openable_name(&name.to_string_lossy()))
}

/// Drops the view steps the desktop records from `action` (#3143), keeping its unchecked and
/// dialog flags on the steps that remain (#6860). Recorded Save steps stay in `action` so
/// playback can authorize them under the active or inherited automation gate on the selected path
/// before skipping execution (`skip_shell_saves`).
fn strip_shell_steps(action: &mut Action) {
    use photocraft_engine::actions_cmds::shell_view_command;
    let (mut steps, mut disabled, mut dialogs) = (Vec::new(), std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
    for (i, step) in std::mem::take(&mut action.steps).into_iter().enumerate() {
        if shell_view_command(&step.command) {
            continue;
        }
        if action.disabled.contains(&i) {
            disabled.insert(steps.len());
        }
        if action.dialogs.contains(&i) {
            dialogs.insert(steps.len());
        }
        steps.push(step);
    }
    (action.steps, action.disabled, action.dialogs) = (steps, disabled, dialogs);
}

/// The warnings for inputs whose result takes the output name of an earlier input's (`pic.png` and
/// `pic.tif` saved as JPEG, `Logo.png` and `logo.tif` where the disk ignores case, or a `--naming`
/// template without a distinguishing part). Batch keeps Photoshop's measured behaviour, the later
/// result replaces the earlier one (docs/batch-naming.md), but says so before it starts instead of
/// losing a result silently (#17289). Names are grouped by their lowercased file name, a cheap
/// superset of the clashes, and each candidate pair is confirmed with the engine's
/// `same_destination`, so case folding follows the disk the results go to.
fn shared_target_warnings(inputs: &[photocraft_engine::file_cmds::BatchInput], targets: &[PathBuf]) -> Vec<String> {
    let mut seen = std::collections::HashMap::<String, Vec<usize>>::new();
    let mut warnings = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        let key = target.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
        let earlier = seen.entry(key).or_default();
        // The latest earlier input with the same destination is the one this result replaces.
        let replaced =
            earlier.iter().rev().find(|&&first| targets.get(first).is_some_and(|other| photocraft_engine::file_cmds::same_destination(other, target)));
        if let Some(&first) = replaced {
            let input = |i: usize| inputs.get(i).map(|input| input.path.as_str()).unwrap_or_default();
            warnings.push(format!(
                "{} and {} are both saved as {}: the later result replaces the earlier one; pass --naming \"{{name}}_{{serial}}.{{ext}}\" to keep both",
                input(first),
                input(index),
                target.display()
            ));
        }
        earlier.push(index);
    }
    warnings
}

pub(crate) fn batch(a: &BatchArgs, out: &mut dyn Write, err: &mut dyn Write) -> Result {
    let (in_dir, out_dir) = (a.in_dir.as_path(), a.out.as_path());
    let (actions, mut set, warnings, automation) = load_batch_actions_file(&a.actions, a.action.as_deref())?;
    set.iter_mut().for_each(strip_shell_steps);
    let mut seen_warnings = std::collections::HashSet::<String>::new();
    warn_dedup(err, &warnings, &mut seen_warnings);
    let opts = ExportOptions::from(&a.export);
    // Results are saved as `<out>/<stem>.<ext>`, so an `--out` that is the `--in` folder would
    // replace the originals (#492).
    if !a.in_place && same_dir(in_dir, out_dir) {
        return Err(CliError::OutIsIn(out_dir.to_path_buf()));
    }
    let inputs: Vec<photocraft_engine::file_cmds::BatchInput> = if a.recursive {
        photocraft_engine::file_cmds::list_images_tree_filtered(in_dir, out_dir, "photocraft-cli batch", is_input)?
    } else {
        let mut images = Vec::new();
        let entries = std::fs::read_dir(in_dir).map_err(|source| CliError::ReadDir { path: in_dir.to_path_buf(), source })?;
        for entry in entries {
            let path = entry.map_err(|source| CliError::ReadDir { path: in_dir.to_path_buf(), source })?.path();
            if is_input(&path) {
                let input = path.to_str().ok_or_else(|| CliError::BatchOption(format!("batch input path must be valid UTF-8: {path:?}")))?;
                images.push(photocraft_engine::file_cmds::BatchInput { path: input.to_owned(), rel_dir: String::new() });
            }
        }
        // The tree listing already holds the engine's order (each folder's files, then its
        // subfolders), which `{serial}` numbers; only the flat listing needs sorting.
        images.sort_by(|a, b| a.path.cmp(&b.path));
        images
    };
    let (mut ok, mut failed) = (0, 0);
    // `--format .jpg` names outputs `<stem>.jpg`, as `--format jpg` does (#490).
    let format = a.export.format.as_deref().map(|f| f.strip_prefix('.').unwrap_or(f));
    let named = photocraft_engine::file_cmds::plan_batch_names(
        &inputs,
        &out_dir.to_string_lossy(),
        format.unwrap_or("same"),
        &json!({"naming": a.naming.as_deref().unwrap_or(""), "startingSerial": a.start_serial.unwrap_or(1)}),
    )
    .map_err(|error| CliError::Naming(error.to_string()))?;
    let targets: Vec<PathBuf> = match named {
        Some(paths) => paths.into_iter().map(PathBuf::from).collect(),
        None => inputs
            .iter()
            .map(|input| {
                let path = Path::new(&input.path);
                let ext = format.map_or_else(|| photocraft_engine::file_cmds::batch_same_format(&input.path), str::to_owned);
                let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                out_dir.join(format!("{stem}.{ext}"))
            })
            .collect(),
    };
    let plan: Vec<_> = inputs.iter().zip(&targets).map(|(input, target)| (input.path.clone(), target.to_string_lossy().into_owned())).collect();
    photocraft_engine::file_cmds::validate_flat_outputs(&plan).map_err(|error| CliError::Naming(error.to_string()))?;
    if let Some(log) = &a.error_log {
        let same = |path: &Path| photocraft_engine::file_cmds::same_destination(log, path);
        if same(&a.actions) {
            return Err(CliError::BatchOption("--error-log must not replace the --actions file".into()));
        }
        if inputs.iter().any(|input| same(Path::new(&input.path))) || targets.iter().any(|target| same(target)) {
            return Err(CliError::BatchOption("--error-log must not replace an input or batch output".into()));
        }
    }
    warn_all(err, &shared_target_warnings(&inputs, &targets));
    std::fs::create_dir_all(out_dir)?;
    let mut failures = Vec::new();
    let policy = crate::gpu::GpuPolicy::from_args(&a.gpu)?;
    let mut renderer = policy.create_renderer();
    for (input, target) in inputs.iter().zip(targets) {
        let input = Path::new(&input.path);
        // The selected format encodes the bytes, whatever extension `--naming` gives the file.
        // Without --format, a file PhotoCraft only opens (.kra, raw, …) is saved as PSD, the
        // same format `--naming`'s {ext} plans.
        let ext = format.map_or_else(|| photocraft_engine::file_cmds::batch_same_format(&input.to_string_lossy()), str::to_owned);
        let mut h = Headless::trusted_local();
        h.set_renderer(renderer.take());
        let mut import_warnings = Vec::<String>::new();
        let r = (|| -> Result<Vec<String>> {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            // Steps that play another action find it in the set; the session's playback stack
            // stops an action that calls itself.
            h.session.actions_mut().list = ActionList::from_file(ActionsFile::new(set.clone(), Vec::new()));
            // Actions automation wrote (marked droplets, actions.json entries, or calledActions)
            // keep automation's gate in CLI batch runs too (#11578).
            h.session.automation_gate = Some(photocraft_automation::workspace::authorize_desktop_engine_step);
            // Recorded Save steps stay in called actions until playback reaches them on the
            // selected path, where they are authorized under the active or inherited gate and then
            // skipped instead of executed.
            h.session.recording.skip_shell_saves = true;
            let opened = h.open_with_approval(input, a.approve_high_memory)?;
            import_warnings = serde_json::from_value(opened["warnings"].clone()).unwrap_or_default();
            for warning in &import_warnings {
                let _ = writeln!(err, "warning: {}: {warning}", input.display());
            }
            let step_result = (|| -> Result {
                if automation {
                    h.session.authorize = h.session.automation_gate;
                }
                for (id, p) in &actions {
                    if photocraft_engine::actions_cmds::shell_view_command(id) || photocraft_engine::actions_cmds::noop_step(&h.session, id, p) {
                        continue;
                    }
                    if photocraft_engine::actions_cmds::shell_save_command(id) {
                        // The CLI writes the batch target itself, but a recorded Save is still a
                        // step of an automation-marked action/droplet: judge it with the kept gate
                        // as engine Batch and droplets do, so a refused Save command cannot ride
                        // along by being skipped here.
                        if let Some(gate) = h.session.authorize {
                            gate(id, p).map_err(|source| CliError::Command { id: id.clone(), source: source.into() })?;
                        }
                        continue;
                    }
                    let r = h.command_run(id, p.clone()).map_err(|source| CliError::Command { id: id.clone(), source })?;
                    // A failed step inside a called action makes this file an error, not a saved result.
                    if let Some(message) = photocraft_engine::actions_cmds::nested_failure(id, &r) {
                        return Err(CliError::NestedFailure { id: id.clone(), message });
                    }
                }
                Ok(())
            })();
            if automation {
                h.session.authorize = None;
            }
            step_result?;
            let r = h.save(None, Some(&target), Some(&ext), &opts)?;
            Ok(serde_json::from_value(r["warnings"].clone()).unwrap_or_default())
        })();
        let mut diags = h.drain_diagnostics();
        diags.retain(|warning| !import_warnings.contains(warning));
        // Release the item's GPU caches before the renderer moves on to the next file.
        if h.session.active_index().is_some() {
            let _ = h.close(None);
        }
        if let Some(recovered) = h.take_renderer() {
            renderer = Some(recovered);
        }
        match r {
            Ok(mut ws) => {
                ok += 1;
                let _ = writeln!(out, "ok    {} -> {}", input.display(), target.display());
                // Each file's own export warnings (e.g. transparency composited over white) are
                // reported for that file, even when an earlier file had the same warning.
                ws.retain(|warning| !import_warnings.contains(warning));
                warn_all(err, &ws);
                // A fallback diagnostic can also be in this file's export warnings; report it
                // once, through the per-file warnings above, not twice.
                let pending: Vec<String> = diags.into_iter().filter(|d| !ws.contains(d)).collect();
                warn_dedup(err, &pending, &mut seen_warnings);
            }
            Err(e) => {
                failed += 1;
                let _ = writeln!(err, "FAIL  {}: {e}", input.display());
                warn_dedup(err, &diags, &mut seen_warnings);
                failures.push((input.to_string_lossy().into_owned(), e.to_string()));
                if a.stop_on_error {
                    break;
                }
            }
        }
    }
    let skipped = inputs.len().saturating_sub(ok + failed);
    if skipped > 0 {
        let _ = writeln!(err, "--stop-on-error: {skipped} remaining input(s) skipped");
        let _ = writeln!(out, "{ok} succeeded, {failed} failed, {skipped} skipped");
    } else {
        let _ = writeln!(out, "{ok} succeeded, {failed} failed");
    }
    // After the summary, so a log that can't be written doesn't hide the counts.
    if let Some(path) = &a.error_log {
        let bytes = photocraft_engine::file_cmds::encode_batch_error_log(failures.iter().map(|(file, error)| (file.as_str(), error.as_str())));
        photocraft_format::atomic_write(path, &bytes)?;
    }
    if failed > 0 { Err(CliError::FilesFailed(failed)) } else { Ok(()) }
}

pub(crate) fn droplet(a: &DropletArgs, out: &mut dyn Write, err: &mut dyn Write) -> Result {
    // The engine command takes its paths as JSON text, so a path that isn't valid UTF-8 stops here
    // with the same exit 1 as `info`'s, not at parsing.
    fn text<'a>(path: &'a Path, what: &'static str) -> Result<&'a str> {
        path.to_str().ok_or_else(|| CliError::PathNotUtf8 { what, path: path.to_path_buf() })
    }
    let inputs = a.inputs.iter().map(|i| text(i, "droplet input")).collect::<Result<Vec<_>>>()?;
    let mut p = json!({"droplet": text(&a.file, "droplet file")?, "input": inputs});
    if let Some(o) = &a.out {
        p["output"] = json!(text(o, "--out")?);
    }
    let mut s = photocraft_engine::Session::new();
    // Droplets made from an action automation wrote (or calling one in `calledActions`) keep
    // automation's gate when run through `photocraft-cli droplet` too (#11578).
    s.automation_gate = Some(photocraft_automation::workspace::authorize_desktop_engine_step);
    let id = "file.automate.runDroplet";
    let r = s.execute(id, p)?;
    for f in r["files"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "ok    {}", f.as_str().unwrap_or_default());
    }
    for notice in r["notices"].as_array().into_iter().flatten() {
        if let Some(file) = notice["file"].as_str() {
            for warning in notice["warnings"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str) {
                if let Some(source) = notice["source"].as_str() {
                    let _ = writeln!(err, "warning: {file}: {warning} (source: {source})");
                } else {
                    let _ = writeln!(err, "warning: {file}: {warning}");
                }
            }
        }
    }
    let errors = r["errors"].as_array().cloned().unwrap_or_default();
    for e in &errors {
        let _ = writeln!(err, "FAIL  {}: {}", e["file"].as_str().unwrap_or_default(), e["error"].as_str().unwrap_or_default());
    }
    // The log can fail independently of the files. Keep the file count when both fail.
    if let Some(message) = photocraft_engine::actions_cmds::nested_failure(id, &r) {
        if errors.is_empty() {
            return Err(CliError::Other(message));
        }
        let _ = writeln!(err, "error: {message}");
    }
    if errors.is_empty() { Ok(()) } else { Err(CliError::FilesFailed(errors.len())) }
}

#[cfg(test)]
#[path = "batch_collision_tests.rs"]
mod collision_tests;

#[cfg(test)]
mod batch_action_set_tests {
    use super::*;
    use crate::test_support::{Invoke, invoke};
    use serde_json::Value;

    #[test]
    fn batch_plays_transitive_actions_captured_in_a_droplet() {
        use photocraft_engine::actions_cmds::ActionStep;

        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        std::fs::create_dir(dir.path().join("in")).unwrap();
        let Invoke { code, stderr, .. } = invoke(&["run", "--new", r#"{"width":8,"height":6}"#, "--out", &path("in/a.png")]);
        assert_eq!(code, 0, "{stderr}");

        let mut maker = photocraft_engine::Session::new();
        let list = &mut maker.actions_mut().list;
        list.push(Action::new("Middle", vec![ActionStep::new("actions.play", json!({"action": "Rotate"}))])).unwrap();
        list.push(Action::new("Rotate", vec![ActionStep::new("image.imageRotation.90cw", json!({}))])).unwrap();
        maker
            .execute("file.automate.createDroplet", json!({"path": path("turn.pcdroplet"), "steps": [["actions.play", {"action": "Middle"}]], "shim": false}))
            .unwrap();

        let Invoke { code, stdout, stderr } = invoke(&["batch", "--actions", &path("turn.pcdroplet"), "--in", &path("in"), "--out", &path("out")]);
        assert_eq!(code, 0, "{stdout}{stderr}");
        let Invoke { code, stdout: info, stderr } = invoke(&["info", &path("out/a.png"), "--compact"]);
        assert_eq!(code, 0, "{stderr}");
        let info: Value = serde_json::from_str(&info).unwrap();
        assert_eq!((info["width"].as_u64(), info["height"].as_u64()), (Some(6), Some(8)), "the captured leaf rotated the input");
    }

    /// `photocraft-cli droplet` and `photocraft-cli batch --actions <droplet>` keep automation's
    /// gate on droplets made from actions automation wrote (directly or via `calledActions`), while
    /// allowing safe steps in marked droplets and keeping user-authored droplets unconfined (#11578).
    #[test]
    fn droplet_and_batch_cli_keep_automations_gate_on_marked_droplets() {
        use photocraft_engine::actions_cmds::ActionStep;

        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        std::fs::create_dir(dir.path().join("in")).unwrap();
        let Invoke { code, stderr, .. } = invoke(&["run", "--new", r#"{"width":8,"height":6}"#, "--out", &path("in/a.png")]);
        assert_eq!(code, 0, "{stderr}");
        let Invoke { code, stderr, .. } = invoke(&["run", "--new", r#"{"width":4,"height":4}"#, "--out", &path("secret.png")]);
        assert_eq!(code, 0, "{stderr}");

        let mut maker = photocraft_engine::Session::new();
        let open_step = ActionStep::new("file.openAs", json!({"path": path("secret.png"), "as": "png"}));
        let mut planted = Action::new("Planted", vec![open_step.clone()]);
        planted.automation = true;
        let mut planted_safe = Action::new("PlantedSafe", vec![ActionStep::new("image.imageRotation.90cw", json!({}))]);
        planted_safe.automation = true;
        let mine = Action::new("Mine", vec![open_step]);
        let wrapper = Action::new("Wrapper", vec![ActionStep::new("actions.play", json!({"action": "Planted"}))]);
        let list = &mut maker.actions_mut().list;
        list.push(planted).unwrap();
        list.push(planted_safe).unwrap();
        list.push(mine).unwrap();
        list.push(wrapper).unwrap();

        for (file, action) in
            [("planted.pcdroplet", "Planted"), ("planted-safe.pcdroplet", "PlantedSafe"), ("mine.pcdroplet", "Mine"), ("wrapper.pcdroplet", "Wrapper")]
        {
            maker.execute("file.automate.createDroplet", json!({"path": path(file), "action": action, "format": "png", "shim": false})).unwrap();
        }

        // `photocraft-cli droplet`: marked ambient file access is refused (direct and via calledActions).
        let Invoke { code, stderr, .. } = invoke(&["droplet", &path("planted.pcdroplet"), &path("in/a.png"), "--out", &path("drop-planted")]);
        assert_ne!(code, 0, "marked droplet with file.openAs must fail");
        assert!(stderr.contains("disabled"), "{stderr}");
        assert!(!dir.path().join("drop-planted/a.png").exists());

        let Invoke { code, stderr, .. } = invoke(&["droplet", &path("wrapper.pcdroplet"), &path("in/a.png"), "--out", &path("drop-wrapper")]);
        assert_ne!(code, 0, "user droplet calling marked action with file.openAs must fail");
        assert!(stderr.contains("disabled"), "{stderr}");
        assert!(!dir.path().join("drop-wrapper/a.png").exists());

        // Safe steps in a marked droplet and user-authored droplets still run.
        let Invoke { code, stdout, stderr } = invoke(&["droplet", &path("planted-safe.pcdroplet"), &path("in/a.png"), "--out", &path("drop-safe")]);
        assert_eq!(code, 0, "{stdout}{stderr}");
        assert!(dir.path().join("drop-safe/a.png").is_file());

        let Invoke { code, stdout, stderr } = invoke(&["droplet", &path("mine.pcdroplet"), &path("in/a.png"), "--out", &path("drop-mine")]);
        assert_eq!(code, 0, "{stdout}{stderr}");
        assert!(dir.path().join("drop-mine/a.png").is_file());

        // `photocraft-cli batch --actions <droplet>`: keeps the same gate.
        let Invoke { code, stderr, .. } = invoke(&["batch", "--actions", &path("planted.pcdroplet"), "--in", &path("in"), "--out", &path("batch-planted")]);
        assert_ne!(code, 0, "CLI batch on marked droplet with file.openAs must fail");
        assert!(stderr.contains("disabled"), "{stderr}");
        assert!(!dir.path().join("batch-planted/a.png").exists());

        let Invoke { code, stderr, .. } = invoke(&["batch", "--actions", &path("wrapper.pcdroplet"), "--in", &path("in"), "--out", &path("batch-wrapper")]);
        assert_ne!(code, 0, "CLI batch on wrapper droplet calling marked action must fail");
        assert!(stderr.contains("disabled"), "{stderr}");
        assert!(!dir.path().join("batch-wrapper/a.png").exists());

        let Invoke { code, stdout, stderr } = invoke(&["batch", "--actions", &path("mine.pcdroplet"), "--in", &path("in"), "--out", &path("batch-mine")]);
        assert_eq!(code, 0, "{stdout}{stderr}");
        assert!(dir.path().join("batch-mine/a.png").is_file());
    }

    /// Recorded Save steps stay in called actions during CLI Batch so playback authorizes them
    /// only on the selected path under the active or inherited automation gate before skipping
    /// execution (`PRRT_kwDOU1UDD87JgUi8`, `PRRT_kwDOU1UDD87JgUjD`, #11578).
    #[test]
    fn called_save_steps_are_authorized_on_selected_path_with_inherited_gate() {
        use photocraft_engine::actions_cmds::ActionStep;

        fn allow_all(_: &str, _: &Value) -> photocraft_engine::Result<()> {
            Ok(())
        }

        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let save_target = dir.path().join("side-effect.png");
        let save_step = ActionStep::new("file.saveAs", json!({"path": save_target.to_string_lossy()}));

        let mut planted_save = Action::new("PlantedSave", vec![save_step.clone(), ActionStep::new("image.imageRotation.90cw", json!({}))]);
        planted_save.automation = true;
        let wrapper_save = Action::new("WrapperSave", vec![ActionStep::new("actions.play", json!({"action": "PlantedSave"}))]);
        let cond_skip = Action::new("CondSkip", vec![ActionStep::new("actions.conditional", json!({"if": "never", "then": "PlantedSave"}))]);
        let cond_take = Action::new("CondTake", vec![ActionStep::new("actions.conditional", json!({"if": "always", "then": "PlantedSave"}))]);

        // Unmarked outer `A` -> marked `B` -> unmarked `C` containing a recorded Save step.
        let nested_c = Action::new("NestedC", vec![save_step.clone(), ActionStep::new("image.imageRotation.90cw", json!({}))]);
        let mut nested_b = Action::new("NestedB", vec![ActionStep::new("actions.play", json!({"action": "NestedC"}))]);
        nested_b.automation = true;
        let nested_a = Action::new("NestedA", vec![ActionStep::new("actions.play", json!({"action": "NestedB"}))]);

        let mine_save = Action::new("MineSave", vec![save_step]);
        let mine_wrapper = Action::new("MineWrapper", vec![ActionStep::new("actions.play", json!({"action": "MineSave"}))]);
        let all_actions = vec![planted_save, wrapper_save, cond_skip, cond_take, nested_c, nested_b, nested_a, mine_save, mine_wrapper];

        let run_with_policy = |action: &str, gate: Option<fn(&str, &Value) -> photocraft_engine::Result<()>>| {
            let mut h = Headless::trusted_local();
            h.session.actions_mut().list = ActionList::from_file(ActionsFile::new(all_actions.clone(), Vec::new()));
            h.session.automation_gate = gate;
            h.session.recording.skip_shell_saves = true;
            h.session.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
            let result = h.session.execute("actions.play", json!({"action": action}));
            let failed = result.as_ref().ok().and_then(|v| photocraft_engine::actions_cmds::nested_failure("actions.play", v));
            let dims = h.session.active().map(|d| (d.doc.size.width, d.doc.size.height));
            (result, failed, dims)
        };

        // 1. Unselected conditional branch pointing to a marked action with Save does not fail.
        let (res, failed, dims) = run_with_policy("CondSkip", None);
        assert!(res.is_ok() && failed.is_none(), "{res:?} / {failed:?}");
        assert_eq!(dims, Some((8, 6)));

        // 2. Selected conditional branch pointing to a marked action with Save fails closed without
        //    a policy, fails under desktop policy, and passes with allow_all while skipping Save.
        let (res, failed, _) = run_with_policy("CondTake", None);
        let msg = res.err().map(|e| e.to_string()).or(failed).unwrap_or_default();
        assert!(msg.contains("no automation policy"), "{msg}");

        let (res, failed, _) = run_with_policy("CondTake", Some(photocraft_automation::workspace::authorize_desktop_engine_step));
        let msg = res.err().map(|e| e.to_string()).or(failed).unwrap_or_default();
        assert!(msg.contains("disabled"), "{msg}");

        let (res, failed, dims) = run_with_policy("CondTake", Some(allow_all));
        assert!(res.is_ok() && failed.is_none(), "{res:?} / {failed:?}");
        assert_eq!(dims, Some((6, 8)), "editing step after skipped Save still ran");
        assert!(!save_target.exists());

        // 3. Nested A (unmarked) -> B (marked) -> C (unmarked with Save) fails closed without a
        //    policy, fails under desktop policy, and passes with allow_all while skipping Save.
        let (res, failed, _) = run_with_policy("NestedA", None);
        let msg = res.err().map(|e| e.to_string()).or(failed).unwrap_or_default();
        assert!(msg.contains("no automation policy"), "{msg}");

        let (res, failed, _) = run_with_policy("NestedA", Some(photocraft_automation::workspace::authorize_desktop_engine_step));
        let msg = res.err().map(|e| e.to_string()).or(failed).unwrap_or_default();
        assert!(msg.contains("disabled"), "{msg}");

        let (res, failed, dims) = run_with_policy("NestedA", Some(allow_all));
        assert!(res.is_ok() && failed.is_none(), "{res:?} / {failed:?}");
        assert_eq!(dims, Some((6, 8)), "editing step after skipped Save still ran");
        assert!(!save_target.exists());

        // 4. Unmarked wrapper calling an unmarked action with Save succeeds with no policy.
        let (res, failed, _) = run_with_policy("MineWrapper", None);
        assert!(res.is_ok() && failed.is_none(), "{res:?} / {failed:?}");
        assert!(!save_target.exists());

        // End-to-end CLI batch checks with droplets.
        std::fs::create_dir(dir.path().join("in")).unwrap();
        let Invoke { code, stderr, .. } = invoke(&["run", "--new", r#"{"width":8,"height":6}"#, "--out", &path("in/a.png")]);
        assert_eq!(code, 0, "{stderr}");

        let mut maker = photocraft_engine::Session::new();
        maker.actions_mut().list = ActionList::from_file(ActionsFile::new(all_actions, Vec::new()));
        for (file, action) in [
            ("wrapper-save.pcdroplet", "WrapperSave"),
            ("cond-skip.pcdroplet", "CondSkip"),
            ("cond-take.pcdroplet", "CondTake"),
            ("nested-a.pcdroplet", "NestedA"),
            ("mine-save.pcdroplet", "MineWrapper"),
        ] {
            maker.execute("file.automate.createDroplet", json!({"path": path(file), "action": action, "format": "png", "shim": false})).unwrap();
        }

        for (file, out_name) in
            [("wrapper-save.pcdroplet", "batch-wrapper-save"), ("cond-take.pcdroplet", "batch-cond-take"), ("nested-a.pcdroplet", "batch-nested-a")]
        {
            let Invoke { code, stderr, .. } = invoke(&["batch", "--actions", &path(file), "--in", &path("in"), "--out", &path(out_name)]);
            assert_ne!(code, 0, "{file} must fail under desktop policy");
            assert!(stderr.contains("disabled"), "{file}: {stderr}");
            assert!(!dir.path().join(out_name).join("a.png").exists());
            assert!(!save_target.exists());
        }

        for (file, out_name) in [("cond-skip.pcdroplet", "batch-cond-skip"), ("mine-save.pcdroplet", "batch-mine-save")] {
            let Invoke { code, stdout, stderr } = invoke(&["batch", "--actions", &path(file), "--in", &path("in"), "--out", &path(out_name)]);
            assert_eq!(code, 0, "{file}: {stdout}{stderr}");
            assert!(dir.path().join(out_name).join("a.png").is_file());
            assert!(!save_target.exists(), "{file}: recorded file.saveAs must remain skipped");
        }
    }

    /// An unmarked action running a nested `file.automate.batch` with `overrideSaveAs: false` on a
    /// `Leaf` containing `file.saveAs` succeeds in CLI Save-skip mode (instead of failing pre-run
    /// validation), while a marked `Leaf` or a nested Save inside a marked action still enforces
    /// fail-closed Save authorization before skipping (`PRRT_kwDOU1UDD87JhIst`, #11578).
    #[test]
    fn nested_batch_honors_skip_shell_saves_and_keeps_save_authorization() {
        use photocraft_engine::actions_cmds::ActionStep;

        fn allow_all(_: &str, _: &Value) -> photocraft_engine::Result<()> {
            Ok(())
        }

        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let nested_in = dir.path().join("nested-in");
        let outer_in = dir.path().join("outer-in");
        std::fs::create_dir(&nested_in).unwrap();
        std::fs::create_dir(&outer_in).unwrap();
        let Invoke { code, stderr, .. } = invoke(&["run", "--new", r#"{"width":8,"height":6}"#, "--out", &path("nested-in/n.png")]);
        assert_eq!(code, 0, "{stderr}");
        let Invoke { code, stderr, .. } = invoke(&["run", "--new", r#"{"width":8,"height":6}"#, "--out", &path("outer-in/a.png")]);
        assert_eq!(code, 0, "{stderr}");

        let save_target = dir.path().join("recorded-save.png");
        let save_step = ActionStep::new("file.saveAs", json!({"path": save_target.to_string_lossy()}));
        let leaf_unmarked = Action::new("Leaf", vec![save_step.clone(), ActionStep::new("image.imageRotation.90cw", json!({}))]);
        let mut leaf_marked = Action::new("MarkedLeaf", vec![save_step.clone(), ActionStep::new("image.imageRotation.90cw", json!({}))]);
        leaf_marked.automation = true;
        let sub_save = Action::new("SubSave", vec![save_step]);
        let mut leaf_calls_sub = Action::new("MarkedCallerLeaf", vec![ActionStep::new("actions.play", json!({"action": "SubSave"}))]);
        leaf_calls_sub.automation = true;

        let nested_out_ok = path("nested-out-ok");
        let nested_out_marked = path("nested-out-marked");
        let nested_out_sub = path("nested-out-sub");
        let outer = Action::new(
            "Outer",
            vec![ActionStep::new(
                "file.automate.batch",
                json!({"action": "Leaf", "input": [path("nested-in/n.png")], "output": nested_out_ok, "format": "png", "overrideSaveAs": false}),
            )],
        );
        let outer_marked = Action::new(
            "OuterMarked",
            vec![ActionStep::new(
                "file.automate.batch",
                json!({"action": "MarkedLeaf", "input": [path("nested-in/n.png")], "output": nested_out_marked, "format": "png", "overrideSaveAs": false}),
            )],
        );
        let outer_sub = Action::new(
            "OuterSub",
            vec![ActionStep::new(
                "file.automate.batch",
                json!({"action": "MarkedCallerLeaf", "input": [path("nested-in/n.png")], "output": nested_out_sub, "format": "png", "overrideSaveAs": false}),
            )],
        );

        // End-to-end CLI batch: unmarked Outer -> nested Batch on Leaf with file.saveAs succeeds.
        let set_json = json!({"version": 1, "actions": [outer.clone(), leaf_unmarked.clone(), outer_marked.clone(), leaf_marked.clone(), outer_sub.clone(), leaf_calls_sub.clone(), sub_save.clone()]});
        let actions_file = path("actions.json");
        std::fs::write(&actions_file, set_json.to_string()).unwrap();

        let Invoke { code, stdout, stderr } =
            invoke(&["batch", "--actions", &actions_file, "--action", "Outer", "--in", &path("outer-in"), "--out", &path("outer-out-ok")]);
        assert_eq!(code, 0, "{stdout}{stderr}");
        assert!(dir.path().join("outer-out-ok/a.png").is_file());
        assert!(dir.path().join("nested-out-ok/n.png").is_file());
        assert!(!save_target.exists(), "recorded file.saveAs must remain skipped");

        // Direct session checks for marked nested Batch and marked Leaf calling an unmarked SubSave:
        // fail closed without policy, fail under desktop policy, pass under allow_all while skipping Save.
        let actions = vec![leaf_unmarked, leaf_marked, leaf_calls_sub, sub_save, outer, outer_marked, outer_sub];
        for (outer_name, out_dir) in [("OuterMarked", &nested_out_marked), ("OuterSub", &nested_out_sub)] {
            let run = |gate: Option<fn(&str, &Value) -> photocraft_engine::Result<()>>| {
                let mut h = Headless::trusted_local();
                h.session.actions_mut().list = ActionList::from_file(ActionsFile::new(actions.clone(), Vec::new()));
                h.session.automation_gate = gate;
                h.session.recording.skip_shell_saves = true;
                h.session.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
                let res = h.session.execute("actions.play", json!({"action": outer_name}));
                let failed = res.as_ref().ok().and_then(|v| photocraft_engine::actions_cmds::nested_failure("actions.play", v));
                (res, failed)
            };

            let (res, failed) = run(None);
            let msg = res.err().map(|e| e.to_string()).or(failed).unwrap_or_default();
            assert!(msg.contains("no automation policy"), "{outer_name}: {msg}");

            let (res, failed) = run(Some(photocraft_automation::workspace::authorize_desktop_engine_step));
            let msg = res.err().map(|e| e.to_string()).or(failed).unwrap_or_default();
            assert!(msg.contains("disabled"), "{outer_name}: {msg}");
            assert!(!std::path::Path::new(out_dir).join("n.png").exists());

            let (res, failed) = run(Some(allow_all));
            assert!(res.is_ok() && failed.is_none(), "{outer_name}: {res:?} / {failed:?}");
            assert!(!save_target.exists(), "{outer_name}: recorded file.saveAs must remain skipped");
        }
    }

    /// A folder of `.tx` textures (tiled MIP-mapped TIFFs the codecs read but can't write) is picked
    /// up by `batch`, and each one is written in the format asked for.
    #[test]
    fn batch_picks_up_tx_textures_and_writes_the_chosen_format() {
        let dir = std::env::temp_dir().join(format!("photocraft-cli-tx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = |name: &str| dir.join(name).to_string_lossy().to_string();
        std::fs::create_dir_all(dir.join("in")).unwrap();
        let Invoke { code, stderr, .. } = invoke(&["run", "--new", r#"{"width":8,"height":6}"#, "--out", &path("in/wall.tif")]);
        assert_eq!(code, 0, "{stderr}");
        std::fs::rename(dir.join("in/wall.tif"), dir.join("in/wall.tx")).unwrap();
        std::fs::write(dir.join("steps.json"), r#"["image.adjustments.invert"]"#).unwrap();
        let Invoke { code, stdout, stderr } =
            invoke(&["batch", "--actions", &path("steps.json"), "--in", &path("in"), "--out", &path("out"), "--format", "png"]);
        assert_eq!(code, 0, "{stdout}{stderr}");
        assert!(dir.join("out/wall.png").is_file(), "{stdout}{stderr}");
        // Without `--format` a texture is saved as PSD, as other formats PhotoCraft only reads.
        let Invoke { code, stdout, stderr } = invoke(&["batch", "--actions", &path("steps.json"), "--in", &path("in"), "--out", &path("same")]);
        assert_eq!(code, 0, "{stdout}{stderr}");
        assert!(dir.join("same/wall.psd").is_file(), "{stdout}{stderr}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A batched action that plays another action of its set finds it in every file's session; a
    /// failure inside the called action fails the file, and a self-call stops instead of looping.
    #[test]
    fn batch_plays_an_action_that_calls_another_action_of_its_set() {
        let dir = std::env::temp_dir().join(format!("photocraft-cli-action-set-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = |name: &str| dir.join(name).to_string_lossy().to_string();
        std::fs::create_dir_all(dir.join("in")).unwrap();
        for name in ["a", "b"] {
            let Invoke { code, stderr, .. } = invoke(&["run", "--new", r#"{"width":8,"height":6}"#, "--out", &path(&format!("in/{name}.png"))]);
            assert_eq!(code, 0, "{stderr}");
        }
        let set = json!({"version": 1, "actions": [
            {"name": "Outer", "steps": [["actions.play", {"action": "Rotate"}]]},
            {"name": "Rotate", "steps": [["image.imageRotation.90cw", {}]]},
            {"name": "Calls bad", "steps": [["actions.play", {"action": "Bad"}]]},
            {"name": "Bad", "steps": [["layer.delete", {"layer": 999_999}]]},
            {"name": "Loop", "steps": [["actions.play", {"action": "Loop"}]]},
        ]});
        std::fs::write(dir.join("actions.json"), set.to_string()).unwrap();
        let batch = |action: &str| invoke(&["batch", "--actions", &path("actions.json"), "--action", action, "--in", &path("in"), "--out", &path(action)]);

        let Invoke { code, stdout, stderr } = batch("Outer");
        assert_eq!(code, 0, "{stdout}{stderr}");
        for name in ["a", "b"] {
            let Invoke { code, stdout: info, stderr } = invoke(&["info", &path(&format!("Outer/{name}.png")), "--compact"]);
            assert_eq!(code, 0, "{stderr}");
            let info: Value = serde_json::from_str(&info).unwrap();
            assert_eq!((info["width"].as_u64(), info["height"].as_u64()), (Some(6), Some(8)), "rotated by the called action");
        }
        for action in ["Calls bad", "Loop"] {
            let Invoke { code, stdout, stderr } = batch(action);
            assert_ne!(code, 0, "{stdout}");
            assert_eq!(stderr.matches("FAIL").count(), 2, "{stderr}");
            assert!(!dir.join(action).join("a.png").exists(), "a file whose called action failed is not saved");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Save and view steps recorded inside a batched action set are skipped, also in a called
    /// action, and unchecked steps stay unchecked once they are gone (#6860).
    #[test]
    fn batch_skips_save_and_view_steps_inside_an_action_set() {
        let dir = std::env::temp_dir().join(format!("photocraft-cli-action-set-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = |name: &str| dir.join(name).to_string_lossy().to_string();
        std::fs::create_dir_all(dir.join("in")).unwrap();
        let Invoke { code, stderr, .. } = invoke(&["run", "--new", r#"{"width":8,"height":6}"#, "--out", &path("in/a.png")]);
        assert_eq!(code, 0, "{stderr}");
        let set = json!({"version": 1, "actions": [
            {"name": "Outer", "steps": [["actions.play", {"action": "Rotate"}], ["file.saveAs", {}]]},
            {"name": "Rotate", "steps": [
                ["file.save", {}],
                ["image.imageRotation.90cw", {}],
                ["view.fitOnScreen", {}],
                ["image.imageRotation.90cw", {}],
                ["file.saveAs", {}],
            ], "disabled": [3], "dialogs": [1]},
        ]});
        std::fs::write(dir.join("actions.json"), set.to_string()).unwrap();
        for action in ["Outer", "Rotate"] {
            let Invoke { code, stdout, stderr } =
                invoke(&["batch", "--actions", &path("actions.json"), "--action", action, "--in", &path("in"), "--out", &path(action)]);
            assert_eq!(code, 0, "{stdout}{stderr}");
            let Invoke { code, stdout: info, stderr } = invoke(&["info", &path(&format!("{action}/a.png")), "--compact"]);
            assert_eq!(code, 0, "{stderr}");
            let info: Value = serde_json::from_str(&info).unwrap();
            assert_eq!((info["width"].as_u64(), info["height"].as_u64()), (Some(6), Some(8)), "{action}: rotated once, the unchecked step skipped");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::{Color, ColorMode, Document, Rect, SampleType, Size};
    use photocraft_io::{BandRenderer, IoError, RenderBand, RenderError};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn batch_inputs_recognize_gimp_xcf_names_but_not_arbitrary_gzip() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["plain.xcf", "upper.XCF", "alias.xcfgz", "upper-alias.XCFGZ", "compressed.xcf.gz", "upper-compressed.XCF.GZ", "ordinary.PNG"] {
            let path = dir.path().join(name);
            std::fs::write(&path, b"").unwrap();
            assert!(is_input(&path), "{name} should be selected");
        }
        for name in ["notes.txt.gz", "archive.tar.gz", "backup.xcf.gz.tmp", "notes.txt"] {
            let path = dir.path().join(name);
            std::fs::write(&path, b"").unwrap();
            assert!(!is_input(&path), "{name} should be skipped");
        }
        let directory = dir.path().join("folder.xcf.gz");
        std::fs::create_dir(&directory).unwrap();
        assert!(!is_input(&directory), "a directory is not an input image");
        assert!(!is_input(&dir.path().join("missing.xcf.gz")), "a missing file is not an input image");
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            let path = dir.path().join(std::ffi::OsString::from_vec(b"non-utf8-\xff.XCF.GZ".to_vec()));
            std::fs::write(&path, b"").unwrap();
            assert!(is_input(&path), "a non-UTF8 filename can still have the compound suffix");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn flat_batch_rejects_non_utf8_input_before_writing_output() {
        use std::os::unix::ffi::OsStringExt;

        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        std::fs::create_dir(&input).unwrap();
        let original = input.join(std::ffi::OsString::from_vec(b"photo-\xff.xcf".to_vec()));
        let alias = input.join("photo-\u{fffd}.xcf");
        std::fs::write(&original, b"original file").unwrap();
        std::fs::write(&alias, b"replacement-character file").unwrap();
        let actions = dir.path().join("actions.json");
        std::fs::write(&actions, "[]").unwrap();
        let output = dir.path().join("out");
        let crate::test_support::Invoke { code, stdout, stderr } =
            crate::test_support::invoke(&["batch", "--actions", actions.to_str().unwrap(), "--in", input.to_str().unwrap(), "--out", output.to_str().unwrap()]);

        assert_eq!(code, 1, "{stdout}{stderr}");
        assert!(stderr.contains("batch input path must be valid UTF-8"), "{stderr}");
        assert!(stderr.contains(&format!("{original:?}")), "the diagnostic must distinguish the invalid bytes from the valid alias: {stderr}");
        assert!(stdout.is_empty(), "discovery must fail before processing any input: {stdout}");
        assert!(!output.exists(), "discovery must fail before creating the output directory");
        assert_eq!(std::fs::read(&original).unwrap(), b"original file");
        assert_eq!(std::fs::read(&alias).unwrap(), b"replacement-character file");
    }

    struct RecordingRenderer {
        calls: Arc<AtomicUsize>,
    }

    impl BandRenderer for RecordingRenderer {
        fn render_bands(
            &mut self,
            doc: &Document,
            rect: Rect,
            band_rows: i32,
            ctl: &photocraft_raster::Interrupt<'_>,
            sink: &mut dyn FnMut(RenderBand) -> Result<(), IoError>,
        ) -> Result<(), RenderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            photocraft_io::CpuRenderer.render_bands(doc, rect, band_rows, ctl, sink)
        }
    }

    #[test]
    fn batch_loop_recovers_renderer_after_error_on_first_item() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut renderer: Option<Box<dyn BandRenderer>> = Some(Box::new(RecordingRenderer { calls: calls.clone() }));

        let tmp = std::env::temp_dir().join(format!("pc-batch-regress-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let bad_file = tmp.join("01_bad.png");
        std::fs::write(&bad_file, b"not a valid png or document file").unwrap();

        let good_file = tmp.join("02_good.pcraft");
        let mut good_doc = Document::with_background("test", Size::new(32, 32), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let extra_layer = good_doc.layers[0].clone();
        good_doc.layers.push(extra_layer);
        photocraft_automation::files::save(&good_doc, &good_file, None, &Default::default(), None).unwrap();

        let target_dir = tmp.join("out");
        std::fs::create_dir_all(&target_dir).unwrap();

        let inputs = [bad_file, good_file];
        let opts = ExportOptions::default();

        for (idx, input) in inputs.iter().enumerate() {
            let mut h = Headless::trusted_local();
            h.set_renderer(renderer.take());
            let r = (|| -> Result<Vec<String>> {
                h.open(input)?;
                let target = target_dir.join(format!("{idx}.png"));
                let r = h.save(None, Some(&target), Some("png"), &opts)?;
                Ok(serde_json::from_value(r["warnings"].clone()).unwrap_or_default())
            })();
            if let Some(recovered) = h.take_renderer() {
                renderer = Some(recovered);
            }
            if idx == 0 {
                assert!(r.is_err(), "first corrupt item must fail");
            } else {
                assert!(r.is_ok(), "second valid item must succeed: {:?}", r);
            }
        }

        assert!(renderer.is_some(), "renderer must be preserved across batch items");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "renderer must have been invoked on the second item");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
