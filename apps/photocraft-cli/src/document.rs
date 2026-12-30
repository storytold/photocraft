use std::io::Write;
use std::path::Path;

use photocraft_automation::{Headless, files};
use photocraft_codecs::{FidelityWarning, Format, from_extension};
use serde_json::{Value, json};

use photocraft_engine::{photo_cmds, type_extra_cmds::missing_font_warnings};
use photocraft_io::ExportOptions;

use crate::{
    CliError, Result,
    args::{ConvertArgs, InfoArgs, RunArgs, Step, is_photo_merge},
    output::{JsonStyle, print_json, warn_all, warn_dedup},
};

/// An output that is the input file itself, however it is spelt (relative, with `./`, through a
/// hard or symbolic link), would replace the original, and a lossy re-encode can't be undone: it
/// is refused unless `--in-place` asks for it, as `batch` refuses an `--out` that is its `--in`
/// folder (#7437). The paths are compared when the command starts and the save opens `output`
/// again later, so another process swapping in a link meanwhile goes unnoticed: this guards
/// against mistakes, it is not a security boundary.
fn refuse_overwriting_input(in_place: bool, input: &Path, output: &Path) -> Result {
    if !in_place && photocraft_engine::file_cmds::same_file(input, output) {
        return Err(CliError::OutIsInput(output.to_path_buf()));
    }
    Ok(())
}

/// `N` or `N-M`, 1-based and inclusive, into a normalized `(first, last)`.
fn parse_pdf_pages(s: &str) -> Result<(u32, u32)> {
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    let bad = || CliError::Other(format!("invalid --pdf-pages {s:?}; use N or N-M"));
    let a = a.trim().parse::<u32>().map_err(|_| bad())?;
    let b = b.trim().parse::<u32>().map_err(|_| bad())?;
    if a == 0 || b == 0 {
        return Err(CliError::Other(format!("--pdf-pages is 1-based; {s:?} starts at 0")));
    }
    Ok((a.min(b), a.max(b)))
}

pub(crate) fn convert(a: &ConvertArgs, _out: &mut dyn Write, err: &mut dyn Write) -> Result {
    let (input, output) = (&a.input, &a.output);
    let opts = ExportOptions::from(&a.export);
    refuse_overwriting_input(a.in_place, input, output)?;
    let import_opts = photocraft_io::ImportOptions {
        psd_high_memory_approved: a.approve_high_memory,
        pdf_dpi: a.pdf_dpi.unwrap_or(300.0),
        pdf_pages: a.pdf_pages.as_deref().map(parse_pdf_pages).transpose()?,
        pdf_editable: a.pdf_editable,
        ..Default::default()
    };
    let mut o = files::open_with_options(input, &import_opts)?;
    // Preferences › Raw Defaults › Resolution at its default, as `run` and `info` open a raw.
    photocraft_engine::file_cmds::raw_defaults(&photocraft_engine::Session::new(), &o.warnings, &mut o.document);
    let mut seen_warnings = std::collections::HashSet::<String>::new();
    warn_dedup(err, &o.warnings, &mut seen_warnings);
    warn_dedup(err, &missing_font_warnings(&o.document), &mut seen_warnings);
    let policy = crate::gpu::GpuPolicy::from_args(&a.gpu)?;
    let mut renderer = policy.create_renderer();
    let ws = match renderer.as_mut() {
        Some(renderer) => files::save_with_renderer(&o.document, output, a.export.format.as_deref(), &opts, None, Some(&mut **renderer)),
        None => files::save(&o.document, output, a.export.format.as_deref(), &opts, None),
    };
    // A failed GPU export can leave fallback reasons queued: report them before the error
    // propagates, or the user would never learn why the GPU was not used.
    if let Some(renderer) = renderer.as_mut() {
        warn_dedup(err, &renderer.drain_diagnostics(), &mut seen_warnings);
    }
    let ws = ws?;
    warn_dedup(err, &ws, &mut seen_warnings);
    Ok(())
}

pub(crate) fn info(a: &InfoArgs, out: &mut dyn Write, err: &mut dyn Write) -> Result {
    let file = &a.file;
    let mut h = Headless::trusted_local();
    let opened = h.open_with_approval(file, a.approve_high_memory)?;
    let mut warnings = opened["warnings"].as_array().cloned().unwrap_or_default();
    if let Some(st) = h.session.active() {
        warnings.extend(missing_font_warnings(&st.doc).into_iter().map(Value::String));
    }
    if a.brief {
        let warning_lines: Vec<String> = warnings.iter().map(|w| w.as_str().map(str::to_owned).unwrap_or_else(|| w.to_string())).collect();
        let mut seen = std::collections::HashSet::new();
        warn_dedup(err, &warning_lines, &mut seen);
        let doc = h.inspect(None)?;
        return write_brief_info(out, &doc);
    }
    let mut doc = match (a.detail, h.session.active()) {
        (true, Some(st)) => photocraft_engine::inspect::document_detail(st),
        _ => h.inspect(None)?,
    };
    doc["warnings"] = Value::Array(warnings);
    doc["file"] = json!(file.to_string_lossy());
    // Drop per-session noise.
    if let Value::Object(m) = &mut doc {
        for k in ["history", "historySelection", "canUndo", "canRedo", "revision"] {
            m.remove(k);
        }
    }
    print_json(out, &doc, if a.compact { JsonStyle::Compact } else { JsonStyle::Pretty })
}

/// Concise summary for `info --brief`: canvas size/mode header plus one line per layer.
fn write_brief_info(out: &mut dyn Write, doc: &Value) -> Result {
    let width = doc["width"].as_u64().unwrap_or(0);
    let height = doc["height"].as_u64().unwrap_or(0);
    let mode = doc["mode"].as_str().unwrap_or("Unknown");
    let depth = doc["depth"].as_u64().unwrap_or(0);
    let dpi = doc["resolution"].as_f64().map(|r| r as f32);
    match dpi {
        Some(res) if res.is_finite() && res.fract() == 0.0 => {
            writeln!(out, "{width}x{height} {mode} {depth}-bit {res:.0}dpi")?;
        }
        Some(res) if res.is_finite() => {
            writeln!(out, "{width}x{height} {mode} {depth}-bit {res}dpi")?;
        }
        _ => {
            writeln!(out, "{width}x{height} {mode} {depth}-bit")?;
        }
    }
    if let Some(layers) = doc["layers"].as_array() {
        write_brief_layers(out, layers, 0)?;
    }
    Ok(())
}

/// `[x, y, width, height]` of a layer for `info --brief`: its own bounds, or for a group (which
/// has no pixels of its own) the union of its children's, hidden ones included, as `layer.list`
/// measures it. Fill and adjustment layers, empty groups, and layers whose bounds are empty (zero
/// width or height, such as a type layer of only whitespace) have none, and add nothing to a group.
fn brief_bounds(layer: &Value) -> Option<[i64; 4]> {
    if let Some(arr) = layer["bounds"].as_array() {
        let n: Vec<i64> = arr.iter().filter_map(Value::as_i64).collect();
        return <[i64; 4]>::try_from(n).ok().filter(|b| b[2] > 0 && b[3] > 0);
    }
    let children = layer["children"].as_array()?;
    children.iter().filter_map(brief_bounds).reduce(|a, b| {
        let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
        let (x1, y1) = ((a[0] + a[2]).max(b[0] + b[2]), (a[1] + a[3]).max(b[1] + b[3]));
        [x0, y0, x1 - x0, y1 - y0]
    })
}

fn write_brief_layers(out: &mut dyn Write, layers: &[Value], depth: usize) -> Result {
    let indent = "  ".repeat(depth);
    for layer in layers {
        let id = layer["id"].as_u64().unwrap_or(0);
        let kind = layer["kind"].as_str().unwrap_or("unknown");
        let name = layer["name"].as_str().unwrap_or("");
        let quoted_name = serde_json::to_string(name).unwrap_or_else(|_| format!("{name:?}"));
        let visible = layer["visible"].as_bool().unwrap_or(false);
        let bounds = match brief_bounds(layer) {
            Some([x, y, w, h]) => format!("[{x},{y},{w},{h}]"),
            None => "none".to_owned(),
        };
        writeln!(out, "{indent}#{id} {kind} {quoted_name} bounds={bounds} visible={visible}")?;
        if let Some(children) = layer["children"].as_array() {
            write_brief_layers(out, children, depth + 1)?;
        }
    }
    Ok(())
}

/// `(id, params)` pairs from repeated `--cmd`/`--params` flags.
fn command_list(a: &RunArgs) -> Result<Vec<(String, Value)>> {
    let mut cmds: Vec<(String, Value)> = Vec::new();
    for step in &a.steps {
        match step {
            Step::Cmd(id) => match inline_params(id) {
                Some(hint) => return Err(hint),
                None => cmds.push((id.clone(), json!({}))),
            },
            Step::Params(p) => cmds.last_mut().ok_or(CliError::ParamsBeforeCmd)?.1 = p.clone(),
        }
    }
    Ok(cmds)
}

/// The longest id or parameter text [`inline_params`] echoes, in characters.
const HINT_ECHO_CHARS: usize = 80;

/// A `--cmd` value that carries its parameters (`file.placeEmbedded {"path":…}`, #8673) gets a
/// pointer to `--params`, rather than an "unknown command" for the whole string. The object need
/// not be valid JSON yet: once it sits in `--params`, that flag reports the parse error. The value
/// is echoed once and cut short past [`HINT_ECHO_CHARS`]; apostrophes are quoted, so a short
/// suggestion pastes into a POSIX shell as it is.
fn inline_params(cmd: &str) -> Option<CliError> {
    let cmd = cmd.trim();
    let split = cmd.find(|c: char| c == '{' || c.is_whitespace())?;
    let (id, params) = (cmd[..split].trim(), cmd[split..].trim());
    if id.is_empty() || !params.starts_with('{') {
        return None;
    }
    Some(CliError::InlineParams { id: shorten(id), params: shorten(params).replace('\'', r"'\''") })
}

fn shorten(s: &str) -> String {
    match s.char_indices().nth(HINT_ECHO_CHARS) {
        Some((end, _)) => format!("{}…", &s[..end]),
        None => s.to_string(),
    }
}

/// Reported once by `run --gpu` when a step is `file.export.quickExport`.
const QUICK_EXPORT_CPU_NOTE: &str = "file.export.quickExport runs on the CPU compositor; --gpu applies to --out and the export commands that take a renderer";

fn check_photo_merge_files(id: &str, params: &mut Value, output: &Path) -> Result {
    let from_folder = !photo_cmds::uses_open_documents(params) && params.get("paths").or_else(|| params.get("input")).is_some_and(Value::is_string);
    let inputs = photo_cmds::input_files(params).map_err(|source| CliError::Command { id: id.to_owned(), source: source.into() })?;
    for input in &inputs {
        refuse_overwriting_input(false, Path::new(input), output)?;
    }
    if from_folder {
        // Keep the ordered list we checked if the folder gains files before the merge runs.
        params["paths"] = json!(inputs);
    }
    Ok(())
}

pub(crate) fn run_cmds(a: &RunArgs, out: &mut dyn Write, err: &mut dyn Write) -> Result {
    let opts = ExportOptions::from(&a.export);
    let mut h = Headless::trusted_local();
    let policy = crate::gpu::GpuPolicy::from_args(&a.gpu)?;
    policy.apply_to_headless(&mut h);
    // Opening, running commands and exporting can all notice the same missing font:
    // one `run` invocation reports each warning line at most once.
    let mut reported_fonts = std::collections::HashSet::<String>::new();
    // The parser permits neither source only when the first command loads its own images.
    if let Some(new) = &a.new {
        h.command_run("file.new", new.clone()).map_err(CliError::New)?;
    } else if let Some(file) = &a.file {
        // Refused before the file is read or any command runs.
        if let Some(out) = &a.out {
            refuse_overwriting_input(a.in_place, file, out)?;
        }
        let o = h.open_with_approval(file, a.approve_high_memory)?;
        let ws: Vec<String> = serde_json::from_value(o["warnings"].clone()).unwrap_or_default();
        warn_all(err, &ws);
        reported_fonts.extend(ws);
    }
    let cmds = command_list(a)?;
    for (id, mut params) in cmds {
        if let Some(output) = a.out.as_deref()
            && !a.in_place
            && is_photo_merge(&id)
        {
            if photo_cmds::uses_open_documents(&params) {
                for input in h.session.documents().iter().filter_map(|doc| doc.path.as_deref()) {
                    refuse_overwriting_input(false, Path::new(input), output)?;
                }
            }
            check_photo_merge_files(&id, &mut params, output)?;
        }
        // A step that is a silent no-op in action playback (Deselect with nothing selected, an Arrange that cannot move the layer) is one in a script too (#8802).
        if photocraft_engine::actions_cmds::noop_step(&h.session, &id, &params) {
            print_json(out, &json!({"command": id, "result": null}), JsonStyle::Compact)?;
            continue;
        }
        let r = h.command_run(&id, params).map_err(|source| CliError::Command { id: id.clone(), source })?;
        // A direct Batch reports per-file errors and continues, as in Scripts, unless it was
        // cancelled, ran out of script steps or couldn't write its error log; failed action or
        // script calls still stop the command list before export.
        let failure = if id == "file.automate.batch" {
            photocraft_engine::actions_cmds::batch_stop(&r)
        } else {
            photocraft_engine::actions_cmds::nested_failure(&id, &r)
        };
        if let Some(message) = failure {
            return Err(CliError::NestedFailure { id, message });
        }
        if id == "file.automate.photomerge"
            && let Some(failed) = r.get("failed").and_then(Value::as_array)
        {
            for source in failed.iter().filter_map(Value::as_str) {
                let _ = writeln!(err, "warning: Photomerge could not align {source:?}");
            }
        }
        let mut found = h.session.active().map(|st| missing_font_warnings(&st.doc)).unwrap_or_default();
        // A type command names the layers whose box cuts their text in its result (#28290).
        if id.starts_with("type.") {
            found.extend(r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
        }
        let new_warnings: Vec<String> = found.into_iter().filter(|w| reported_fonts.insert(w.clone())).collect();
        warn_all(err, &new_warnings);
        // Quick Export composites and encodes inside the engine, which has no renderer: say so
        // once, so `--gpu` never looks as if it applied to it (docs/development.md, GPU).
        if policy.enabled && id == "file.export.quickExport" {
            warn_dedup(err, &[QUICK_EXPORT_CPU_NOTE.to_string()], &mut reported_fonts);
        }
        let mut result = json!({"command": id, "result": r});
        if !new_warnings.is_empty() {
            result["warnings"] = json!(new_warnings);
        }
        print_json(out, &result, JsonStyle::Compact)?;
    }
    // A `run` with only `--out` still reports missing fonts before exporting.
    let remaining: Vec<String> =
        h.session.active().map(|st| missing_font_warnings(&st.doc)).unwrap_or_default().into_iter().filter(|w| reported_fonts.insert(w.clone())).collect();
    warn_all(err, &remaining);
    if let Some(o) = a.out.as_deref() {
        let format = a.export.format.as_deref();
        let saved = h.save(None, Some(o), format, &opts);
        // Report GPU diagnostics even when the export fails: the fallback reason is queued
        // during the failed export and would otherwise be lost on the error path.
        let failed_diags: Vec<String> = h.drain_diagnostics().into_iter().filter(|w| reported_fonts.insert(w.clone())).collect();
        warn_all(err, &failed_diags);
        let r = saved?;
        let mut ws: Vec<String> = serde_json::from_value(r["warnings"].clone()).unwrap_or_default();
        // Choosing JPEG already implies lossy compression. Keep specific export losses.
        let selected = format.or_else(|| o.extension().and_then(|ext| ext.to_str())).and_then(from_extension);
        if selected == Some(Format::Jpeg) {
            let notice = FidelityWarning::LossyCompression.to_string();
            ws.retain(|w| w != &notice);
        }
        warn_dedup(err, &ws, &mut reported_fonts);
    }
    let diags = h.drain_diagnostics();
    let diags: Vec<String> = diags.into_iter().filter(|w| reported_fonts.insert(w.clone())).collect();
    warn_all(err, &diags);
    Ok(())
}

#[cfg(test)]
mod photo_merge_input_tests {
    use super::*;

    #[test]
    fn folder_merge_uses_the_inputs_checked_for_overwrite() {
        let folder = tempfile::tempdir().unwrap();
        let selected = folder.path().join("selected.png");
        let output = folder.path().join("arrived.png");
        std::fs::write(&selected, b"existing image").unwrap();
        let folder_input = json!({"input": folder.path().to_str().unwrap()});
        let mut checked = folder_input.clone();
        check_photo_merge_files("file.automate.photomerge", &mut checked, &output).unwrap();

        // A file can appear in the time between validation and running the command.
        std::fs::write(&output, b"new image").unwrap();
        let rescanned = photo_cmds::input_files(&folder_input).unwrap();
        assert!(rescanned.iter().any(|file| Path::new(file) == output.as_path()));
        let actual = photo_cmds::input_files(&checked).unwrap();
        assert_eq!(actual.len(), 1);
        assert_eq!(Path::new(&actual[0]), selected.as_path());

        let mut existing_output = folder_input.clone();
        assert!(matches!(check_photo_merge_files("file.automate.photomerge", &mut existing_output, &output), Err(CliError::OutIsInput(_))));
        let mut open = json!({"useOpenDocuments": true, "paths": folder.path().to_str().unwrap()});
        let original = open.clone();
        check_photo_merge_files("file.automate.photomerge", &mut open, &output).unwrap();
        assert_eq!(open, original);

        let mut list = json!({"paths": [selected.to_str().unwrap()], "input": folder.path().to_str().unwrap()});
        let original = list.clone();
        check_photo_merge_files("file.automate.mergeToHdrPro", &mut list, &output).unwrap();
        assert_eq!(list, original);
    }
}

#[cfg(test)]
mod missing_font_warning_tests {
    use super::*;
    use crate::{
        batch::is_input,
        test_support::{Invoke, invoke},
    };

    #[test]
    fn missing_typeface_is_reported_by_run_info_and_convert() {
        let family = "DefinitelyMissingPhotoCraftTypeface1251";
        let folder = std::env::temp_dir().join(format!("photocraft-cli-font-warnings-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let native = folder.join("missing.pcraft");
        let png = folder.join("missing.png");
        let native_str = native.to_string_lossy().to_string();
        let png_str = png.to_string_lossy().to_string();
        let params = json!({"x": 6, "y": 38, "text": "Missing font warning", "font": family, "size": 20}).to_string();

        let Invoke { code, stdout, stderr } = invoke(&[
            "run",
            "--new",
            r#"{"width":256,"height":96,"background":"white"}"#,
            "--cmd",
            "type.create",
            "--params",
            &params,
            "--cmd",
            "type.resolveMissingFonts",
            "--out",
            &native_str,
        ]);
        assert_eq!(code, 0, "{stderr}");
        assert_eq!(stderr.matches(family).count(), 1, "multi-command runs should not repeat the same missing font warning");
        let commands: Vec<Value> = stdout.lines().map(|s| serde_json::from_str(s).unwrap()).collect();
        assert_eq!(commands.len(), 2, "{stdout}");
        assert!(commands[0]["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|s| s.contains(family))));
        assert!(commands[1].get("warnings").is_none(), "only newly detected missing fonts are reported");

        let Invoke { code, stdout, stderr } = invoke(&["info", &native_str, "--compact"]);
        assert_eq!(code, 0, "{stderr}");
        let info: Value = serde_json::from_str(&stdout).unwrap();
        assert!(info["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|s| s.contains(family))));
        assert!(stderr.is_empty(), "info puts warnings in JSON, not stderr");

        let Invoke { code, stderr, .. } = invoke(&["convert", &native_str, &png_str]);
        assert_eq!(code, 0, "{stderr}");
        assert!(stderr.contains(&format!("warning: font '{family}'")), "{stderr}");
        assert!(png.is_file());

        // Even with no commands, run --out checks the opened document before export.
        let Invoke { code, stdout, stderr } = invoke(&["run", &native_str, "--out", &png_str]);
        assert_eq!(code, 0, "{stderr}");
        assert!(stdout.is_empty());
        assert_eq!(stderr.matches(family).count(), 1);

        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn convert_reads_and_writes_openraster() {
        let folder = std::env::temp_dir().join(format!("photocraft-cli-ora-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = |name: &str| folder.join(name).to_string_lossy().to_string();
        let (native, ora, png) = (path("layers.pcraft"), path("layers.ora"), path("back.png"));
        let Invoke { code, stderr, .. } = invoke(&["run", "--new", r#"{"width":16,"height":12}"#, "--cmd", "layer.new.layer", "--out", &native]);
        assert_eq!(code, 0, "{stderr}");
        let Invoke { code, stderr, .. } = invoke(&["convert", &native, &ora]);
        assert_eq!(code, 0, "{stderr}");
        let Invoke { code, stdout, stderr } = invoke(&["info", &ora, "--compact"]);
        assert_eq!(code, 0, "{stderr}");
        let info: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(info["layers"].as_array().map(Vec::len), Some(2), "{info}");
        let Invoke { code, stderr, .. } = invoke(&["convert", &ora, &png]);
        assert_eq!(code, 0, "{stderr}");
        assert!(is_input(std::path::Path::new(&ora)));
        // Krita documents are batch inputs too (import-only).
        for name in ["sketch.kra", "old.KRZ"] {
            std::fs::write(folder.join(name), b"").unwrap();
            assert!(is_input(&folder.join(name)), "{name}");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn no_type_layers_do_not_produce_missing_font_warnings() {
        let folder = std::env::temp_dir().join(format!("photocraft-cli-no-font-warning-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let native = folder.join("blank.pcraft");
        let png = folder.join("blank.png");
        let native_str = native.to_string_lossy().to_string();
        let png_str = png.to_string_lossy().to_string();
        let Invoke { code, stderr, .. } = invoke(&["run", "--new", r#"{"width":16,"height":16}"#, "--out", &native_str]);
        assert_eq!(code, 0, "{stderr}");
        assert!(!stderr.contains("font '"), "{stderr}");
        let Invoke { code, stdout, stderr } = invoke(&["info", &native_str, "--compact"]);
        assert_eq!(code, 0, "{stderr}");
        let info: Value = serde_json::from_str(&stdout).unwrap();
        assert!(info["warnings"].as_array().unwrap().iter().all(|w| !w.as_str().unwrap_or_default().contains("font '")));
        let Invoke { code, stderr, .. } = invoke(&["convert", &native_str, &png_str]);
        assert_eq!(code, 0, "{stderr}");
        assert!(!stderr.contains("font '"), "{stderr}");
        let _ = std::fs::remove_dir_all(&folder);
    }
}

#[cfg(test)]
mod cut_text_warning_tests {
    use super::*;
    use crate::test_support::{Invoke, invoke};

    const RED: &str = r##"{"color":"#ff0000"}"##;

    fn create_and_restyle(size: u32, style: &str) -> Invoke {
        let params = json!({"text": "Enormous headline that cannot fit", "name": "Head", "box": [20, 20, 200, 80], "size": size}).to_string();
        let new = r#"{"width":640,"height":240}"#;
        invoke(&["run", "--new", new, "--cmd", "type.create", "--params", &params, "--cmd", "type.setStyle", "--params", style])
    }

    #[test]
    fn run_warns_about_a_cut_layer_again_only_when_the_numbers_change() {
        let Invoke { code, stdout, stderr } = create_and_restyle(70, RED);
        assert_eq!(code, 0, "{stderr}");
        assert_eq!(stderr.matches("warning: type layer \"Head\"").count(), 1, "{stderr}");
        let created: Value = serde_json::from_str(stdout.lines().next().unwrap()).unwrap();
        assert!(created["warnings"][0].as_str().unwrap().contains("Head"), "{created}");

        // A new size needs another height: the step that set it says so.
        let Invoke { code, stderr, .. } = create_and_restyle(70, r#"{"size":60}"#);
        assert_eq!(code, 0, "{stderr}");
        assert_eq!(stderr.matches("warning: type layer \"Head\"").count(), 2, "{stderr}");

        let Invoke { code, stderr, .. } = create_and_restyle(12, RED);
        assert_eq!(code, 0, "{stderr}");
        assert!(!stderr.contains("Head"), "{stderr}");
    }
}

#[cfg(test)]
mod inline_params_tests {
    use super::inline_params;
    use crate::error::CliError;

    fn hint(cmd: &str) -> String {
        inline_params(cmd).map(|e| e.to_string()).unwrap_or_default()
    }

    #[test]
    fn only_an_id_followed_by_an_object_gets_the_hint() {
        let h = hint(r#" file.placeEmbedded  {"path":"a.png"} "#);
        assert!(h.contains(r#"--cmd file.placeEmbedded --params '{"path":"a.png"}'"#), "{h}");
        assert!(matches!(inline_params(r#"file.placeEmbedded{"path":"a.png"}"#), Some(CliError::InlineParams { .. })));
        // Malformed JSON still belongs in --params, which then names the parse error.
        assert!(hint("layer.new.layer {oops").contains("--params '{oops'"));
        let h = hint(r#"file.placeEmbedded {"path":"O'Brien.png"}"#);
        assert!(h.ends_with(r#"--params '{"path":"O'\''Brien.png"}'"#), "{h}");
        for plain in ["file.placeEmbedded", "file.placeEmbedded extra", r#"{"path":"a.png"}"#, "  ", ""] {
            assert!(inline_params(plain).is_none(), "{plain:?}");
        }
    }

    #[test]
    fn the_hint_names_the_value_once_and_bounds_it() {
        let params = format!(r#"{{"text":"{}"}}"#, "é".repeat(4000));
        let h = hint(&format!("type.create {params}"));
        assert_eq!(h.matches("--params").count(), 2, "{h}");
        assert!(!h.contains(&params));
        assert!(h.chars().count() < 300, "{} chars", h.chars().count());
        assert!(h.ends_with("…'"), "{h}");
        let id = "x".repeat(4000);
        let h = hint(&format!("{id} {{}}"));
        assert!(h.chars().count() < 300, "{} chars", h.chars().count());
    }
}

#[cfg(test)]
mod brief_info_tests {
    use super::*;

    fn render_brief(doc: &Value) -> String {
        let mut buf = Vec::new();
        write_brief_info(&mut buf, doc).unwrap();
        String::from_utf8(buf).unwrap()
    }

    #[test]
    fn a_group_unions_its_children_and_ignores_empty_bounds() {
        let group = json!({"kind": "Group", "bounds": null, "children": [
            {"kind": "Type", "bounds": [0, 0, 0, 0]},
            {"kind": "Type", "bounds": [40, 80, 100, 30]},
            {"kind": "Pixel", "bounds": [10, 100, 20, 60], "visible": false},
            {"kind": "Pixel", "bounds": null},
        ]});
        assert_eq!(brief_bounds(&group), Some([10, 80, 130, 80]));
        assert_eq!(brief_bounds(&json!({"bounds": [0, 0, 0, 0]})), None);
        let only_empty = json!({"bounds": null, "children": [{"bounds": [0, 0, 0, 0]}, {"bounds": [5, 5, 10, 0]}]});
        assert_eq!(brief_bounds(&only_empty), None);
    }

    #[test]
    fn fractional_f32_resolution_prints_without_f64_widening_noise() {
        let doc = json!({
            "width": 640,
            "height": 360,
            "mode": "Rgb",
            "depth": 8,
            "resolution": 72.1_f32,
            "layers": [],
        });
        assert_eq!(render_brief(&doc), "640x360 Rgb 8-bit 72.1dpi\n");

        let whole = json!({
            "width": 640,
            "height": 360,
            "mode": "Rgb",
            "depth": 8,
            "resolution": 300.0_f32,
            "layers": [],
        });
        assert_eq!(render_brief(&whole), "640x360 Rgb 8-bit 300dpi\n");

        let missing = json!({
            "width": 640,
            "height": 360,
            "mode": "Rgb",
            "depth": 8,
            "layers": [],
        });
        assert_eq!(render_brief(&missing), "640x360 Rgb 8-bit\n");
    }
}
