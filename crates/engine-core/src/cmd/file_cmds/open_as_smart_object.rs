//! File › Open as Smart Object… (#11678): a file opens as a new untitled document with the file's
//! size, resolution, colour mode, bit depth and profile, holding one embedded smart object layer.
//!
//! The layer is built as File › Place Embedded builds one (an embedded smart object at the file's own
//! size and position `0, 0`; an SVG whose page has a physical size is scaled to fill the document) and put
//! into the document before it is admitted, so the opening snapshot already shows it.
//!
//! With `imageSequence` (#28421) the numbered run the file belongs to opens instead: one untitled document
//! "Untitled-N" holding a smart object whose contents are a document with a video layer of every frame.

use super::open::import_result_for_open;
use super::paths::{absolute_path, file_name, name_after_highest, read_file, stem};
use super::{Affine, Arc, Document, EngineError, Layer, LayerContent, Result, Session, SmartObject, SmartSource, Value, flattened_checked, json, str_param};
use crate::color_cmds::ColorExt;
use crate::jobs::{JobCtx, OpenSource, PendingPsdPreflight, SourceFingerprint, Started};
use crate::layer_place::Place;

const CMD: &str = "file.openAsSmartObject";

/// The history step's name.
const LABEL: &str = "Open As Smart Object";

/// Opens the file as a document holding one embedded smart object. The read, decode and flatten
/// run on the job's worker (inline under `execute`); the document is built, given File › Open's
/// colour policy and admitted, or held for its profile prompt, when the job is applied. The reply
/// has the shape of File › Open's job: `{document, docId, name, layer, warnings, color}`, or
/// `{held, name, warnings, color, smartObject}` while the profile prompt waits, or
/// `{pendingPreflight, …}` while File › Open's memory prompt waits (#12262).
pub(super) fn open_as_smart_object(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path", CMD)?.to_string();
    let opts = import_options(s.prefs());
    if let Some(fps) = sequence_rate(p)? {
        return open_sequence(s, path, fps, opts);
    }
    let name = file_name(&path);
    // An interactive caller (the app) asks before opening a PSD that had damaged data, and before
    // opening a PSD or layered TIFF over the soft memory limit, as File › Open does.
    let interactive = p.get("confirmDamage").and_then(Value::as_bool).unwrap_or(false);
    let test_memory = photocraft_io::memory::TestMemoryScope::capture();
    crate::jobs::run(
        s,
        &format!("Opening {name}"),
        false,
        move |ctx| {
            let _test_memory = test_memory.enter();
            ctx.progress(0.0, "Reading");
            let bytes = Arc::new(read_file(&path)?);
            ctx.check()?;
            let outcome = decode(ctx, &name, bytes, &opts, interactive)?;
            Ok((name, path, outcome))
        },
        move |s, (name, path, outcome)| finish(s, &name, Some(&absolute_path(&path)), outcome, interactive),
    )
}

/// File › Open as Smart Object's memory prompt answered with Open (`file.approveMemory`): the
/// command's job again, on the file the prompt held, with File › Open's one-shot approval of that
/// file's estimate. The result is the command's, so the file still opens as a smart object.
pub(super) fn start_approved(s: &mut Session, preflight: PendingPsdPreflight, background: bool) -> Result<Started> {
    let PendingPsdPreflight { name, source, fingerprint, required, confirm_damage, origin, .. } = preflight;
    // The prompt holds the bytes that were read, the ones that become the embedded source.
    let OpenSource::Bytes(bytes) = source else {
        return Err(EngineError::Other(format!("{name}: the file to open as a smart object is no longer held")));
    };
    if !fingerprint.matches_source(&OpenSource::Bytes(Arc::clone(&bytes))) {
        return Err(EngineError::SourceChanged { name });
    }
    let mut opts = import_options(s.prefs());
    opts.psd_high_memory_approved = true;
    opts.psd_approved_estimate = Some(required);
    let label = format!("Opening {name}");
    let params = json!({"name": name.as_str()});
    let test_memory = photocraft_io::memory::TestMemoryScope::capture();
    s.start_job_with_spawn(
        CMD,
        params,
        &label,
        false,
        background,
        move |ctx| {
            let _test_memory = test_memory.enter();
            let outcome = decode(ctx, &name, bytes, &opts, confirm_damage)?;
            Ok((name, outcome))
        },
        move |s, (name, outcome)| finish(s, &name, origin.as_deref(), outcome, confirm_damage),
    )
}

/// File › Open's import options, upright even with Ignore Rotation Metadata on (#25913): the smart object re-decodes
/// its embedded source upright, so its first contents must be upright too.
fn import_options(prefs: &crate::prefs::Preferences) -> photocraft_io::ImportOptions {
    photocraft_io::ImportOptions { ignore_rotation: false, ..crate::jobs::import_options(prefs) }
}

/// What the job's worker hands to its apply step.
enum Outcome {
    /// The file decoded and flattened.
    Decoded(Box<Decoded>),
    /// A PSD or layered TIFF over the soft memory limit, read for an interactive caller: the
    /// apply step queues File › Open's memory prompt for it, holding the bytes read.
    NeedsApproval { required: u64, soft_limit: u64, hard_limit: u64, available_ram: Option<u64>, bytes: Arc<Vec<u8>> },
}

/// A decoded file: the import, the file as one image (the smart object's rendered contents), the
/// file's bytes (its embedded source) and whether an interactive caller is asked about damage.
struct Decoded {
    r: photocraft_io::ImportResult,
    pixels: photocraft_raster::Surface,
    bytes: Arc<Vec<u8>>,
    /// The smart object's placement in its source's pixels: the identity, or the scale that fits an SVG to the document.
    placement: Affine,
    damaged: bool,
}

/// The worker's decode and flatten of `bytes`. A memory refusal an interactive caller can answer
/// becomes [`Outcome::NeedsApproval`]; any other caller keeps the typed refusal.
fn decode(ctx: &JobCtx, name: &str, bytes: Arc<Vec<u8>>, opts: &photocraft_io::ImportOptions, interactive: bool) -> Result<Outcome> {
    ctx.progress(0.05, "Decoding");
    let (r, damaged) = match import_result_for_open(name, &bytes, opts) {
        Ok(imported) => imported,
        Err(EngineError::PsdApprovalRequired { required, soft_limit, hard_limit, available_ram, .. }) if interactive => {
            return Ok(Outcome::NeedsApproval { required, soft_limit, hard_limit, available_ram, bytes });
        }
        Err(e) => return Err(e),
    };
    ctx.check()?;
    ctx.progress(0.9, "Flattening");
    let pixels = flattened_checked(&r.document, r.document.pixel_format(), CMD)?;
    let placement = svg_fit_placement(name, &bytes, r.document.size)?;
    // The fit may have parsed a physical-size page again, which can't be stopped part-way: stop before the apply.
    ctx.check()?;
    Ok(Outcome::Decoded(Box::new(Decoded { r, pixels, bytes, placement, damaged: interactive && damaged })))
}

/// The placement that makes an SVG or SVGZ smart object fill its document. File › Open sizes a page given in inches,
/// centimetres, millimetres, points or picas at 72 pixels to the inch, but the smart object measures its source at one
/// pixel to each unit, so the identity placement would draw the artwork larger than the document. Every other source
/// keeps the identity; a page whose root tag gives no physical size is settled from that tag, without a second parse.
/// The size of a physical page comes from the parser File › Open uses, so a page too large for the smart object's render
/// budget at one pixel to each unit is fitted too; a failure to read it is an error, not the identity.
fn svg_fit_placement(name: &str, bytes: &[u8], document: photocraft_geom::Size) -> Result<Affine> {
    let identity = Affine { m: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] };
    if !photocraft_io::is_svg_input(name, bytes) {
        return Ok(identity);
    }
    let source = photocraft_io::svg::physical_page_unit_size(bytes).map_err(|e| crate::error::io_open_error(name, e))?;
    Ok(source.filter(|source| !source.is_empty()).map_or(identity, |source| {
        let sx = f64::from(document.width) / f64::from(source.width);
        let sy = f64::from(document.height) / f64::from(source.height);
        Affine { m: [sx, 0.0, 0.0, sy, 0.0, 0.0] }
    }))
}

/// The job's apply step: admit (or hold) the document, or queue the memory prompt. `origin` is the
/// file's absolute path, which the memory prompt keeps for the approved job.
fn finish(s: &mut Session, file: &str, origin: Option<&str>, outcome: Outcome, confirm_damage: bool) -> Result<Value> {
    match outcome {
        Outcome::Decoded(decoded) => apply(s, file, origin, *decoded),
        Outcome::NeedsApproval { required, soft_limit, hard_limit, available_ram, bytes } => {
            let source = OpenSource::Bytes(bytes);
            let fingerprint = SourceFingerprint::of(&source)?;
            let id = s.store_pending_preflight(PendingPsdPreflight {
                id: 0,
                name: file.to_string(),
                source,
                fingerprint,
                required,
                soft_limit,
                hard_limit,
                available_ram,
                confirm_damage,
                smart_object: true,
                origin: origin.map(str::to_string),
            })?;
            // File › Open's preflight reply, so the app shows the same prompt.
            Ok(json!({
                "pendingPreflight": id,
                "name": file,
                "estimated": required,
                "softLimit": soft_limit,
                "hardLimit": hard_limit,
                "availableRam": available_ram,
                "capacityUnknown": available_ram.is_none(),
                "uncertainCapacityWarning": photocraft_io::memory::uncertain_capacity_warning(required, available_ram),
                "smartObject": true,
            }))
        }
    }
}

fn apply(s: &mut Session, file: &str, origin: Option<&str>, Decoded { r, pixels, bytes, placement, damaged }: Decoded) -> Result<Value> {
    let warnings = r.warnings;
    let mut src = r.document;
    super::tag_exr_colorspace(s, file, &mut src);
    super::raw_defaults(s, &warnings, &mut src);
    let layer_name = stem(file);
    // "<name>-1", or the number after the highest one open under that name.
    let name = numbered_name(s, &layer_name, |n| s.held_open_named(n));

    let mut doc = Document::new(name.clone(), src.size, src.mode, src.depth);
    doc.resolution_dpi = src.resolution_dpi;
    doc.icc_profile = src.icc_profile.clone();
    doc.color_table = src.color_table.clone();
    doc.duotone = src.duotone.clone();
    // A developed RAW keeps its camera, so the opening defaults chosen for that camera apply
    // when the wrapper reaches the RAW Develop dialog, as they do for File › Open.
    if warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE)) {
        doc.metadata.exif = src.metadata.exif.clone();
    }
    doc.guides = src.guides.clone();

    // Embedded (not linked): the original file name keeps its extension, so Edit Contents opens it.
    let source = SmartSource::Embedded { file_name: file.to_string(), bytes: bytes.clone() };
    let so = SmartObject::new(source, placement, Some(pixels));
    // Edit Contents resolves the contents' relative links against the file they came from (#12239).
    if let Some(origin) = origin {
        s.note_smart_origin(doc.id, so.contents_id, origin.to_string(), &bytes);
    }
    let layer = Layer::new(layer_name, LayerContent::Smart(so));
    let layer_id = layer.id;
    crate::layer_place::insert_new(&mut doc, None, layer, Place::AutoEditable);

    // File › Open's completion: a raw has no embedded profile to ask about; otherwise the profile
    // prompt holds the document, and without a question the Color Settings policy is applied.
    let raw = warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE));
    let question = s.color().open_question(&doc).filter(|_| !raw);
    if damaged || question.is_some() {
        let held = s.hold_open(doc, false);
        return Ok(json!({"held": held, "name": name, "warnings": warnings, "color": question, "damaged": damaged, "smartObject": true}));
    }
    let color = s.color().open_policy(&mut doc, s.prefs().file_handling.ignore_exif_profile_tag);
    let index = admit_as_smart_object(s, doc);
    let id = s.documents().get(index).map(|st| st.doc.id.0);
    // Admission numbers the document again, so the reply reads the name it was admitted under.
    let name = s.documents().get(index).map_or(name, |st| st.doc.name.clone());
    Ok(json!({"document": index, "docId": id, "name": name, "layer": layer_id.0, "warnings": warnings, "color": color, "smartObject": true}))
}

/// The name of a new document made from the file `base`: numbered after the highest untitled one
/// open under that name, not into a gap. A document that has a file of its own (one called
/// "small-3", say) doesn't count, but its name is taken, as are those `also_taken`.
fn numbered_name(s: &Session, base: &str, also_taken: impl Fn(&str) -> bool) -> String {
    let untitled = s.documents().iter().filter(|d| d.path.is_none()).map(|d| d.doc.name.as_str());
    name_after_highest(base, untitled, |n| s.documents().iter().any(|d| d.doc.name == n) || also_taken(n))
}

/// Admits a document built by Open as Smart Object (one smart object layer) as an untitled
/// document: the opening snapshot already shows the placed layer, is named after it, and the
/// history is the single state "Open As Smart Object", as File › Open's is one state.
pub fn admit_as_smart_object(s: &mut Session, doc: Document) -> usize {
    admit(s, doc, true)
}

/// [`admit_as_smart_object`]; `renumber` names the document after its layer again (an image sequence's
/// "Untitled-N" keeps its name).
fn admit(s: &mut Session, mut doc: Document, renumber: bool) -> usize {
    let layer_name = doc.layers.first().map(|l| l.name.clone());
    // The number was free when the file was read, but documents held for their prompts did not count
    // then, and one of them may have been cancelled since: number it again now, as each document is
    // admitted.
    if let Some(base) = layer_name.as_ref().filter(|_| renumber) {
        doc.name = numbered_name(s, base, |_| false);
    }
    // Untitled: no path, so Save asks where to save.
    let index = s.add_document(doc, None);
    if let Some(st) = s.active_mut() {
        if let (Some(first), Some(name)) = (st.snapshots_mut().iter_mut().find(|snap| snap.id == 0), layer_name) {
            first.name = name;
        }
        st.history.set_current_label(LABEL);
        // No file holds this document yet; closing it must ask before discarding it.
        st.saved_revision = 0;
    }
    index
}

/// The frame rate an image sequence plays at when the caller gives none: the Frame Rate dialog's first value.
const DEFAULT_SEQUENCE_FPS: f32 = 30.0;

/// The image sequence's frame rate when `imageSequence` is on, `None` when it is off. `fps` belongs to the
/// image sequence, so without it `fps` is refused rather than ignored.
fn sequence_rate(p: &Value) -> Result<Option<f32>> {
    let bad = |msg: String| EngineError::BadParams { cmd: CMD.into(), msg };
    let on = match p.get("imageSequence") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(v) => return Err(bad(format!("`imageSequence` must be true or false, got {v}"))),
    };
    let fps = crate::timeline_cmds::fps_param(CMD, p)?;
    match (on, fps) {
        (true, fps) => Ok(Some(fps.unwrap_or(DEFAULT_SEQUENCE_FPS))),
        (false, None) => Ok(None),
        (false, Some(_)) => Err(bad("`fps` is the image sequence's frame rate; it needs `\"imageSequence\": true`".into())),
    }
}

/// An image sequence read on the job's worker: the smart object's contents (encoded) and first frame, and
/// what the new document takes from the first frame.
struct Sequence {
    /// The layer's name: the picked file's name without its extension.
    layer_name: String,
    /// The embedded contents' file name, `<layer name>.pcraft`.
    contents_name: String,
    contents: Arc<Vec<u8>>,
    /// The contents flattened: the first frame.
    pixels: photocraft_raster::Surface,
    /// The new document, without layers or name yet: the first frame's size, mode, depth, resolution and profile.
    doc: Document,
    frames: usize,
    fps: f32,
    warnings: Vec<String>,
}

/// File › Open as Smart Object with Image Sequence: the numbered run `path` belongs to opens as one
/// unsaved document "Untitled-N" at the first frame's size, resolution, mode, depth and profile, holding
/// one embedded smart object layer named after `path` at `0, 0`. The contents are a document with the group
/// "Video Group 1" holding the video layer "Layer 1": one frame per file, in frame order, playing at `fps`,
/// as File › Open's Image Sequence builds one (#14057). Its first frame shows. Nothing opens when the name
/// has no number, a frame is missing or fails to load, or the frames differ in size.
fn open_sequence(s: &mut Session, path: String, fps: f32, opts: photocraft_io::ImportOptions) -> Result<Value> {
    let name = file_name(&path);
    crate::jobs::run(s, &format!("Opening {name}"), false, move |ctx| read_sequence(ctx, &path, fps, &opts), apply_sequence)
}

/// The worker's part of [`open_sequence`]: find the run, read every frame and build the contents.
fn read_sequence(ctx: &JobCtx, path: &str, fps: f32, opts: &photocraft_io::ImportOptions) -> Result<Sequence> {
    ctx.progress(0.0, "Finding the frames");
    let files = crate::video_cmds::sequence_files(path)?;
    let first = files.first().ok_or_else(|| EngineError::Other(crate::video_cmds::NOT_A_SEQUENCE.into()))?;
    ctx.check()?;
    // The document takes the first frame's size, mode, depth, resolution and profile.
    let model = import_frame(first, opts)?.document;
    let fmt = model.pixel_format();
    let mut warnings = Vec::new();
    let mut frames = Vec::with_capacity(files.len());
    let limit = crate::video_cmds::footage_byte_limit();
    // Each frame stores whole tiles however little it draws, so count the tiles kept so far.
    let mut kept = 0u64;
    for (i, file) in files.iter().enumerate() {
        ctx.check()?;
        ctx.progress(0.05 + 0.85 * i as f32 / files.len() as f32, "Reading the frames");
        let r = import_frame(file, opts)?;
        let mut doc = r.document;
        if doc.size != model.size {
            return Err(EngineError::Other(format!(
                "`{}` is {} x {} pixels, and the sequence's frames are {} x {}",
                file.display(),
                doc.size.width,
                doc.size.height,
                model.size.width,
                model.size.height
            )));
        }
        // A Targa's alpha opens as a channel; a frame's alpha is transparency, as a video layer's footage has it.
        if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("tga")) {
            photocraft_io::tga_alpha_channel_to_transparency(&mut doc);
        }
        for w in r.warnings {
            let w = format!("`{}`: {w}", file.display());
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
        let frame = flattened_checked(&doc, fmt, CMD)?;
        let tile = u64::from(photocraft_geom::TILE_SIZE.unsigned_abs()).pow(2) * frame.format().bytes_per_pixel() as u64;
        kept = kept.saturating_add(tile.saturating_mul(frame.tile_count() as u64));
        if kept > limit {
            return Err(EngineError::Other(format!("`{}`: the sequence needs more than {} MiB of frames", file.display(), limit >> 20)));
        }
        frames.push(frame);
    }
    ctx.progress(0.9, "Building the smart object");
    let layer_name = stem(path);
    let n = frames.len();
    let mut doc = Document::new(String::new(), model.size, model.mode, model.depth);
    doc.resolution_dpi = model.resolution_dpi;
    doc.icc_profile = model.icc_profile.clone();
    // An Indexed or Duotone frame keeps its colour table or inks, as the single-file path keeps them.
    doc.color_table = model.color_table.clone();
    doc.duotone = model.duotone.clone();
    drop(model);
    let mut contents = Document::new(format!("{layer_name}.pcraft"), doc.size, doc.mode, doc.depth);
    contents.resolution_dpi = doc.resolution_dpi;
    contents.icc_profile = doc.icc_profile.clone();
    contents.color_table = doc.color_table.clone();
    contents.duotone = doc.duotone.clone();
    let mut layer = Layer::raster(contents.next_layer_name("Layer"), fmt);
    let mut video = photocraft_doc::VideoData::new(frames, fps);
    video.original_frames = Some(video.frames.clone());
    if let (Some(first), LayerContent::Raster(surface)) = (video.frames.first(), &mut layer.content) {
        *surface = first.clone();
    }
    layer.video = Some(video);
    let group = Layer::group(contents.next_layer_name("Video Group"), vec![layer]);
    contents.layers.push(group);
    contents.timeline = Some(photocraft_doc::Timeline::new(n, fps));
    let pixels = flattened_checked(&contents, fmt, CMD)?;
    let bytes = Arc::new(crate::smart_cmds::encode_source(&contents)?);
    ctx.check()?;
    Ok(Sequence { layer_name, contents_name: contents.name, contents: bytes, pixels, doc, frames: n, fps, warnings })
}

/// One frame of an image sequence, read within the footage limit and decoded as File › Open decodes it.
fn import_frame(file: &std::path::Path, opts: &photocraft_io::ImportOptions) -> Result<photocraft_io::ImportResult> {
    let bytes = crate::allocation::read_file_within(file, crate::video_cmds::footage_byte_limit())
        .map_err(|e| EngineError::Other(format!("read `{}`: {e}", file.display())))?;
    super::open::import_result_with(&file.to_string_lossy(), &bytes, opts)
}

/// The job's apply step of [`open_sequence`]: the document is built, given the Color Settings policy and admitted.
fn apply_sequence(s: &mut Session, seq: Sequence) -> Result<Value> {
    let Sequence { layer_name, contents_name, contents, pixels, mut doc, frames, fps, warnings } = seq;
    doc.name = super::untitled_name("Untitled", |n| s.documents().iter().any(|d| d.doc.name == n) || s.held_open_named(n));
    let source = SmartSource::Embedded { file_name: contents_name, bytes: contents };
    let layer = Layer::new(layer_name, LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, Some(pixels))));
    let layer_id = layer.id;
    crate::layer_place::insert_new(&mut doc, None, layer, Place::AutoEditable);
    let color = s.color().open_policy(&mut doc, s.prefs().file_handling.ignore_exif_profile_tag);
    let index = admit(s, doc, false);
    let id = s.documents().get(index).map(|st| st.doc.id.0);
    let name = s.documents().get(index).map(|st| st.doc.name.clone());
    Ok(
        json!({"document": index, "docId": id, "name": name, "layer": layer_id.0, "frames": frames, "fps": fps, "warnings": warnings, "color": color, "smartObject": true}),
    )
}

#[cfg(test)]
#[path = "open_as_smart_object_sequence_tests.rs"]
mod sequence_tests;
