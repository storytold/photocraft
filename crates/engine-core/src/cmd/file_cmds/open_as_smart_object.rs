//! File › Open as Smart Object… (#11678): a file opens as a new untitled document with the file's
//! size, resolution, colour mode, bit depth and profile, holding one embedded smart object layer.
//!
//! The layer is built as File › Place Embedded builds one (an embedded smart object at the file's own
//! size and position `0, 0`; an SVG whose page has a physical size is scaled to fill the document) and put
//! into the document before it is admitted, so the opening snapshot already shows it.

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
    let name = file_name(&path);
    let opts = import_options(s.prefs());
    // An interactive caller (the app) asks before opening a PSD that had damaged data, and before
    // opening a PSD or layered TIFF over the soft memory limit, as File › Open does.
    let interactive = p.get("confirmDamage").and_then(Value::as_bool).unwrap_or(false);
    // The size, resolution and mode asked for an SVG (#28429): checked before anything is read for a path named as an
    // SVG; any other file ignores them, unless its bytes turn out to be an SVG.
    let svg = match SvgSize::from_params(p) {
        Err(e) if names_svg(&path) => return Err(e),
        svg => svg,
    };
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
            let outcome = decode(ctx, &name, bytes, &opts, interactive, svg)?;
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
            let outcome = decode(ctx, &name, bytes, &opts, confirm_damage, Ok(None))?;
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
/// becomes [`Outcome::NeedsApproval`]; any other caller keeps the typed refusal. An SVG with a size
/// asked for (`svg`) is drawn at that size instead of flattened at its own; another file ignores `svg`, a refusal
/// included.
fn decode(
    ctx: &JobCtx,
    name: &str,
    bytes: Arc<Vec<u8>>,
    opts: &photocraft_io::ImportOptions,
    interactive: bool,
    svg: Result<Option<SvgSize>>,
) -> Result<Outcome> {
    ctx.progress(0.05, "Decoding");
    let (mut r, damaged) = match import_result_for_open(name, &bytes, opts) {
        Ok(imported) => imported,
        Err(EngineError::PsdApprovalRequired { required, soft_limit, hard_limit, available_ram, .. }) if interactive => {
            return Ok(Outcome::NeedsApproval { required, soft_limit, hard_limit, available_ram, bytes });
        }
        Err(e) => return Err(e),
    };
    ctx.check()?;
    let svg = if photocraft_io::is_svg_input(name, &bytes) { svg? } else { None };
    if let Some(size) = svg {
        ctx.progress(0.5, "Rendering");
        let (document, pixels, placement) = size.document(name, &bytes, &r.document)?;
        r.document = document;
        ctx.check()?;
        return Ok(Outcome::Decoded(Box::new(Decoded { r, pixels, bytes, placement, damaged: interactive && damaged })));
    }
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
    let mut so = SmartObject::new(source, placement, Some(pixels));
    so.svgz_as_vector = svgz_as_vector(file, &bytes);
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
pub fn admit_as_smart_object(s: &mut Session, mut doc: Document) -> usize {
    let layer_name = doc.layers.first().map(|l| l.name.clone());
    // The number was free when the file was read, but documents held for their prompts did not count
    // then, and one of them may have been cancelled since: number it again now, as each document is
    // admitted.
    if let Some(base) = &layer_name {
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

/// The size, resolution and colour mode File › Open as Smart Object gives the document of an SVG
/// (#28429): `width` and `height` in pixels, `resolution` in pixels per inch, `mode`. A side left
/// out follows the drawing's proportions, and both follow the resolution at 72 pixels to the inch
/// (one unit of a page without a physical size is 1/72 inch).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SvgSize {
    width: Option<u32>,
    height: Option<u32>,
    resolution: f64,
    mode: photocraft_color::ColorMode,
}

/// The most pixels a smart object draws an SVG at (the renderer's budget).
const SVG_PIXEL_BUDGET: u64 = 24_000_000;

/// Whether `path` names an SVG or SVGZ file by its extension.
fn names_svg(path: &str) -> bool {
    matches!(photocraft_io::extension(path).as_str(), "svg" | "svgz")
}

/// Whether a smart object of the file `name` holding `bytes` draws them as a compressed SVG, as Place Embedded
/// marks an SVGZ (`SmartObject::svgz_as_vector`).
fn svgz_as_vector(name: &str, bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1f, 0x8b]) && photocraft_io::is_svg_input(name, bytes)
}

/// The parameters that ask for an [`SvgSize`].
const SVG_SIZE_KEYS: [&str; 4] = ["width", "height", "resolution", "mode"];

impl SvgSize {
    /// The size the params ask for; `None` when they name none of [`SVG_SIZE_KEYS`] (the SVG then
    /// opens at its own size, as before). A value of the wrong type or out of range is an error, as is
    /// `antiAlias: false`, which needs a smart object that draws its SVG without anti-aliasing.
    pub(super) fn from_params(p: &Value) -> Result<Option<SvgSize>> {
        let bad = |msg: String| EngineError::BadParams { cmd: CMD.into(), msg };
        let given = |key: &str| p.get(key).filter(|v| !v.is_null());
        match given("antiAlias") {
            None | Some(Value::Bool(true)) => {}
            Some(Value::Bool(false)) => {
                return Err(bad("\"antiAlias\": false (an SVG smart object without anti-aliasing) is not supported yet".into()));
            }
            Some(_) => return Err(bad("\"antiAlias\" must be true or false".into())),
        }
        if !SVG_SIZE_KEYS.iter().any(|key| given(key).is_some()) {
            return Ok(None);
        }
        let max = crate::document_preset_cmds::MAX_DIMENSION;
        let side = |key: &str| -> Result<Option<u32>> {
            let Some(v) = given(key) else { return Ok(None) };
            v.as_u64()
                .filter(|n| (1..=u64::from(max)).contains(n))
                .and_then(|n| u32::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| bad(format!("\"{key}\" must be a whole number of pixels from 1 to {max}")))
        };
        let top = crate::document_preset_cmds::MAX_RESOLUTION;
        let resolution = match given("resolution") {
            None => 72.0,
            Some(v) => v
                .as_f64()
                .filter(|r| r.is_finite() && (1.0..=top).contains(r))
                .ok_or_else(|| bad(format!("\"resolution\" must be a number of pixels per inch from 1 to {top}")))?,
        };
        let mode = match given("mode") {
            None => photocraft_color::ColorMode::Rgb,
            Some(v) => v.as_str().and_then(svg_mode).ok_or_else(|| bad("\"mode\" must be \"rgb\", \"grayscale\", \"cmyk\" or \"lab\"".into()))?,
        };
        let (width, height) = (side("width")?, side("height")?);
        if let (Some(w), Some(h)) = (width, height)
            && u64::from(w) * u64::from(h) > SVG_PIXEL_BUDGET
        {
            return Err(bad(format!("\"width\" × \"height\" must be at most {SVG_PIXEL_BUDGET} pixels")));
        }
        Ok(Some(SvgSize { width, height, resolution, mode }))
    }

    /// The document's width and height in pixels for a page of `points` (its size at 72 pixels to the inch).
    fn pixels(&self, points: (f64, f64)) -> Result<photocraft_geom::Size> {
        let (pw, ph) = points;
        if !(pw.is_finite() && ph.is_finite() && pw > 0.0 && ph > 0.0) {
            return Err(EngineError::Other("Open as Smart Object: the SVG has no size".into()));
        }
        let max = crate::document_preset_cmds::MAX_DIMENSION;
        let at = |v: f64| -> Result<u32> {
            let v = v.round().max(1.0);
            if v.is_finite() && v <= f64::from(max) {
                Ok(v as u32)
            } else {
                Err(EngineError::Other(format!("Open as Smart Object: the SVG would be more than {max} pixels a side at this size")))
            }
        };
        let k = self.resolution / 72.0;
        let (w, h) = match (self.width, self.height) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, at(f64::from(w) * ph / pw)?),
            (None, Some(h)) => (at(f64::from(h) * pw / ph)?, h),
            (None, None) => (at(pw * k)?, at(ph * k)?),
        };
        if u64::from(w) * u64::from(h) > SVG_PIXEL_BUDGET {
            return Err(EngineError::Other(format!("Open as Smart Object: the SVG would be more than {SVG_PIXEL_BUDGET} pixels at this size")));
        }
        Ok(photocraft_geom::Size::new(w, h))
    }

    /// The document for the SVG `bytes` named `name` at this size (no layers yet: [`apply`] reads its size, mode,
    /// depth, resolution and profile), the smart object's pixels drawn from the SVG at that size, and its placement,
    /// which stretches the drawing over the whole document. `opened` is File › Open's document of the SVG, whose size
    /// is the smart object's source box when the page has no physical size.
    fn document(&self, name: &str, bytes: &Arc<Vec<u8>>, opened: &Document) -> Result<(Document, photocraft_raster::Surface, Affine)> {
        let points = photocraft_io::svg::page_points(bytes).map_err(|e| crate::error::io_open_error(name, e))?;
        let size = self.pixels(points)?;
        // The smart object measures its SVG at one pixel to each unit, the box File › Open gives a page without a
        // physical size (see `svg_fit_placement`).
        let unit = photocraft_io::svg::physical_page_unit_size(bytes).map_err(|e| crate::error::io_open_error(name, e))?.unwrap_or(opened.size);
        if unit.is_empty() {
            return Err(EngineError::Other("Open as Smart Object: the SVG has no size".into()));
        }
        let placement = Affine { m: [f64::from(size.width) / f64::from(unit.width), 0.0, 0.0, f64::from(size.height) / f64::from(unit.height), 0.0, 0.0] };
        let mut doc = Document::new(opened.name.clone(), size, self.mode, opened.depth);
        doc.resolution_dpi = self.resolution as f32;
        // An RGB document keeps the profile File › Open gives the SVG; another mode takes its working space.
        doc.icc_profile = if self.mode == opened.mode { opened.icc_profile.clone() } else { None };
        let source = SmartSource::Embedded { file_name: name.to_string(), bytes: Arc::clone(bytes) };
        let mut so = SmartObject::new(source, placement, None);
        so.svgz_as_vector = svgz_as_vector(name, bytes);
        let pixels =
            crate::smart_cmds::render(&doc, &so)?.ok_or_else(|| EngineError::Other("Open as Smart Object: the SVG could not be drawn at this size".into()))?;
        Ok((doc, pixels, placement))
    }
}

/// The colour modes Open as Smart Object offers an SVG's document.
fn svg_mode(mode: &str) -> Option<photocraft_color::ColorMode> {
    use photocraft_color::ColorMode;
    match mode {
        "rgb" => Some(ColorMode::Rgb),
        "grayscale" | "gray" => Some(ColorMode::Grayscale),
        "cmyk" => Some(ColorMode::Cmyk),
        "lab" => Some(ColorMode::Lab),
        _ => None,
    }
}

#[cfg(test)]
#[path = "open_as_smart_object_svg_tests.rs"]
mod svg_tests;
