use std::io::Write;
use std::path::{Path, PathBuf};

use photocraft_automation::headless::SaveAllError;
use photocraft_automation::{Headless, files};
use photocraft_codecs::{FidelityWarning, Format, from_extension};
use serde_json::{Value, json};

use photocraft_engine::{photo_cmds, type_extra_cmds::missing_font_warnings};
use photocraft_io::ExportOptions;

use crate::{
    CliError, Result,
    args::{ConvertArgs, InfoArgs, RunArgs, RunSourceRequired, Step, is_photo_merge},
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

/// The longest side of a `run --preview`, in pixels.
const PREVIEW_SIDE: u32 = 1200;

/// The files a `run` writes that must not be one of its input files: every `--out` unless `--in-place` allows it,
/// and the `--preview`, which nothing allows.
struct Protected<'a> {
    outs: &'a [PathBuf],
    preview: Option<&'a Path>,
}

impl<'a> Protected<'a> {
    fn of(a: &'a RunArgs) -> Self {
        Self { outs: if a.in_place { &[] } else { &a.out }, preview: a.preview.as_deref() }
    }

    fn is_empty(&self) -> bool {
        self.outs.is_empty() && self.preview.is_none()
    }

    /// Refuses the input file `input` as one of these files.
    fn refuse(&self, input: &Path) -> Result {
        for out in self.outs {
            refuse_overwriting_input(false, input, out)?;
        }
        match self.preview {
            Some(preview) if photocraft_engine::file_cmds::same_file(input, preview) => Err(CliError::PreviewIsInput(preview.to_path_buf())),
            _ => Ok(()),
        }
    }
}

/// Where the write of a `run` output ends up, for telling two outputs apart before either exists. Links that exist
/// are followed (`destination_identity`). A file that is a link leading nowhere yet is followed as the write follows
/// it, to the file it will create (`photocraft_format::atomic`). Any other path that cannot be looked up is taken
/// as it is spelt, also one through a folder that is a link to a folder not there yet.
fn written_at(path: &Path) -> Option<PathBuf> {
    let mut current = path.to_path_buf();
    // The write follows a chain of 40 links; one more pass resolves where the last of them leads.
    for _ in 0..=40 {
        if let Some(resolved) = photocraft_engine::file_cmds::destination_identity(&current) {
            return Some(resolved);
        }
        match std::fs::read_link(&current) {
            Ok(link) => current = current.parent().unwrap_or(Path::new("")).join(link),
            Err(_) => return std::path::absolute(&current).ok(),
        }
    }
    None
}

/// Refuses a `run` that names one file as two of its outputs (`--out` or `--preview`): the later one would replace
/// the earlier. They are compared as the files they are or will be ([`written_at`]), so one file under two
/// spellings is found before it exists: with `./`, as a link to the other, and in another case where the folder
/// ignores it (Windows and macOS).
fn refuse_one_file_twice(a: &RunArgs) -> Result {
    use photocraft_engine::file_cmds::{same_file, same_kept_destination};
    if a.out.len() + usize::from(a.preview.is_some()) < 2 {
        return Ok(());
    }
    let files: Vec<(&Path, Option<PathBuf>)> = a.out.iter().map(PathBuf::as_path).chain(a.preview.as_deref()).map(|file| (file, written_at(file))).collect();
    for (at, (file, resolved)) in files.iter().enumerate() {
        let twice = files.iter().take(at).any(|(earlier, earlier_resolved)| {
            same_file(earlier, file) || matches!((earlier_resolved, resolved), (Some(one), Some(other)) if same_kept_destination(one, other))
        });
        if twice {
            return Err(CliError::OutputTwice(file.to_path_buf()));
        }
    }
    Ok(())
}

/// Prints what the renderer queued and no line of this run said yet.
fn warn_drained(h: &mut Headless, err: &mut dyn Write, reported: &mut std::collections::HashSet<String>) {
    let drained: Vec<String> = h.drain_diagnostics().into_iter().filter(|w| reported.insert(w.clone())).collect();
    warn_all(err, &drained);
}

/// Says of each of `outs` that it is on disk although the run fails.
fn warn_written(err: &mut dyn Write, outs: &[PathBuf]) {
    for out in outs {
        let _ = writeln!(err, "warning: --out {}: written before the error", out.display());
    }
}

/// Writes the `--out` files of a `run`, every one or, if one of them is refused, none: `save_all` encodes each
/// before it writes the first (all but a `.pcraft` folder). Among several outputs an error and a warning name
/// their own; those of a single one read as they always did. A write that fails leaves the outputs before it on
/// disk, and each is said to be.
fn write_outputs(a: &RunArgs, h: &mut Headless, opts: &ExportOptions, err: &mut dyn Write, reported: &mut std::collections::HashSet<String>) -> Result {
    // `parse` takes a --format with one --out only.
    let format = a.export.format.as_deref();
    let several = a.out.len() > 1;
    // What this run said before its outputs: a file does not repeat it under its name.
    let said_before = if several { reported.clone() } else { Default::default() };
    let targets: Vec<(&Path, Option<&str>)> = a.out.iter().map(|o| (o.as_path(), format)).collect();
    let saved = h.save_all(None, &targets, opts);
    // Report GPU diagnostics even when the export fails: the fallback reason is queued
    // during the failed export and would otherwise be lost on the error path.
    warn_drained(h, err, reported);
    let (saved, failed) = match saved.map_err(|stopped| *stopped) {
        Ok(saved) => (saved, None),
        Err(SaveAllError { at, error, written }) => (written, Some((at, error))),
    };
    let mut of_outputs = Vec::new();
    for (o, r) in a.out.iter().zip(&saved) {
        let mut ws: Vec<String> = serde_json::from_value(r["warnings"].clone()).unwrap_or_default();
        // Choosing JPEG already implies lossy compression. Keep specific export losses.
        let selected = format.or_else(|| o.extension().and_then(|ext| ext.to_str())).and_then(from_extension);
        if selected == Some(Format::Jpeg) {
            let notice = FidelityWarning::LossyCompression.to_string();
            ws.retain(|w| w != &notice);
        }
        if several {
            // Each file reports what it loses, also when another file loses the same, as `batch` does.
            ws.retain(|w| !said_before.contains(w));
            for w in &ws {
                let _ = writeln!(err, "warning: --out {}: {w}", o.display());
            }
            of_outputs.extend(ws);
        } else {
            warn_dedup(err, &ws, reported);
        }
    }
    reported.extend(of_outputs);
    let Some((at, source)) = failed else { return Ok(()) };
    warn_written(err, a.out.get(..saved.len()).unwrap_or_default());
    Err(match a.out.get(at).filter(|_| several) {
        Some(path) => CliError::Output { path: path.as_path().into(), source },
        None => source.into(),
    })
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

pub(crate) fn info(a: &InfoArgs, out: &mut dyn Write) -> Result {
    let file = &a.file;
    let mut h = Headless::trusted_local();
    let opened = h.open_with_approval(file, a.approve_high_memory)?;
    let mut doc = match (a.detail, h.session.active()) {
        (true, Some(st)) => photocraft_engine::inspect::document_detail(st),
        _ => h.inspect(None)?,
    };
    let mut warnings = opened["warnings"].as_array().cloned().unwrap_or_default();
    if let Some(st) = h.session.active() {
        warnings.extend(missing_font_warnings(&st.doc).into_iter().map(Value::String));
    }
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

/// `(id, params)` pairs from repeated `--cmd`/`--params` flags and the `--commands` file, in order.
fn command_list(a: &RunArgs) -> Result<Vec<(String, Value)>> {
    let mut cmds: Vec<(String, Value)> = Vec::new();
    for step in &a.steps {
        match step {
            Step::Cmd(id) => match inline_params(id) {
                Some(hint) => return Err(hint),
                None => cmds.push((id.clone(), json!({}))),
            },
            Step::Params(p) => cmds.last_mut().ok_or(CliError::ParamsBeforeCmd)?.1 = p.clone(),
            Step::Commands(file) => cmds.extend(crate::actions::read_commands(file)?),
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

fn check_photo_merge_files(id: &str, params: &mut Value, protected: &Protected) -> Result {
    let from_folder = !photo_cmds::uses_open_documents(params) && params.get("paths").or_else(|| params.get("input")).is_some_and(Value::is_string);
    let inputs = photo_cmds::input_files(params).map_err(|source| CliError::Command { id: id.to_owned(), source: source.into() })?;
    for input in &inputs {
        protected.refuse(Path::new(input))?;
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
    // The commands are read first: a missing or malformed --commands file is reported before the
    // input is opened (or `file.new` runs), and an input that won't open doesn't hide it.
    let cmds = command_list(a)?;
    // The parser permits neither source only when the first command loads its own images; a
    // --commands file that starts the list is held to that here, now that it has been read.
    if a.new.is_none() && a.file.is_none() && !cmds.first().is_some_and(|(id, _)| is_photo_merge(id)) {
        return Err(RunSourceRequired.into());
    }
    refuse_one_file_twice(a)?;
    // The preview is written last, through the automation layer, which takes UTF-8 paths: said now, not after the
    // outputs are written.
    if let Some(preview) = a.preview.as_deref().filter(|preview| preview.to_str().is_none()) {
        return Err(CliError::PathNotUtf8 { what: "--preview", path: preview.to_path_buf() });
    }
    let protected = Protected::of(a);
    if let Some(new) = &a.new {
        h.command_run("file.new", new.clone()).map_err(CliError::New)?;
    } else if let Some(file) = &a.file {
        // Refused before the file is read or any command runs.
        protected.refuse(file)?;
        let o = h.open_with_approval(file, a.approve_high_memory)?;
        let ws: Vec<String> = serde_json::from_value(o["warnings"].clone()).unwrap_or_default();
        warn_all(err, &ws);
        reported_fonts.extend(ws);
    }
    for (id, mut params) in cmds {
        if !protected.is_empty() && is_photo_merge(&id) {
            if photo_cmds::uses_open_documents(&params) {
                for input in h.session.documents().iter().filter_map(|doc| doc.path.as_deref()) {
                    protected.refuse(Path::new(input))?;
                }
            }
            check_photo_merge_files(&id, &mut params, &protected)?;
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
    // The preview is drawn before the outputs are encoded and written after them, so that an output that is refused
    // leaves no preview either.
    let preview = match &a.preview {
        Some(path) => {
            // A read-only file, which a save never replaces, is refused before an output is written.
            files::refuse_read_only(path).map_err(|source| CliError::Preview { path: path.as_path().into(), source })?;
            let drawn = h.render_png(None, PREVIEW_SIDE);
            // What the renderer queued is reported whether the preview was drawn or not.
            warn_drained(&mut h, err, &mut reported_fonts);
            Some(drawn.map_err(|source| CliError::Preview { path: path.as_path().into(), source })?)
        }
        None => None,
    };
    if !a.out.is_empty() {
        write_outputs(a, &mut h, &opts, err, &mut reported_fonts)?;
    }
    if let (Some(path), Some(png)) = (&a.preview, preview)
        && let Err(source) = h.write_render(path, &png)
    {
        warn_written(err, &a.out);
        return Err(CliError::Preview { path: path.as_path().into(), source });
    }
    warn_drained(&mut h, err, &mut reported_fonts);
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
        let protected = Protected { outs: std::slice::from_ref(&output), preview: None };
        let folder_input = json!({"input": folder.path().to_str().unwrap()});
        let mut checked = folder_input.clone();
        check_photo_merge_files("file.automate.photomerge", &mut checked, &protected).unwrap();

        // A file can appear in the time between validation and running the command.
        std::fs::write(&output, b"new image").unwrap();
        let rescanned = photo_cmds::input_files(&folder_input).unwrap();
        assert!(rescanned.iter().any(|file| Path::new(file) == output.as_path()));
        let actual = photo_cmds::input_files(&checked).unwrap();
        assert_eq!(actual.len(), 1);
        assert_eq!(Path::new(&actual[0]), selected.as_path());

        let mut existing_output = folder_input.clone();
        assert!(matches!(check_photo_merge_files("file.automate.photomerge", &mut existing_output, &protected), Err(CliError::OutIsInput(_))));
        let mut open = json!({"useOpenDocuments": true, "paths": folder.path().to_str().unwrap()});
        let original = open.clone();
        check_photo_merge_files("file.automate.photomerge", &mut open, &protected).unwrap();
        assert_eq!(open, original);

        let mut list = json!({"paths": [selected.to_str().unwrap()], "input": folder.path().to_str().unwrap()});
        let original = list.clone();
        check_photo_merge_files("file.automate.mergeToHdrPro", &mut list, &protected).unwrap();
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

        // With several outputs it is still said once, for the document, and not again under each output's name.
        let jpg_str = folder.join("missing.jpg").to_string_lossy().to_string();
        let Invoke { code, stderr, .. } = invoke(&["run", &native_str, "--out", &png_str, "--out", &jpg_str]);
        assert_eq!(code, 0, "{stderr}");
        assert_eq!(stderr.matches(family).count(), 1, "{stderr}");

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
