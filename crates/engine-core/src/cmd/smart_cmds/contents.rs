use super::filters::{smart, smart_mut};
use super::placing::{detach_psd, snap_affine};
use super::rendering::{
    preview_frame_box, refresh_link_or_fail_in, refresh_modified, refresh_or_fail, source_box, unapplied_filter_warning, unapplied_filters,
};
use super::source::{authorized_source_bytes, source_bytes};
use super::{
    Affine, Arc, ColorMode, DocId, Document, EngineError, Layer, LayerContent, LayerId, Metadata, Result, SampleType, Session, SmartContentsId, SmartLink,
    SmartObject, SmartSource, Value, affine_homography, bad, base_name, decode_source, decode_source_with_warnings, encode_source, json, layer_param, other,
    placement, set_placement,
};
use photocraft_geom::warp::{Warp, WarpStyle};

pub(super) fn path_param<'a>(cmd: &str, p: &'a Value) -> Result<&'a str> {
    p.get("path").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| bad(cmd, "pass `path`"))
}

/// Instances sharing contents in this document, including those inside groups.
pub(super) fn instances(doc: &Document, contents_id: SmartContentsId) -> Vec<LayerId> {
    doc.walk().into_iter().filter_map(|(_, _, l)| matches!(&l.content, LayerContent::Smart(sm) if sm.contents_id == contents_id).then_some(l.id)).collect()
}

/// How Replace Contents places the new contents against the frame the replaced ones filled
/// (`fit`, #8065).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Fill the frame exactly, per axis when the shapes differ: the reference application's
    /// Replace Contents, and the default.
    Contents,
    /// Scale uniformly until the frame is covered, centred on it; what spills past the frame is
    /// not cropped.
    Cover,
    /// Scale uniformly until the contents fit inside the frame, centred on it.
    Contain,
    /// Keep the placement as it is: the new contents are mapped by the old transform, at their
    /// own pixel size from the source origin.
    None,
}

impl Fit {
    /// The `fit` parameter: absent or null means [`Fit::Contents`]; anything else but the four
    /// names is refused, before the document changes.
    pub fn from_params(cmd: &str, p: &Value) -> Result<Fit> {
        match p.get("fit") {
            None | Some(Value::Null) => Ok(Fit::Contents),
            Some(v) => match v.as_str() {
                Some("contents") => Ok(Fit::Contents),
                Some("cover") => Ok(Fit::Cover),
                Some("contain") => Ok(Fit::Contain),
                Some("none") => Ok(Fit::None),
                _ => Err(bad(cmd, "`fit` is \"contents\", \"cover\", \"contain\" or \"none\"")),
            },
        }
    }
}

/// Swaps shared contents, keeping each instance's transform and filters, and re-renders.
/// `fit` places the new contents against the frame they replace ([`Fit`]); the commands that only
/// re-point at the *same* artwork pass `None`. `alone` changes only the layer `p` names and gives it
/// contents of its own, so the copies it shared contents with keep theirs, and so does an open
/// contents editor for them (#26917).
pub(super) fn set_source(
    s: &mut Session,
    p: &Value,
    label: &str,
    keep_psd: bool,
    alone: bool,
    make: impl FnOnce(&Metadata, &SmartSource) -> Result<SmartSource>,
) -> Result<Value> {
    let id = layer_param(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let new = make(&doc.metadata, &smart(doc, id)?.source)?;
    set_shared_source(s, id, label, keep_psd, new, None, alone)
}

/// The name of `source`'s file without its extension, as Replace Contents and Relink to File match it against layer
/// names; `None` when it is empty.
fn source_stem(meta: &Metadata, source: &SmartSource, relinking: bool) -> Option<String> {
    let name = match source {
        // Already a bare file name, so a `\` or `/` in it is part of the name.
        SmartSource::Embedded { file_name, .. } => file_name.clone(),
        // PSD UUIDs have their own names. For a relink, use the same decoded file name as
        // the renderer. Keep the stored name for unresolved links and for Replace Contents.
        SmartSource::Linked { path } => photocraft_io::linked::linked_file_name(meta, path)
            .or_else(|| {
                if !relinking {
                    return None;
                }
                let file = crate::doc_path::resolve(path).ok()?;
                Some(file.file_name()?.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| base_name(path)),
    };
    let stem = name.rsplit_once('.').map(|(stem, _)| stem).filter(|stem| !stem.is_empty()).unwrap_or(&name);
    (!stem.is_empty()).then(|| stem.to_string())
}

// Keep the shared-instance transaction out of the per-command source-builder instantiations.
fn set_shared_source(s: &mut Session, id: LayerId, label: &str, keep_psd: bool, new: SmartSource, fit: Option<Fit>, alone: bool) -> Result<Value> {
    // `Fit::None` keeps every placement, so it measures only a warped instance, to report a warp
    // left on the replaced contents' box.
    let keep_placement = fit == Some(Fit::None);
    // Only Replace Contents supplies a fit, including the keep-placement option.
    let replacing = fit.is_some();
    // Relink changes the shared link. Convert to Linked makes an independent instance.
    let relinking = !alone && matches!(new, SmartSource::Linked { .. });
    let fit = fit.filter(|f| *f != Fit::None);
    let ctx = s.inline_edit_ctx();
    let (parent, contents_id, changed, remaining, warnings) = s.edit(label, |doc, _| {
        let contents_id = smart(doc, id)?.contents_id;
        let changed = if alone { vec![id] } else { instances(doc, contents_id) };
        let mut warnings = std::collections::BTreeSet::new();
        let replacement = if replacing || relinking { source_stem(&doc.metadata, &new, relinking) } else { None };
        for &instance in &changed {
            if !keep_psd {
                restate_psd_placement(doc, instance)?;
            }
            let sm = smart(doc, instance)?;
            let new_name = replacement.as_ref().and_then(|stem| {
                let old = source_stem(&doc.metadata, &sm.source, relinking)?;
                let suffix = doc.layer(instance)?.name.strip_prefix(&old)?;
                // Only Replace Contents carries a suffix. An embedded PSD file can have a Linked UUID.
                if relinking && (!suffix.is_empty() || photocraft_io::linked::is_embedded(&doc.metadata, &sm.source)) {
                    return None;
                }
                Some(format!("{stem}{suffix}"))
            });
            let kept_warp = keep_placement && sm.warp.as_ref().is_some_and(|w| !w.is_identity());
            // The frame the replaced contents filled, measured while they are still the source.
            let frame = if fit.is_some() || kept_warp { contents_frame(doc, sm) } else { None };
            warnings.extend(unreadable_warp_note(doc, instance)?);
            let sm = smart_mut(doc, instance)?;
            sm.source = new.clone();
            sm.source_size = None;
            if alone {
                sm.contents_id = SmartContentsId::fresh();
            }
            if !keep_psd {
                detach_psd(doc.layer_mut(instance).ok_or(EngineError::NoLayer(instance))?);
            }
            if let Some(fit) = fit {
                warnings.extend(fit_replaced_contents(doc, instance, frame, fit)?);
            }
            if kept_warp {
                warnings.extend(kept_warp_warning(doc, instance, frame)?);
            }
            warnings.extend(unapplied_filters(smart(doc, instance)?).iter().map(|name| unapplied_filter_warning(name)));
            if matches!(new, SmartSource::Linked { .. }) {
                refresh_link_or_fail_in(doc, instance, false, &ctx)?;
            } else {
                super::rendering::refresh_or_fail_in(doc, instance, &ctx)?;
            }
            // Placement warnings identify the layer by its name before the replacement.
            if let Some(name) = new_name {
                doc.layer_mut(instance).ok_or(EngineError::NoLayer(instance))?.name = name;
            }
        }
        // Copies that still use the old contents id: only when `alone` left some behind.
        let remaining = if alone { instances(doc, contents_id) } else { Vec::new() };
        Ok((doc.id, contents_id, changed, remaining, warnings))
    })?;
    if let Some(&keeper) = remaining.first() {
        // The copies that kept the contents keep their open editor, so it can still save into
        // them; it never reaches the layer that now has contents of its own. An editor opened
        // from that layer is re-pointed at a copy that stayed.
        for l in s.smart_links.iter_mut().filter(|l| l.parent == parent && l.contents_id == contents_id && l.layer == id) {
            l.layer = keeper;
        }
    } else {
        // An old editor must not overwrite newly replaced/relinked contents on close. Keep its
        // document open, but the next Edit Contents opens the replacement source.
        s.smart_links.retain(|l| l.parent != parent || l.contents_id != contents_id);
    }
    // Every instance changed, not only `layer`: list them, so a caller doesn't repeat the
    // command once per copy (#4075).
    Ok(json!({"layer": id.0, "instances": changed.iter().map(|l| l.0).collect::<Vec<_>>(), "warnings": warnings}))
}

/// What [`Fit::None`] must say about warped smart object `id`: its warp stays normalised over the
/// box of the replaced contents (`frame`, measured before the source was swapped), so new contents
/// with another box are warped by bounds that aren't theirs. `None` when both boxes were measured
/// and are the same.
fn kept_warp_warning(doc: &Document, id: LayerId, frame: Option<[f64; 4]>) -> Result<Option<String>> {
    if let (Some(old), Some(new)) = (frame, contents_frame(doc, smart(doc, id)?))
        && old.iter().zip(&new).all(|(a, b)| (a - b).abs() < 1e-9)
    {
        return Ok(None);
    }
    let name = doc.layer(id).map(|l| l.name.clone()).unwrap_or_default();
    Ok(Some(format!(
        "layer \"{name}\": its warp was kept as it is and still spans the replaced contents' source pixels, so new contents of another size are warped by the old contents' box: check Edit ▸ Transform ▸ Warp"
    )))
}

/// What the caller must be told when instance `id` came from a PSD placed layer whose warp could
/// not be read (#10518): import kept the reference application's warped pixels, so the re-render after the source
/// changes is the first time the copy is drawn without its warp. The note names the instance's id
/// as well as its name: mockup copies often share one name, and each affected copy gets its own line.
pub(crate) fn unreadable_warp_note(doc: &Document, id: LayerId) -> Result<Option<String>> {
    let sm = smart(doc, id)?;
    let unreadable = sm.warp.is_none() && sm.psd_raw.as_ref().is_some_and(|raw| photocraft_io::blocks::placed_warp_unreadable(b"SoLd", raw.as_slice()));
    Ok(unreadable.then(|| {
        let name = doc.layer(id).map(|l| l.name.clone()).unwrap_or_default();
        format!("layer \"{name}\" (id {}): its warp from the PSD could not be read, so the new contents are drawn without it", id.0)
    }))
}

/// Embed Linked: every linked smart object that shares this layer's file path becomes embedded in
/// one history step (#18182). Copies that share `contents_id` are included because they share the
/// path; other spellings of the same file are not measured and stay as they are.
pub(super) fn convert_to_embedded(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    convert_to_embedded_layers(s, &[id])
}

/// Embed Linked for several linked smart objects in one history step (with several layers
/// selected, #18459), each with every layer that links to its file (#18182). Every file is read
/// first, so one that can't be read refuses the whole step. The output's `layer` is `ids[0]`.
pub(super) fn convert_to_embedded_layers(s: &mut Session, ids: &[LayerId]) -> Result<Value> {
    let first = *ids.first().ok_or_else(|| other("no smart object to embed"))?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let mut sources: Vec<(String, SmartSource)> = Vec::with_capacity(ids.len());
    for &id in ids {
        let src = &smart(doc, id)?.source;
        let path = match src {
            SmartSource::Linked { path } => path.clone(),
            SmartSource::Embedded { .. } => return Err(other("the smart object is not linked")),
        };
        if sources.iter().any(|(known, _)| known == &path) {
            continue;
        }
        let (file_name, bytes) = source_bytes(&doc.metadata, src).ok_or_else(|| other("the linked file can't be read"))?;
        sources.push((path, SmartSource::Embedded { file_name, bytes }));
    }
    let changed: Vec<(LayerId, SmartSource)> = doc
        .walk()
        .into_iter()
        .filter_map(|(_, _, l)| match &l.content {
            LayerContent::Smart(sm) => match &sm.source {
                SmartSource::Linked { path: linked } => sources.iter().find(|(path, _)| path == linked).map(|(_, new)| (l.id, new.clone())),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let contents: Vec<SmartContentsId> = changed.iter().map(|(layer, _)| smart(doc, *layer).map(|sm| sm.contents_id)).collect::<Result<_>>()?;
    let (parent, warnings) = s.edit("Embed Linked Smart Object", |doc, _| {
        let mut warnings = std::collections::BTreeSet::new();
        for (instance, new) in &changed {
            let instance = *instance;
            warnings.extend(unreadable_warp_note(doc, instance)?);
            let sm = smart_mut(doc, instance)?;
            sm.source = new.clone();
            sm.source_size = None;
            warnings.extend(unapplied_filters(smart(doc, instance)?).iter().map(|name| unapplied_filter_warning(name)));
            refresh_or_fail(doc, instance)?;
        }
        Ok((doc.id, warnings))
    })?;
    s.smart_links.retain(|l| l.parent != parent || !contents.contains(&l.contents_id));
    Ok(json!({"layer": first.0, "instances": changed.iter().map(|(l, _)| l.0).collect::<Vec<_>>(), "warnings": warnings}))
}

/// The longest file name component `convert_to_linked_folder` writes, leaving room within a
/// 255-byte file name limit.
#[cfg(not(target_arch = "wasm32"))]
const MAX_LINKED_FILE_NAME_BYTES: usize = 240;

/// Extension of an embedded smart object's file name (`.xcf.gz` counts as one extension).
#[cfg(not(target_arch = "wasm32"))]
fn embedded_extension(embedded_name: &str) -> Option<&str> {
    let tail = embedded_name.len().checked_sub(".xcf.gz".len());
    if tail.is_some_and(|at| embedded_name.as_bytes()[at..].eq_ignore_ascii_case(b".xcf.gz")) {
        return Some(&embedded_name[embedded_name.len() - "xcf.gz".len()..]);
    }
    std::path::Path::new(embedded_name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && !e.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c)))
}

/// Validates that `layer_name` can be used as a file name inside a chosen folder without path
/// traversal or invalid file-name characters.
#[cfg(not(target_arch = "wasm32"))]
fn validate_linked_file_name(layer_name: &str) -> Result<()> {
    let invalid = || other(format!("Cannot convert layer \"{layer_name}\" to linked: its name is not a valid file name"));
    if layer_name.is_empty()
        || layer_name.trim().is_empty()
        || layer_name == "."
        || layer_name == ".."
        || layer_name.chars().all(|c| c == '.' || c.is_whitespace())
        || layer_name.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        || crate::file_cmds::is_windows_device_name(layer_name)
    {
        return Err(invalid());
    }
    Ok(())
}

/// Validates a finished file-name component and verifies that joining it onto `folder_path` stays
/// strictly inside `folder_path`.
#[cfg(not(target_arch = "wasm32"))]
fn checked_folder_child(folder_path: &std::path::Path, layer_name: &str, candidate: &str) -> Result<std::path::PathBuf> {
    let invalid = || other(format!("Cannot convert layer \"{layer_name}\" to linked: its name is not a valid file name"));
    if candidate.is_empty()
        || candidate.len() > MAX_LINKED_FILE_NAME_BYTES
        || candidate.ends_with('.')
        || candidate.ends_with(' ')
        || crate::file_cmds::is_windows_device_name(candidate)
    {
        return Err(invalid());
    }
    let mut components = std::path::Path::new(candidate).components();
    let single_normal = matches!(components.next(), Some(std::path::Component::Normal(_))) && components.next().is_none();
    if !single_normal {
        return Err(invalid());
    }
    let full = folder_path.join(candidate);
    if full.parent() != Some(folder_path) {
        return Err(invalid());
    }
    Ok(full)
}

/// A selected embedded smart object ready to publish: the file name parts its layer name gives
/// and its contents, borrowed from the document.
#[cfg(not(target_arch = "wasm32"))]
struct FolderTarget<'a> {
    id: LayerId,
    layer_name: &'a str,
    stem: String,
    ext: Option<String>,
    bytes: &'a [u8],
}

/// The embedded file name and bytes of smart object `id`, borrowed from the document. Only the
/// contents the document keeps are read: a PSD source whose declared payload is not all there is
/// refused, and its identifier is never opened as a path on disk.
#[cfg(not(target_arch = "wasm32"))]
fn embedded_contents<'a>(doc: &'a Document, id: LayerId, layer_name: &str) -> Result<(String, &'a [u8])> {
    let unavailable = || other(format!("Cannot convert layer \"{layer_name}\" to linked: its embedded contents are unavailable"));
    match &smart(doc, id)?.source {
        SmartSource::Embedded { file_name, bytes } => Ok((file_name.clone(), bytes.as_slice())),
        SmartSource::Linked { path } => photocraft_io::linked::embedded_payload(&doc.metadata, path).ok_or_else(unavailable),
    }
}

/// Validates every selected layer's name, reads nothing from disk and copies no contents: the
/// targets borrow their bytes from `doc`, so copies sharing one embedded source cost nothing extra.
#[cfg(not(target_arch = "wasm32"))]
fn folder_targets<'a>(doc: &'a Document, ids: &[LayerId], folder_path: &std::path::Path) -> Result<Vec<FolderTarget<'a>>> {
    let mut targets = Vec::with_capacity(ids.len());
    for &id in ids {
        let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        let layer_name = layer.name.as_str();
        validate_linked_file_name(layer_name)?;
        let (embedded_name, bytes) = embedded_contents(doc, id, layer_name)?;
        let ext = embedded_extension(&embedded_name).map(str::to_owned);
        let stem = match ext.as_deref() {
            Some(ext) => {
                let dot_ext = format!(".{ext}");
                if layer_name.len() > dot_ext.len()
                    && layer_name.is_char_boundary(layer_name.len() - dot_ext.len())
                    && layer_name[layer_name.len() - dot_ext.len()..].eq_ignore_ascii_case(&dot_ext)
                {
                    &layer_name[..layer_name.len() - dot_ext.len()]
                } else if ext.eq_ignore_ascii_case("xcf.gz")
                    && layer_name.len() > ".xcf".len()
                    && layer_name.is_char_boundary(layer_name.len() - ".xcf".len())
                    && layer_name[layer_name.len() - ".xcf".len()..].eq_ignore_ascii_case(".xcf")
                {
                    &layer_name[..layer_name.len() - ".xcf".len()]
                } else {
                    layer_name
                }
            }
            None => layer_name,
        };
        let base_candidate = match ext.as_deref() {
            Some(ext) => format!("{stem}.{ext}"),
            None => stem.to_string(),
        };
        checked_folder_child(folder_path, layer_name, &base_candidate)?;
        targets.push(FolderTarget { id, layer_name, stem: stem.to_string(), ext, bytes });
    }
    Ok(targets)
}

/// The chosen folder as an absolute path, checked to be a folder. A relative request is taken
/// from the working directory once, so the files written, the links stored and the paths returned
/// all name the same files, whatever folder the document is in (or whether it has one). A folder
/// whose absolute path is not valid Unicode (a relative request from such a working directory) is
/// refused: the stored link is text, and would name a different path.
#[cfg(not(target_arch = "wasm32"))]
fn resolve_output_folder(folder: &str) -> Result<std::path::PathBuf> {
    let path = std::path::absolute(folder).map_err(|e| other(format!("cannot use folder \"{folder}\": {e}")))?;
    require_unicode_folder(path, folder)
}

/// `path` itself when it is valid Unicode and a folder, else the error for `folder`.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn require_unicode_folder(path: std::path::PathBuf, folder: &str) -> Result<std::path::PathBuf> {
    if path.to_str().is_none() {
        return Err(other(format!("cannot use folder \"{folder}\": its absolute path is not valid Unicode, so it cannot be stored in a link")));
    }
    let meta = std::fs::metadata(&path).map_err(|e| other(format!("cannot use folder \"{folder}\": {e}")))?;
    if !meta.is_dir() {
        return Err(other(format!("cannot use \"{folder}\": not a folder")));
    }
    Ok(path)
}

/// What identifies a file this conversion published, so rollback can tell it from a replacement.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
    created: Option<std::time::SystemTime>,
    #[cfg(unix)]
    file: (u64, u64),
}

/// The stamp of the regular file at `path`, not following a link.
#[cfg(not(target_arch = "wasm32"))]
fn file_stamp(path: &std::path::Path) -> std::io::Result<FileStamp> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    };
    Ok(FileStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
        created: meta.created().ok(),
        #[cfg(unix)]
        file,
    })
}

/// A file this conversion published. `stamp` is `None` when the file could not be identified right
/// after it was published; rollback then leaves it alone and reports it.
#[cfg(not(target_arch = "wasm32"))]
pub(super) struct PublishedFile {
    path: std::path::PathBuf,
    stamp: Option<FileStamp>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PublishedFile {
    pub(super) fn new(path: std::path::PathBuf) -> Self {
        let stamp = file_stamp(&path).ok();
        Self { path, stamp }
    }
}

/// Removes the files this conversion published that are still the ones it published and returns a
/// description of each it left: a file another program replaced since, or one that could not be
/// removed. The other files are still removed. (A replacement landing between the check and the
/// removal of one file cannot be told apart without holding the file open.)
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn rollback_published(files: &[PublishedFile]) -> Vec<String> {
    use std::io::ErrorKind;
    let mut left = Vec::new();
    for file in files {
        let shown = file.path.display();
        match (&file.stamp, file_stamp(&file.path)) {
            (_, Err(err)) if err.kind() == ErrorKind::NotFound => {}
            (_, Err(err)) => left.push(format!("{shown} ({err})")),
            (None, Ok(_)) => left.push(format!("{shown} (could not be identified as written by this conversion)")),
            (Some(written), Ok(now)) if *written != now => left.push(format!("{shown} (replaced by another program)")),
            (Some(_), Ok(_)) => match std::fs::remove_file(&file.path) {
                Ok(()) => {}
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => left.push(format!("{shown} ({err})")),
            },
        }
    }
    left
}

/// Rolls back what was published and returns `err`, naming every file that could not be removed.
#[cfg(not(target_arch = "wasm32"))]
fn fail_and_roll_back(published: &[PublishedFile], err: EngineError) -> EngineError {
    let left = rollback_published(published);
    if left.is_empty() { err } else { other(format!("{err}; these exported files were left in place: {}", left.join("; "))) }
}

/// What Convert to Linked into `folder` checks before it writes anything: the folder, each layer's
/// name and that each target's embedded contents are in the document. The dispatch checks it
/// before a floating selection drops, so a refusal leaves the piece floating.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn check_folder_conversion(s: &Session, ids: &[LayerId], folder: &str) -> Result<()> {
    let folder_path = resolve_output_folder(folder)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    folder_targets(doc, ids, &folder_path).map(|_| ())
}

#[cfg(target_arch = "wasm32")]
pub(super) fn check_folder_conversion(s: &Session, ids: &[LayerId], folder: &str) -> Result<()> {
    let _ = (s, ids);
    Err(other(format!("cannot write to {folder}: no file system on the web")))
}

/// Convert to Linked for several embedded smart objects into `folder` in one history step (#26919).
/// Validates the folder and every selected layer's name, and borrows all embedded contents from the
/// document before writing any file (a PSD source whose contents are not in the document refuses
/// the whole conversion, and is never read from disk); existing files are never overwritten: each
/// file is staged, synced and published exclusively, with `-1`, `-2`, ... suffixes for collisions.
/// A relative `folder` is resolved once, and the absolute paths are what is written and linked.
/// When a write or the document edit fails, the files published so far are removed, except any
/// another program has replaced since; the error names the files left.
/// Each converted layer gets its own file and a fresh `contents_id`, even when copies previously
/// shared contents.
pub(super) fn convert_to_linked_folder(s: &mut Session, ids: &[LayerId], folder: &str) -> Result<Value> {
    let first = *ids.first().ok_or_else(|| other("no embedded smart object selected"))?;
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (s, first);
        return Err(other(format!("cannot write to {folder}: no file system on the web")));
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::ErrorKind;

        // Phase 1: resolve the folder, validate every layer name and borrow all embedded contents
        // before touching disk.
        let folder_path = resolve_output_folder(folder)?;
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        let targets = folder_targets(doc, ids, &folder_path)?;

        // Phase 2: publish each synced file without replacing an existing entry. Check for
        // collisions before staging the bytes, and let exclusive publication settle races.
        let mut used_names = std::collections::HashSet::<String>::new();
        let mut published: Vec<PublishedFile> = Vec::with_capacity(targets.len());
        let mut plan: Vec<(LayerId, String)> = Vec::with_capacity(targets.len());

        for FolderTarget { id, layer_name, stem, ext, bytes } in targets {
            let mut suffix: Option<usize> = None;
            let (key, full_path) = loop {
                let candidate = match (suffix, ext.as_deref()) {
                    (None, Some(ext)) => format!("{stem}.{ext}"),
                    (Some(n), Some(ext)) => format!("{stem}-{n}.{ext}"),
                    (None, None) => stem.clone(),
                    (Some(n), None) => format!("{stem}-{n}"),
                };
                let full_path = match checked_folder_child(&folder_path, layer_name, &candidate) {
                    Ok(p) => p,
                    Err(err) => return Err(fail_and_roll_back(&published, err)),
                };
                let key = candidate.to_lowercase();
                if !used_names.contains(&key) {
                    match std::fs::symlink_metadata(&full_path) {
                        Ok(_) => {}
                        Err(err) if err.kind() == ErrorKind::NotFound => match photocraft_format::write_export_noreplace(&full_path, bytes) {
                            Ok(()) => break (key, full_path),
                            Err(err) if !err.published && err.error.kind() == ErrorKind::AlreadyExists => {}
                            Err(err) => {
                                if err.published {
                                    published.push(PublishedFile::new(full_path.clone()));
                                }
                                return Err(fail_and_roll_back(&published, other(format!("{}: {err}", full_path.display()))));
                            }
                        },
                        Err(err) => return Err(fail_and_roll_back(&published, other(format!("{}: {err}", full_path.display())))),
                    }
                }
                suffix = match suffix {
                    None => Some(1),
                    Some(n) => match n.checked_add(1) {
                        Some(next) => Some(next),
                        None => return Err(fail_and_roll_back(&published, other(format!("Cannot find a free file name for layer \"{layer_name}\"")))),
                    },
                };
            };
            published.push(PublishedFile::new(full_path.clone()));
            used_names.insert(key);
            plan.push((id, full_path.to_string_lossy().into_owned()));
        }

        let ctx = s.inline_edit_ctx();
        let edit_result = s.edit("Convert Smart Object to Linked", |doc, _| {
            let mut warnings = std::collections::BTreeSet::new();
            let mut old_contents = Vec::with_capacity(plan.len());
            for (id, path_str) in &plan {
                let cid = smart(doc, *id)?.contents_id;
                if !old_contents.contains(&cid) {
                    old_contents.push(cid);
                }
                restate_psd_placement(doc, *id)?;
                warnings.extend(unreadable_warp_note(doc, *id)?);
                let sm = smart_mut(doc, *id)?;
                sm.source = SmartSource::Linked { path: path_str.clone() };
                sm.source_size = None;
                sm.contents_id = SmartContentsId::fresh();
                detach_psd(doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?);
                warnings.extend(unapplied_filters(smart(doc, *id)?).iter().map(|name| unapplied_filter_warning(name)));
                refresh_link_or_fail_in(doc, *id, false, &ctx)?;
            }
            let remaining: Vec<(SmartContentsId, Vec<LayerId>)> = old_contents.into_iter().map(|cid| (cid, instances(doc, cid))).collect();
            Ok((doc.id, remaining, warnings))
        });

        let (parent, remaining, warnings) = match edit_result {
            Ok(ok) => ok,
            Err(err) => return Err(fail_and_roll_back(&published, err)),
        };

        let converted_layers: Vec<LayerId> = plan.iter().map(|(id, _)| *id).collect();
        for (contents_id, left) in remaining {
            if let Some(&keeper) = left.first() {
                for l in s.smart_links.iter_mut().filter(|l| l.parent == parent && l.contents_id == contents_id && converted_layers.contains(&l.layer)) {
                    l.layer = keeper;
                }
            } else {
                s.smart_links.retain(|l| l.parent != parent || l.contents_id != contents_id);
            }
        }

        let instances: Vec<u64> = plan.iter().map(|(id, _)| id.0).collect();
        let paths: Vec<String> = plan.iter().map(|(_, path_str)| crate::file_cmds::forward_slashes(path_str.clone())).collect();
        Ok(json!({"layer": first.0, "instances": instances, "paths": paths, "warnings": warnings}))
    }
}

/// How much a replacement's shape may differ from the frame's before the stretch is reported:
/// a tenth of a percent of the aspect ratio.
const SHAPE_SLACK: f64 = 1e-3;

/// The contents' box in source pixels: what the placement maps into the document, so the frame
/// the art stands in. Contents PhotoCraft can't decode itself (a native AI, PDF or EPS vector
/// with no display preview, #11529) keep the frame their PSD placed layer recorded.
///
/// This is also why the frame needs no extra state on the object: it is the placement of the current
/// source box, as durable across `.pcraft` and PSD saves as the transform and source it is read
/// from. With [`Fit::Contents`] [`fit_map`] maps each replacement's box exactly onto the box the
/// previous contents filled, so the frame is a fixed point of Replace Contents; with [`Fit::Cover`]
/// and [`Fit::Contain`] the next frame is the covering or contained box.
fn contents_frame(doc: &Document, sm: &SmartObject) -> Option<[f64; 4]> {
    source_box(doc, sm).or_else(|| placed_frame(sm))
}

/// The source-pixel frame a PSD placed layer records for its embedded file.
fn placed_frame(sm: &SmartObject) -> Option<[f64; 4]> {
    let placed = photocraft_io::smart_map::parse_sold(sm.psd_raw.as_ref()?.as_slice())?;
    let (w, h) = photocraft_io::smart_map::stored_size(&placed.descriptor)?;
    (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then_some([0.0, 0.0, w, h])
}

/// The map from the new contents' box onto the box the replaced contents filled: the frame in
/// source pixels, so composing it under the placement keeps the document frame exactly as it was
/// — position, rotation, size — for this replacement *and for every one after it*.
///
/// With [`Fit::Contents`] the scale is uniform when the two shapes match, and per-axis when they
/// don't: Photoshop's Replace Contents fills the frame ([`fit_replaced_contents`] reports the
/// stretch). [`Fit::Cover`] and [`Fit::Contain`] keep the new contents' shape, taking the larger or
/// the smaller of the two axis scales and centring the result on the frame; the frame a later
/// Replace Contents fills is then the box these contents were placed in. `None` when a box is
/// degenerate, so the caller keeps the placement and says so.
fn fit_map(old: [f64; 4], new: [f64; 4], fit: Fit) -> Option<Affine> {
    let [x0, y0, x1, y1] = old;
    let [u0, v0, u1, v1] = new;
    let (ow, oh, nw, nh) = (x1 - x0, y1 - y0, u1 - u0, v1 - v0);
    if [ow, oh, nw, nh].iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return None;
    }
    let (kx, ky) = (ow / nw, oh / nh);
    if [kx, ky].iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return None;
    }
    let (kx, ky) = match fit {
        Fit::Contents => (kx, ky),
        Fit::Cover => (kx.max(ky), kx.max(ky)),
        Fit::Contain => (kx.min(ky), kx.min(ky)),
        Fit::None => return Some(Affine::IDENTITY),
    };
    // Centred on the frame: for `Contents` the slack is zero on both axes.
    let (ex, ey) = ((ow - kx * nw) / 2.0, (oh - ky * nh) / 2.0);
    Some(Affine { m: [kx, 0.0, 0.0, ky, x0 + ex - kx * u0, y0 + ey - ky * v0] })
}

/// Whether the fit changes the placement at all: the new contents already sit in the frame, so
/// Replace Contents stays silent (and the transform stays exactly as it was, lossless).
fn already_fitted(m: &Affine) -> bool {
    let [a, b, c, d, e, f] = m.m;
    [(a - 1.0), b, c, (d - 1.0), e, f].iter().all(|v| v.abs() < 1e-9)
}

/// The fit's other half: `w`, the warp of the replaced contents, carried into the new contents'
/// source space over the box `box_new`, with `inv` the fit's inverse (the warp's output space
/// steps back while the placement carries the whole fit), so the warped art keeps spanning the
/// warped frame it spanned before instead of a fraction of it.
///
/// `rebase` maps the replaced contents' frame onto `box_new`. A custom mesh and a cylinder store
/// output points, so they are mapped by `rebase`: under the placement the warped outline then
/// lands on the box the fit placed the new contents in. With [`Fit::Contents`] that box is the
/// frame and `rebase` is `inv`. With [`Fit::Cover`] and [`Fit::Contain`] mapping by `inv` would
/// cancel the fit and stretch the new contents over the old outline, so the warped outline is
/// carried from the frame onto the covering or contained box instead.
///
/// [`photocraft_geom::warp`] stores its mesh knots normalised over `bounds` and its control points
/// as output coordinates, so a custom mesh and a cylinder have both mapped by `rebase`: the mesh's
/// relative shape holds over the new contents, and with [`Fit::Contents`] that is the exact
/// conjugation of the fit. A uniform fit leaves a preset's percentage bend exact too. A preset is
/// one Bezier patch (`to_mesh` splits it exactly), so a *stretched* fit stores it as that mesh, its
/// points mapped by `inv`, rather than keeping a bend percentage that would now measure the wrong
/// axis — the same way a rotated Warp commit stores a cylinder as its mesh. A cylinder stays a
/// cylinder under a fit, since a fit is axis-aligned and
/// [`crate::warp_cmds::cylinder_in_source`] follows the change of aspect in the ellipses' depth, so
/// a PSD save still writes `warpCylinder`.
///
/// A fit that only restates units (`units_only`: a PSD's stored size to the contents' pixels) keeps a
/// preset when its axis ratios differ by no more than the rounding of the two sizes to whole units
/// ([`MAX_ROUNDING_SLACK`] at most); any other fit is a stretch as soon as the ratios differ.
fn fit_warp(w: &Warp, inv: &Affine, rebase: &Affine, box_new: [f64; 4], units_only: bool) -> Option<Warp> {
    let by = |a: &Affine, p: [f64; 2]| [a.m[0] * p[0] + a.m[2] * p[1] + a.m[4], a.m[1] * p[0] + a.m[3] * p[1] + a.m[5]];
    // A fit that only restates units (`units_only`) has axis ratios that differ by the rounding of
    // either size to whole units (a stored size in points, the contents' pixels): up to half a unit
    // of each size per axis. When both sizes can be roundings of one shape, the fit is uniform and a
    // preset stays a preset; its bend then differs from the exact one by under a unit. The gap is
    // capped, so small contents don't pass a real stretch for rounding. A replacement of other
    // contents is no restatement: any difference in the axis ratios is a stretch there.
    let stretched = if units_only {
        let (w_px, h_px) = ((box_new[2] - box_new[0]).abs(), (box_new[3] - box_new[1]).abs());
        let (w_st, h_st) = (w_px / inv.m[0].abs(), h_px / inv.m[3].abs());
        // The aspect ratios a size may have had before it was rounded.
        let aspects = |w: f64, h: f64| ((w - 0.5).max(0.0) / (h + 0.5), (w + 0.5) / (h - 0.5).max(f64::MIN_POSITIVE));
        let ((lo_px, hi_px), (lo_st, hi_st)) = (aspects(w_px, h_px), aspects(w_st, h_st));
        let one_shape = lo_px <= hi_st && lo_st <= hi_px;
        let gap = (inv.m[0] - inv.m[3]).abs() / inv.m[0].abs().max(inv.m[3].abs());
        // A NaN (no sizes) is not within the slack.
        gap.is_nan() || gap > MAX_ROUNDING_SLACK || !one_shape || inv.m[1].abs() > 1e-9 || inv.m[2].abs() > 1e-9
    } else {
        (inv.m[0] - inv.m[3]).abs() > 1e-9 || inv.m[1].abs() > 1e-9 || inv.m[2].abs() > 1e-9
    };
    // A custom mesh's knots are normalised over its own bounds, which a PSD may store wider or
    // narrower than the contents' frame: they move with the points, so every source pixel keeps
    // the mesh parameter it had. `rebase` is axis-aligned with positive scales, so the mapped
    // corners stay ordered. Bounds that were the frame land on `box_new` up to rounding, and stay
    // exactly `box_new`.
    let [b0, b1] = by(rebase, [w.bounds[0], w.bounds[1]]);
    let [b2, b3] = by(rebase, [w.bounds[2], w.bounds[3]]);
    let rebased = [b0, b1, b2, b3];
    let tol = 1e-9 * (1.0 + box_new.iter().fold(0.0f64, |a, v| a.max(v.abs())));
    let rebased = if rebased.iter().zip(&box_new).all(|(a, b)| (a - b).abs() <= tol) { box_new } else { rebased };
    match w.style {
        WarpStyle::None => Some(Warp::none(box_new)),
        WarpStyle::Custom => match w.mesh.as_ref() {
            // The corner points are positions over the source box, not always knots of the mesh
            // (a placed warp stores them where they lie): the rebase is axis-aligned with positive
            // scales and keeps the knots, so they stay valid over `rebased` as they are.
            Some(m) => Some(Warp { corners: w.corners.clone(), ..Warp::custom(m.map_points(|p| by(rebase, p)), rebased) }),
            None => Some(Warp { bounds: rebased, ..w.clone() }),
        },
        WarpStyle::Cylinder => crate::warp_cmds::cylinder_in_source(w, &affine_homography(rebase), rebased),
        _ if stretched => Some(Warp::custom(w.to_mesh(4, 4).map_points(|p| by(inv, p)), rebased)),
        _ => Some(Warp { bounds: rebased, mesh: None, ..w.clone() }),
    }
}

/// The most the axis ratios of a units-only fit may differ ([`fit_warp`]) and still count as rounding.
const MAX_ROUNDING_SLACK: f64 = 0.05;

/// Places smart object `id`'s new contents against the frame its old contents filled, as `fit` says
/// ([`fit_map`]), and its warp with them ([`fit_warp`]). [`Fit::Contents`] fills the frame, keeping
/// its position, rotation and size: Photoshop's Replace Contents puts the new art where the old art
/// stood (#11529). [`Fit::Cover`] and [`Fit::Contain`] keep the new contents' shape and centre them
/// on the frame, at another size when the shapes differ. `frame` is the old box, measured before the
/// source was swapped. Every instance gets its own fit, since copies of one contents differ in
/// placement.
///
/// Returns what the caller must be told: a placement that had to be kept because a box couldn't be
/// measured, art of another shape being stretched to fill the frame, and a warp that could not
/// follow the fit. Contents whose shape matches the frame, and a replacement that changes nothing,
/// say nothing.
fn fit_replaced_contents(doc: &mut Document, id: LayerId, frame: Option<[f64; 4]>, fit: Fit) -> Result<Vec<String>> {
    let name = doc.layer(id).map(|l| l.name.clone()).unwrap_or_default();
    let kept =
        format!("layer \"{name}\": the frame of the replaced contents could not be measured, so its transform was kept: the new contents may not fit it");
    let (Some(old), Some(new)) = (frame, contents_frame(doc, smart(doc, id)?)) else { return Ok(vec![kept]) };
    let [x0, y0, x1, y1] = old;
    let [u0, v0, u1, v1] = new;
    let Some(m) = fit_map(old, new, fit) else { return Ok(vec![kept]) };
    if already_fitted(&m) {
        return Ok(Vec::new());
    }
    let (ow, oh, nw, nh) = (x1 - x0, y1 - y0, u1 - u0, v1 - v0);
    // The frame's shape against the contents': the fit is per-axis (a stretch) only when these differ.
    let shape = ((ow / oh) / (nw / nh) - 1.0).abs();
    // The frame onto the new contents' box, per axis: what a mesh's or a cylinder's output points
    // are carried by ([`fit_warp`]). `None` for `Contents`, where it is the fit's inverse itself.
    let rebase = match fit {
        Fit::Contents => None,
        _ => match fit_map(old, new, Fit::Contents).and_then(|c| c.inverse()) {
            Some(r) => Some(r),
            None => {
                return Ok(vec![format!(
                    "layer \"{name}\": the new contents' size is too far from the frame they replace to rescale the placement, so its transform was kept: the new contents may not fit it"
                )]);
            }
        },
    };
    let sm = smart_mut(doc, id)?;
    let warp_kept = compose_fit(sm, &m, rebase.as_ref(), new, false);
    let mut notes = Vec::new();
    if shape > SHAPE_SLACK && fit == Fit::Contents {
        notes.push(format!(
            "layer \"{name}\": the new contents are {nw:.0} × {nh:.0} px and the frame they replace is {ow:.0} × {oh:.0} px, so they are stretched to fill the frame"
        ));
    }
    if shape > SHAPE_SLACK && fit == Fit::Cover {
        let k = m.m[0];
        notes.push(format!(
            "layer \"{name}\": the new contents are {nw:.0} × {nh:.0} px and the frame they replace is {ow:.0} × {oh:.0} px, so at {pw:.0} × {ph:.0} px they cover it and extend past it; what extends past the frame is not cropped",
            pw = k * nw,
            ph = k * nh
        ));
    }
    if warp_kept {
        notes.push(format!(
            "layer \"{name}\": its warp could not be rescaled with the fit, so it still spans the replaced contents' source pixels: check Edit ▸ Transform ▸ Warp"
        ));
    }
    Ok(notes)
}

/// Composes fit `m` (from the contents' box `new` onto the frame) under `sm`'s placement, and its
/// warp with it ([`fit_warp`]). `rebase` maps the frame onto `new` for a [`Fit::Cover`] or
/// [`Fit::Contain`] fit; `None` takes the fit's own inverse, as a [`Fit::Contents`] fit does.
/// `units_only` says the fit restates units for the same art ([`restate_units`]), not a replacement.
/// Returns true when the fit has no inverse, so the warp was kept as it was and still spans the old
/// source space: the caller says so.
pub(super) fn compose_fit(sm: &mut SmartObject, m: &Affine, rebase: Option<&Affine>, new: [f64; 4], units_only: bool) -> bool {
    // A fit this extreme leaves the warp's source space: keep the warp and say so, rather than
    // leave it silently spanning the replaced contents' pixels.
    let inverse = m.inverse();
    let warp = match (&sm.warp, inverse) {
        (Some(w), Some(inv)) => fit_warp(w, &inv, rebase.unwrap_or(&inv), new, units_only),
        (Some(w), None) => Some(w.clone()),
        (None, _) => None,
    };
    match sm.perspective {
        None => sm.transform = snap_affine(sm.transform.mul(m)),
        Some(_) => {
            let h = placement(sm).mul(&affine_homography(m));
            set_placement(sm, h);
        }
    }
    let kept = sm.warp.is_some() && inverse.is_none();
    sm.warp = warp;
    kept
}

/// A placed layer opened from a PSD is placed by the size its `SoLd` record stores (`Sz  `), the
/// box its corners frame, and that size need not be its contents' pixel size: while the record is
/// kept, the file's own pixels show it. Once the record is dropped and the layer re-renders from
/// its contents (Edit Contents saved, Replace Contents, a relink, a copy with contents of its own),
/// the placement is first restated for the contents' pixels, so the art fills the frame the file
/// showed it in instead of being scaled by the two sizes' ratio and shifted off it (#10553).
///
/// `None` when there is nothing to restate: no `SoLd` record, contents that can't be measured, or
/// a stored size that already is the contents' pixel size (every file PhotoCraft writes), so the
/// placement stays exactly as it was.
pub(super) fn psd_units_fit(doc: &Document, sm: &SmartObject) -> Option<(Affine, [f64; 4])> {
    units_fit(sm, || {
        // A native vector's preview frame is the exact (possibly fractional) size PhotoCraft stores;
        // its rounded display canvas must not stand in for it.
        preview_frame_box(doc, sm).or_else(|| source_box(doc, sm))
    })
}

/// [`psd_units_fit`] for a caller that has measured the contents' box already (`measured`, from
/// [`source_box`]): the fit comes from that measurement instead of reading the source again, so a
/// linked file replaced in between can't give the two different sizes.
pub(super) fn psd_units_fit_measured(doc: &Document, sm: &SmartObject, measured: [f64; 4]) -> Option<(Affine, [f64; 4])> {
    units_fit(sm, || preview_frame_box(doc, sm).or(Some(measured)))
}

/// [`psd_units_fit`] with the contents' box from `pixels`, asked for only when there is a record.
pub(super) fn units_fit(sm: &SmartObject, pixels: impl FnOnce() -> Option<[f64; 4]>) -> Option<(Affine, [f64; 4])> {
    // A linked file's size is recorded once the layer was drawn from the file: from then on its
    // placement is in the file's pixels, also when the file changes size on disk.
    if matches!(sm.source, SmartSource::Linked { .. }) && sm.source_size.is_some() {
        return None;
    }
    let stored = placed_frame(sm)?;
    let pixels = pixels()?;
    let m = fit_map(stored, pixels, Fit::Contents)?;
    (!already_fitted(&m) && m.inverse().is_some()).then_some((m, pixels))
}

/// Restates `sm`'s placement for its contents' pixels ([`psd_units_fit`]) and keeps its PSD record,
/// whose stored size becomes the pixel size, so the two still agree and a later call changes
/// nothing. `pixels` gives the contents' box. Every render from the contents starts here (#27064).
pub(super) fn restate_keeping_record(sm: &mut SmartObject, pixels: impl FnOnce(&SmartObject) -> Option<[f64; 4]>) {
    if let Some((m, pixels)) = units_fit(sm, || pixels(sm))
        && rebase_record(sm, pixels)
    {
        restate_units(sm, &m, pixels);
    }
}

/// Composes `m`, a fit that only restates `sm`'s placement in the units of its contents' `pixels`
/// ([`units_fit`]), and keeps its imported Puppet Warp meshes: the art lands where it did, so a mesh
/// (document pixels) made for the placement before still fits the one after, and its saved placement
/// follows. The saved placement of a mesh made for another one is restated too: left in the old
/// units, it could equal the new placement by chance, and the mesh would be drawn where it doesn't fit.
pub(super) fn restate_units(sm: &mut SmartObject, m: &Affine, pixels: [f64; 4]) {
    let before = sm.placement_json();
    compose_fit(sm, m, None, pixels, true);
    let after = sm.placement_json();
    if after == before {
        return;
    }
    for f in sm.smart_filters.iter_mut().filter(|f| f.command == crate::distort_cmds::PUPPET_SMART) {
        if let Some(mesh) = f.params.get_mut("mesh").and_then(Value::as_object_mut)
            && let Some(made_for) = mesh.get("placement")
        {
            let restated = if *made_for == before { Some(after.clone()) } else { restated_placement(made_for, m, pixels) };
            match restated {
                Some(placement) => mesh.insert("placement".into(), placement),
                None => mesh.remove("placement"),
            };
        }
    }
}

/// `placement` ([`SmartObject::placement_json`]) restated as [`restate_units`] does; `None` when it
/// can't be read.
fn restated_placement(placement: &Value, m: &Affine, pixels: [f64; 4]) -> Option<Value> {
    let transform = Affine { m: serde_json::from_value(placement.get("transform")?.clone()).ok()? };
    let mut sm = SmartObject::new(SmartSource::Linked { path: String::new() }, transform, None);
    sm.perspective = serde_json::from_value(placement.get("perspective")?.clone()).ok()?;
    sm.warp = serde_json::from_value(placement.get("warp")?.clone()).ok()?;
    compose_fit(&mut sm, m, None, pixels, true);
    Some(sm.placement_json())
}

/// Makes `pixels` the stored size of `sm`'s PSD record. False when the record was left as it is.
pub(super) fn rebase_record(sm: &mut SmartObject, [x0, y0, x1, y1]: [f64; 4]) -> bool {
    let rebased = sm.psd_raw.as_ref().and_then(|raw| photocraft_io::smart_map::rebase_sold_size(raw, (x1 - x0, y1 - y0)));
    let changed = rebased.is_some();
    if let Some(raw) = rebased {
        sm.psd_raw = Some(Arc::new(raw));
    }
    changed
}

/// Follows a [`rebase_record`] of a layer from `old_raw` to `new_raw` in every placed block it kept
/// from the PSD (`SoLd`, `SoLE`): a save may write them all, and they must agree on the stored
/// `size`. A block that is the record stays the record; another keeps its own metadata.
pub(super) fn rebase_placed_blocks(blocks: &mut [([u8; 4], Arc<Vec<u8>>)], old_raw: Option<&Arc<Vec<u8>>>, new_raw: Option<&Arc<Vec<u8>>>, size: (f64, f64)) {
    for (_, data) in blocks.iter_mut().filter(|(key, _)| matches!(key, b"SoLd" | b"SoLE")) {
        if let (Some(old_raw), Some(new_raw)) = (old_raw, new_raw)
            && Arc::ptr_eq(data, old_raw)
        {
            *data = new_raw.clone();
        } else if let Some(rebased) = photocraft_io::smart_map::rebase_sold_size(data, size) {
            *data = Arc::new(rebased);
        }
    }
}

/// [`rebase_placed_blocks`] after a redraw that may have rebased `old_raw`, the record before it.
pub(super) fn follow_rebased_record(blocks: &mut [([u8; 4], Arc<Vec<u8>>)], old_raw: Option<&Arc<Vec<u8>>>, sm: &SmartObject) {
    let (Some(old), Some(new)) = (old_raw, sm.psd_raw.as_ref()) else { return };
    if !Arc::ptr_eq(old, new)
        && let Some([x0, y0, x1, y1]) = placed_frame(sm)
    {
        rebase_placed_blocks(blocks, old_raw, sm.psd_raw.as_ref(), (x1 - x0, y1 - y0));
    }
}

/// `layer`'s placement restated for contents of size `frame`, then its PSD record dropped: for a
/// caller that is about to give it contents of that size. Without a `frame` the placement stays.
pub fn detach_psd_in_frame(layer: &mut Layer, frame: Option<(f64, f64)>) {
    if let LayerContent::Smart(sm) = &mut layer.content
        && let Some((m, pixels)) = units_fit(sm, || frame.map(|(w, h)| [0.0, 0.0, w, h]))
    {
        restate_units(sm, &m, pixels);
    }
    detach_psd(layer);
}

/// `layer`'s placement restated for the pixels of the contents it still has in `doc`, then its PSD
/// record dropped: for a caller that is about to give it other contents.
pub fn detach_psd_in_pixels(doc: &Document, layer: &mut Layer) {
    if let LayerContent::Smart(sm) = &mut layer.content
        && let Some((m, pixels)) = psd_units_fit(doc, sm)
    {
        restate_units(sm, &m, pixels);
    }
    detach_psd(layer);
}

/// [`psd_units_fit`] applied to smart object `id` of `doc`, before its PSD record is dropped.
fn restate_psd_placement(doc: &mut Document, id: LayerId) -> Result<()> {
    if let Some((m, pixels)) = psd_units_fit(doc, smart(doc, id)?) {
        restate_units(smart_mut(doc, id)?, &m, pixels);
    }
    Ok(())
}

/// The layers Replace Contents and Relink to File change when they run on `id`: every instance
/// that shares its contents, so a locked copy is not rewritten through an unlocked one (#26177).
pub(super) fn replace_targets_of(s: &Session, id: LayerId) -> Result<Vec<LayerId>> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    Ok(instances(doc, smart(doc, id)?.contents_id))
}

/// [`replace_targets_of`] for the layer `p` names (`layer`, else the active layer).
pub(super) fn replace_targets(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    replace_targets_of(s, layer_param(s, p)?)
}

pub(super) fn replace_contents(s: &mut Session, p: &Value) -> Result<Value> {
    let path = path_param("layer.smartObjects.replaceContents", p)?.to_string();
    Fit::from_params("layer.smartObjects.replaceContents", p)?; // refuse a bad `fit` before reading the file
    let bytes = photocraft_format::read_file(std::path::Path::new(&path)).map_err(|e| other(format!("can't read {path}: {e}")))?;
    // As the host splits it: on Unix a `\` is part of the file's name.
    let name = std::path::Path::new(&path).file_name().and_then(|n| n.to_str()).unwrap_or(&path);
    replace_contents_from_bytes(s, p, name, bytes)
}

/// Replace Contents with a file the caller already read, for the smart object `p` names (`layer`,
/// else the active layer) and placed as its `fit` says ([`Fit`]): the body of the command minus its
/// ambient path read (#8061).
pub fn replace_contents_from_bytes(s: &mut Session, p: &Value, file_name: &str, bytes: Vec<u8>) -> Result<Value> {
    let fit = Fit::from_params("layer.smartObjects.replaceContents", p)?;
    // Without `layer` the active object is the target: refuse an ambiguous selection before any edit, as the
    // command's own precondition does (the workspace-read path calls this without it).
    if crate::commands::explicit_layer(s, p)?.is_none() {
        super::one_selected_for_replace(s).map_err(EngineError::Other)?;
    }
    let id = layer_param(s, p)?;
    replace_contents_fit(s, id, file_name, bytes, fit)
}

/// Replace Contents from a file's name and bytes: what the desktop and web file pickers hand over.
pub fn replace_contents_bytes(s: &mut Session, id: LayerId, file_name: &str, bytes: Vec<u8>) -> Result<Value> {
    replace_contents_fit(s, id, file_name, bytes, Fit::Contents)
}

/// [`replace_contents_bytes`] with the new contents placed as `fit` says.
pub fn replace_contents_fit(s: &mut Session, id: LayerId, file_name: &str, bytes: Vec<u8>, fit: Fit) -> Result<Value> {
    super::lock_all(s, &replace_targets_of(s, id)?)?;
    decode_source(file_name, &bytes)?; // fail before touching the document
    set_shared_source(s, id, "Replace Contents", false, SmartSource::Embedded { file_name: file_name.to_string(), bytes: Arc::new(bytes) }, Some(fit), false)
}

/// Image › Variables Pixel Replacement on a smart object (#18043): `id` alone gets `source` as its
/// contents, placed by `transform`. The layer stays a smart object and its smart filters re-render
/// over the new contents. Other instances sharing its contents keep theirs, so the layer gets
/// contents of its own. The old warp, Distort/Perspective and stack mode belonged to the old
/// contents and are cleared (not measured in the reference application).
pub(crate) fn replace_placed_contents(
    doc: &mut Document,
    id: LayerId,
    source: SmartSource,
    transform: photocraft_geom::Affine,
    ctx: &crate::jobs::JobCtx,
) -> Result<()> {
    let sm = smart_mut(doc, id)?;
    sm.contents_id = SmartContentsId::fresh();
    sm.source = source;
    sm.vector_preview = None;
    sm.transform = transform;
    sm.perspective = None;
    sm.warp = None;
    sm.stack_mode = None;
    detach_psd(doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?);
    super::rendering::refresh_or_fail_in(doc, id, ctx)
}

/// The file name and bytes of smart object `id`'s contents.
pub fn contents_of(doc: &Document, id: LayerId) -> Result<(String, Arc<Vec<u8>>)> {
    source_bytes(&doc.metadata, &smart(doc, id)?.source).ok_or_else(|| other("the smart object's contents are unavailable"))
}

/// Writes the smart object's file as it is. To a path with another extension (a `.png` for
/// `.psb` or `.pcraft` contents) the contents are opened and exported in that format instead.
pub(super) fn export_contents(s: &mut Session, p: &Value) -> Result<Value> {
    let path = path_param("layer.smartObjects.exportContents", p)?;
    let id = layer_param(s, p)?;
    let (name, bytes) = contents_of(&s.active().ok_or(EngineError::NoDocument)?.doc, id)?;
    let ext = |f: &str| {
        let e = std::path::Path::new(f).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
        e.map(|e| match e.as_str() {
            "jpeg" => "jpg".to_string(),
            "tiff" => "tif".to_string(),
            _ => e,
        })
    };
    if ext(path).is_none() || ext(path) == ext(&name) {
        crate::file_cmds::write_file(path, &bytes)?;
        return Ok(json!({"path": path, "fileName": name, "bytes": bytes.len(), "converted": false}));
    }
    let (contents, mut warnings) = decode_source_with_warnings(&name, &bytes)?;
    let r = photocraft_io::export(&contents, path, &photocraft_io::ExportOptions { read_linked_files: s.authorize.is_none(), ..Default::default() })
        .map_err(|e| other(format!("can't export the contents as {}: {e}", base_name(path))))?;
    crate::file_cmds::write_file(path, &r.bytes)?;
    warnings.extend(r.warnings);
    Ok(json!({"path": path, "fileName": name, "bytes": r.bytes.len(), "converted": true, "warnings": warnings}))
}

/// The smart object Edit Contents opens: `layer`, else the top-most selected smart object.
pub(super) fn edit_target(s: &Session, p: &Value) -> Result<LayerId> {
    fn holds_smart(l: &photocraft_doc::Layer) -> bool {
        l.children().is_some_and(|c| c.iter().any(|l| matches!(l.content, LayerContent::Smart(_)) || holds_smart(l)))
    }
    // Without `layer`, the top-most selected smart object is the one opened, whichever layer is active (#18464). A
    // selected group that holds a smart object was not measured: the active layer still decides there.
    let top_selected = s.active().filter(|_| p.get("layer").is_none_or(Value::is_null)).and_then(|st| {
        let selected = st.selected_layers();
        let layers = st.doc.walk();
        if layers.iter().any(|(_, _, l)| selected.contains(&l.id) && holds_smart(l)) {
            return None;
        }
        layers.iter().rev().find(|(_, _, l)| selected.contains(&l.id) && matches!(l.content, LayerContent::Smart(_))).map(|(_, _, l)| l.id)
    });
    match top_selected {
        Some(id) => Ok(id),
        None => layer_param(s, p),
    }
}

pub(super) fn edit_contents(s: &mut Session, p: &Value) -> Result<Value> {
    let id = edit_target(s, p)?;
    // Refused before anything opens (#18460).
    super::lock_all(s, &[id])?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let parent = st.doc.id;
    let contents_id = smart(&st.doc, id)?.contents_id;
    // Already open for editing: switch to that document rather than opening another copy.
    if let Some(index) =
        s.smart_links.iter().find(|l| l.parent == parent && l.contents_id == contents_id).and_then(|l| s.documents().iter().position(|d| d.doc.id == l.child))
    {
        s.set_active(index);
        return Ok(json!({"document": index, "parentLayer": id.0}));
    }
    let source = &smart(&st.doc, id)?.source;
    let (name, bytes) = authorized_source_bytes(s, "layer.smartObjects.editContents", &st.doc.metadata, source)?
        .ok_or_else(|| other("the smart object's contents are unavailable"))?;
    let (mut child, warnings) = decode_source_with_warnings(&name, &bytes)?;
    // Bundles keep their document id; each open copy needs its own.
    child.id = DocId::fresh();
    child.name = name;
    let opened_size = child.size;
    let index = s.add_document(child, None);
    // The contents have no Save path, but their relative links still resolve against the file
    // they were embedded from (#12239).
    // Only while the object still holds the embedded bytes the origin was recorded for: after
    // Replace Contents, Relink or Convert to Linked the contents no longer come from that file,
    // and Undo of that step puts the same bytes back.
    let origin = s.smart_origin(parent, contents_id, &bytes);
    if let (Some(origin), Some(st)) = (origin, s.docs.get_mut(index)) {
        st.link_base = Some(origin);
        // Opening looked at the links before they could be resolved: look again, so a file that changed since shows
        // as out of date.
        crate::link_watch::note_opened(s, index);
    }
    // Admission may replace an ID already owned by another open document.
    let child_id = s.documents().get(index).ok_or(EngineError::NoDocument)?.doc.id;
    s.smart_links.retain(|l| l.child != child_id);
    s.smart_links.push(SmartLink { child: child_id, parent, layer: id, contents_id, opened_size });
    Ok(json!({"document": index, "parentLayer": id.0, "warnings": warnings}))
}

/// The source box the parent currently places. A PSD's stored size already defines that
/// box, so fit the saved child directly to it. For native contents only the manifest is
/// needed, and a link's recorded size avoids rereading a file that may have changed.
fn parent_frame(doc: &Document, sm: &SmartObject, opened_size: photocraft_geom::Size) -> Option<[f64; 4]> {
    if let Some(frame) = placed_frame(sm) {
        return Some(frame);
    }
    let size = match &sm.source {
        SmartSource::Linked { .. } => sm.source_size.unwrap_or(opened_size),
        SmartSource::Embedded { bytes, .. } if photocraft_format::is_pcraft(bytes) => photocraft_format::read_manifest(bytes).ok()?.document.size,
        SmartSource::Embedded { .. } => return source_box(doc, sm),
    };
    Some([0.0, 0.0, f64::from(size.width), f64::from(size.height)])
}

/// The file name and new bytes of an embedded PNG whose edited contents `child` a PNG still holds (#27006); `None` for
/// any other contents, which are stored in PhotoCraft's own format so that nothing in them is lost.
fn png_contents(parent: &Document, contents_id: SmartContentsId, child: &Document) -> Option<(String, Vec<u8>)> {
    let first = *instances(parent, contents_id).first()?;
    let (name, bytes) = match &smart(parent, first).ok()?.source {
        SmartSource::Embedded { file_name, bytes } => (file_name.clone(), bytes.as_slice()),
        // A file embedded in an opened PSD; one linked on disk has no such block.
        SmartSource::Linked { path } => photocraft_io::linked::embedded_payload(&parent.metadata, path)?,
    };
    let is_png = bytes.starts_with(b"\x89PNG\r\n\x1a\n") && name.to_ascii_lowercase().ends_with(".png");
    if !is_png || !fits_png(child) {
        return None;
    }
    // An export that had to change or drop something says so in its warnings.
    // The file's `sTER` stereo pairing, which `fits_png` lets through, is written back as File › Save writes it.
    let mut opts = photocraft_io::ExportOptions::default();
    photocraft_io::apply_file_encoding(child, &mut opts.encode);
    photocraft_io::export(child, "png", &opts).ok().filter(|r| r.warnings.is_empty()).map(|r| (name, r.bytes))
}

/// Whether a PNG holds all of `doc`: one plain pixel layer inside the canvas (clear beyond it), in RGB or Grayscale at 8 or 16 bits, and
/// nothing else set in the layer or the document. Comparing with a bare layer and a bare document covers every other
/// property, a later one too. Not counted as lost: the layer's name and locks, the selection, the unsaved
/// [`Document::first_ids`], and a stereo PNG's `sTER` mark, which the export writes again.
fn fits_png(doc: &Document) -> bool {
    let [layer] = &doc.layers[..] else { return false };
    let LayerContent::Raster(pixels) = &layer.content else { return false };
    let bare_layer = Layer { id: layer.id, locks: layer.locks, ..Layer::new(layer.name.clone(), layer.content.clone()) };
    let bare = Document {
        id: doc.id,
        resolution_dpi: doc.resolution_dpi,
        icc_profile: doc.icc_profile.clone(),
        layers: doc.layers.clone(),
        selection: doc.selection.clone(),
        first_ids: doc.first_ids.clone(),
        // The PNG's `sTER` pairing is written again on export; any other remembered encoding setting is not.
        file_encoding: photocraft_doc::FileEncoding { png_stereo: doc.file_encoding.png_stereo, ..Default::default() },
        metadata: Metadata { xmp: doc.metadata.xmp.clone(), exif: doc.metadata.exif.clone(), text: doc.metadata.text.clone(), ..Default::default() },
        ..Document::new(doc.name.clone(), doc.size, doc.mode, doc.depth)
    };
    matches!(doc.mode, ColorMode::Rgb | ColorMode::Grayscale)
        && matches!(doc.depth, SampleType::U8 | SampleType::U16)
        // Only a clear default leaves everything outside the canvas empty: with an opaque one `covered_bounds` is just
        // where pixels differ from it, and the default's own area beyond the canvas would be lost.
        && pixels.default_is_clear()
        && doc.bounds().contains_rect(&pixels.covered_bounds())
        && *layer == bare_layer
        && *doc == bare
}

/// Writes an Edit Contents document back into all its parent instances (one undoable step in the
/// parent) and marks it saved, unless it has a file of its own, which this doesn't write. Returns
/// `None` if `index` isn't an Edit Contents document, else the warnings for the instances it
/// re-rendered (a PSD warp that could not be read, #10518, or a kept filter that is not applied,
/// #28028).
pub fn commit_child(s: &mut Session, index: usize) -> Result<Option<Vec<String>>> {
    let Some(st) = s.docs.get(index) else { return Ok(None) };
    let child = st.doc.clone();
    let Some(link) = s.smart_links.iter().find(|l| l.child == child.id).copied() else { return Ok(None) };
    let parent = s.docs.iter().position(|d| d.doc.id == link.parent).ok_or_else(|| other("the smart object's document was closed"))?;
    // The contents' own file once they were saved as one, else the file they came from.
    let link_base = st.link_path().map(str::to_owned);
    let png = s.docs.get(parent).and_then(|st| png_contents(&st.doc, link.contents_id, &child));
    let (png_name, bytes) = match png {
        Some((name, bytes)) => (Some(name), Arc::new(bytes)),
        None => (None, Arc::new(encode_source(&child)?)),
    };
    // Drawn anew from the new contents, so with the preference of now (#28338).
    let preference = photocraft_geom::Interpolation::parse_all(s.prefs().general.image_interpolation.name());
    let prev = s.active;
    let used = s.use_order();
    s.active = Some(parent);
    s.note_active_change();
    let r = s.edit("Update Smart Objects", |doc, _| {
        let ids = instances(doc, link.contents_id);
        if ids.is_empty() {
            return Err(other("the smart object's instances were removed"));
        }
        let new = [0.0, 0.0, f64::from(child.size.width), f64::from(child.size.height)];
        let mut warnings = Vec::new();
        for id in ids {
            warnings.extend(unreadable_warp_note(doc, id)?);
            // Its masks move from the box it was drawn in (the object as it is now, kept here) onto the one the preference of
            // now draws the new contents in, once the fit below has set their placement.
            let method = smart(doc, id)?.interpolation.unwrap_or(preference);
            let framed = doc.layer(id).ok_or(EngineError::NoLayer(id))?.frame.is_some();
            let mut previous = smart(doc, id)?.clone();
            previous.cache = None;
            for told in unapplied_filters(smart(doc, id)?).iter().map(|name| unapplied_filter_warning(name)) {
                if !warnings.contains(&told) {
                    warnings.push(told);
                }
            }
            let old = parent_frame(doc, smart(doc, id)?, link.opened_size);
            let sm = smart_mut(doc, id)?;
            // The fit that took the new contents' units onto the old ones, for the masks' map below.
            let mut fit = Affine::IDENTITY;
            if let Some(m) = old.and_then(|frame| fit_map(frame, new, Fit::Contents))
                && !already_fitted(&m)
                && m.inverse().is_some()
            {
                fit = m;
                // Contents still as large as they were opened: only the PSD's stored size differs.
                if sm.psd_raw.is_some() && child.size == link.opened_size {
                    restate_units(sm, &m, new);
                } else {
                    compose_fit(sm, &m, None, new, false);
                }
            }
            let name = match &sm.source {
                SmartSource::Embedded { file_name, .. } => file_name.as_str(),
                SmartSource::Linked { .. } => child.name.as_str(),
            };
            let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
            let file_name = png_name.clone().unwrap_or_else(|| format!("{stem}.pcraft"));
            sm.source = SmartSource::Embedded { file_name, bytes: bytes.clone() };
            sm.drawn_interpolation = Some(preference);
            sm.source_size = None;
            detach_psd(doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?);
            let map = if framed { None } else { crate::transform_cmds::box_map(doc, &previous, smart(doc, id)?, &fit, method) };
            let fmt = doc.pixel_format();
            crate::transform_cmds::follow_box_map(fmt, doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?, map, method)?;
            refresh_or_fail(doc, id)?;
        }
        Ok(warnings)
    });
    s.active = prev;
    s.note_active_change();
    s.restore_use_order(used);
    let warnings = r?;
    // The saved contents are still the file's contents, edited, so the origin applies to them too.
    // The entry for the earlier bytes stays: Undo of the update puts those bytes back.
    if let Some(origin) = link_base {
        s.note_smart_origin(link.parent, link.contents_id, origin, &bytes);
    }
    // Contents saved as a file of their own stay changed: that file doesn't hold these edits (#27790).
    if let Some(st) = s.docs.get_mut(index)
        && st.path.is_none()
    {
        st.saved_revision = st.revision;
    }
    Ok(Some(warnings))
}

/// Called before a document closes: drops its Edit Contents links. Closing an Edit Contents
/// document discards its unsaved edits, as `file.close` does for any document (#17250); saving it
/// ([`commit_child`]) is what updates the smart object.
pub(crate) fn on_close(s: &mut Session, index: usize) {
    let Some(st) = s.docs.get(index) else { return };
    let id = st.doc.id;
    s.smart_links.retain(|l| l.child != id && l.parent != id);
    // Decoded sources are shared by content hash across documents, so the closing document's
    // can't be told apart: drop them all. Other documents decode again on their next re-render.
    if s.docs.get(index).is_some_and(|st| st.doc.walk().iter().any(|(_, _, l)| matches!(l.content, LayerContent::Smart(_)))) {
        super::purge_source_cache();
    }
}

pub(super) fn is_smart_child(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if s.smart_links.iter().any(|l| l.child == d.doc.id) { Ok(()) } else { Err("this document isn't smart object contents".into()) }
}

pub(super) fn update_all(s: &mut Session) -> Result<Value> {
    let ids: Vec<LayerId> = s
        .active()
        .ok_or(EngineError::NoDocument)?
        .doc
        .walk()
        .into_iter()
        .filter(|(_, _, l)| matches!(&l.content, LayerContent::Smart(sm) if matches!(sm.source, SmartSource::Linked { .. })))
        .map(|(_, _, l)| l.id)
        .collect();
    let mut updated = Vec::new();
    let mut warnings = Vec::new();
    s.edit("Update All Modified Smart Objects", |doc, _| {
        for id in &ids {
            // Read before the re-render, which draws a copy with an unreadable PSD warp flat (#10518).
            let note = unreadable_warp_note(doc, *id)?;
            if refresh_modified(doc, *id)? {
                updated.push(id.0);
                warnings.extend(note);
            }
        }
        Ok(())
    })?;
    Ok(json!({"updated": updated, "warnings": warnings}))
}

#[cfg(test)]
#[path = "edit_contents_keeps_format_tests.rs"]
mod edit_contents_keeps_format_tests;
#[cfg(test)]
#[path = "edit_contents_topmost_tests.rs"]
mod edit_contents_topmost_tests;
#[cfg(test)]
#[path = "embed_linked_same_file_tests.rs"]
mod embed_linked_same_file_tests;

#[cfg(test)]
#[path = "replace_layer_name_tests.rs"]
mod replace_layer_name_tests;

#[cfg(test)]
#[path = "relink_layer_name_tests.rs"]
mod relink_layer_name_tests;
