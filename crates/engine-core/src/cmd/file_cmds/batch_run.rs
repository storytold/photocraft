use super::open::{import_at_raw_ppi, raw_open_resolution};
#[cfg(not(target_arch = "wasm32"))]
use super::paths::list_file_paths;
use super::paths::{extension, file_name, join, list_files, list_images, read_file, sanitize, stem, write_file};
use super::processing::parse_steps;
use super::save::{SaveOpts, encode, encode_with_interrupt, save_doc, save_doc_as};
use super::{Arc, Document, EngineError, Result, Session, Value, batch_naming, json, str_param};
use crate::actions_cmds::ActionsExt;
use crate::color_cmds::ColorExt;
use std::path::{Path, PathBuf};

/// Inputs of a batch command: `"input"` is a folder or an array of files.
pub(crate) fn batch_inputs(p: &Value, cmd: &str) -> Result<Vec<String>> {
    match p.get("input").or_else(|| p.get("files")) {
        Some(Value::Array(a)) => a
            .iter()
            .enumerate()
            .map(|(i, v)| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("input file {} must be a path string", i + 1) })
            })
            .collect(),
        Some(Value::String(dir)) => list_images(dir),
        _ => Err(EngineError::BadParams { cmd: cmd.into(), msg: "missing \"input\" (folder or array of files)".into() }),
    }
}

#[test]
fn batch_rejects_a_non_path_input_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("source.png");
    let image = photocraft_codecs::Image::from_u8(4, 4, photocraft_codecs::ChannelLayout::Rgb, vec![255; 48]).unwrap();
    let bytes = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    std::fs::write(&input, bytes).unwrap();
    for (cmd, format) in [("file.automate.batch", "png"), ("file.scripts.imageProcessor", "jpg")] {
        let output = dir.path().join(format);
        let mut s = crate::session();
        let mut params = json!({"input": [&input, 17], "output": &output, "format": format});
        if cmd == "file.automate.batch" {
            params["steps"] = json!([]);
        }
        let err = s.execute(cmd, params).unwrap_err();
        assert!(matches!(&err, EngineError::BadParams { cmd: name, msg } if name == cmd && msg == "input file 2 must be a path string"), "{err}");
        assert!(!output.exists());
    }
}

/// One input of a batch run: the file, and the folder it sits in relative to the input folder
/// (`""` at the top level, `"a/b"` two levels down), which its result keeps under `output`.
#[derive(Clone, Debug, PartialEq)]
pub struct BatchInput {
    pub path: String,
    pub rel_dir: String,
}

/// Subfolders below a batch input folder are walked at most this deep ("Include All Subfolders").
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const MAX_SUBFOLDER_DEPTH: usize = 32;

/// A batch over subfolders lists at most this many files; a larger tree is an error, not a run
/// that silently stops partway.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const MAX_SUBFOLDER_FILES: usize = 100_000;

/// [`batch_inputs`] for the commands whose Photoshop dialog has "Include All Subfolders" (Batch,
/// Image Processor): with `"includeSubfolders": true` a folder input also yields the images in its
/// subfolders, each tagged with its relative folder. `output` (when inside the input folder, as
/// the dialog's default `<input>/batch` is) is not walked, so a rerun doesn't process its results.
pub(crate) fn batch_inputs_tree(p: &Value, cmd: &str, output: &str) -> Result<Vec<BatchInput>> {
    match recursive_folder(p, cmd)? {
        Some(dir) => list_files_tree(dir, output, cmd, false),
        None => flat_inputs(p, cmd, false),
    }
}

fn recursive_folder<'a>(p: &'a Value, cmd: &str) -> Result<Option<&'a str>> {
    match p.get("includeSubfolders") {
        None | Some(Value::Null | Value::Bool(false)) => Ok(None),
        Some(Value::Bool(true)) => Ok(p.get("input").or_else(|| p.get("files")).and_then(Value::as_str)),
        Some(_) => Err(EngineError::BadParams { cmd: cmd.into(), msg: "\"includeSubfolders\" must be true or false".into() }),
    }
}

/// Collect flat inputs with Batch's explicit unsupported-file policy; arrays keep their order.
fn flat_inputs(p: &Value, cmd: &str, include_non_images: bool) -> Result<Vec<BatchInput>> {
    match p.get("input").or_else(|| p.get("files")) {
        Some(Value::String(dir)) if include_non_images => {
            Ok(list_files(dir, true)?.into_iter().map(|path| BatchInput { path, rel_dir: String::new() }).collect())
        }
        _ => Ok(batch_inputs(p, cmd)?.into_iter().map(|path| BatchInput { path, rel_dir: String::new() }).collect()),
    }
}

#[derive(Default)]
struct BatchFolderInputs {
    files: Vec<BatchInput>,
    // Positions in traversal order, kept out of text path and output planning.
    unrepresentable: Vec<(usize, PathBuf)>,
}

fn batch_folder_inputs(p: &Value, cmd: &str, output: &str, include_non_images: bool) -> Result<BatchFolderInputs> {
    let Some(dir) = recursive_folder(p, cmd)? else {
        return Ok(BatchFolderInputs { files: flat_inputs(p, cmd, include_non_images)?, ..Default::default() });
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let skip = (!output.is_empty()).then(|| Path::new(output));
        let mut inputs = BatchFolderInputs::default();
        for (index, (path, rel)) in list_file_paths_tree(Path::new(dir), skip, cmd, include_non_images)?.into_iter().enumerate() {
            if let Some(input) = text_batch_path(&path, &rel) {
                inputs.files.push(input);
            } else {
                inputs.unrepresentable.push((index, path));
            }
        }
        Ok(inputs)
    }
    #[cfg(target_arch = "wasm32")]
    {
        list_files_tree(dir, output, cmd, include_non_images).map(|files| BatchFolderInputs { files, ..Default::default() })
    }
}

/// The selected files under `dir` and its subfolders: each folder's files sorted by name, then its
/// subfolders in name order (depth first). Bounded by [`MAX_SUBFOLDER_DEPTH`] and
/// [`MAX_SUBFOLDER_FILES`]; a folder reached twice (a symlink loop) is walked once, and `skip`
/// (the output folder) is left out.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn list_files_tree(dir: &str, skip: &str, cmd: &str, include_non_images: bool) -> Result<Vec<BatchInput>> {
    let skip = (!skip.is_empty()).then(|| Path::new(skip));
    // Other tree consumers retain their existing text-path behavior.
    Ok(list_file_paths_tree(Path::new(dir), skip, cmd, include_non_images)?
        .into_iter()
        .map(|(path, rel)| BatchInput {
            path: path.to_string_lossy().into_owned(),
            rel_dir: rel.iter().map(|part| part.to_string_lossy()).collect::<Vec<_>>().join("/"),
        })
        .collect())
}

#[cfg(not(target_arch = "wasm32"))]
fn list_file_paths_tree(root: &Path, skip: Option<&Path>, cmd: &str, include_non_images: bool) -> Result<Vec<(PathBuf, PathBuf)>> {
    let canon = |p: &Path| std::fs::canonicalize(p).map_err(|error| EngineError::Other(format!("{}: {error}", p.display())));
    let root_canon = canon(root)?;
    let skip = if let Some(skip) = skip {
        match std::fs::canonicalize(skip) {
            Ok(path) => Some(path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(EngineError::Other(format!("{}: {error}", skip.display()))),
        }
    } else {
        None
    };
    let mut seen = std::collections::HashSet::new();
    seen.insert(root_canon);
    let mut out = Vec::new();
    // Depth first with an explicit stack (no recursion): (folder, relative folder, depth).
    let mut stack = vec![(root.to_path_buf(), PathBuf::new(), 0)];
    while let Some((folder, rel, depth)) = stack.pop() {
        // A reached unreadable folder fails before any output is written.
        let mut files = list_file_paths(&folder, include_non_images)?;
        if out.len().saturating_add(files.len()) > MAX_SUBFOLDER_FILES {
            return Err(EngineError::BadParams {
                cmd: cmd.into(),
                msg: format!("{} holds more than {MAX_SUBFOLDER_FILES} files with its subfolders", root.display()),
            });
        }
        files.sort();
        out.extend(files.into_iter().map(|path| (path, rel.clone())));
        if depth >= MAX_SUBFOLDER_DEPTH {
            continue;
        }
        let read_error = |error| EngineError::Other(format!("{}: {error}", folder.display()));
        let rd = std::fs::read_dir(&folder).map_err(read_error)?;
        let mut subs = Vec::new();
        for entry in rd {
            let path = entry.map_err(read_error)?.path();
            let metadata = match std::fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue, // Broken links are not inputs.
                Err(error) => return Err(EngineError::Other(format!("{}: {error}", path.display()))),
            };
            if metadata.is_dir()
                && let Some(name) = path.file_name()
            {
                subs.push((name.to_os_string(), path));
            }
        }
        subs.sort();
        // Pushed in reverse so the stack pops them in name order.
        for (name, sub) in subs.into_iter().rev() {
            let c = canon(&sub)?;
            if skip.as_ref() == Some(&c) || !seen.insert(c) {
                continue;
            }
            stack.push((sub, rel.join(name), depth + 1));
        }
    }
    Ok(out)
}

#[cfg(not(target_arch = "wasm32"))]
fn text_batch_path(path: &Path, rel: &Path) -> Option<BatchInput> {
    let input = path.to_str()?;
    let rel = rel.iter().map(|part| part.to_str()).collect::<Option<Vec<_>>>()?.join("/");
    Some(BatchInput { path: input.to_owned(), rel_dir: rel })
}

#[cfg(not(target_arch = "wasm32"))]
fn batch_path(path: PathBuf, rel: PathBuf, cmd: &str) -> Result<BatchInput> {
    text_batch_path(&path, &rel).ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("batch input path must be valid UTF-8: {path:?}") })
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn list_files_tree(dir: &str, _skip: &str, _cmd: &str, _include_non_images: bool) -> Result<Vec<BatchInput>> {
    Err(EngineError::Other(format!("cannot list {dir}: no file system on the web")))
}

/// Image-only tree traversal shared by callers that handle errors per input.
pub fn list_images_tree(dir: &str, skip: &str, cmd: &str) -> Result<Vec<BatchInput>> {
    list_files_tree(dir, skip, cmd, false)
}

/// Apply a native caller's input filter before converting selected paths to Batch's text format.
#[cfg(not(target_arch = "wasm32"))]
pub fn list_images_tree_filtered(dir: &Path, skip: &Path, cmd: &str, accept: impl Fn(&Path) -> bool) -> Result<Vec<BatchInput>> {
    list_file_paths_tree(dir, Some(skip), cmd, false)?.into_iter().filter(|(path, _)| accept(path)).map(|(path, rel)| batch_path(path, rel, cmd)).collect()
}

/// Opens each input in a scratch session, runs `f` on it and saves it to `output` as `format`
/// (`"same"` keeps the input's extension). Errors per file are collected, not fatal. A run where
/// an output would replace another input is refused before anything is written
/// ([`refuse_outputs_over_inputs`]).
pub(crate) fn process_files(
    s: &Session,
    inputs: &[String],
    output: &str,
    format: &str,
    save: SaveOpts,
    suffix: &str,
    f: &dyn Fn(&mut Session) -> Result<()>,
) -> Result<Value> {
    let inputs: Vec<BatchInput> = inputs.iter().map(|path| BatchInput { path: path.clone(), rel_dir: String::new() }).collect();
    refuse_outputs_over_inputs(&inputs, output, format, suffix)?;
    Ok(process_tree(s, &inputs, output, format, save, TreeNaming::Suffix(suffix), &|scratch, _| f(scratch).map(|()| false)))
}

/// Where [`process_tree`] writes `input` with `TreeNaming::Suffix(suffix)`.
fn planned_output(input: &BatchInput, output: &str, format: &str, suffix: &str) -> String {
    let BatchInput { path, rel_dir } = input;
    let ext = if format == "same" { same_format(path) } else { format.trim_start_matches('.').to_ascii_lowercase() };
    join(&join(output, rel_dir), &format!("{}{suffix}.{ext}", stem(path)))
}

/// Err, naming both files, when an input's output is another input of the run: inputs are read one
/// at a time, so writing it would replace a source before it is read (or one already read with a
/// different image). An output that is its own input is the in-place case and stays allowed. Only
/// an output that exists can be an input. It is compared with every input by file identity (a link
/// or another name for the same file counts; a hard link does not), and with inputs of its file
/// name (any case) by [`same_resolved_destination`](super::paths::same_resolved_destination) as well. The inputs' identities are read
/// once, and only when some output exists.
fn refuse_outputs_over_inputs(inputs: &[BatchInput], output: &str, format: &str, suffix: &str) -> Result<()> {
    use std::collections::HashMap;
    let name = |path: &str| file_name(path).to_lowercase();
    // The inputs by file name (any case), so each existing output looks up its namesakes only.
    let mut by_names: HashMap<String, Vec<usize>> = HashMap::new();
    for (j, input) in inputs.iter().enumerate() {
        by_names.entry(name(&input.path)).or_default().push(j);
    }
    let mut identities: Option<HashMap<FileIdentity, Vec<usize>>> = None;
    for (i, input) in inputs.iter().enumerate() {
        let out = planned_output(input, output, format, suffix);
        if !std::path::Path::new(&out).exists() {
            continue;
        }
        let identities = identities.get_or_insert_with(|| {
            let mut map: HashMap<FileIdentity, Vec<usize>> = HashMap::new();
            for (j, input) in inputs.iter().enumerate() {
                if let Some(id) = file_identity(&input.path) {
                    map.entry(id).or_default().push(j);
                }
            }
            map
        });
        let by_identity = file_identity(&out).and_then(|id| identities.get(&id)).and_then(|js| js.iter().copied().find(|j| *j != i));
        let out_name = name(&out);
        let by_name = || {
            let namesakes = by_names.get(&out_name).map_or(&[][..], Vec::as_slice);
            namesakes.iter().copied().find(|&j| j != i && inputs.get(j).is_some_and(|other| super::paths::same_resolved_destination(&other.path, &out)))
        };
        if let Some(other) = by_identity.or_else(by_name).and_then(|j| inputs.get(j)) {
            return Err(EngineError::Other(format!(
                "the output of {} would replace the source file {} ({out}) before it is read; choose a different output folder (nothing was written)",
                input.path, other.path
            )));
        }
    }
    Ok(())
}

/// What names one existing file whatever path reaches it ([`file_identity`]).
type FileIdentity = std::path::PathBuf;

/// The path `path` resolves to once links are followed, kept as the platform's path: lossy text
/// would merge names that differ only in bytes that are not UTF-8, and lowercasing would merge two
/// files in a case-sensitive Windows folder. Another case of an input's name on a case-insensitive
/// volume is caught by the file-name check in [`refuse_outputs_over_inputs`]. Two hard links of one
/// file differ: a save replaces the output's name and leaves the other link as it was, so no source
/// is lost. `None` when the file can't be resolved.
fn file_identity(path: &str) -> Option<FileIdentity> {
    std::fs::canonicalize(path).ok()
}

pub(super) enum TreeNaming<'a> {
    Suffix(&'a str),
    Unique,
}

/// [`process_files`] for inputs from subfolders: each result goes to its input's relative folder
/// under `output` (created as needed), so `a/x.png` and `b/x.png` don't collide. `f` gets the
/// output path and returns `true` when it wrote the result there itself (Batch writes what a
/// recorded save marked); otherwise the active document is saved after it.
pub(super) fn process_tree(
    s: &Session,
    inputs: &[BatchInput],
    output: &str,
    format: &str,
    save: SaveOpts,
    naming: TreeNaming<'_>,
    f: &dyn Fn(&mut Session, &str) -> Result<bool>,
) -> Value {
    process_tree_prepared(s, inputs, output, (format, save, naming), None, f)
}

/// Image Processor's run-local RAW settings use the same naming/export path and scratch ownership.
pub(super) fn process_tree_prepared(
    s: &Session,
    inputs: &[BatchInput],
    output: &str,
    options: (&str, SaveOpts, TreeNaming<'_>),
    prepare: Option<PrepareInput<'_>>,
    f: &dyn Fn(&mut Session, &str) -> Result<bool>,
) -> Value {
    let (format, save, naming) = options;
    let (suffix, unique) = match naming {
        TreeNaming::Suffix(suffix) => (suffix, false),
        TreeNaming::Unique => ("", true),
    };
    let outputs = inputs.iter().map(|input| (input.path.as_str(), planned_output(input, output, format, suffix)));
    process_outputs(s, outputs, save, unique, prepare, f)
}

/// The extension a batch output takes with Format "Same": the input's own, except for formats
/// PhotoCraft opens but can't write, camera raws above all (#5799: a folder of ARWs failed on
/// every file), GIMP files (`gz` is the last extension of `.xcf.gz`), Photoshop templates and the
/// codec formats without a writer in this build. Those are saved as PSD, the format Photoshop's
/// Save As offers for a raw. Formats the codecs read that are missing from `photocraft_formats`,
/// the registry export looks writers up in (JPEG 2000), are saved as PSD too.
/// An input whose file name has no extension (a dot in a folder name doesn't count) is saved as PNG.
/// The format Batch's "Save in the same format" writes for `path`: its own, or PSD for a file
/// PhotoCraft only opens.
pub fn same_format(path: &str) -> String {
    const IMPORT_ONLY: &[&str] = &[
        "pdn", "kra", "krz", "af", "afdesign", "afphoto", "afpub", "heic", "heif", "hif", "svg", "svgz", "cin", "pcx", "xpm", "xcf", "xcfgz", "gz", "psdt",
        "tx",
    ];
    let ext = extension(path).unwrap_or_else(|| "png".into());
    let no_writer = match photocraft_formats::from_extension(&ext) {
        Some(f) => f.capabilities().write != photocraft_formats::Availability::Available,
        None => photocraft_codecs::from_extension(&ext).is_some_and(|f| f.caps().read),
    };
    if photocraft_io::raw::EXTENSIONS.contains(&ext.as_str()) || IMPORT_ONLY.contains(&ext.as_str()) || no_writer { "psd".into() } else { ext }
}

#[cfg(test)]
#[test]
fn same_format_takes_the_file_names_extension() {
    assert_eq!(same_format("/in/a.PNG"), "png");
    assert_eq!(same_format("/in/IMG_0001.ARW"), "psd");
    assert_eq!(same_format("/in/a.kra"), "psd");
    assert_eq!(same_format("/in/IMG_0001.HEIC"), "psd");
    assert_eq!(same_format("/in/logo.svg"), "psd");
    assert_eq!(same_format("/in/scan.cin"), "psd");
    // Formats PhotoCraft opens and does not write are saved as PSD.
    for name in ["/in/scan.dcm", "/in/scan.DICOM", "/in/scan.dc3", "/in/page.xcf", "/in/page.xcf.gz", "/in/page.xcfgz", "/in/card.psdt", "/in/wall.tx"] {
        assert_eq!(same_format(name), "psd", "{name}");
    }
    for f in photocraft_formats::Format::ALL.into_iter().filter(|f| {
        f.capabilities().read == photocraft_formats::Availability::Available && f.capabilities().write != photocraft_formats::Availability::Available
    }) {
        for ext in f.extensions() {
            assert_eq!(same_format(&format!("/in/a.{ext}")), "psd", "{f:?} .{ext}");
        }
    }
    // A folder batch opens every format the codecs read; those export has no registry entry for,
    // such as JPEG 2000, are saved as PSD. JPEG-LS has a registry entry that writes.
    assert_eq!(same_format("/in/scan.jls"), "jls");
    assert_eq!(same_format("/in/scan.jp2"), "psd");
    for f in photocraft_codecs::Format::ALL.into_iter().filter(|f| f.caps().read) {
        for ext in f.extensions() {
            if photocraft_formats::from_extension(ext).is_none() {
                assert_eq!(same_format(&format!("/in/a.{ext}")), "psd", "{f:?} .{ext}");
            }
        }
    }
    assert_eq!(same_format("/in/a.pam"), "pam");
    assert_eq!(same_format("/in/a.dds"), "dds");
    // No extension in the file name: PNG, not the path after a dot in a folder name.
    assert_eq!(same_format("/in/v1.2/scan"), "png");
    assert_eq!(same_format("C:\\in.d\\scan"), "png");
    assert_eq!(same_format("/in/.hidden"), "png");
}

/// A per-input failure retaining the complete response from nested work.
struct FileFailure {
    error: EngineError,
    result: Option<Value>,
}

impl From<EngineError> for FileFailure {
    fn from(error: EngineError) -> Self {
        Self { error, result: None }
    }
}

impl FileFailure {
    /// Ordinary failures keep their shape; nested failures also keep their results.
    fn value(&self, key: &str, input: &str) -> Value {
        let mut failure = json!({"error": self.error.to_string()});
        failure[key] = json!(input);
        // Marks a nesting or playback-budget stop, which an enclosing batch step must not swallow.
        if matches!(self.error, EngineError::BatchLimit(_)) {
            failure["limit"] = json!(true);
        }
        if let Some(result) = &self.result {
            failure["result"] = result.clone();
        }
        failure
    }
}

/// Run one source through its action and output pipeline while finalizing only that document's owned history scope.
fn process_outputs<'a>(
    s: &Session,
    outputs: impl IntoIterator<Item = (&'a str, String)>,
    save: SaveOpts,
    unique: bool,
    prepare: Option<PrepareInput<'_>>,
    f: &dyn Fn(&mut Session, &str) -> Result<bool>,
) -> Value {
    // The scratch sessions have default preferences; a raw opens at the user's Raw Defaults.
    let raw_ppi = raw_open_resolution(s);
    let action_prefs = s.prefs().actions.clone();
    let authorize = s.authorize;
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut opening_notices = Vec::new();
    let mut written = OutputClaims::default();
    let run = |scratch: &mut Session, out: &str| {
        // Nested commands answer to the initiating session's authorization hook.
        scratch.authorize = authorize;
        scratch.prefs.edit(|prefs| prefs.actions = action_prefs.clone());
        f(scratch, out).map_err(FileFailure::from)
    };
    for (path, out) in outputs {
        let notices = std::cell::RefCell::new(Vec::new());
        let input = prepare.map(|prepare| InputPolicy { prepare, notices: &notices, export_notice_sources: false });
        let options = ProcessOptions {
            format: None,
            written: (!unique).then_some(&written),
            ctx: None,
            input: input.as_ref(),
            unique,
            rename: None,
            check_before_open: true,
        };
        let r = process_one(raw_ppi, path, &out, save.clone(), options, &run);
        opening_notices.extend(notices.into_inner());
        match r {
            Ok(Some(PublishedOutput { path: out, warning })) => {
                if let Some(warning) = warning {
                    errors.push(json!({"file": path, "output": out, "error": warning}));
                }
                files.push(out);
            }
            Ok(None) => {
                written.record(&out, path);
                files.push(out);
            }
            Err(error) => errors.push(error.value("file", path)),
        }
    }
    let mut result = json!({"files": files, "errors": errors});
    if !opening_notices.is_empty() {
        result["notices"] = json!(opening_notices);
    }
    result
}

pub(super) type PrepareInput<'a> = &'a dyn Fn(&mut Session, &str) -> Result<()>;

/// Process the current in-memory images in scratch sessions: unsaved edits are included and
/// resizing never touches the open documents' pixels, selection, history or save state.
/// Untitled names use the shared filename sanitizer before becoming output stems.
pub(super) fn process_document_copies(
    s: &Session,
    documents: &[&crate::DocState],
    output: &str,
    format: &str,
    save: SaveOpts,
    f: &dyn Fn(&mut Session, &str) -> Result<bool>,
) -> Value {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut written = OutputClaims::default();
    for state in documents {
        // Export resolves stored links against this source, including non-active documents.
        let _document = crate::doc_path::scope(state.link_path().map(std::path::Path::new));
        // An untitled document's name is a label, not a path: keep it as one portable component.
        let path = state.path.clone().unwrap_or_else(|| format!("{}.psd", sanitize(&state.doc.name)));
        let ext = if format == "same" { same_format(&path) } else { format.trim_start_matches('.').to_ascii_lowercase() };
        let out = join(output, &format!("{}.{ext}", stem(&path)));
        // Copies must not overwrite any open source file, including aliases of its path.
        if s.documents().iter().filter_map(|doc| doc.path.as_deref()).any(|source| super::paths::same_destination(source, &out)) {
            errors.push(json!({"file": path, "error": format!("output would replace an open source file: {out}; choose a different output folder")}));
            continue;
        }
        let prepare = |scratch: &mut Session, _: &str| {
            scratch.authorize = s.authorize;
            scratch.prefs.edit(|prefs| *prefs = s.prefs().clone());
            scratch.add_document(state.doc.as_ref().clone(), state.path.clone());
            if let Some(copy) = scratch.active_mut() {
                copy.link_base = state.link_base.clone();
            }
            // The moved selection belongs to the displayed image; commit it only in the copy.
            if let Some(floating) = crate::float_cmds::floating(state).cloned() {
                let copy = scratch.active_mut().ok_or(EngineError::NoDocument)?;
                copy.floating = Some(crate::float_cmds::Floating { revision: copy.revision, ..floating });
                crate::float_cmds::drop_floating(scratch)?;
            }
            Ok(())
        };
        let notices = std::cell::RefCell::new(Vec::new());
        let input = InputPolicy { prepare: &prepare, notices: &notices, export_notice_sources: false };
        let run = |scratch: &mut Session, out: &str| f(scratch, out).map_err(FileFailure::from);
        let options = ProcessOptions {
            format: Some(&ext),
            written: Some(&written),
            ctx: None,
            input: Some(&input),
            unique: false,
            rename: None,
            check_before_open: true,
        };
        match process_one(f64::from(s.prefs().raw_defaults.resolution), &path, &out, save.clone(), options, &run) {
            Ok(_) => {
                written.record(&out, &path);
                files.push(out);
            }
            Err(error) => errors.push(error.value("file", &path)),
        }
    }
    json!({"files": files, "errors": errors})
}

struct InputPolicy<'a> {
    prepare: PrepareInput<'a>,
    notices: &'a std::cell::RefCell<Vec<Value>>,
    export_notice_sources: bool,
}

struct ProcessOptions<'a> {
    format: Option<&'a str>,
    written: Option<&'a OutputClaims>,
    ctx: Option<&'a crate::jobs::JobCtx>,
    input: Option<&'a InputPolicy<'a>>,
    unique: bool,
    /// The output to use instead of `out`, or `None` to keep it, asked once the input has opened
    /// so an input that does not open fails as such; an error fails the input.
    rename: Option<&'a dyn Fn() -> Result<Option<String>>>,
    /// Whether `written` checks `out` before the input opens. A renumbered input's name is
    /// checked once it has opened instead: an earlier output may have moved into `out`, and an
    /// input that fails to open must count as such before its new name is refused.
    check_before_open: bool,
}

/// Open and process one scratch input, collecting opening diagnostics even on failure.
/// All destination writes retain the worker's cancellation checkpoint.
fn process_one(
    raw_ppi: f64,
    path: &str,
    out: &str,
    save: SaveOpts,
    options: ProcessOptions<'_>,
    f: &dyn Fn(&mut Session, &str) -> std::result::Result<bool, FileFailure>,
) -> std::result::Result<Option<PublishedOutput>, FileFailure> {
    if let Some(written) = options.written.filter(|_| options.check_before_open) {
        written.check(out).map_err(EngineError::Other)?;
    }
    let mut scratch = Session::new();
    let source = options.input.is_some_and(|input| input.export_notice_sources).then_some(path);
    let result = (|| -> std::result::Result<Option<PublishedOutput>, FileFailure> {
        if let Some(input) = options.input {
            (input.prepare)(&mut scratch, path)?;
        } else {
            let bytes = read_file(path)?;
            let doc = import_at_raw_ppi(raw_ppi, &file_name(path), &bytes)?;
            scratch.add_document(doc, Some(path.to_string()));
        }
        let renamed = options.rename.map(|rename| rename()).transpose()?.flatten();
        if let (Some(written), Some(renamed)) = (options.written, &renamed) {
            written.check(renamed).map_err(EngineError::Other)?;
        }
        let out = renamed.as_deref().unwrap_or(out);
        if let Some(ctx) = options.ctx {
            ctx.publish_batch_preview(path, scratch.active().map(|state| state.doc.clone()));
        }
        let saved_by_action = f(&mut scratch, out)?;
        if saved_by_action {
            // The action's saved snapshot is already written: a cancel or Esc arriving now stops the
            // inputs after this one, not this result.
            return Ok(None);
        }
        if let Some(ctx) = options.ctx {
            ctx.check()?;
            if ctx.batch_interrupt_requested() {
                return Err(EngineError::Cancelled.into());
            }
        }
        // The file keeps the Layer Mask Display Options the document shows, also inherited ones.
        if let Some(index) = scratch.active_index() {
            scratch.own_mask_overlay(index);
        }
        let d = scratch.active().ok_or(EngineError::NoDocument)?;
        if options.unique {
            let (bytes, warnings) = encode(&d.doc, out, save)?;
            let actual = save_unique_output(out, &bytes)?;
            record_export_warnings(&mut scratch, &actual.path, source, warnings);
            return Ok(Some(actual));
        }
        let warnings = if let Some(format) = options.format {
            let ext = if format == "same" { same_format(path) } else { format.trim_start_matches('.').to_ascii_lowercase() };
            if let Some(ctx) = options.ctx { save_batch_doc(&d.doc, out, &ext, save, ctx)? } else { save_doc_as(&d.doc, out, &ext, save)? }
        } else {
            save_doc(&d.doc, out, save)?
        };
        record_export_warnings(&mut scratch, out, source, warnings);
        Ok(None)
    })();
    if let Some(input) = options.input {
        input.notices.borrow_mut().extend(scratch.batch_open_notices.take().unwrap_or_default());
    }
    result
}

struct PublishedOutput {
    path: String,
    warning: Option<String>,
}

/// Claim a destination atomically so another process creating it during export cannot lose its file.
#[cfg(not(target_arch = "wasm32"))]
fn save_unique_output(out: &str, bytes: &[u8]) -> Result<PublishedOutput> {
    use std::{fs, io::ErrorKind, path::Path};

    let path = Path::new(out);
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).map_err(|error| EngineError::Other(format!("{}: {error}", dir.display())))?;
    let name = file_name(out);
    let prefix = out.strip_suffix(&name).unwrap_or_default();
    let (stem, extension) = name.rsplit_once('.').unwrap_or((&name, ""));
    for suffix in 0..=100_000 {
        let candidate = if suffix == 0 { out.to_owned() } else { format!("{prefix}{stem}_{suffix}.{extension}") };
        let path = Path::new(&candidate);
        // Avoid staging encoded bytes when the name is already visibly occupied, including
        // directories and dangling symlinks. The publication still checks the name atomically.
        match fs::symlink_metadata(path) {
            Ok(_) => continue,
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(EngineError::Other(format!("{candidate}: {error}"))),
        }
        match photocraft_format::write_noreplace(path, bytes) {
            Ok(()) => return Ok(PublishedOutput { path: candidate, warning: None }),
            Err(error) if error.published => return Ok(PublishedOutput { path: candidate, warning: Some(error.to_string()) }),
            Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(EngineError::Other(format!("{candidate}: {error}"))),
        }
    }
    Err(EngineError::Other(format!("{out}: no free output name through suffix _100000")))
}

#[cfg(target_arch = "wasm32")]
fn save_unique_output(out: &str, _bytes: &[u8]) -> Result<PublishedOutput> {
    Err(EngineError::Other(format!("cannot write {out}: no file system on the web")))
}

/// Encode before the Batch write checkpoint. Esc accepted during an action or encode therefore
/// leaves the current destination untouched; the worker owns the write once the checkpoint passes.
fn save_batch_doc(doc: &Document, out: &str, format: &str, save: SaveOpts, ctx: &crate::jobs::JobCtx) -> Result<Vec<String>> {
    let cancelled = || ctx.cancelled() || ctx.batch_interrupt_requested();
    let ctl = photocraft_raster::Interrupt::cancel_only(&cancelled);
    let (bytes, warnings) = encode_with_interrupt(doc, format, save, &ctl)?;
    ctx.batch_before_write()?;
    write_file(out, &bytes)?;
    Ok(warnings)
}

/// Keep encoder diagnostics beside the existing per-file opening notices, including snapshots.
fn record_export_warnings(scratch: &mut Session, out: &str, source: Option<&str>, warnings: Vec<String>) {
    if !warnings.is_empty() {
        let mut notice = json!({"file": out, "warnings": warnings});
        if let Some(source) = source {
            notice["source"] = json!(source);
        }
        scratch.batch_open_notices.get_or_insert_with(Vec::new).push(notice);
    }
}

#[derive(Clone, Debug)]
pub(super) struct BatchPolicy {
    pub(super) stop_on_error: bool,
    pub(super) error_log: Option<String>,
}

impl BatchPolicy {
    fn parse(p: &Value, cmd: &str) -> Result<Self> {
        let stop_on_error = match p.get("stopOnError") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "\"stopOnError\" must be true or false".into() }),
        };
        let error_log = match p.get("errorLog") {
            None | Some(Value::Null) => None,
            Some(Value::String(path)) if path.trim().is_empty() => None,
            Some(Value::String(path)) => Some(path.clone()),
            Some(_) => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "\"errorLog\" must be a file path string".into() }),
        };
        Ok(Self { stop_on_error, error_log })
    }
}

/// Photoshop-compatible Batch log encoding, shared by the desktop command and CLI.
pub fn encode_batch_error_log<'a>(errors: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<u8> {
    encode_error_log("Batch", errors)
}

/// The same encoding with `Droplet` frame lines, for a droplet that logs errors (#13713): only the
/// two frame lines differ, the entry layout stays the one #13665 measured for Batch.
pub fn encode_droplet_error_log<'a>(errors: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<u8> {
    encode_error_log("Droplet", errors)
}

/// One error log: `frame` names the run on the first and last line, and each entry is a `File:` and
/// an `Error:` line. UTF-16 big-endian with BOM `FE FF` and CRLF (#13665).
fn encode_error_log<'a>(frame: &str, errors: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<u8> {
    let mut body = format!("Start {frame}\r\n\r\n");
    for (input, reason) in errors {
        let input = native_separators(input);
        body.push_str(&format!("File: \"{input}\"\r\nError: {reason}\r\n\r\n"));
    }
    body.push_str(&format!("End {frame}\r\n"));
    let mut bytes = vec![0xfe, 0xff];
    for word in body.encode_utf16() {
        bytes.extend_from_slice(&word.to_be_bytes());
    }
    bytes
}

/// Paths in the log use the platform's separators: backslashes on Windows, also for a folder given with `/`.
fn native_separators(path: &str) -> String {
    if cfg!(windows) { path.replace('/', "\\") } else { path.to_string() }
}

/// The `(file, error)` pairs of a run's `errors` values, as an error log writes them.
pub fn error_log_entries(errors: &[Value]) -> Vec<(String, String)> {
    errors
        .iter()
        .map(|error| {
            let file = error.get("file").or_else(|| error.get("document")).and_then(Value::as_str).unwrap_or("?");
            let reason = error.get("error").and_then(Value::as_str).unwrap_or("?");
            (file.to_string(), reason.to_string())
        })
        .collect()
}

fn write_error_log(path: &str, errors: &[Value]) -> Result<()> {
    let bytes = encode_batch_error_log(error_log_entries(errors).iter().map(|(file, error)| (file.as_str(), error.as_str())));
    super::paths::write_file(path, &bytes).map_err(|error| EngineError::Other(format!("error log: {error}")))
}

fn error_log_failure(path: Option<&str>, errors: &[Value]) -> Option<String> {
    path.and_then(|path| write_error_log(path, errors).err().map(|error| error.to_string()))
}

fn batch_outcome(files: Vec<String>, errors: Vec<Value>, stopped: Option<(String, Vec<String>)>, error_log: Option<&str>) -> Value {
    let mut result = json!({"files": files, "errors": errors});
    if let Some((at, skipped)) = stopped {
        result["stopped"] = json!(at);
        result["skipped"] = json!(skipped);
    }
    if let Some(path) = error_log {
        result["errorLog"] = json!(path);
    }
    result
}

/// How Batch refuses an error log that would replace a file the run reads or writes (#13665). A
/// droplet writes its own log, so it names the same rule there (#13713).
pub(crate) const ERROR_LOG_CONFLICT: &str = "\"errorLog\" must not replace an input or batch output";

fn validate_error_log(
    policy: &BatchPolicy,
    inputs: impl IntoIterator<Item = impl AsRef<Path>>,
    outputs: impl IntoIterator<Item = impl AsRef<Path>>,
) -> Result<()> {
    let Some(log) = &policy.error_log else { return Ok(()) };
    if inputs.into_iter().any(|path| super::paths::same_destination(log, path)) || outputs.into_iter().any(|path| super::paths::same_destination(log, path)) {
        return Err(EngineError::BadParams { cmd: "file.automate.batch".into(), msg: ERROR_LOG_CONFLICT.into() });
    }
    Ok(())
}

/// A flat Batch result must not replace another input before it is opened. Compare resolved
/// identities once for the whole plan, so aliases and large folder batches stay safe and linear.
#[cfg(not(target_arch = "wasm32"))]
pub fn validate_flat_outputs(outputs: &[(String, String)]) -> Result<()> {
    validate_written_outputs(outputs, &|_| true, std::iter::empty())
}

/// [`validate_flat_outputs`] for the outputs at the indices `written` accepts: every input stays a
/// source, but an input that fails before it is opened writes nothing to its name.
#[cfg(not(target_arch = "wasm32"))]
fn validate_written_outputs<'a>(
    outputs: &[(String, String)],
    written: &dyn Fn(usize) -> bool,
    unrepresentable: impl IntoIterator<Item = &'a Path>,
) -> Result<()> {
    let sources: std::collections::HashMap<_, _> =
        outputs.iter().enumerate().filter_map(|(index, (input, _))| std::fs::canonicalize(input).ok().map(|identity| (identity, index))).collect();
    let unrepresentable: std::collections::HashSet<_> = unrepresentable.into_iter().filter_map(|path| std::fs::canonicalize(path).ok()).collect();
    for (index, (_, output)) in outputs.iter().enumerate().filter(|(index, _)| written(*index)) {
        let identity = super::paths::destination_identity(std::path::Path::new(output))
            .ok_or_else(|| EngineError::BadParams { cmd: "file.automate.batch".into(), msg: format!("output path cannot be resolved safely: {output}") })?;
        if unrepresentable.contains(&identity) || sources.get(&identity).is_some_and(|&source_index| source_index != index) {
            return Err(EngineError::BadParams {
                cmd: "file.automate.batch".into(),
                msg: format!("output would replace another input file: {output}; choose a different destination or naming template"),
            });
        }
    }
    Ok(())
}

/// Exercise the native runner without recorded opening or collision-policy overrides.
#[cfg(test)]
pub(super) fn process_batch_outputs(
    raw_ppi: f64,
    outputs: Vec<(String, String)>,
    format: &str,
    save: SaveOpts,
    policy: &BatchPolicy,
    ctx: &crate::jobs::JobCtx,
    f: &dyn Fn(&mut Session, &str) -> Result<bool>,
) -> Result<Value> {
    process_batch_outputs_with(
        BatchRun {
            raw_ppi,
            format,
            save,
            policy,
            input: None,
            check_duplicates: false,
            rename: None,
            shifted: None,
            skip_write: false,
            explicit_outputs: None,
        },
        outputs.into_iter().map(Ok).collect(),
        ctx,
        &|scratch, out| f(scratch, out).map_err(FileFailure::from),
    )
}

#[derive(Default)]
struct ExplicitRunOutputs {
    paths: Vec<String>,
    skip_default_out: bool,
}

/// Filesystem-aware destination key for deduplicating pending writes within one input run:
/// case-folded on case-insensitive platforms (Windows, macOS), exact on case-sensitive ones.
fn pending_write_key(dest: &str) -> String {
    #[cfg(not(target_arch = "wasm32"))]
    let resolved = super::paths::destination_identity(Path::new(dest)).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| dest.to_owned());
    #[cfg(target_arch = "wasm32")]
    let resolved = dest.to_owned();
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        resolved.to_lowercase()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        resolved
    }
}

struct PendingExplicitWrite {
    key: String,
    dest: String,
    doc: Arc<Document>,
    opts: SaveOpts,
    from_source: bool,
}

#[derive(Default)]
struct ExplicitSaveTracker {
    pending: Vec<PendingExplicitWrite>,
    save_as: Vec<(photocraft_doc::DocId, String, SaveOpts, bool)>,
    /// The source document identity, revision, and pending destination key captured by the latest
    /// recorded `file.saveACopy`. Cleared if a later write replaces that pending destination.
    source_copy: Option<(photocraft_doc::DocId, u64, String)>,
}

impl ExplicitSaveTracker {
    fn contains_key(&self, dest: &str) -> bool {
        let key = pending_write_key(dest);
        self.pending.iter().any(|entry| entry.key == key)
    }

    fn pending_targets(&self, dest: &str) -> bool {
        self.pending.iter().any(|entry| super::paths::same_file(&entry.dest, dest))
    }

    fn upsert(&mut self, dest: String, doc: Arc<Document>, opts: SaveOpts, from_source: bool) {
        let key = pending_write_key(&dest);
        if self.source_copy.as_ref().is_some_and(|(_, _, copy_key)| copy_key == &key) {
            self.source_copy = None;
        }
        if let Some(entry) = self.pending.iter_mut().find(|entry| entry.key == key) {
            entry.dest = dest;
            entry.doc = doc;
            entry.opts = opts;
            entry.from_source = from_source;
        } else {
            self.pending.push(PendingExplicitWrite { key, dest, doc, opts, from_source });
        }
    }

    fn record_save_as(&mut self, doc_id: photocraft_doc::DocId, dest: String, opts: SaveOpts, from_source: bool) {
        if let Some(entry) = self.save_as.iter_mut().find(|(id, _, _, _)| *id == doc_id) {
            entry.1 = dest;
            entry.2 = opts;
            entry.3 |= from_source;
        } else {
            self.save_as.push((doc_id, dest, opts, from_source));
        }
    }

    fn update_plain_save(&mut self, scratch: &mut Session) -> Result<bool> {
        let Some(doc_id) = scratch.active().map(|st| st.doc.id) else {
            return Ok(false);
        };
        let Some((_, dest, opts, from_source)) = self.save_as.iter().find(|(id, _, _, _)| *id == doc_id).cloned() else {
            return Ok(false);
        };
        if let Some(index) = scratch.active_index() {
            scratch.own_mask_overlay(index);
        }
        let st = scratch.active_mut().ok_or(EngineError::NoDocument)?;
        st.saved_revision = st.revision;
        let doc = st.doc.clone();
        self.upsert(dest, doc, opts, from_source);
        Ok(true)
    }

    /// Reverts the active document from its staged Save As snapshot so `file.revert` after a
    /// recorded `file.saveAs` reloads the staged state instead of reading an unwritten or stale
    /// destination on disk.
    fn revert_active(&self, scratch: &mut Session) -> Result<bool> {
        let Some(doc_id) = scratch.active().map(|st| st.doc.id) else {
            return Ok(false);
        };
        let Some((_, dest, _, _)) = self.save_as.iter().find(|(id, _, _, _)| *id == doc_id) else {
            return Ok(false);
        };
        let key = pending_write_key(dest);
        let Some(staged) = self.pending.iter().find(|entry| entry.key == key) else {
            return Ok(false);
        };
        let fresh = (*staged.doc).clone();
        scratch.coalesce_request = None;
        scratch.edit("Revert", |doc, active| {
            let (id, name) = (doc.id, doc.name.clone());
            let first_ids = std::mem::take(&mut doc.first_ids);
            *doc = fresh;
            doc.id = id;
            doc.name = name;
            doc.first_ids = first_ids;
            *active = doc.top_layer();
            Ok(())
        })?;
        if let Some(st) = scratch.active_mut() {
            st.saved_revision = st.revision;
        }
        Ok(true)
    }

    fn refresh_dirty_active(&mut self, scratch: &mut Session) -> Result<()> {
        let Some(doc_id) = scratch.active().map(|st| st.doc.id) else {
            return Ok(());
        };
        let Some((_, dest, opts, from_source)) = self.save_as.iter().find(|(id, _, _, _)| *id == doc_id).cloned() else {
            return Ok(());
        };
        if !scratch.active().is_some_and(|st| st.saved_revision != st.revision) {
            return Ok(());
        }
        if let Some(index) = scratch.active_index() {
            scratch.own_mask_overlay(index);
        }
        let doc = scratch.active().ok_or(EngineError::NoDocument)?.doc.clone();
        self.upsert(dest, doc, opts, from_source);
        Ok(())
    }

    fn has_source_save_as(&self) -> bool {
        self.save_as
            .iter()
            .any(|(_, dest, _, from_source)| *from_source && self.pending.iter().any(|entry| entry.key == pending_write_key(dest) && entry.from_source))
    }

    /// True when a recorded `file.saveACopy` from the source document still holds the final
    /// revision at its pending destination and no plain Save asked to write the default destination.
    fn source_handled_by_copy(&self, scratch: &Session, has_plain_save: bool) -> bool {
        if has_plain_save {
            return false;
        }
        let Some((copy_doc_id, copy_rev, copy_key)) = &self.source_copy else {
            return false;
        };
        if !self.pending.iter().any(|entry| entry.key == *copy_key) {
            return false;
        }
        scratch.active().is_none_or(|st| st.doc.id == *copy_doc_id && st.revision == *copy_rev)
    }

    fn flush(
        self,
        scratch: &mut Session,
        source_path: &str,
        export_notice_sources: bool,
        ctx: &crate::jobs::JobCtx,
        explicit_outputs: &std::cell::RefCell<ExplicitRunOutputs>,
        explicit_claims: &std::cell::RefCell<OutputClaims>,
    ) -> Result<()> {
        for write in &self.pending {
            if super::paths::same_file(&write.dest, source_path) {
                validate_recorded_replaces_self_doc(&write.dest, &write.doc, &write.opts)?;
            }
        }
        for write in self.pending {
            let warnings = save_batch_doc(&write.doc, &write.dest, &write.dest, write.opts, ctx)?;
            record_export_warnings(scratch, &write.dest, export_notice_sources.then_some(source_path), warnings);
            explicit_outputs.borrow_mut().paths.push(write.dest.clone());
            explicit_claims.borrow_mut().record(&write.dest, source_path);
        }
        Ok(())
    }
}

struct BatchRun<'a> {
    raw_ppi: f64,
    format: &'a str,
    save: SaveOpts,
    policy: &'a BatchPolicy,
    input: Option<&'a InputPolicy<'a>>,
    check_duplicates: bool,
    /// The output for the input at an index when it differs from the planned one, asked once
    /// that input has opened; an error fails that input. The index counts only the inputs whose
    /// path is valid UTF-8.
    rename: Option<&'a dyn Fn(usize) -> Result<Option<String>>>,
    /// The name the input at an index takes when it differs from the planned one, unchecked: such
    /// an input is checked against what is already written once it has opened.
    shifted: Option<&'a dyn Fn(usize) -> Result<Option<String>>>,
    /// Override Save As on with an action that holds no Save step: each input plays the action
    /// and closes unwritten, so the run writes no output, claims no output name and lists none
    /// (#23111).
    skip_write: bool,
    /// Explicit destinations written by recorded `file.saveAs` / `file.saveACopy` steps for the
    /// input that just ran (used by Save and Close with Override Save As off, #35956).
    explicit_outputs: Option<&'a std::cell::RefCell<ExplicitRunOutputs>>,
}

type PlannedBatchInput = std::result::Result<(String, String), PathBuf>;

/// Share background progress, interruption and write ordering across native and recorded inputs.
/// Recorded opening and destination policy vary without replacing those lifecycle checks.
fn process_batch_outputs_with(
    config: BatchRun<'_>,
    outputs: Vec<PlannedBatchInput>,
    ctx: &crate::jobs::JobCtx,
    f: &dyn Fn(&mut Session, &str) -> std::result::Result<bool, FileFailure>,
) -> Result<Value> {
    let BatchRun { raw_ppi, format, save, policy, input, check_duplicates, rename, shifted, skip_write, explicit_outputs } = config;
    let mut written = OutputClaims::default();
    let total = outputs.len();
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut stopped = None;
    let mut done = 0;
    let mut interrupted = Vec::new();
    // Inputs with a usable path so far: `rename` and `shifted` index those alone.
    let mut usable = 0;
    for (index, planned) in outputs.iter().enumerate() {
        let display_path;
        let path = match planned {
            Ok((path, _)) => path,
            Err(native) => {
                display_path = format!("{native:?}");
                &display_path
            }
        };
        if ctx.cancelled() {
            break;
        }
        if ctx.batch_take_interrupt() && !ctx.batch_wait_for_decision() {
            ctx.publish_batch_preview(path, None);
            ctx.cancel();
            break;
        }
        ctx.progress(index as f32 / total.max(1) as f32, &format!("{} of {total}: {}", index + 1, file_name(path)));
        if let Some(slot) = explicit_outputs {
            *slot.borrow_mut() = ExplicitRunOutputs::default();
        }
        let (out, result) = match planned {
            Ok((input_path, output)) => {
                let input_index = usable;
                usable += 1;
                // The new name is asked for once the input has opened, so an input that does not
                // open still counts as one (#14875).
                let renamed = std::cell::RefCell::new(None);
                let resolve = || -> Result<Option<String>> {
                    let out = rename.map_or(Ok(None), |rename| rename(input_index))?;
                    renamed.borrow_mut().clone_from(&out);
                    Ok(out)
                };
                let options = ProcessOptions {
                    format: Some(format),
                    written: check_duplicates.then_some(&written),
                    ctx: Some(ctx),
                    input,
                    unique: false,
                    rename: rename.is_some().then_some(&resolve as &dyn Fn() -> Result<Option<String>>),
                    // A name that can't be made is reported once the input has opened.
                    check_before_open: shifted.is_none_or(|shifted| matches!(shifted(input_index), Ok(None))),
                };
                let result = process_one(raw_ppi, input_path, output, save.clone(), options, f);
                (Some(renamed.take().unwrap_or_else(|| output.clone())), result)
            }
            Err(_) => (None, Err(EngineError::Other(format!("batch input path must be valid UTF-8: {path}")).into())),
        };
        // A run whose Override Save As found no Save step writes nothing per file (#23111): its
        // results list no output and claim no output name. When a Save and Close action wrote
        // explicit recorded `file.saveAs` / `file.saveACopy` destinations (#35956), always retain
        // any explicit paths already flushed to disk even if a later write fails, and gate only
        // the default output on success.
        let explicit = explicit_outputs.map(|slot| std::mem::take(&mut *slot.borrow_mut())).unwrap_or_default();
        let mut written_outs: Vec<String> = explicit.paths;
        if result.is_ok()
            && !skip_write
            && !explicit.skip_default_out
            && let Some(out) = out.as_ref()
        {
            written_outs.push(out.clone());
        }
        for out in &written_outs {
            written.record(out, path);
        }
        // An input that failed on its own (not because it was stopped) stays a failure with its
        // reason, even when a cancel or Esc lands while it runs.
        let failure = result.as_ref().err().filter(|error| !matches!(&error.error, EngineError::Cancelled)).map(|error| error.value("file", path));
        if ctx.cancelled() {
            ctx.publish_batch_preview(path, None);
            // A cancel that lands while the result is written still leaves that file written.
            let had_written = !written_outs.is_empty();
            if had_written {
                files.extend(written_outs);
            }
            if let Some(failure) = failure {
                errors.push(failure);
                done = index + 1;
            } else if had_written {
                done = index + 1;
            } else {
                done = index;
            }
            break;
        }
        if ctx.batch_take_interrupt() {
            let continue_next = ctx.batch_wait_for_decision();
            ctx.publish_batch_preview(path, None);
            if !written_outs.is_empty() {
                files.extend(written_outs);
            }
            match failure {
                Some(failure) => {
                    errors.push(failure);
                    done = index + 1;
                }
                None if continue_next => {
                    interrupted.push(path.clone());
                    done = index + 1;
                }
                None => {}
            }
            if continue_next {
                continue;
            }
            ctx.cancel();
            break;
        }
        ctx.batch_after_write();
        ctx.publish_batch_preview(path, None);
        done = index + 1;
        match result {
            Ok(_) => files.extend(written_outs),
            Err(error) => {
                files.extend(written_outs);
                errors.push(error.value("file", path));
                if policy.stop_on_error {
                    // Stop For Errors first asks the desktop over the same pause the Esc
                    // question uses (#13667): Continue leaves the error recorded and processes
                    // the next input. Stop, and a run no desktop can answer, end here with
                    // today's partial result.
                    if ctx.batch_pause_for_error(path, &error.error.to_string()) == Some(true) {
                        continue;
                    }
                    stopped = Some(path.clone());
                    break;
                }
            }
        }
    }
    // No checkpoint follows the last input: a later Esc has nothing to interrupt.
    ctx.batch_close_interrupts();
    let log_failure = error_log_failure(policy.error_log.as_deref(), &errors);
    let cancelled = ctx.cancelled();
    if !cancelled {
        ctx.progress(1.0, "");
    }
    let mut skipped = interrupted;
    skipped.extend(outputs.iter().skip(done).map(|input| match input {
        Ok((path, _)) => path.clone(),
        Err(path) => format!("{path:?}"),
    }));
    let mut result = batch_outcome(files, errors, stopped.map(|at| (at, skipped.clone())), policy.error_log.as_deref().filter(|_| log_failure.is_none()));
    if !skipped.is_empty() {
        result["skipped"] = json!(skipped);
    }
    if cancelled {
        result["cancelled"] = json!(true);
    }
    if let Some(error) = log_failure {
        result["errorLogError"] = json!(error);
    }
    Ok(result)
}

/// The output paths a batch run has written, so a later input whose output name matches an
/// earlier one's (`a.png` and `a.jpg` saved as JPEG, or the same name in two input folders) is
/// reported instead of silently replacing that result (#420, #422). Names are compared ignoring
/// case, because macOS and Windows file systems do, and through symlinked folders, so two
/// spellings of one destination are one claim.
#[derive(Default)]
pub struct OutputClaims(pub(super) std::collections::HashMap<String, String>);

impl OutputClaims {
    fn key(out: &str) -> String {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(identity) = super::paths::destination_identity(std::path::Path::new(out)) {
            return identity.to_string_lossy().to_lowercase();
        }
        out.to_lowercase()
    }
    /// `Err` (naming the earlier input) when `out` was already written in this run.
    pub fn check(&self, out: &str) -> std::result::Result<(), String> {
        match self.0.get(&Self::key(out)) {
            Some(first) => Err(format!("not written: {out} already holds the result of {first} from this run (same output name)")),
            None => Ok(()),
        }
    }
    /// Remember that `input`'s result was written to `out`.
    pub fn record(&mut self, out: &str, input: &str) {
        self.0.insert(Self::key(out), input.to_string());
    }
}

/// A recorded Save, Save As or Save a Copy, which marks the result Batch writes to its destination
/// (Photoshop's "Override Action 'Save As' Commands").
pub(crate) fn batch_save_point(id: &str) -> bool {
    matches!(id, "file.save" | "file.saveAs" | "file.saveACopy")
}

/// Explicit recorded destination of a `file.saveAs` or `file.saveACopy` action step: either a
/// non-empty `path`, or a `folder` and non-empty `extension` resolved against the active
/// document's stem (matching GUI `replay_save` and `file.saveACopy`). Returns `Ok(None)` only
/// when none of `path`, `folder` or `extension` is present, and fails closed on malformed values.
fn recorded_save_destination(st: &crate::DocState, id: &str, params: &Value) -> Result<Option<String>> {
    if !matches!(id, "file.saveAs" | "file.saveACopy") {
        return Ok(None);
    }
    if !step_has_recorded_save_destination(id, params) {
        return Ok(None);
    }
    if let Some(path) = params.get("path").filter(|v| !v.is_null()) {
        let path = path
            .as_str()
            .filter(|p| !p.is_empty())
            .ok_or_else(|| EngineError::BadParams { cmd: id.into(), msg: "`path` must be a non-empty file path string".into() })?;
        return Ok(Some(path.to_string()));
    }
    let folder = params
        .get("folder")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::BadParams { cmd: id.into(), msg: format!("{id} needs a `path`, or a `folder` and an `extension`") })?;
    let ext = params
        .get("extension")
        .and_then(Value::as_str)
        .map(|e| e.trim_start_matches('.'))
        .filter(|e| !e.is_empty())
        .ok_or_else(|| EngineError::BadParams { cmd: id.into(), msg: format!("{id} needs a `path`, or a `folder` and an `extension`") })?;
    let source = st.path.as_deref().or(st.source_filename.as_deref()).unwrap_or(&st.doc.name);
    let stem = Path::new(source).file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty());
    let name = format!("{}.{ext}", stem.as_deref().unwrap_or("Untitled"));
    Ok(Some(if folder.is_empty() { name } else { join(folder, &name) }))
}

/// Whether `step` supplies any explicit destination key for `file.saveAs` / `file.saveACopy`.
fn step_has_recorded_save_destination(id: &str, params: &Value) -> bool {
    matches!(id, "file.saveAs" | "file.saveACopy") && ["path", "folder", "extension"].iter().any(|k| params.get(*k).is_some_and(|v| !v.is_null()))
}

/// `SaveOpts` for replaying an explicit recorded `file.saveAs` or `file.saveACopy` step.
/// `file.saveAs` defaults `tiffLayers` to `true` (matching GUI Save As / `TiffChoice::default`)
/// and sets `document_save = true`; `file.saveACopy` keeps `SaveOpts::from_params`'s defaults.
fn save_opts_for_recorded_step(
    file_handling: &crate::prefs::FileHandling,
    save_color: &crate::color_cmds::ColorState,
    id: &str,
    params: &Value,
) -> Result<SaveOpts> {
    let mut opts = SaveOpts::from_params_with(file_handling, save_color, params, id)?;
    opts.document_save = id != "file.saveACopy";
    if id == "file.saveAs" {
        opts.tiff_layers = match params.get("tiffLayers") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(v)) => *v,
            Some(v) => return Err(EngineError::BadParams { cmd: id.into(), msg: format!("`tiffLayers` must be true or false, got {v}") }),
        };
    } else if let Some(v) = params.get("tiffLayers").filter(|v| !v.is_null())
        && v.as_bool().is_none()
    {
        return Err(EngineError::BadParams { cmd: id.into(), msg: format!("`tiffLayers` must be true or false, got {v}") });
    }
    Ok(opts)
}

fn optional_bool_param(params: &Value, cmd: &str, key: &str, default: bool) -> Result<bool> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(v)) => Ok(*v),
        Some(v) => Err(EngineError::BadParams { cmd: cmd.into(), msg: format!("`{key}` must be true or false, got {v}") }),
    }
}

fn prepare_recorded_save_doc(scratch: &mut Session, id: &str, dest: &str, params: &Value, opts: &SaveOpts) -> Result<Arc<Document>> {
    if let Some(index) = scratch.active_index() {
        scratch.own_mask_overlay(index);
    }
    if id != "file.saveACopy" {
        return Ok(scratch.active().ok_or(EngineError::NoDocument)?.doc.clone());
    }
    let keep_layers = optional_bool_param(params, id, "layers", true)?;
    let alpha_channels = optional_bool_param(params, id, "alphaChannels", true)?;
    if keep_layers && alpha_channels {
        return Ok(scratch.active().ok_or(EngineError::NoDocument)?.doc.clone());
    }
    let mut doc = (*scratch.active().ok_or(EngineError::NoDocument)?.doc).clone();
    if !keep_layers {
        super::save::flatten_copy(&mut doc)?;
    }
    if !alpha_channels {
        photocraft_io::tiff_layers::drop_alpha_channels_for_copy(&mut doc, dest, opts.tiff_layers);
    }
    Ok(Arc::new(doc))
}

struct RecordedDestContext<'a> {
    policy: &'a BatchPolicy,
    file_handling: &'a crate::prefs::FileHandling,
    save_color: &'a crate::color_cmds::ColorState,
    source_path: &'a str,
    source_writable: bool,
    read_only_source: bool,
    check_duplicates: bool,
    #[cfg(not(target_arch = "wasm32"))]
    inputs: &'a [BatchInput],
    #[cfg(not(target_arch = "wasm32"))]
    sources: &'a std::cell::OnceCell<std::collections::HashSet<PathBuf>>,
    explicit_claims: &'a std::cell::RefCell<OutputClaims>,
    planned_explicit: &'a std::cell::RefCell<Vec<String>>,
}

fn source_format_is_writable(out: &str, encode_format: &str) -> bool {
    extension(out).is_some_and(|ext| {
        ext == encode_format
            && (matches!(ext.as_str(), "psd" | "psb" | "pcraft" | "ora")
                || photocraft_formats::from_extension(&ext).is_some_and(|format| format.capabilities().write == photocraft_formats::Availability::Available))
    })
}

fn validate_recorded_replaces_self_doc(dest: &str, doc: &Document, opts: &SaveOpts) -> Result<()> {
    let tiff = extension(dest).and_then(|ext| photocraft_formats::from_extension(&ext)) == Some(photocraft_formats::Format::Tiff);
    if tiff {
        if !matches!(doc.pixel_format().mode, photocraft_color::ColorMode::Rgb | photocraft_color::ColorMode::Grayscale | photocraft_color::ColorMode::Cmyk)
            || doc.mode == photocraft_color::ColorMode::Multichannel
        {
            return Err(EngineError::Other("Save and Close cannot preserve this TIFF color mode".into()));
        }
        if !opts.tiff_layers && super::save::tiff_would_write_layers(doc) {
            return Err(EngineError::Other("Save and Close would flatten TIFF layer data; keep tiffLayers enabled".into()));
        }
    }
    Ok(())
}

fn validate_recorded_replaces_self(id: &str, dest: &str, params: &Value, from_source: bool, source_writable: bool, read_only: bool) -> Result<()> {
    if !source_writable {
        return Err(EngineError::Other(format!("Save and Close needs Save As for this source format: {dest}")));
    }
    if !from_source {
        return Err(EngineError::Other("Save and Close needs the original source document or its recorded Save snapshot".into()));
    }
    if id == "file.saveACopy" && params.get("overwrite").and_then(Value::as_bool) != Some(true) {
        return Err(EngineError::BadParams {
            cmd: id.into(),
            msg: "`path` is the document's own file, so the copy would replace it: choose another path, or pass \"overwrite\": true".into(),
        });
    }
    if read_only {
        return Err(EngineError::Other(format!("Save and Close cannot replace this source; save it to a separate output folder: {dest}")));
    }
    preserve_source(dest)?;
    Ok(())
}

fn check_copy_overwrite_consent(scratch: &Session, id: &str, dest: &str, params: &Value) -> Result<()> {
    if id != "file.saveACopy" || params.get("overwrite").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    let replaces_own = scratch
        .active()
        .and_then(|st| st.path.as_deref())
        .is_some_and(|own| super::paths::same_file(dest, own) || pending_write_key(dest) == pending_write_key(own));
    if replaces_own {
        return Err(EngineError::BadParams {
            cmd: id.into(),
            msg: "`path` is the document's own file, so the copy would replace it: choose another path, or pass \"overwrite\": true".into(),
        });
    }
    Ok(())
}

fn stage_recorded_save(
    scratch: &mut Session,
    id: &str,
    params: &Value,
    from_source: bool,
    tracker: &mut ExplicitSaveTracker,
    dest_ctx: &RecordedDestContext<'_>,
) -> Result<bool> {
    let dest = {
        let st = scratch.active().ok_or(EngineError::NoDocument)?;
        recorded_save_destination(st, id, params)?
    };
    let Some(dest) = dest else {
        return Ok(false);
    };
    dest_ctx.planned_explicit.borrow_mut().push(dest.clone());
    validate_error_log(dest_ctx.policy, std::iter::empty::<&Path>(), [dest.as_str()])?;
    let replaces_self = super::paths::same_file(&dest, dest_ctx.source_path);
    #[cfg(not(target_arch = "wasm32"))]
    if !replaces_self {
        let identity = super::paths::destination_identity(Path::new(&dest))
            .ok_or_else(|| EngineError::Other(format!("recorded Save destination path cannot be resolved safely: {dest}")))?;
        if dest_ctx.sources.get_or_init(|| batch_naming::input_identities(dest_ctx.inputs)).contains(&identity) {
            return Err(EngineError::Other(format!("recorded Save destination would replace another input file: {dest}")));
        }
    }
    let mut opts = save_opts_for_recorded_step(dest_ctx.file_handling, dest_ctx.save_color, id, params)?;
    if replaces_self {
        opts.preserve_alpha = true;
        opts.keep_merged_image = super::save::maximize_compatibility_param(params, id)?.is_none();
    }
    check_copy_overwrite_consent(scratch, id, &dest, params)?;
    if replaces_self {
        let read_only = dest_ctx.read_only_source || scratch.batch_open.as_ref().is_some_and(|binding| binding.read_only);
        validate_recorded_replaces_self(id, &dest, params, from_source, dest_ctx.source_writable, read_only)?;
    }
    if dest_ctx.check_duplicates && !tracker.contains_key(&dest) {
        dest_ctx.explicit_claims.borrow().check(&dest).map_err(EngineError::Other)?;
    }
    let doc = prepare_recorded_save_doc(scratch, id, &dest, params, &opts)?;
    if replaces_self {
        validate_recorded_replaces_self_doc(&dest, &doc, &opts)?;
    }
    tracker.upsert(dest.clone(), doc, opts.clone(), from_source);
    if id == "file.saveAs" {
        let st = scratch.active_mut().ok_or(EngineError::NoDocument)?;
        st.saved_revision = st.revision;
        st.path = Some(dest.clone());
        let doc_id = st.doc.id;
        tracker.record_save_as(doc_id, dest, opts, from_source);
    } else if from_source {
        let copy_key = pending_write_key(&dest);
        tracker.source_copy = scratch.active().map(|st| (st.doc.id, st.revision, copy_key));
    }
    Ok(true)
}

/// Whether Batch and droplets keep a recorded step: save points mark the result, while other
/// shell-only saves and view steps (zoom, fit) don't change the output (#2752).
pub(crate) fn batch_keeps_step(id: &str) -> bool {
    (batch_save_point(id) || !crate::actions_cmds::shell_save_command(id)) && !crate::actions_cmds::shell_view_command(id)
}

/// Refuses a batch or droplet nested past [`MAX_BATCH_DEPTH`](crate::actions_cmds::MAX_BATCH_DEPTH),
/// before it reads or decodes anything: each level keeps its parent's scratch document open.
pub(crate) fn check_batch_depth(s: &Session, cmd: &str) -> Result<()> {
    if s.recording.batch_depth >= crate::actions_cmds::MAX_BATCH_DEPTH {
        return Err(EngineError::BatchLimit(format!(
            "invalid parameters for `{cmd}`: batches and droplets are nested more than {} deep",
            crate::actions_cmds::MAX_BATCH_DEPTH
        )));
    }
    Ok(())
}

pub(crate) fn batch_action(list: &[crate::actions_cmds::Action], p: &Value) -> Result<usize> {
    const CMD: &str = "file.automate.batch";
    crate::actions_cmds::refuse_deleted(p, "action", CMD)?;
    if let Some(set) = p.get("set").filter(|v| !v.is_null()) {
        let set = set.as_str().ok_or_else(|| EngineError::BadParams { cmd: CMD.into(), msg: "set must be a string".into() })?;
        let name =
            p.get("action").and_then(Value::as_str).ok_or_else(|| EngineError::BadParams { cmd: CMD.into(), msg: "a set needs a named action".into() })?;
        return list
            .iter()
            .position(|a| a.name == name && a.set.as_deref() == Some(set))
            .ok_or_else(|| EngineError::BadParams { cmd: CMD.into(), msg: format!("no action named `{name}` in set `{set}`") });
    }
    crate::actions_cmds::resolve(list, p, CMD)
}

/// Apply the selected file-error policy while retaining per-file results for direct callers.
/// Resolve explicit or named steps, then run folder work on scratch documents or edit live tabs.
/// Named actions carry their recursion context and both routes normalize recorded parameters.
pub(super) fn batch(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.automate.batch";
    let crate::automate_cmds::DropletBatchContext { export_notice_sources, override_save_as: droplet_override_save_as } =
        crate::automate_cmds::take_droplet_batch_context(s);
    check_batch_depth(s, cmd)?;
    let quiet_raw = match p.get("suppressOpenOptions") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        _ => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "suppressOpenOptions must be a boolean".into() }),
    };
    let quiet_profiles = match p.get("suppressWarnings") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        _ => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "suppressWarnings must be a boolean".into() }),
    };
    let override_open = match p.get("overrideOpen") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        _ => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "overrideOpen must be a boolean".into() }),
    };
    // Save and Close destination adapted from #10026 (@edaldridgePersonal, b96be5300cfa).
    let save_and_close = match p.get("destination") {
        None | Some(Value::Null) => false,
        Some(Value::String(value)) if value == "folder" => false,
        Some(Value::String(value)) if value == "saveAndClose" => true,
        _ => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "destination must be folder or saveAndClose".into() }),
    };
    let save_close_tiff_layers = if save_and_close {
        match p.get("tiffLayers") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(value)) => *value,
            _ => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "tiffLayers must be a boolean".into() }),
        }
    } else {
        false
    };
    if save_and_close {
        if p.get("output").is_some_and(|v| !v.is_null()) {
            return Err(EngineError::BadParams { cmd: cmd.into(), msg: "Save and Close writes each source; omit output".into() });
        }
        if p.get("format").is_some_and(|v| !v.is_null() && v.as_str() != Some("same")) {
            return Err(EngineError::BadParams { cmd: cmd.into(), msg: "Save and Close requires the source format (same)".into() });
        }
    }
    let include_non_images = match p.get("includeNonImages") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        _ => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "includeNonImages must be a boolean".into() }),
    };
    let policy = BatchPolicy::parse(p, cmd)?;
    let source = match p.get("source") {
        None | Some(Value::Null) => "folder",
        Some(Value::String(value)) if matches!(value.as_str(), "folder" | "open") => value.as_str(),
        _ => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "source must be folder or open".into() }),
    };
    if source == "open" && (save_and_close || override_open || quiet_raw || quiet_profiles || include_non_images) {
        return Err(EngineError::BadParams { cmd: cmd.into(), msg: "recorded folder-opening and Save and Close options require a folder source".into() });
    }
    // Steps that call another action play it from the caller's actions; the playback stack comes
    // along so an action that batches itself is caught as a recursive call.
    let called = match p.get("calledActions") {
        None | Some(Value::Null) => s.actions().called.clone(),
        // A droplet brings the actions it calls (#2794) and plays from those alone.
        Some(v) => {
            let actions: Vec<crate::actions_cmds::Action> =
                serde_json::from_value(v.clone()).map_err(|e| EngineError::BadParams { cmd: cmd.into(), msg: format!("\"calledActions\": {e}") })?;
            if actions.len() > 4096 {
                return Err(EngineError::BadParams { cmd: cmd.into(), msg: "\"calledActions\" holds more than 4096 actions".into() });
            }
            // In the droplet's order, so its calls by index keep their targets: a captured set can
            // hold two actions of one name, which `push` would refuse and `from_file` renames.
            Some(crate::actions_cmds::ActionList::from_file(crate::actions_cmds::ActionsFile::new(actions, Vec::new())))
        }
    };
    let mut called_name = None;
    // A named action automation wrote keeps automation's gate here as when it plays (#11578).
    let mut kept = None;
    let mut steps = if let Some(st) = p.get("steps") {
        parse_steps(st)?
    } else if let Some(act) = p.get("action").filter(|v| v.is_array()) {
        parse_steps(act)?
    } else {
        // The caller selects the source; calledActions supplies only its internal namespace.
        let index = batch_action(s.actions().playable().actions(), p)?;
        let (_, action, _) = crate::actions_cmds::playback_plan(s, &json!({"action": index}))?;
        called_name = Some(crate::actions_record::PlaybackFrame::of(index, &action));
        kept = crate::actions_cmds::kept_gate(s, &action);
        let mut steps: Vec<_> = action.enabled_steps().map(|(_, step)| (step.command.clone(), step.params.clone())).collect();
        if p.get("calledActions").is_some_and(|value| !value.is_null()) {
            crate::actions_cmds::restore_embedded_indices(&mut steps);
        }
        steps
    };
    let action_name = s
        .action_history
        .as_ref()
        .map(|group| group.name.clone())
        .or_else(|| s.recording.playback_stack.first().map(|frame| frame.name.clone()))
        .or_else(|| called_name.as_ref().map(|frame| frame.name.clone()))
        .or_else(|| p.get("action").and_then(Value::as_str).map(str::to_string))
        .or_else(|| p.get("action").and_then(|action| action.get("name")).and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| "Batch".into());
    // Preserve the current Save snapshots and view-step policy while adding named actions.
    steps.retain(|(id, _)| batch_keeps_step(id) && id != "file.export.quickExport");
    let mut override_save = false;
    if let Some(value) = p.get("overrideSaveAs").filter(|v| !v.is_null()) {
        override_save = value.as_bool().ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: "overrideSaveAs must be a boolean".into() })?;
        let has_save = steps.iter().any(|(id, _)| batch_save_point(id));
        if save_and_close && override_save {
            return Err(EngineError::BadParams { cmd: cmd.into(), msg: "Save and Close does not represent Override Save As".into() });
        }
        // Override on with no Save step: a folder Batch plays the action on every file and saves
        // nothing (#23111). Opened Files keeps refusing it: the reference measurement covers the
        // folder source only.
        let folder_saves_nothing = override_save && !has_save && source == "folder";
        if !save_and_close && override_save != has_save && !folder_saves_nothing {
            return Err(EngineError::BadParams {
                cmd: cmd.into(),
                msg: if override_save {
                    "this recorded Batch requires a Save step in its action".into()
                } else {
                    "Batch cannot follow action Save destinations without Override Save As".into()
                },
            });
        }
    }
    // The folder run's per-file close: Override Save As on with an action that holds no Save step
    // plays the action and writes nothing (#23111).
    let override_saves_nothing = override_save && source == "folder" && !steps.iter().any(|(id, _)| batch_save_point(id));
    let follow_recorded_saves = save_and_close && !override_save && !droplet_override_save_as;
    if let Some((id, _)) = steps.iter().find(|(id, _)| !batch_save_point(id) && crate::commands::find(id).is_none()) {
        return Err(EngineError::BadParams { cmd: cmd.into(), msg: format!("unknown command `{id}` in the action") });
    }
    let output = if save_and_close || source == "open" {
        match p.get("output") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(path)) => path.clone(),
            Some(_) => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "output must be a folder path".into() }),
        }
    } else {
        str_param(p, "output", cmd)?.to_string()
    };
    let BatchFolderInputs { files: inputs, unrepresentable } =
        if source == "folder" { batch_folder_inputs(p, cmd, &output, include_non_images)? } else { BatchFolderInputs::default() };
    if save_and_close
        && inputs.iter().any(|input| s.documents().iter().any(|doc| doc.path.as_deref().is_some_and(|path| super::paths::same_file(&input.path, path))))
    {
        return Err(EngineError::BadParams { cmd: cmd.into(), msg: "Save and Close cannot overwrite a source already open in this session".into() });
    }
    let check_folder_format = include_non_images && p.get("input").or_else(|| p.get("files")).is_some_and(Value::is_string);
    let format = p.get("format").and_then(Value::as_str).unwrap_or("same").to_string();
    // A batch inside a played action charges its inputs × steps (at least one each: an input is read,
    // decoded and saved even with no steps) to the playback tree it is in and
    // hands the count on, so nested batches cannot multiply past the limit. A top-level named
    // action starts fresh; standalone explicit steps retain their existing behavior. A batch nested
    // in another batch (a droplet a droplet runs) is charged the same way, so the levels share one budget.
    let named = called_name.is_some();
    let nested = s.recording.playing > 0 || s.recording.batch_depth > 0;
    let mut playback_steps = 0;
    if nested || named {
        let spent = if nested { s.recording.playback_steps } else { 0 };
        playback_steps = spent.saturating_add((steps.len().max(1) as u64).saturating_mul(if source == "open" {
            s.documents().len()
        } else {
            inputs.len() + unrepresentable.len()
        } as u64));
        if playback_steps > crate::actions_cmds::MAX_PLAYBACK_STEPS {
            return Err(EngineError::BatchLimit(format!("invalid parameters for `{cmd}`: this batch would exceed the action playback step limit")));
        }
        if nested {
            s.recording.playback_steps = playback_steps;
        }
    }
    let mut playback_stack = s.recording.playback_stack.clone();
    playback_stack.extend(called_name);
    let actions = crate::actions_cmds::ActionState { list: s.actions().list.clone(), called, ..Default::default() };
    let run = crate::ActionRecording {
        playing: if named { s.recording.playing.saturating_add(1) } else { s.recording.playing },
        playback_stack,
        playback_steps,
        script_depth: s.recording.script_depth,
        script_steps: s.recording.script_steps,
        budget_shared: nested,
        batch_depth: s.recording.batch_depth.saturating_add(1),
        ..Default::default()
    };
    if source == "open" {
        let save = SaveOpts::from_params(s, p, cmd)?;
        let questions = std::mem::take(&mut s.jobs.batch_failure_questions)
            && policy.stop_on_error
            && !nested
            && s.recording.script_depth == 0
            && s.authorize.is_none()
            && s.action_history.is_none();
        if questions && s.jobs.opened_batch.is_some() {
            return Err(EngineError::Other("an Opened Files batch is already waiting for an answer".into()));
        }
        let batch = OpenedBatch::new(s, p, &output, &format, &policy, save)?;
        let started = OpenedBatchRun {
            batch,
            steps,
            action_name,
            playback: run,
            called: actions.called,
            named,
            history: None,
            document_path: crate::doc_path::current(),
            kept,
        };
        let owns_history = started.begin(s)?;
        let progress = started.drive(s, questions, owns_history);
        return Ok(s.keep_opened_batch(progress));
    }
    let check_duplicates = recorded_output_guard(p);
    // A folder input the opener will refuse fails before its action starts, so it takes no serial.
    let counts = |input: &BatchInput| {
        #[cfg(not(target_arch = "wasm32"))]
        if check_folder_format && !super::paths::openable_name(&input.path) {
            return false;
        }
        let _ = (input, check_folder_format);
        true
    };
    let naming = if save_and_close { None } else { batch_naming::naming(&output, &format, p)? };
    let names = naming.as_ref().map(|naming| naming.plan(&inputs, &counts)).transpose()?;
    // The serial index each input takes when every input opens.
    let mut next = 0;
    let serials: Vec<Option<usize>> = inputs
        .iter()
        .map(|input| {
            counts(input).then(|| {
                next += 1;
                next - 1
            })
        })
        .collect();
    let mut save = SaveOpts::from_params(s, p, cmd)?;
    if save_and_close {
        save.tiff_layers = save_close_tiff_layers;
        save.preserve_alpha = true;
        save.keep_merged_image = super::save::maximize_compatibility_param(p, cmd)?.is_none();
        save.document_save = true;
    }
    // Scratch sessions answer to the caller's gate, or to the kept gate of an action automation
    // wrote: a gate can only be added here, never removed.
    let authorize = s.authorize.or(kept);
    // Scratch sessions know automation's gate too, so an action the steps play (`actions.play`)
    // that automation wrote keeps it there as in this session (#11578).
    let automation_gate = s.automation_gate;
    // The hook carries the caller's interface language: the job runs on a worker thread.
    let package_folder_name = s.package_folder_name.clone();
    let raw_ppi = raw_open_resolution(s);
    let action_prefs = s.prefs().actions.clone();
    // An empty recorded Content-Aware Fill step plays with the remembered workspace settings.
    let caf_workspace = s.prefs().dialogs.get(crate::atn_cmds::CAF_WORKSPACE_PREFS).cloned();
    let prefs = s.prefs.clone();
    let file_handling = s.prefs().file_handling.clone();
    let color_settings = s.color().settings.clone();
    let raw_settings = s.batch_raw_open.as_ref().unwrap_or(&s.prefs().raw_defaults).clone();
    let script_count = s.recording.script_steps;
    let outputs: Vec<(String, String)> = if save_and_close {
        inputs.iter().map(|input| (input.path.clone(), input.path.clone())).collect()
    } else {
        match names {
            Some(names) => inputs.iter().map(|input| input.path.clone()).zip(names).collect(),
            None => inputs
                .iter()
                .map(|input| {
                    let ext = if format == "same" { same_format(&input.path) } else { format.trim_start_matches('.').to_ascii_lowercase() };
                    (input.path.clone(), join(&output, &format!("{}.{ext}", stem(&input.path))))
                })
                .collect(),
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    validate_written_outputs(&outputs, &|index| inputs.get(index).is_none_or(counts), unrepresentable.iter().map(|(_, path)| path.as_path()))?;
    // Every native source is protected, but a refused input has no result path. A refused input's
    // name is never written, so the log may take it.
    let sources = outputs.iter().map(|(path, _)| Path::new(path)).chain(unrepresentable.iter().map(|(_, path)| path.as_path()));
    // The same plan is reported in `plannedOutputs`: the names belong to the run whether or not the
    // entry wrote them, and a droplet guards its own log with them (#13713 review).
    let planned_outputs: Vec<String> = outputs.iter().zip(&inputs).filter(|(_, input)| counts(input)).map(|((_, out), _)| out.clone()).collect();
    validate_error_log(&policy, sources, planned_outputs.iter().map(Path::new))?;

    let mut planned = Vec::with_capacity(outputs.len() + unrepresentable.len());
    let mut ready = outputs.into_iter().map(Ok);
    for (index, path) in unrepresentable {
        let preceding = index - planned.len();
        planned.extend(ready.by_ref().take(preceding));
        planned.push(Err(path));
    }
    planned.extend(ready);
    let was_playing = nested;
    #[cfg(test)]
    let history_observer = s.batch_history_observer;
    crate::jobs::run(
        s,
        "Batch",
        false,
        move |ctx| {
            let carried = std::cell::Cell::new(playback_steps);
            let script_steps = std::cell::Cell::new(script_count);
            let notices = std::cell::RefCell::new(Vec::new());
            // Whether this input's source opened read-only; Save and Close must not replace it.
            let read_only_source = std::cell::Cell::new(false);
            // Whether this input's bytes were read, so a failure after it is in its data.
            let bytes_read = std::cell::Cell::new(false);
            let prepare = |scratch: &mut Session, path: &str| -> Result<()> {
                read_only_source.set(false);
                bytes_read.set(false);
                #[cfg(not(target_arch = "wasm32"))]
                if check_folder_format && !super::paths::openable_name(path) {
                    return Err(EngineError::Other(format!("unsupported Batch folder input: {path}")));
                }
                #[cfg(target_arch = "wasm32")]
                let _ = check_folder_format;
                if quiet_profiles || quiet_raw {
                    scratch.prefs = prefs.clone();
                    // Batch opens its inputs upright whichever of its options are on (#25913).
                    scratch.prefs.edit(|p| p.file_handling.ignore_rotation_metadata = false);
                    scratch.color_mut().settings = color_settings.clone();
                    if quiet_profiles {
                        scratch.color_mut().settings.ask_on_mismatch = false;
                        scratch.color_mut().settings.ask_on_missing = false;
                    }
                    scratch.authorize = authorize;
                    if quiet_raw {
                        scratch.batch_raw_open = Some(raw_settings.clone());
                    }
                    scratch.batch_open_notices = Some(Vec::new());
                }
                if override_open {
                    scratch.batch_open = Some(crate::state::BatchOpen { path: path.to_string(), sources: Vec::new(), raw_ppi, read_only: false });
                } else {
                    let bytes = read_file(path)?;
                    bytes_read.set(true);
                    if quiet_profiles || quiet_raw {
                        super::open::open_bytes_as(scratch, &file_name(path), &bytes, None, Some(path.to_string()))?;
                        read_only_source.set(scratch.active().is_some_and(|state| state.source_read_only));
                    } else {
                        let (doc, read_only) = super::open::import_source_at_raw_ppi(raw_ppi, &file_name(path), &bytes)?;
                        read_only_source.set(read_only);
                        scratch.add_document(doc, Some(path.to_string()));
                    }
                }
                Ok(())
            };
            // An input whose data does not open (corrupt or truncated) fails before its action
            // starts, so it gives its serial number and letter to the next input (#14875). A
            // missing or unreadable input keeps its number; one refused by its name took none.
            let failed_opens = std::cell::Cell::new(0usize);
            let open = |scratch: &mut Session, path: &str| -> Result<()> {
                let result = prepare(scratch, path);
                if result.is_err() && bytes_read.get() {
                    failed_opens.set(failed_opens.get() + 1);
                }
                result
            };
            #[cfg(not(target_arch = "wasm32"))]
            let sources = std::cell::OnceCell::new();
            // The name the input at `index` takes after the inputs that failed to open so far, when it moved.
            let shifted = |index: usize| -> Result<Option<String>> {
                let failed = failed_opens.get();
                let (Some(naming), Some(Some(serial)), Some(input)) = (&naming, serials.get(index), inputs.get(index)) else { return Ok(None) };
                if failed == 0 {
                    return Ok(None);
                }
                naming.name(input, serial.saturating_sub(failed), true).map(Some)
            };
            let rename = |index: usize| -> Result<Option<String>> {
                let Some(out) = shifted(index)? else { return Ok(None) };
                // The planned names were checked against the inputs and the error log; check the new one too.
                #[cfg(not(target_arch = "wasm32"))]
                batch_naming::check_replaces_no_input(sources.get_or_init(|| batch_naming::input_identities(&inputs)), &out)?;
                validate_error_log(&policy, std::iter::empty::<&Path>(), [out.clone()])?;
                Ok(Some(out))
            };
            let input = InputPolicy { prepare: &open, notices: &notices, export_notice_sources };
            let explicit_outputs = std::cell::RefCell::new(ExplicitRunOutputs::default());
            let explicit_claims = std::cell::RefCell::new(OutputClaims::default());
            let planned_explicit = std::cell::RefCell::new(Vec::<String>::new());
            let mut save_color = crate::color_cmds::ColorState::default();
            save_color.settings = color_settings.clone();
            let has_explicit_save_dest = follow_recorded_saves && steps.iter().any(|(id, p)| step_has_recorded_save_destination(id, p));
            let run = |scratch: &mut Session, out: &str| -> std::result::Result<bool, FileFailure> {
                let _auth = crate::jobs::render_authorization_scope(authorize);
                let source_id = scratch.active().map(|state| state.doc.id);
                let source_path = scratch
                    .batch_open
                    .as_ref()
                    .map(|binding| binding.path.clone())
                    .or_else(|| scratch.active().and_then(|state| state.path.clone()))
                    .unwrap_or_default();
                let encode_format = if format == "same" { same_format(&source_path) } else { format.trim_start_matches('.').to_ascii_lowercase() };
                // Save and Close writes over the source, so its bytes must be the source's own
                // format: a source PhotoCraft reads but saves as PSD (Cineon, whose extension has
                // a writer elsewhere) would otherwise get PSD bytes under its own name.
                let source_writable = !save_and_close || source_format_is_writable(out, &encode_format);
                let check_source_writable = || -> Result<()> {
                    if !source_writable {
                        return Err(EngineError::Other(format!("Save and Close needs Save As for this source format: {out}")));
                    }
                    Ok(())
                };
                if !has_explicit_save_dest {
                    check_source_writable()?;
                }
                // An Override Open action that ran no Open step did not process this input.
                let check_opened = |scratch: &Session| -> Result<()> {
                    if scratch.batch_open.as_ref().is_some_and(|binding| binding.sources.is_empty()) {
                        return Err(EngineError::Other("Override Open requires an executed Open step for this input".into()));
                    }
                    Ok(())
                };
                let is_from_source = |scratch: &Session, doc_id: photocraft_doc::DocId| {
                    scratch.batch_open.as_ref().map_or(source_id == Some(doc_id), |binding| binding.sources.contains(&doc_id))
                };
                // Check the actual result, including a saved snapshot after Close, before either write path.
                let validate_result = |scratch: &Session, doc: &Document| -> Result<()> {
                    check_opened(scratch)?;
                    if !save_and_close {
                        return Ok(());
                    }
                    check_source_writable()?;
                    if !is_from_source(scratch, doc.id) {
                        return Err(EngineError::Other("Save and Close needs the original source document or its recorded Save snapshot".into()));
                    }
                    // As File > Save does, never replace a source opened read-only (an Affinity,
                    // Krita, XCF or PDN file, even one named `.png`) with a flat encoding.
                    if read_only_source.get() || scratch.batch_open.as_ref().is_some_and(|binding| binding.read_only) {
                        return Err(EngineError::Other(format!("Save and Close cannot replace this source; save it to a separate output folder: {out}")));
                    }
                    // All recorded Opens passed their gates before inspecting the original source,
                    // including when this result is a saved snapshot whose document has been closed.
                    preserve_source(out)?;
                    validate_recorded_replaces_self_doc(out, doc, &save)?;
                    Ok(())
                };
                scratch.authorize = authorize;
                scratch.automation_gate = automation_gate;
                scratch.package_folder_name = package_folder_name.clone();
                *scratch.actions_mut() = actions.clone();
                scratch.recording = run.clone();
                scratch.recording.playback_steps = carried.get();
                scratch.recording.script_steps = script_steps.get();
                scratch.prefs.edit(|prefs| {
                    prefs.actions = action_prefs.clone();
                    // Recorded commands can open another RAW with the caller's resolution.
                    prefs.raw_defaults.resolution = raw_settings.resolution;
                    prefs.raw_defaults.resolution_unit = raw_settings.resolution_unit;
                    // Only this entry: the scratch session keeps every other remembered dialog value at its default.
                    if let Some(workspace) = &caf_workspace {
                        prefs.dialogs.insert(crate::atn_cmds::CAF_WORKSPACE_PREFS.into(), workspace.clone());
                    }
                });
                let owns_history = scratch.action_history.is_none() && scratch.prefs().actions.create_single_history_state;
                if owns_history {
                    crate::actions_cmds::begin_document_history(scratch, &action_name);
                }
                let dest_ctx = RecordedDestContext {
                    policy: &policy,
                    file_handling: &file_handling,
                    save_color: &save_color,
                    source_path: &source_path,
                    source_writable,
                    read_only_source: read_only_source.get(),
                    check_duplicates,
                    #[cfg(not(target_arch = "wasm32"))]
                    inputs: &inputs,
                    #[cfg(not(target_arch = "wasm32"))]
                    sources: &sources,
                    explicit_claims: &explicit_claims,
                    planned_explicit: &planned_explicit,
                };
                let result = (|| -> std::result::Result<bool, FileFailure> {
                    let mut saved: Option<Arc<Document>> = None;
                    let mut tracker = ExplicitSaveTracker::default();
                    for (id, params) in &steps {
                        ctx.check()?;
                        if ctx.batch_interrupt_requested() {
                            return Err(EngineError::Cancelled.into());
                        }
                        // A recorded Save is a step too: Batch writes the output for it.
                        charge_script_step(scratch)?;
                        if batch_save_point(id) {
                            // The scratch session never executes a save point, so the gate would not see it.
                            if let Some(gate) = scratch.authorize {
                                gate(id, params)?;
                            }
                            if follow_recorded_saves {
                                let plain_save = id == "file.save" || (id == "file.saveAs" && !step_has_recorded_save_destination(id, params));
                                if plain_save && tracker.update_plain_save(scratch)? {
                                    continue;
                                }
                                let from_source = scratch.active().is_some_and(|st| is_from_source(scratch, st.doc.id));
                                if stage_recorded_save(scratch, id, params, from_source, &mut tracker, &dest_ctx)? {
                                    check_opened(scratch)?;
                                    continue;
                                }
                            }
                            let st = scratch.active_mut().ok_or(EngineError::NoDocument)?;
                            saved = Some(st.doc.clone());
                            // Batch performs the action's Save / Save As (to its destination), so the
                            // document is saved there as far as the steps after it see: a Close recorded
                            // without a save policy (`"save":"ask"`) then closes it. A Save a Copy leaves
                            // the document as changed as it was.
                            if id != "file.saveACopy" {
                                st.saved_revision = st.revision;
                            }
                            continue;
                        }
                        if follow_recorded_saves && id == "file.revert" {
                            if let Some(gate) = scratch.authorize {
                                gate(id, params)?;
                            }
                            if tracker.revert_active(scratch)? {
                                ctx.publish_batch_preview(&source_path, scratch.active().map(|state| state.doc.clone()));
                                continue;
                            }
                        }
                        let params = crate::actions_cmds::playback_params(scratch, id, params)?;
                        let r = scratch.execute(id, params)?;
                        // A nested batch, droplet or played action that hit the nesting or shared playback
                        // limit fails this input too, instead of saving it unprocessed.
                        if let Some(limit) = crate::actions_cmds::limit_stop(&r) {
                            // The child result stays, so the files it wrote before the stop are reported.
                            return Err(FileFailure { error: EngineError::BatchLimit(limit), result: Some(r) });
                        }
                        ctx.publish_batch_preview(&source_path, scratch.active().map(|state| state.doc.clone()));
                        // A failed step inside a called action makes this file an error, not a saved result.
                        if let Some(error) = crate::actions_cmds::nested_failure(id, &r) {
                            return Err(FileFailure { error: EngineError::Other(error), result: Some(r) });
                        }
                    }
                    tracker.refresh_dirty_active(scratch)?;
                    let source_handled_by_copy = tracker.source_handled_by_copy(scratch, saved.is_some());
                    if tracker.has_source_save_as() || source_handled_by_copy {
                        check_opened(scratch)?;
                        let prior_save = saved.filter(|_| !tracker.pending_targets(out));
                        if let Some(doc) = &prior_save {
                            validate_result(scratch, doc)?;
                        }
                        tracker.flush(scratch, &source_path, export_notice_sources, ctx, &explicit_outputs, &explicit_claims)?;
                        if let Some(doc) = prior_save {
                            let warnings = save_batch_doc(&doc, out, &encode_format, save.clone(), ctx)?;
                            record_export_warnings(scratch, out, export_notice_sources.then_some(source_path.as_str()), warnings);
                        } else {
                            explicit_outputs.borrow_mut().skip_default_out = true;
                        }
                        return Ok(true);
                    }
                    // While the saved document is still open the steps after the save reach the result too
                    // (#3058), so it is saved after the action as usual. Closed after its save, or with another
                    // document left active, it is written as the save found it.
                    match saved {
                        Some(doc) if scratch.active().is_none_or(|d| d.doc.id != doc.id) => {
                            validate_result(scratch, &doc)?;
                            tracker.flush(scratch, &source_path, export_notice_sources, ctx, &explicit_outputs, &explicit_claims)?;
                            let warnings = save_batch_doc(&doc, out, &encode_format, save.clone(), ctx)?;
                            record_export_warnings(scratch, out, export_notice_sources.then_some(source_path.as_str()), warnings);
                            Ok(true)
                        }
                        _ => {
                            // Override Save As is on and the action holds no Save step: the
                            // action played and any open document closes unwritten with the scratch
                            // session, so nothing reaches the output (#23111). No document need
                            // still be open, as the action may end with Close. `true` keeps
                            // process_one from writing the document; the run's skip_write flag
                            // keeps the result from listing an output nobody wrote.
                            if override_saves_nothing {
                                check_opened(scratch)?;
                            } else {
                                validate_result(scratch, &scratch.active().ok_or(EngineError::NoDocument)?.doc)?;
                            }
                            tracker.flush(scratch, &source_path, export_notice_sources, ctx, &explicit_outputs, &explicit_claims)?;
                            Ok(override_saves_nothing)
                        }
                    }
                })();
                if owns_history {
                    crate::actions_cmds::finish_document_history(scratch);
                }
                #[cfg(test)]
                if let Some(observe) = history_observer {
                    observe(scratch);
                }
                carried.set(scratch.recording.playback_steps);
                script_steps.set(scratch.recording.script_steps);
                result
            };
            let mut result = process_batch_outputs_with(
                BatchRun {
                    raw_ppi,
                    format: &format,
                    save: save.clone(),
                    policy: &policy,
                    input: Some(&input),
                    check_duplicates,
                    rename: Some(&rename),
                    shifted: Some(&shifted),
                    skip_write: override_saves_nothing,
                    explicit_outputs: Some(&explicit_outputs),
                },
                planned,
                ctx,
                &run,
            )?;
            // `files` only names the results that were written. The plan says which names the run
            // took for itself, so a caller that writes its own log can protect the entries that
            // failed before their write (#13713 review).
            let mut planned_outputs = planned_outputs;
            planned_outputs.extend(planned_explicit.into_inner());
            if !planned_outputs.is_empty() {
                result["plannedOutputs"] = json!(planned_outputs);
            }
            let notices = notices.into_inner();
            if !notices.is_empty() {
                result["notices"] = json!(notices);
            }
            Ok((result, carried.get(), script_steps.get()))
        },
        move |s, (result, carried, script_steps)| {
            if was_playing {
                s.recording.playback_steps = carried;
            }
            s.recording.script_steps = script_steps;
            let mut result = result;
            mark_script_limit(s, &mut result);
            if let (Some(notices), Some(imports)) = (&mut s.batch_open_notices, result.get("notices").and_then(Value::as_array)) {
                notices.extend(imports.iter().cloned().map(|mut notice| {
                    // A nested Folder droplet retains the source in its own result only.
                    if export_notice_sources && let Some(fields) = notice.as_object_mut() {
                        fields.remove("source");
                    }
                    notice
                }));
            }
            Ok(result)
        },
    )
}

/// Preserve the recorded/structured collision policy while ordinary native Batch keeps
/// current main's later-file-wins behavior. The validated request uses this in both source modes.
fn recorded_output_guard(p: &Value) -> bool {
    p.get("destination").and_then(Value::as_str) == Some("saveAndClose")
        || p.get("includeNonImages").and_then(Value::as_bool) == Some(true)
        || p.get("namingComponents").is_some_and(|value| !value.is_null())
}

/// Run `f` under `kept`, automation's gate for an action automation wrote
/// ([`crate::actions_cmds::kept_gate`]), when there is one; removed again after.
fn with_kept_gate<T>(s: &mut Session, kept: Option<fn(&str, &Value) -> Result<()>>, f: impl FnOnce(&mut Session) -> T) -> T {
    if kept.is_none() {
        return f(s);
    }
    s.authorize = kept;
    let result = f(s);
    s.authorize = None;
    result
}

/// Live-document playback stays on the caller's thread. Only the desktop can retain
/// this state after a failed document and resume it from a prompt answer.
struct OpenedBatchRun {
    batch: OpenedBatch,
    steps: Vec<(String, Value)>,
    action_name: String,
    playback: crate::ActionRecording,
    called: Option<crate::actions_cmds::ActionList>,
    named: bool,
    history: Option<crate::action_history::ActionHistoryContinuation>,
    document_path: Option<std::path::PathBuf>,
    /// The gate of an action automation wrote, installed around the steps (#11578).
    kept: Option<fn(&str, &Value) -> Result<()>>,
}

pub(crate) struct PausedOpenedBatch {
    run: OpenedBatchRun,
    input: String,
    message: String,
}

enum OpenedBatchProgress {
    Done(Value),
    Paused(Box<PausedOpenedBatch>),
}

impl OpenedBatchRun {
    fn begin(&self, s: &mut Session) -> Result<bool> {
        // Flush against the caller's library, before installing Batch's called-action namespace.
        if self.named {
            crate::actions_cmds::flush_recording(s)?;
        }
        let owns_history = self.history.is_some() || (s.action_history.is_none() && s.prefs().actions.create_single_history_state);
        if let Some(history) = &self.history {
            history.resume(s)?;
        } else if owns_history {
            crate::actions_cmds::begin_document_history(s, &self.action_name);
        }
        Ok(owns_history)
    }

    fn drive(self, s: &mut Session, questions: bool, owns_history: bool) -> OpenedBatchProgress {
        let Self { mut batch, steps, action_name, mut playback, mut called, named, history, document_path, kept } = self;
        let _document = crate::doc_path::scope(document_path.as_deref());
        drop(history);
        let previous_recording = if named { s.recording.target.take() } else { None };
        let previous_playing = std::mem::replace(&mut s.recording.playing, playback.playing);
        std::mem::swap(&mut s.recording.playback_stack, &mut playback.playback_stack);
        std::mem::swap(&mut s.recording.playback_steps, &mut playback.playback_steps);
        let previous_shared = std::mem::replace(&mut s.recording.budget_shared, playback.budget_shared);
        let previous_depth = std::mem::replace(&mut s.recording.batch_depth, playback.batch_depth);
        std::mem::swap(&mut s.actions_mut().called, &mut called);

        // The steps run in this session: install the kept gate around them, as playback does.
        let failure = with_kept_gate(s, kept, |s| {
            if batch.policy.stop_on_error {
                batch.advance_until_failure(s, &steps)
            } else {
                while batch.advance(s, &steps).is_some() {}
                None
            }
        });
        let progress = match failure {
            Some((input, message)) if questions => {
                let history = if owns_history { crate::action_history::suspend_document_history(s) } else { None };
                Err((batch, input, message, history))
            }
            failure => {
                let result = batch.finish(s, failure.map(|(input, _)| input));
                if owns_history {
                    crate::actions_cmds::finish_document_history(s);
                }
                Ok(result)
            }
        };
        s.recording.playing = previous_playing;
        std::mem::swap(&mut s.recording.playback_stack, &mut playback.playback_stack);
        if previous_playing == 0 && !previous_shared {
            std::mem::swap(&mut s.recording.playback_steps, &mut playback.playback_steps);
        }
        s.recording.budget_shared = previous_shared;
        s.recording.batch_depth = previous_depth;
        std::mem::swap(&mut s.actions_mut().called, &mut called);
        if named {
            s.recording.target = previous_recording;
        }
        match progress {
            Ok(result) => OpenedBatchProgress::Done(result),
            Err((batch, input, message, history)) => {
                let run = Self { batch, steps, action_name, playback, called, named, history, document_path, kept };
                OpenedBatchProgress::Paused(Box::new(PausedOpenedBatch { run, input, message }))
            }
        }
    }
}

impl Session {
    fn keep_opened_batch(&mut self, progress: OpenedBatchProgress) -> Value {
        match progress {
            OpenedBatchProgress::Done(result) => result,
            OpenedBatchProgress::Paused(waiting) => {
                self.jobs.opened_batch = Some(waiting);
                json!({"pending": true})
            }
        }
    }

    /// The failure in an Opened Files run launched by the interactive Batch dialog.
    pub fn opened_batch_question(&self) -> Option<crate::jobs::BatchQuestion> {
        let paused = self.jobs.opened_batch.as_ref()?;
        Some(crate::jobs::BatchQuestion::Failure { input: paused.input.clone(), message: paused.message.clone() })
    }

    /// Resolve the paused failure. Continue runs only the remaining original tabs.
    pub fn answer_opened_batch(&mut self, continue_next: bool) -> Option<Result<Value>> {
        let paused = self.jobs.opened_batch.take()?;
        let before = self.active_layer_stamp();
        let result = if continue_next {
            self.resume_opened_batch(paused)
        } else {
            let PausedOpenedBatch { run, input, .. } = *paused;
            Ok(run.batch.finish(self, Some(input)))
        };
        self.note_layer_change(before);
        Some(result)
    }

    fn resume_opened_batch(&mut self, mut paused: Box<PausedOpenedBatch>) -> Result<Value> {
        // Command dispatch recorded the original Batch invocation. Its remaining steps run within
        // the same recording boundary while preserving anything the caller recorded in the meantime.
        let recording = self.recording.target.take();
        let result = match paused.run.begin(self) {
            Ok(owns_history) => {
                let journal_end = self.journal.len();
                // A child can coalesce with the tail entry before appending anything of its own.
                let journal_tail = self.journal.last().cloned();
                let typed_layer = self.typed_layer.take();
                let progress = paused.run.drive(self, true, owns_history);
                self.journal.truncate(journal_end);
                if let Some((last, original)) = self.journal.last_mut().zip(journal_tail) {
                    *last = original;
                }
                self.typed_layer = typed_layer;
                Ok(self.keep_opened_batch(progress))
            }
            Err(error) => {
                // The completed prefix can still be finalized by Stop after a refused resume.
                paused.message = error.to_string();
                self.jobs.opened_batch = Some(paused);
                Err(error)
            }
        };
        self.recording.target = recording;
        result
    }
}

/// The planned identities, completed writes and results of one Opened Files run.
/// The command still takes every turn in order, and finalizes once after the last turn or Stop.
struct OpenedBatch {
    originals: Vec<(u64, String, String)>,
    previous: Option<u64>,
    /// `previous` when another run was only visiting it as this one started: it stays uncounted at the end.
    previous_visited: Option<u64>,
    planned: Option<Vec<String>>,
    format: String,
    policy: BatchPolicy,
    save: SaveOpts,
    files: Vec<String>,
    errors: Vec<Value>,
    /// What the written files could not hold, as the folder run lists it.
    notices: Vec<Value>,
    done: usize,
    /// Each document whose own copy this run wrote, with the revision that copy holds.
    closed: Vec<(u64, u64)>,
    written: OutputClaims,
    check_duplicates: bool,
}

impl OpenedBatch {
    fn new(s: &Session, p: &Value, output: &str, format: &str, policy: &BatchPolicy, save: SaveOpts) -> Result<Self> {
        let originals: Vec<(u64, String, String)> = s
            .documents()
            .iter()
            .map(|state| {
                let path = state.path.clone().unwrap_or_else(|| format!("{}.psd", state.doc.name));
                (state.doc.id.0, state.doc.name.clone(), path)
            })
            .collect();
        if originals.is_empty() {
            return Err(EngineError::NoDocument);
        }
        let previous = s.active().map(|state| state.doc.id.0);
        let previous_visited = s.visited_active().map(|id| id.0);
        let virtual_inputs: Vec<BatchInput> = originals.iter().map(|(_, _, path)| BatchInput { path: path.clone(), rel_dir: String::new() }).collect();
        let planned = if output.is_empty() {
            None
        } else {
            let named = batch_naming::plan(&virtual_inputs, output, format, p)?;
            Some(match named {
                Some(paths) => paths,
                None => virtual_inputs
                    .iter()
                    .map(|input| {
                        let ext = if format == "same" { same_format(&input.path) } else { format.trim_start_matches('.').to_ascii_lowercase() };
                        join(output, &format!("{}.{ext}", stem(&input.path)))
                    })
                    .collect(),
            })
        };
        // As for a folder: no result may replace another open document's file.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(paths) = &planned {
            let plan: Vec<(String, String)> = originals.iter().map(|(_, _, path)| path.clone()).zip(paths.iter().cloned()).collect();
            validate_flat_outputs(&plan)?;
        }
        validate_error_log(policy, originals.iter().map(|(_, _, path)| path.clone()), planned.iter().flat_map(|paths| paths.iter().cloned()))?;
        Ok(Self {
            originals,
            previous,
            previous_visited,
            planned,
            format: format.to_owned(),
            policy: policy.clone(),
            save,
            files: Vec::new(),
            errors: Vec::new(),
            notices: Vec::new(),
            done: 0,
            closed: Vec::new(),
            written: OutputClaims::default(),
            check_duplicates: recorded_output_guard(p),
        })
    }

    fn advance_until_failure(&mut self, s: &mut Session, steps: &[(String, Value)]) -> Option<(String, String)> {
        while let Some(turn) = self.advance(s, steps) {
            if let Err(failure) = turn {
                return Some(failure);
            }
        }
        None
    }

    /// Executes one original document. A later call starts at the next identity. The documents the
    /// turn activates do not count as used; what the user activates between turns does.
    fn advance(&mut self, s: &mut Session, steps: &[(String, Value)]) -> Option<std::result::Result<(), (String, String)>> {
        let used = s.use_order();
        let turn = self.turn(s, steps);
        s.keep_use_order(used);
        turn
    }

    fn turn(&mut self, s: &mut Session, steps: &[(String, Value)]) -> Option<std::result::Result<(), (String, String)>> {
        let index = self.done;
        let (id, name, path) = self.originals.get(index)?;
        self.done += 1;
        // The document a recorded Save / Save As marked as saved, with its earlier saved
        // revision: when Batch then writes nothing, it reads as changed again.
        let mut marked: Option<(u64, u64)> = None;
        // The document the successful write of this turn preserved, with that snapshot revision:
        // only that document at that revision may be considered for closing.
        let mut wrote: Option<(u64, u64)> = None;
        let result = (|| -> std::result::Result<(), FileFailure> {
            // A rejected destination cannot edit the next document either.
            if self.check_duplicates
                && let Some(paths) = &self.planned
            {
                let out = paths.get(index).ok_or_else(|| EngineError::Other("batch output plan is incomplete".into()))?;
                self.written.check(out).map_err(EngineError::Other)?;
            }
            let position = s.documents().iter().position(|state| state.doc.id.0 == *id).ok_or(EngineError::NoDocument)?;
            s.set_active(position);
            let mut saved: Option<(Arc<Document>, u64)> = None;
            for (command, params) in steps {
                // A recorded Save is a step too: Batch writes the output for it.
                charge_script_step(s)?;
                if batch_save_point(command) {
                    // A save point isn't executed, so the gate wouldn't see it: ask it here, as the
                    // folder source does, before the output is written.
                    if let Some(gate) = s.authorize {
                        gate(command, params)?;
                    }
                    let state = s.active_mut().ok_or(EngineError::NoDocument)?;
                    saved = Some((state.doc.clone(), state.revision));
                    // With no destination nothing is written, so the document stays changed.
                    if command != "file.saveACopy" && self.planned.is_some() {
                        if marked.is_none() {
                            marked = Some((state.doc.id.0, state.saved_revision));
                        }
                        state.saved_revision = state.revision;
                    }
                    continue;
                }
                let params = crate::actions_cmds::playback_params(s, command, params)?;
                let response = s.execute(command, params)?;
                if let Some(error) = crate::actions_cmds::nested_failure(command, &response) {
                    return Err(FileFailure { error: EngineError::Other(error), result: Some(response) });
                }
            }
            let Some(paths) = &self.planned else { return Ok(()) };
            let out = paths.get(index).ok_or_else(|| EngineError::Other("batch output plan is incomplete".into()))?;
            // The snapshot and the revision it carries: a successful write below preserved exactly
            // this document at exactly this revision, and no other.
            let (doc, revision) = match saved {
                Some((saved, _)) if s.active().is_some_and(|state| state.doc.id == saved.id) => {
                    let state = s.active().ok_or(EngineError::NoDocument)?;
                    (state.doc.clone(), state.revision)
                }
                Some((saved, saved_revision)) => (saved, saved_revision),
                None => {
                    let state = s.documents().iter().find(|state| state.doc.id.0 == *id).ok_or(EngineError::NoDocument)?;
                    (state.doc.clone(), state.revision)
                }
            };
            ensure_opened_output_does_not_replace_another_document(s, *id, out)?;
            let ext = if self.format == "same" { same_format(path) } else { self.format.trim_start_matches('.').to_ascii_lowercase() };
            let warnings = save_doc_as(&doc, out, &ext, self.save.clone())?;
            if !warnings.is_empty() {
                self.notices.push(json!({"file": out, "warnings": warnings}));
            }
            wrote = Some((doc.id.0, revision));
            self.written.record(out, path);
            self.files.push(out.clone());
            Ok(())
        })();
        if result.is_err()
            && let Some((doc, revision)) = marked
            && let Some(position) = s.documents().iter().position(|state| state.doc.id.0 == doc)
        {
            s.set_active(position);
            if let Some(state) = s.active_mut() {
                state.saved_revision = revision;
            }
        }
        if let Err(error) = result {
            self.errors.push(error.value("document", name));
            return Some(Err((name.clone(), error.error.to_string())));
        }
        if let Some((doc, revision)) = wrote {
            // Identity first: a step that activated another tab makes this turn write that other
            // tab's snapshot under this input's planned name, so this document never reached the
            // folder. Then a file of its own: a document that was never saved keeps its tab - a
            // recorded Save step marks it saved without ever giving it a file, so `path` is its own
            // condition; the reference application instead raises its save dialog there, which is a
            // separate item. Then the revision: unsaved changes are no reason to keep the tab, the
            // measured reference closes a document whose copy it wrote even when the action changed
            // it, but a document past the revision that copy holds is not the document on disk,
            // whether the newer revision came from a later turn's edit or from a recorded Save in
            // another turn whose own write went elsewhere.
            let found = s.documents().iter().find(|state| state.doc.id.0 == *id);
            let written_and_current = doc == *id && found.is_some_and(|state| state.path.is_some() && state.revision == revision);
            if written_and_current {
                self.closed.push((*id, revision));
            }
        }
        Some(Ok(()))
    }

    /// With a destination folder every document whose own copy this run wrote closes when the run
    /// ends, as the reference application does (#13673), whether or not the run left it changed:
    /// unsaved changes are not a reason to keep the tab. A failed step or write, a document with no
    /// file of its own and a document no longer at the revision that copy holds all keep their tabs.
    fn finish(self, s: &mut Session, stopped: Option<String>) -> Value {
        // A Save As completed while Stop for Errors was waiting can make a live document claim the
        // error-log path. Check while every such document is still open, before closing any tabs.
        let log_validation_failure = validate_error_log(
            &self.policy,
            self.originals.iter().map(|(_, _, path)| path.as_str()).chain(s.documents().iter().filter_map(|state| state.path.as_deref())),
            self.planned.iter().flat_map(|paths| paths.iter().map(String::as_str)),
        )
        .err()
        .map(|error| error.to_string());
        // The tab from before the run comes back first, so that closing it goes to the document used before
        // it, not to one the run visited. A closed starting tab gives way to the last used one.
        s.return_from_visits(self.previous.map(photocraft_doc::DocId), self.previous_visited.map(photocraft_doc::DocId));
        // Closing waits for the end of the run: a step that picks a tab by index still sees the tabs
        // it was recorded against, and a step that closed the document itself leaves nothing to close.
        for (id, revision) in &self.closed {
            // Both rules are asked again here, not only at the document's own turn: a later input can
            // reach this document through `document.activate` and edit it, or mark it clean with a
            // recorded Save whose own write went to another tab. Either way the tab now holds a
            // revision this run never wrote, and closing it then would throw that edit away. Skipping
            // the close is not an error entry: the copy the run promised was written.
            let found = s.documents().iter().find(|state| state.doc.id.0 == *id);
            let still_written = found.is_some_and(|state| state.path.is_some() && state.revision == *revision);
            if !still_written {
                continue;
            }
            // Freed off the calling thread, as File > Close does: a run over many large documents
            // would otherwise drop every one of them where the command ran.
            if let Some(position) = s.documents().iter().position(|state| state.doc.id.0 == *id) {
                s.close_and_release(position);
            }
        }
        let log_failure = log_validation_failure.or_else(|| error_log_failure(self.policy.error_log.as_deref(), &self.errors));
        let skipped = self.originals.iter().skip(self.done).map(|(_, name, _)| name.clone()).collect();
        let mut result =
            batch_outcome(self.files, self.errors, stopped.map(|at| (at, skipped)), self.policy.error_log.as_deref().filter(|_| log_failure.is_none()));
        if let Some(error) = log_failure {
            result["errorLogError"] = json!(error);
        }
        // Keep the run's complete output plan visible even when an input fails or the user stops,
        // matching the folder-source report of the plan checked by the log guard.
        if let Some(paths) = &self.planned {
            result["plannedOutputs"] = json!(paths);
        }
        if !self.notices.is_empty() {
            result["notices"] = json!(self.notices);
        }
        result["documents"] = json!(self.originals.len());
        mark_script_limit(s, &mut result);
        result
    }
}

/// An Opened Files run may pause while the user edits another document or completes Save As.
/// Recheck live paths at the write boundary so a document that claimed this planned destination
/// during the pause cannot be overwritten when the batch resumes.
fn ensure_opened_output_does_not_replace_another_document(s: &Session, id: u64, out: &str) -> Result<()> {
    if s.documents().iter().any(|state| state.doc.id.0 != id && state.path.as_deref().is_some_and(|path| super::paths::same_destination(path, out))) {
        return Err(EngineError::Other(format!("output would replace another open document: {out}; choose a different output folder")));
    }
    Ok(())
}

/// A Batch run from a script charges each step it executes to the script's total, as nested
/// playback does (`consume_playback_step`); the Batch itself is only one script step.
pub(super) fn charge_script_step(s: &mut Session) -> Result<()> {
    if s.recording.script_depth == 0 {
        return Ok(());
    }
    let max = crate::automate_cmds::MAX_SCRIPT_STEPS;
    if s.recording.script_steps >= max {
        return Err(EngineError::Other(format!("the script ran more than {max} steps in all (scripts calling scripts)")));
    }
    s.recording.script_steps += 1;
    Ok(())
}

/// A file that failed once the script's step budget is spent failed because of it, and every
/// later script step would fail the same way: the result says so, so a script running this
/// Batch directly stops with that error (`batch_stop`) instead of reporting success.
fn mark_script_limit(s: &Session, result: &mut Value) {
    let max = crate::automate_cmds::MAX_SCRIPT_STEPS;
    let failed = result.get("errors").and_then(Value::as_array).is_some_and(|errors| !errors.is_empty());
    if s.recording.script_depth > 0 && s.recording.script_steps >= max && failed {
        result["scriptLimitError"] = json!(format!("the script ran more than {max} steps in all (scripts calling scripts)"));
    }
}

/// Check source structure once at the common pre-write seam, after Open authorization and ownership.
fn preserve_source(path: &str) -> Result<()> {
    let bytes = read_file(path)?;
    if photocraft_codecs::has_unretained_source_data(&bytes).map_err(|e| EngineError::Other(format!("cannot inspect source data: {e}")))? {
        return Err(EngineError::Other("Save and Close cannot preserve additional source data; save to a separate output folder".into()));
    }
    if photocraft_formats::detect(path, &bytes) == Some(photocraft_formats::Format::OpenExr) {
        preserve_exr(&bytes)?;
    }
    Ok(())
}

/// Only a single flat, unprefixed RGB(A) source can be preserved by the EXR writer.
fn preserve_exr(bytes: &[u8]) -> Result<()> {
    let parts = photocraft_codecs::exr_info(bytes, &Default::default()).map_err(|e| EngineError::Other(format!("cannot inspect EXR source: {e}")))?;
    if parts.len() != 1
        || parts.first().is_none_or(|p| {
            p.data_window != (0, 0, p.width, p.height)
                || p.display_window != p.data_window
                || p.deep
                || p.view.is_some()
                || !(3..=4).contains(&p.channels.len())
                || p.channels.iter().any(|c| !matches!(c.name.as_str(), "R" | "G" | "B" | "A"))
                || ["R", "G", "B"].iter().any(|name| !p.channels.iter().any(|c| c.name == *name))
        })
    {
        return Err(EngineError::Other(
            "Save and Close cannot preserve this EXR's parts or channels, or its data/display windows; save to a separate output folder".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod output_encoding_tests {
    use super::*;
    use crate::jobs::JobCtx;
    use photocraft_color::{ColorMode, SampleType};
    use photocraft_doc::{Layer, LayerContent};
    use photocraft_geom::Size;
    use photocraft_raster::{Interrupt, Surface};

    fn layered_document() -> Document {
        let mut doc = Document::new("Batch output", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
        let format = doc.pixel_format();
        let area = doc.bounds();
        for (name, value) in [("Lower", 64), ("Upper", 192)] {
            let pixels = vec![value; area.width() as usize * area.height() as usize * format.bytes_per_pixel()];
            doc.layers.push(Layer::new(name, LayerContent::Raster(Surface::from_interleaved(format, area, &pixels))));
        }
        doc
    }

    #[test]
    fn batch_encoder_observes_esc_between_psd_layers() {
        let doc = layered_document();
        let ctx = JobCtx::new();
        let cancel = || ctx.batch_interrupt_requested();
        let progress = |fraction: f32| {
            if fraction > 0.0 && fraction < 1.0 {
                ctx.request_batch_interrupt();
            }
        };
        let result = encode_with_interrupt(&doc, "psd", SaveOpts::default(), &Interrupt::new(&cancel, &progress));
        assert!(matches!(result, Err(EngineError::Cancelled)));
        assert!(ctx.batch_take_interrupt());
        assert!(!ctx.cancelled());
    }

    #[test]
    fn batch_save_checks_pending_interrupt_before_encoding_or_writing() {
        let doc = layered_document();
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("out.psd");
        let path = output.to_str().unwrap();
        let save = SaveOpts::default();
        // Without a pending stop, the format error arrives before the final write checkpoint.
        let format = "not-a-supported-output-format";
        assert!(matches!(save_batch_doc(&doc, path, format, save.clone(), &JobCtx::new()), Err(EngineError::Other(_))));

        let esc = JobCtx::new();
        assert!(esc.request_batch_interrupt());
        assert!(matches!(save_batch_doc(&doc, path, format, save.clone(), &esc), Err(EngineError::Cancelled)));
        assert!(esc.batch_take_interrupt());
        assert!(!esc.cancelled());

        let job = JobCtx::new();
        job.cancel();
        assert!(matches!(save_batch_doc(&doc, path, format, save.clone(), &job), Err(EngineError::Cancelled)));
        assert!(!output.exists());
    }
}

#[cfg(test)]
#[path = "batch_override_no_save_tests.rs"]
mod batch_override_no_save_tests;

#[cfg(test)]
mod action_history_tests {
    use super::*;
    use crate::actions_cmds::ActionsExt;
    use crate::actions_cmds::{Action, ActionStep};
    use std::cell::RefCell;

    #[derive(Debug)]
    struct Observed {
        id: photocraft_doc::DocId,
        past: usize,
        label: String,
        name: String,
        undo_name: String,
    }

    thread_local! { static OBSERVED: RefCell<Vec<Observed>> = const { RefCell::new(Vec::new()) }; }

    /// Inspect the real scratch boundary without retaining or changing the scratch session.
    fn observe(s: &Session) {
        assert!(s.action_history.is_none(), "Batch must release the scratch scope on every exit");
        let st = s.active().unwrap();
        let mut history = st.history.clone();
        let (before, _) = history.undo(st.doc.clone()).unwrap();
        let undo_name = before.layer(st.active_layer.unwrap()).unwrap().name.clone();
        let (after, _) = history.redo(before).unwrap();
        assert_eq!(after.as_ref(), st.doc.as_ref(), "redo restores exact document and layer identities");
        let name = st.doc.layer(st.active_layer.unwrap()).unwrap().name.clone();
        OBSERVED.with(|seen| {
            seen.borrow_mut().push(Observed { id: st.doc.id, past: st.history.past_len(), label: st.history.undo_label().unwrap().into(), name, undo_name })
        });
    }

    /// Batch and droplets keep one independent named entry per input, including nested and stopped runs.
    #[test]
    fn batch_and_droplet_document_history_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let image = photocraft_codecs::Image::from_u8(4, 4, photocraft_codecs::ChannelLayout::Rgb, vec![255; 48]).unwrap();
        let bytes = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
        let paths: Vec<_> = ["a.png", "b.png"]
            .iter()
            .map(|name| {
                let path = dir.path().join(name);
                std::fs::write(&path, &bytes).unwrap();
                path
            })
            .collect();
        for (case, single, nested, stopped, droplet, named) in [
            ("batch", true, false, false, false, false),
            ("off", false, false, false, false, false),
            ("nested", true, true, false, false, false),
            ("stopped", true, false, true, false, false),
            ("droplet", true, false, false, true, false),
            ("named", true, false, false, false, true),
            ("named-off", false, false, false, false, true),
            ("named-nested", true, true, false, false, true),
            ("named-stopped", true, false, true, false, true),
        ] {
            OBSERVED.with(|seen| seen.borrow_mut().clear());
            let mut s = crate::session();
            s.batch_history_observer = Some(observe);
            s.execute("actions.setHistory", json!({"singleState":single})).unwrap();
            let mut steps = vec![ActionStep::new("layer.renameLayer", json!({"name":"Prefix"}))];
            if stopped {
                steps.push(ActionStep::new("actions.stopMessage", json!({"message":"Stop here"})));
            }
            steps.push(ActionStep::new("layer.renameLayer", json!({"name":"Final"})));
            let action_steps = if nested {
                s.actions_mut().list.push(Action::new("Child", steps)).unwrap();
                vec![ActionStep::new("actions.play", json!({"action":"Child"}))]
            } else {
                steps
            };
            let output = dir.path().join(case);
            let result = if droplet {
                let path = dir.path().join("named.pcdroplet");
                s.execute("file.automate.createDroplet", json!({"path":path,"name":"Named","steps":action_steps,"output":output,"shim":false})).unwrap();
                s.execute("file.automate.runDroplet", json!({"droplet":path,"input":paths})).unwrap()
            } else if named {
                let index = s.actions().list.actions().len();
                s.actions_mut().list.push(Action::new("Named", action_steps)).unwrap();
                s.execute("file.automate.batch", json!({"action":index,"input":paths,"output":output})).unwrap()
            } else {
                s.execute("file.automate.batch", json!({"action":"Named","steps":action_steps,"input":paths,"output":output})).unwrap()
            };
            assert_eq!(result["errors"].as_array().unwrap().len(), if stopped { 2 } else { 0 }, "{case}: {result}");
            OBSERVED.with(|seen| {
                let seen = seen.borrow();
                assert_eq!(seen.len(), 2, "{case}");
                assert_ne!(seen[0].id, seen[1].id, "inputs have separate editing identities");
                for entry in seen.iter() {
                    assert_eq!(entry.past, if single { 1 } else { 2 }, "{case}: {entry:?}");
                    if single {
                        assert_eq!(entry.label, "Action: Named", "{case}");
                    }
                    assert_eq!(entry.name, if stopped { "Prefix" } else { "Final" }, "{case}");
                    if !single {
                        assert_eq!(entry.undo_name, "Prefix", "OFF undoes only the last step");
                    } else {
                        assert_ne!(entry.undo_name, "Prefix", "ON undoes the whole play");
                    }
                }
            });
        }
    }

    #[test]
    /// Batch over open documents must preserve an enclosing action scope and finish its own document scopes.
    fn opened_document_batch_keeps_top_level_and_parent_history_boundaries() {
        for (single, parent, named) in [false, true]
            .into_iter()
            .flat_map(|single| [false, true].into_iter().flat_map(move |parent| [false, true].into_iter().map(move |named| (single, parent, named))))
        {
            let mut s = crate::session();
            for _ in 0..2 {
                s.execute("file.new", json!({"width":4,"height":4})).unwrap();
            }
            s.execute("actions.setHistory", json!({"singleState":single})).unwrap();
            let before: Vec<_> = s.documents().iter().map(|st| (st.doc.clone(), st.history.past_len())).collect();
            let steps = vec![ActionStep::new("layer.renameLayer", json!({"name":"Prefix"})), ActionStep::new("layer.renameLayer", json!({"name":"Final"}))];
            let params = if named {
                s.actions_mut().list.push(Action::new("Opened batch", steps)).unwrap();
                json!({"source":"open","action":0})
            } else {
                json!({"source":"open","action":"Opened batch","steps":steps})
            };
            if parent {
                s.actions_mut()
                    .list
                    .push(Action::new(
                        "Parent",
                        vec![
                            ActionStep::new("layer.renameLayer", json!({"name":"Before batch"})),
                            ActionStep::new("file.automate.batch", params),
                            ActionStep::new("layer.renameLayer", json!({"name":"After batch"})),
                        ],
                    ))
                    .unwrap();
                let result = s.execute("actions.play", json!({"action":"Parent"})).unwrap();
                assert!(result.get("failed").is_none(), "{result}");
            } else {
                let result = s.execute("file.automate.batch", params).unwrap();
                assert!(result["errors"].as_array().unwrap().is_empty(), "{result}");
            }
            assert!(s.action_history.is_none());
            for (index, (original, past)) in before.iter().enumerate() {
                s.set_active(index);
                let st = s.active().unwrap();
                let after = st.doc.clone();
                assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, if parent && index == 1 { "After batch" } else { "Final" });
                let steps = if parent && index == 1 { 4 } else { 2 };
                assert_eq!(st.history.past_len(), past + if single { 1 } else { steps });
                if single {
                    assert_eq!(st.history.undo_label(), Some(if parent { "Action: Parent" } else { "Action: Opened batch" }));
                }
                assert!(s.undo());
                if single {
                    assert_eq!(s.active().unwrap().doc.as_ref(), original.as_ref());
                } else {
                    assert_ne!(s.active().unwrap().doc.as_ref(), original.as_ref());
                }
                assert!(s.redo());
                assert_eq!(s.active().unwrap().doc.as_ref(), after.as_ref());
            }
        }
    }

    #[test]
    /// A Batch failure restores the library and leaves the caller's active history scope owned by the caller.
    fn opened_document_batch_error_restores_library_without_finishing_parent() {
        for parent in [false, true] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width":4,"height":4})).unwrap();
            s.execute("actions.setHistory", json!({"singleState":true})).unwrap();
            s.actions_mut().list.push(Action::new("Original", vec![])).unwrap();
            let library = serde_json::to_value(s.actions().list.actions()).unwrap();
            let before = s.active().unwrap().doc.clone();
            if parent {
                crate::actions_cmds::begin_document_history(&mut s, "Parent");
            }
            let result = s
                .execute(
                    "file.automate.batch",
                    json!({
                        "source":"open","action":"Broken","calledActions":[Action::new("Foreign", vec![])],
                        "steps":[["layer.renameLayer",{"name":"Prefix"}],["layer.renameLayer",{"name":false}]]
                    }),
                )
                .unwrap();
            assert_eq!(result["errors"].as_array().unwrap().len(), 1, "{result}");
            assert_eq!(serde_json::to_value(s.actions().list.actions()).unwrap(), library);
            if parent {
                assert_eq!(s.action_history.as_ref().unwrap().name, "Parent");
                s.execute("layer.renameLayer", json!({"name":"Parent tail"})).unwrap();
                crate::actions_cmds::finish_document_history(&mut s);
            } else {
                assert!(s.action_history.is_none());
            }
            let st = s.active().unwrap();
            let after = st.doc.clone();
            assert_eq!(st.history.undo_label(), Some(if parent { "Action: Parent" } else { "Action: Broken" }));
            assert!(s.undo());
            assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref());
            assert!(s.redo());
            assert_eq!(s.active().unwrap().doc.as_ref(), after.as_ref());
        }
    }

    thread_local! { static CANCEL_CONTEXT: RefCell<Option<crate::jobs::JobCtx>> = const { RefCell::new(None) }; }

    fn cancel_after_prefix(id: &str, params: &Value) -> Result<()> {
        if id == "layer.renameLayer" && params["name"] == "Cancel here" {
            CANCEL_CONTEXT.with(|ctx| ctx.borrow().as_ref().unwrap().cancel());
            return Err(EngineError::Cancelled);
        }
        Ok(())
    }

    #[test]
    /// Cancellation after a completed edit retains an undoable prefix without leaving a Batch-owned scope open.
    fn cancelled_folder_batch_finalizes_its_completed_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let image = photocraft_codecs::Image::from_u8(4, 4, photocraft_codecs::ChannelLayout::Rgb, vec![255; 48]).unwrap();
        let bytes = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
        let input = dir.path().join("input.png");
        std::fs::write(&input, bytes).unwrap();
        let mut s = crate::session();
        s.execute("actions.setHistory", json!({"singleState":true})).unwrap();
        let ctx = crate::jobs::JobCtx::new();
        s.set_inline_job_ctx(Some(ctx.clone()));
        CANCEL_CONTEXT.with(|slot| *slot.borrow_mut() = Some(ctx.clone()));
        OBSERVED.with(|seen| seen.borrow_mut().clear());
        s.authorize = Some(cancel_after_prefix);
        s.batch_history_observer = Some(observe);
        let result = s
            .execute(
                "file.automate.batch",
                json!({"action":"Cancelled batch","input":[input],"output":dir.path().join("out"),
                    "steps":[["layer.renameLayer",{"name":"Prefix"}],["layer.renameLayer",{"name":"Cancel here"}]]
                }),
            )
            .unwrap();
        CANCEL_CONTEXT.with(|slot| *slot.borrow_mut() = None);
        assert!(ctx.cancelled());
        assert_eq!(result["cancelled"], true, "{result}");
        assert!(result["files"].as_array().unwrap().is_empty(), "{result}");
        OBSERVED.with(|seen| {
            let seen = seen.borrow();
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].past, 1);
            assert_eq!(seen[0].label, "Action: Cancelled batch");
            assert_eq!(seen[0].name, "Prefix");
            assert_ne!(seen[0].undo_name, "Prefix");
        });
    }
}
