//! File-menu commands beyond New/Close: Close All / Others, Revert, Save a Copy, Open As, Place
//! Embedded / Linked, File Info, the Automate and Scripts items (Fit Image, Conditional Mode
//! Change, Batch, Image Processor, Load Files into Stack, Flatten All Layer Effects / Masks),
//! Export › Layers to Files and Color Lookup Tables, plus the document-level guide layouts of the
//! View menu (New Guide Layout, New Guides From Shape, Clear Canvas Guides).
//!
//! Commands that touch the file system take explicit paths (the UI asks for them with its own
//! pickers) and are unavailable on the web, where there is no file system; their byte-level
//! cores ([`place_bytes`], [`open_bytes_as`]) work everywhere.

use std::collections::HashSet;
use std::sync::Arc;

use photocraft_algo::resample::{Resample, resize_surface, translate_surface};
use photocraft_color::{ColorMode, PixelFormat};
use photocraft_doc::{Affine, Document, Layer, LayerContent, LayerId, SmartObject, SmartSource};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba_into};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, explicit_layer};
use crate::{EngineError, Result, Session};

mod batch_run;
mod export;
mod info;
mod info_gps;
mod open;
mod open_as_smart_object;
mod paths;
mod place_steps;
mod processing;
mod raw_open;
mod raw_save_images;
mod save;

pub use batch_naming::plan as plan_batch_names;
use batch_run::batch;
pub use batch_run::same_format as batch_same_format;
use batch_run::same_format;
pub use batch_run::{BatchInput, OutputClaims, encode_batch_error_log, encode_droplet_error_log, error_log_entries, list_images_tree};
pub(crate) use batch_run::{ERROR_LOG_CONFLICT, batch_action, batch_inputs, batch_keeps_step, batch_save_point, process_files};
#[cfg(test)]
pub(crate) use batch_run::{MAX_SUBFOLDER_DEPTH, list_files_tree};
pub(crate) use batch_run::{PausedOpenedBatch, check_batch_depth};
#[cfg(not(target_arch = "wasm32"))]
pub use batch_run::{list_images_tree_filtered, validate_flat_outputs};
pub(crate) use export::bare_format;
use export::{GuideIndex, color_lookup_tables, layers_to_files};
pub use export::{LayerExportReport, SkippedExportLayer, bake_cube, export_layers_report_with, export_layers_with, layers_to_files_needs_more_layers};
pub use info::{
    CAMERA_FIELDS, camera_data, checked_file_info_preview, copyright_marked, file_history, file_info_preview, normalize_media_date, read_file_info,
    starting_xmp, with_history, write_file_info,
};
use info::{file_info, history_text, holds_no_metadata, is_history_only};

/// Whether a document created now starts with Content Credentials on: Preferences › History & Content Credentials ›
/// Document Settings is "Enable for new and saved documents" (#16838).
pub fn new_document_credentials(s: &Session) -> bool {
    s.prefs().history_log.content_credentials.document == crate::prefs::CredentialsDocuments::All
}
#[cfg(test)]
use info::{exposure_text, find_element};
pub use info_gps::{GPS_FIELDS, gps_data};
pub(crate) use open::is_open_as_format;
pub use open::{
    PLACE_EMBEDDED, PLACE_IMAGE, PLACE_LINKED, RAW_LAYOUT_KEYS, open_bytes_as, open_bytes_as_with_options, place_bytes, place_label, place_refusal,
    raw_defaults, raw_layout_param, revert_with, selection_centre,
};
pub(crate) use open::{PlaceInput, apply_place, import, import_placed, import_with_options, tag_exr_colorspace};
use open::{approve_memory, close_all, close_others, open_as, place, revert};
pub(crate) use open::{batch_open_notice, batch_open_params, remember_batch_open};
pub use open_as_smart_object::admit_as_smart_object;
use open_as_smart_object::open_as_smart_object;
#[cfg(not(target_arch = "wasm32"))]
pub use paths::destination_identity;
use paths::is_file;
pub use paths::join;
pub use paths::openable_name;
pub use paths::sanitize;
pub use paths::stem;
pub use paths::{
    extension, holds, holds_at, holds_layers, is_openable_image, is_template, layered_extension, list_images, loses_content_credentials, losses_at,
    mockup_export_loses_editability, portable_device_name, same_destination, same_file, same_file_checked, same_kept_destination, saves_in_place,
    template_name, untitled_name,
};
pub(crate) use paths::{file_name, forward_slashes, is_windows_device_name, read_file, read_file_limited, write_file};
pub(crate) use place_steps::PlaceSteps;
use processing::{conditional_mode_change, fit_image, flatten_all_effects, flatten_all_masks, image_processor, load_files_into_stack};
pub use raw_open::{apply_raw_color_space, apply_raw_opening_preset};
pub use raw_save_images::{RAW_SAVE_IMAGES, RawSaveInput, raw_save_formats, raw_save_problem, save_raw_images};
pub use save::SaveOpts;
pub(crate) use save::encode;
use save::save_a_copy;
pub use save::save_doc;
pub use save::{
    PdfColor, PdfParams, PdfRequest, dds_param, dpx_bits_param, flatten_copy, jpeg_format_param, jpeg_quality, maximize_compatibility_param,
    names_a_profile_file, pcraft_full_composite_param, pdf_params, pdf_spot_plates_param, same_profile, tga_bits_param, tiff_bool_param,
    tiff_compression_param, tiff_would_write_layers,
};

mod batch_naming;
pub(crate) use batch_naming::COMPONENTS as BATCH_NAMING_COMPONENTS;

// ---------- predicates ----------

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

/// The file system is reachable (not on the web).
pub(crate) fn native(_: &Session) -> std::result::Result<(), String> {
    if cfg!(target_arch = "wasm32") { Err("not available on the web (no file system)".into()) } else { Ok(()) }
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

pub fn native_doc(s: &Session) -> std::result::Result<(), String> {
    native(s)?;
    has_doc(s)
}

/// The enabled check of `file.placeEmbedded` and `file.placeLinked`: an open document that is not in
/// Bitmap or Indexed Color mode (#30968), and a native filesystem. The mode is named first, as it is
/// what greys Place Embedded on the web too.
fn can_place(s: &Session) -> std::result::Result<(), String> {
    match s.active().map(|d| d.doc.mode) {
        Some(ColorMode::Bitmap) => Err("not available in Bitmap mode".into()),
        Some(ColorMode::Indexed) => Err("not available in Indexed Color mode".into()),
        _ => native_doc(s),
    }
}

/// Asks the document only, never the disk: menus call this while they draw, and a file on a network share that is
/// off would hold the window for many seconds. [`revert_refusal`] checks the file when Revert is chosen.
fn can_revert(s: &Session) -> std::result::Result<(), String> {
    native(s)?;
    let d = s.active().ok_or("no document open")?;
    if d.path.is_none() {
        return Err("the document has never been saved".into());
    }
    if d.file_in_question {
        return Err("another document may just have been saved over this document's file; try again once both files can be read".into());
    }
    Ok(())
}

/// Why a Revert that was chosen can't run: the document's file is gone. The app shell asks it too, before its
/// unsaved-changes question. It reads the disk, so never call it while something draws.
pub fn revert_refusal(s: &Session) -> Option<String> {
    let path = s.active()?.path.as_deref()?;
    (!is_file(path)).then(|| format!("{path} is not a file on disk"))
}

/// What File › Export › Color Lookup Tables checks before anything else, in the reference
/// application's words, in a stable order: the colour mode, then the Background, then the
/// adjustment layers, hidden ones included (#13743). The menu entry itself is enabled whenever a
/// document is open; a failed check shows its message and exports nothing.
pub fn color_lookup_check(doc: &Document) -> std::result::Result<(), String> {
    if !matches!(doc.mode, ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab) {
        return Err("Could not export Color Lookup Tables because only RGB, LAB, and CMYK color modes are supported.".into());
    }
    if doc.background().is_none() {
        return Err("Could not export Color Lookup Tables because this document has no background.".into());
    }
    if !doc.walk().into_iter().any(|(_, _, l)| matches!(l.content, LayerContent::Adjustment(_))) {
        return Err("Could not export Color Lookup Tables because this document has no adjustment layers.".into());
    }
    Ok(())
}

/// The children of a group that is neither an artboard nor a frame, which are groups too.
fn plain_group_children(layer: &Layer) -> Option<&[Layer]> {
    match &layer.content {
        LayerContent::Group(g) if g.artboard.is_none() && layer.frame.is_none() => Some(&g.children),
        _ => None,
    }
}

/// A selected group contributes its direct shape children. For a directly selected shape,
/// only its own eye matters, even when its parent is hidden (#30853).
fn guide_paths<'a>(d: &'a crate::DocState, named: &'a Option<LayerId>) -> impl Iterator<Item = (LayerId, &'a photocraft_doc::Path)> {
    let ids = if named.is_some() { named.as_slice() } else { d.selected_layers() };
    ids.iter()
        .filter_map(|&id| d.doc.layer(id))
        .filter(|layer| layer.visible)
        .flat_map(|layer| plain_group_children(layer).unwrap_or(std::slice::from_ref(layer)))
        .filter_map(|layer| match &layer.content {
            LayerContent::Shape(shape) if layer.visible && !shape.path.is_empty() => Some((layer.id, &shape.path)),
            _ => None,
        })
}

pub(crate) fn has_shape(s: &Session, named: Option<LayerId>) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if guide_paths(d, &named).next().is_some() {
        return Ok(());
    }
    let layer = if named.is_some() { "the named layer" } else { "the active layer" };
    match named.or(d.active_layer).and_then(|id| d.doc.layer(id)) {
        None if named.is_some() => Err("no such layer".into()),
        Some(l) if matches!(l.content, LayerContent::Shape(_)) && !l.visible => Err(format!("{layer} is hidden")),
        Some(l) if matches!(l.content, LayerContent::Shape(_)) => Err("the shape has no path".into()),
        Some(l) if plain_group_children(l).is_some() && !l.visible => Err("the group is hidden".into()),
        Some(l) if plain_group_children(l).is_some() => Err("the group has no visible shapes".into()),
        _ => Err(format!("{layer} is not a shape layer")),
    }
}

impl crate::DocState {
    /// Complete a successful document save ([`crate::Session::saved_to`]); whether the document's name changed.
    /// File identity is not a history step; callers must finish the write first and must not call this for a
    /// copy or export.
    pub(crate) fn saved_to(&mut self, path: String) -> bool {
        let name = file_name(&path);
        let renamed = self.doc.name != name;
        if renamed {
            Arc::make_mut(self.doc_mut()).name = name;
        }
        // The file now holds just this document, whatever the one it was opened from held.
        if self.doc.file_encoding.source_images.is_some() {
            Arc::make_mut(self.doc_mut()).file_encoding.source_images = None;
        }
        self.path = Some(path);
        self.source_filename = None;
        self.saved_revision = self.revision;
        self.saved_channels = crate::doc_state::channels_by_name(&self.doc);
        self.file_in_question = false;
        self.before.saved = self.doc.canvas_state;
        renamed
    }

    /// A finished save to `path`, the document's own file, wrote the real merged image (`merged`)
    /// or none: a PSD keeps what the file holds now for its later plain Saves (#28449), and a PSB
    /// follows the preference. `merged` is judged from the document that was written, the caller's
    /// snapshot (`maximize || psd_always_has_merged_image(snapshot)`), never from this live
    /// document, which may have changed since. Like [`Self::saved_to`], no history step.
    pub fn note_merged_image(&mut self, path: &str, merged: bool) {
        let own = match extension(path).as_deref() {
            Some("psd") => Some(merged),
            Some("psb") => None,
            _ => return,
        };
        if self.doc.file_encoding.psd_merged_image != own {
            Arc::make_mut(self.doc_mut()).file_encoding.psd_merged_image = own;
        }
    }

    /// Completes a copy of the document in canvas state `written`, written to `path`. One over the document's own file
    /// changes the canvas Revert goes back to, and nothing else: the document stays as unsaved as it was. The state is
    /// the one of the document that was written, which an edit since may have left.
    pub fn copied_to(&mut self, path: &str, written: photocraft_doc::CanvasState) {
        if self.path.as_deref().is_some_and(|own| same_file(path, own)) {
            self.own_file_rewritten(written);
        }
    }

    /// [`Self::copied_to`] for a caller that knows the copy went over the document's own file, as one does whose paths
    /// are not the file system's.
    pub fn own_file_rewritten(&mut self, written: photocraft_doc::CanvasState) {
        self.before.saved = written;
    }

    /// Gives `restored`, a document from history, the file identity [`Self::saved_to`] and
    /// [`Self::note_merged_image`] change outside history.
    pub(crate) fn keep_file_identity(&self, restored: &mut Arc<Document>) {
        if restored.name != self.doc.name {
            Arc::make_mut(restored).name.clone_from(&self.doc.name);
        }
        let source_images = self.doc.file_encoding.source_images;
        if restored.file_encoding.source_images != source_images {
            Arc::make_mut(restored).file_encoding.source_images = source_images;
        }
        // The History Log writes the XMP History text outside history too (#25931): a step back
        // keeps the lines this session logged, and a selection step undone leaves a clean
        // document clean. A restored document's own History is its own: nothing is carried
        // when nothing was logged. A restored packet that cannot take the lines and holds no
        // metadata gives way to one that holds them; one with properties is left as it is, and
        // the lines stay kept for a packet that can take them.
        if let Some(xmp) = logged_history_carried(&self.logged_history, restored.metadata.xmp.as_deref()) {
            Arc::make_mut(restored).metadata.xmp = Some(xmp.into());
        }
        let merged = self.doc.file_encoding.psd_merged_image;
        if restored.file_encoding.psd_merged_image != merged {
            Arc::make_mut(restored).file_encoding.psd_merged_image = merged;
        }
    }

    /// The lines the History Log logged for this document's XMP History in this session, as it
    /// writes them, whether or not the packet of the time could take them (#25931). What was in the
    /// file when it was opened is not part of it.
    pub fn logged_history(&self) -> &str {
        &self.logged_history
    }

    /// Appends `lines` (each ending in LF) to the History text in the document's XMP, for the
    /// History Log (#25931). Not an edit: no History state, and the saved state is unchanged. A
    /// snapshot that showed the document still does, so the next save adds no second snapshot of
    /// an unchanged document. `false` when the stored packet cannot take the text
    /// ([`with_history`]); it is left as it is, and the lines are kept as logged, for a packet that
    /// can take them (Redo, File Info's OK).
    pub fn append_logged_history(&mut self, lines: &str) -> bool {
        if lines.is_empty() {
            return true;
        }
        let xmp = self.logged_history_with(lines);
        self.logged_history.push_str(&history_text(lines));
        let Some(xmp) = xmp else { return false };
        let before = Arc::as_ptr(&self.doc);
        Arc::make_mut(self.doc_mut()).metadata.xmp = Some(xmp.into());
        if Arc::as_ptr(&self.doc) != before && self.snapshots().iter().any(|snap| Arc::as_ptr(&snap.doc) == before) {
            let doc = self.doc.clone();
            for snap in self.snapshots_mut().iter_mut().filter(|snap| Arc::as_ptr(&snap.doc) == before) {
                snap.doc = doc.clone();
            }
        }
        true
    }

    /// The document's XMP packet with `lines` appended to its History text, as
    /// [`Self::append_logged_history`] writes it: with the lines logged before that the packet
    /// lacks (File Info's OK replaced one that could not take them). `None` when the packet cannot
    /// take the text.
    pub fn logged_history_with(&self, lines: &str) -> Option<String> {
        let xmp = self.doc.metadata.xmp.as_deref();
        let mut history = with_logged(&self.logged_history, &file_history(xmp));
        history.push_str(lines);
        with_history(xmp, &history)
    }
}

/// The packet `restored`, of a document brought back from history, a snapshot or a typing step,
/// with the History text the History Log wrote in this session (`logged`, see
/// [`crate::DocState::logged_history`]): the restored text keeps what it held before those lines
/// and takes all of them, whichever of them it already ends with (#25931). A restored packet that
/// cannot take the text (it has no RDF element, which only File Info's OK replaces) gives way to a
/// packet of its own that holds the History only when it holds no metadata at all; one with
/// properties is left as it is, and the lines stay kept in the document for a packet that can take
/// them. `None` when nothing is logged, it already reads so, or the packet is left.
pub(crate) fn logged_history_carried(logged: &str, restored: Option<&str>) -> Option<String> {
    if logged.is_empty() {
        return None;
    }
    let theirs = file_history(restored);
    let text = with_logged(logged, &theirs);
    if text == theirs {
        return None;
    }
    with_history(restored, &text).or_else(|| restored.is_none_or(holds_no_metadata).then(|| with_history(None, &text)).flatten())
}

/// The History text `theirs` with all of the `logged` lines at its end, ending in LF unless empty.
fn with_logged(logged: &str, theirs: &str) -> String {
    // The longest start of the logged lines (whole lines) that the restored text ends with was
    // logged before the state was taken; what comes before it is the restored file's own.
    let mut cuts: Vec<usize> = logged.match_indices('\n').map(|(at, _)| at + 1).collect();
    if !logged.ends_with('\n') {
        cuts.push(logged.len());
    }
    let carried = cuts.iter().rev().chain([&0]).find(|&&cut| theirs.ends_with(&logged[..cut])).map_or(0, |&cut| cut);
    let mut text = theirs[..theirs.len() - carried].to_string();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(logged);
    text
}

pub fn str_param<'a>(p: &'a Value, key: &str, cmd: &str) -> Result<&'a str> {
    p.get(key).and_then(Value::as_str).filter(|v| !v.is_empty()).ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("missing \"{key}\"") })
}

pub(crate) fn u64_param(p: &Value, key: &str, cmd: &str) -> Result<u64> {
    p.get(key).and_then(Value::as_u64).ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("missing or invalid \"{key}\"") })
}

pub(crate) fn f64_param(p: &Value, key: &str) -> Option<f64> {
    p.get(key).and_then(Value::as_f64).filter(|v| v.is_finite())
}

/// A size parameter; zero or negative means "not set" (dialogs send 0 for empty fields).
fn size_param(p: &Value, key: &str) -> Option<f64> {
    f64_param(p, key).filter(|v| *v > 0.0)
}

// ---------- pixels ----------

/// A composite buffer as a surface in `fmt` (straight RGBA → the format's model and depth).
pub(crate) fn buffer_surface(buf: &photocraft_compose::Buffer, fmt: PixelFormat) -> Surface {
    let n = fmt.channels();
    let mut data = vec![0.0f32; buf.px.len() * n];
    for (p, out) in buf.px.iter().zip(data.chunks_exact_mut(n)) {
        from_rgba_into(&fmt, *p, out);
    }
    let mut s = Surface::new(fmt);
    if !buf.rect.is_empty() {
        s.write_region(buf.rect, &data);
    }
    s.prune();
    s
}

/// The flattened image of `doc` as a surface in `fmt`, placed at the origin.
pub(crate) fn flattened(doc: &Document, fmt: PixelFormat) -> Surface {
    photocraft_compose::flatten_to_surface(doc, fmt, None)
}

/// [`flattened`] for documents that came from a file (Save a Copy, Place, Load Files into Stack):
/// a sparse bundle declares its canvas, and one the size of the format allows would be rendered
/// in full, however little it holds. Refused past the compositor's own per-render limit.
pub(crate) fn flattened_checked(doc: &Document, fmt: PixelFormat, cmd: &str) -> Result<Surface> {
    check_flattenable(doc, cmd)?;
    Ok(flattened(doc, fmt))
}

/// The refusal [`flattened_checked`] gives a canvas past the compositor's per-render limit, for a
/// caller that flattens `doc` some other way (a place job, which can be cancelled while it does).
pub(crate) fn check_flattenable(doc: &Document, cmd: &str) -> Result<()> {
    let b = doc.bounds();
    if u64::from(b.width()) * u64::from(b.height()) > photocraft_compose::MAX_RENDER_PIXELS {
        return Err(EngineError::BadParams { cmd: cmd.into(), msg: format!("the document's {}×{} canvas is too large to flatten", b.width(), b.height()) });
    }
    Ok(())
}

fn new_guide_layout(s: &mut Session, p: &Value) -> Result<Value> {
    crate::guide_layout::apply(s, p)
}

fn guides_from_shape(s: &mut Session, p: &Value) -> Result<Value> {
    let named = explicit_layer(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    // A shape selected together with its group counts once.
    let mut taken = HashSet::new();
    let bounds: Vec<_> = guide_paths(d, &named).filter(|(id, _)| taken.insert(*id)).filter_map(|(id, path)| Some((id, path.curve_bounds()?))).collect();
    // Keep the command's bounds reply for the active shape, or the first shape of a group.
    let (_, primary) = bounds
        .iter()
        .find(|(id, _)| Some(*id) == d.active_layer)
        .or_else(|| bounds.first())
        .ok_or_else(|| EngineError::Other("the shape has no path".into()))?;
    let color = crate::guide_layout::preference_color(s);
    s.edit("New Guides From Shape", |doc, _| {
        let guides = &mut doc.guides;
        let (first_horizontal, first_vertical) = (guides.horizontal.len(), guides.vertical.len());
        let mut vertical = GuideIndex::new(&guides.vertical);
        let mut horizontal = GuideIndex::new(&guides.horizontal);
        for &(_, (x0, y0, x1, y1)) in &bounds {
            for x in [x0, x1] {
                vertical.push_unique(&mut guides.vertical, x);
            }
            for y in [y0, y1] {
                horizontal.push_unique(&mut guides.horizontal, y);
            }
        }
        crate::guide_layout::color_new_guides(guides, first_horizontal, first_vertical, color);
        Ok(())
    })?;
    Ok(json!({"bounds": primary}))
}

fn clear_canvas_guides(s: &mut Session) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    // Guides inside an artboard belong to it (View › Clear Selected Artboard Guides); the rest
    // are canvas guides. Without artboards every guide is a canvas guide.
    let boards: Vec<Rect> = d.doc.artboards().iter().map(|b| b.2.rect).collect();
    let in_x = move |x: f64| boards.iter().any(|r| x > f64::from(r.x0) && x < f64::from(r.x1));
    let boards_y: Vec<Rect> = d.doc.artboards().iter().map(|b| b.2.rect).collect();
    let in_y = move |y: f64| boards_y.iter().any(|r| y > f64::from(r.y0) && y < f64::from(r.y1));
    let n = d.doc.guides.vertical.iter().filter(|x| !in_x(**x)).count() + d.doc.guides.horizontal.iter().filter(|y| !in_y(**y)).count();
    if n == 0 {
        return Ok(json!({"cleared": 0}));
    }
    s.edit("Clear Canvas Guides", |doc, _| {
        doc.guides.vertical.retain(|x| in_x(*x));
        doc.guides.horizontal.retain(|y| in_y(*y));
        doc.guides.prune_colors();
        Ok(())
    })?;
    Ok(json!({"cleared": n}))
}

// ---------- registry ----------

/// Register File-menu commands with their parameter contracts and enablement predicates.
/// Filesystem operations are native-only; document operations remain available on the web.
/// Where Fit Image's last values are kept: the preferences' `dialogs` map, by command id.
pub const FIT_IMAGE: &str = "file.automate.fitImage";

/// Keep the width, height and Don't Enlarge a Fit Image ran with, with or without its dialog,
/// for the next opening of the dialog (#13853), as the reference application does.
fn remember_fit_image(s: &mut Session, p: &Value) {
    let mut kept = serde_json::Map::new();
    for key in ["width", "height"] {
        if let Some(v) = p.get(key).and_then(Value::as_f64).filter(|v| v.is_finite() && (1.0..=300_000.0).contains(v)) {
            kept.insert(key.into(), json!(v.round() as u64));
        }
    }
    kept.insert("dontEnlarge".into(), json!(p.get("dontEnlarge").and_then(Value::as_bool).unwrap_or(false)));
    if s.prefs().dialogs.get(FIT_IMAGE) != Some(&Value::Object(kept.clone())) {
        s.prefs.edit(|prefs| prefs.dialogs.insert(FIT_IMAGE.into(), Value::Object(kept)));
    }
}

pub(crate) const SET_CONTENT_CREDENTIALS: &str = "file.setContentCredentials";

/// The document index and setting a `file.setContentCredentials` call names, or why it is refused.
fn content_credentials_request(s: &Session, p: &Value) -> Result<(usize, bool)> {
    let bad = |msg: String| EngineError::BadParams { cmd: SET_CONTENT_CREDENTIALS.into(), msg };
    let on = p.get("enabled").and_then(Value::as_bool).ok_or_else(|| bad("`enabled` must be true or false".into()))?;
    let index = match p.get("document") {
        None | Some(Value::Null) => s.active_index().ok_or(EngineError::NoDocument)?,
        Some(v) => v.as_u64().and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad("`document` must be an index".into()))?,
    };
    let st = s.documents().get(index).ok_or_else(|| bad(format!("no document {index}")))?;
    // A running job applies its result only to the document it started on. The dispatcher leaves this check to the
    // command (`independent_of_document`), since it may name another document than the active one.
    if s.job_locks(st.doc.id) {
        return Err(EngineError::Disabled(
            SET_CONTENT_CREDENTIALS.into(),
            "a command is still running on this document; wait for it to finish or cancel it (Esc)".into(),
        ));
    }
    Ok((index, on))
}

/// `file.setContentCredentials` (#27779): turns Content Credentials on or off for one open document. No history step, so
/// every state and snapshot of the document gets the setting too and Undo or Redo can't bring the other one back. The
/// setting is saved with a `.pcraft`, so a change leaves the document modified.
fn set_content_credentials(s: &mut Session, p: &Value) -> Result<Value> {
    let (index, on) = content_credentials_request(s, p)?;
    let st = s.documents().get(index).ok_or(EngineError::NoDocument)?;
    let (id, before) = (st.doc.id, st.doc.clone());
    let reply = json!({"document": index, "contentCredentials": on});
    // States that share a document go on sharing it.
    let mut switched: std::collections::HashMap<*const Document, Arc<Document>> = std::collections::HashMap::new();
    let held = st.history.documents().chain(st.type_steps.documents()).chain(st.snapshots().iter().map(|snap| &snap.doc));
    for doc in held.chain(crate::action_history::documents(s, id)).chain([&before]) {
        if doc.content_credentials != on {
            switched.entry(Arc::as_ptr(doc)).or_insert_with(|| {
                let mut new = Document::clone(doc);
                new.content_credentials = on;
                Arc::new(new)
            });
        }
    }
    // A state can still have the other setting while the document has this one: Revert reloads what the file says.
    if switched.is_empty() {
        return Ok(reply);
    }
    let replacement = |doc: &Arc<Document>| switched.get(&Arc::as_ptr(doc)).cloned();
    let st = s.document_mut(id).ok_or(EngineError::NoDocument)?;
    if let Some(new) = replacement(&before) {
        *st.doc_mut() = new;
    }
    st.history.replace_documents(replacement);
    st.type_steps.replace_documents(replacement);
    for snap in st.snapshots_mut() {
        if let Some(new) = replacement(&snap.doc) {
            snap.doc = new;
        }
    }
    if before.content_credentials != on {
        // A floating selection goes on floating: only the setting changed under it.
        let floats = crate::float_cmds::floating(st).is_some();
        st.bump_view_revision(false);
        let revision = st.revision;
        if let Some(piece) = st.floating.as_mut().filter(|_| floats) {
            piece.revision = revision;
        }
    }
    crate::action_history::replace_documents(s, id, replacement);
    Ok(reply)
}

pub fn specs() -> Vec<CommandSpec> {
    macro_rules! spec {
        ($id:expr, $label:expr, $menu:expr, $sc:expr, $params:expr, $enabled:expr, $run:expr) => {
            CommandSpec { id: $id, label: $label, menu: $menu, shortcut: $sc, params: $params, enabled: $enabled, journal: true, run: $run }
        };
    }
    vec![
        spec!("file.closeAll", "Close All", &["File"], Some("Cmd+Alt+W"), "{}", has_doc, |s, _| close_all(s)),
        spec!(
            "file.closeOthers",
            "Close Others",
            &["File"],
            Some("Cmd+Alt+P"),
            r##"{"document":index? (the one to keep; default active)}"##,
            has_doc,
            close_others
        ),
        // The document tab's menu (UI-217-6): the tab's own file in the platform file manager.
        // Not a Photoshop menu-bar item; enabled when the target document has a saved path.
        spec!("file.revealInFinder", "Reveal in Finder", &[], None, r##"{"document":index? (default active),"dryRun":bool=false}"##, native_doc, |s, p| {
            let i = match p.get("document") {
                Some(v) => v
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| EngineError::BadParams { cmd: "file.revealInFinder".into(), msg: "`document` must be an index".into() })?,
                None => s.active_index().ok_or(EngineError::NoDocument)?,
            };
            let path = s
                .documents()
                .get(i)
                .and_then(|d| d.path.clone())
                .ok_or_else(|| EngineError::BadParams { cmd: "file.revealInFinder".into(), msg: format!("document {i} has no saved file") })?;
            crate::layer_menu_cmds::reveal(&path, p.get("dryRun").and_then(Value::as_bool).unwrap_or(false))
        }),
        // The document tab's menu (#27779): the flag of the document it names, open but maybe not active.
        spec!(
            SET_CONTENT_CREDENTIALS,
            "Content Credentials",
            &[],
            None,
            r##"{"document":index? (default active),"enabled":bool} (Content Credentials on or off for that document; no history step)"##,
            has_doc,
            set_content_credentials
        ),
        spec!("file.revert", "Revert", &["File"], Some("F12"), "{} (reloads the saved file as one undoable step)", can_revert, |s, _| revert(s)),
        spec!(
            "file.saveACopy",
            "Save a Copy…",
            &["File"],
            Some("Cmd+Alt+S"),
            r##"{"path":str? (format from the extension),"folder":str?,"extension":str? (folder and extension instead of path: the document's own name in that folder, as a recorded Save As),"quality":0..12? (JPEG),"jpegFormat":"baseline|optimized|progressive"? (JPEG; default baseline),"layers":bool=true,"alphaChannels":bool=true (PSD, PSB and layered TIFF: false leaves the alpha channels and the Quick Mask out of the copy, keeping spot channels; the open document is unchanged; other files ignore it),"overwrite":bool=false (replace the document's own file),"tiffLayers":bool=false (TIFF: keep the layers; flat by default),"tiffCompression":"none|lzw|zip"? (TIFF: image compression; unset, none),"tiffTransparency":bool? (TIFF: Save Transparency; off composites over white; unset, kept unless the document has alpha or spot channels),"tiffPyramid":bool=false (TIFF: Save Image Pyramid, half-size copies after the image),"tgaBits":24|32? (TGA: 32 writes the alpha channel, or else the transparency, as the alpha; unset, 32 with an alpha channel or transparency, else 24),"dpxBits":8|10|12|16? (DPX: bits per sample; unset, 8 for an 8-bit document, else 16),"ddsCompression":"none|bc1|bc2|bc3"="none" (DDS: uncompressed, or block compression; BC1 keeps alpha on or off),"ddsMipmaps":bool=false (DDS: also write the full mip chain),"maximizeCompatibility":bool? (PSD/PSB: write the real merged image; unset, Preferences > File Handling > Maximize PSD and PSB File Compatibility),"pdfSpotPlates":bool=true (PDF: spot channels as overprinting Separation plates after the image; a Multichannel document as plates alone, so false refuses it),"pdfStandard":"none|x1a2001|x3-2002|x4-2008"="none" (PDF: write PDF/X; the document flattened, in the output profile's colour),"pdfOutputProfile":"document|working-cmyk"|id|path? (PDF/X: the CMYK output profile; unset, a CMYK document's own or, untagged, the built-in default; else the working CMYK),"pdfBleedMm":0..50=0 (PDF/X: the bleed already inside the document, outside the trim box),"pdfConvert":bool=true (PDF/X-3 and PDF/X-4: false keeps the colour in the document's profile),"pcraftFullComposite":bool? (.pcraft: request the flattened document at its canvas size as composite/full.png; it may be omitted; check the manifest's full_composite member; unset, Preferences › File Handling)}"##,
            native_doc,
            save_a_copy
        ),
        spec!(
            "file.openAs",
            "Open As…",
            &["File"],
            Some("Cmd+Alt+Shift+O"),
            r##"{"path":str,"as":"psd|png|jpg|tiff|raw|…"? (decode as this format),"approveHighMemory":bool=false (explicitly approve high memory usage),"width":n?,"height":n?,"channels":n=1,"depth":8|16|32=8,"byteOrder":"mac|ibm"="mac","interleaved":bool=true,"header":n=0} (with "as":"raw", any of width…header reads the file as Photoshop Raw pixel bytes; width and height are then required)"##,
            native,
            open_as
        ),
        spec!(
            "file.openAsSmartObject",
            "Open as Smart Object…",
            &["File"],
            None,
            r##"{"path":str,"confirmDamage":bool=false (a damaged PSD waits for an answer, and a PSD or layered TIFF over the soft memory limit for file.approveMemory, as File > Open's do)} (opens the file as a new untitled document named "<file name without its last extension>-N" with the file's size, resolution, colour mode, bit depth, profile and guides, holding one embedded smart object layer named after the file) → {document, docId, name, layer, warnings, color, smartObject} (or {held, name, warnings, color, damaged, smartObject} while a prompt waits, or {pendingPreflight, name, estimated, softLimit, hardLimit, availableRam, capacityUnknown, uncertainCapacityWarning, smartObject} while the memory prompt waits)"##,
            native,
            open_as_smart_object
        ),
        // One-shot permission for one file, not something to replay later: never journaled or
        // recorded in an action, since replaying it in another session/on another file would
        // grant memory use nobody approved (#10897). It also releases the queued source on both
        // answers, so it must not be replayed as a step that expects a missing preflight.
        CommandSpec {
            id: "file.approveMemory",
            label: "Approve High Memory PSD Import",
            menu: &[],
            shortcut: None,
            params: r##"{"id":u64,"approve":bool=true,"background":bool=true}"##,
            enabled: always,
            run: approve_memory,
            journal: false,
        },
        spec!(
            "file.placeEmbedded",
            "Place Embedded…",
            &["File"],
            None,
            r##"{"path":str,"scale":%? (default: fit when larger than the canvas),"fit":bool? (default: Preferences > General > Resize Image During Place),"smartObject":bool? (default: Preferences > General > Always Create Smart Objects When Placing),"center":[x,y]?,"centerOnSelection":bool=false (as File > Place Embedded: centre on a hard-edged rectangular selection, over center, and remove the selection in the same step),"approveHighMemory":bool=false (explicitly approve high memory usage),"frame":id|false? (default: selected frame unless artboard is given),"placeStep":bool=false (into a filled frame: the step is named as a place, as from the frame page of Properties, and not Replace Frame Content),"artboard":id? (place on this artboard, centred on it without center, when no frame is requested),"page":int? (a PDF: place only this page, counted from 1, over Preferences > File Handling's page range; other files ignore it)}"##,
            can_place,
            |s, p| place(s, p, false)
        ),
        spec!(
            "file.placeLinked",
            "Place Linked…",
            &["File"],
            None,
            r##"{"path":str,"scale":%?,"fit":bool? (default: Preferences > General > Resize Image During Place),"center":[x,y]?,"approveHighMemory":bool=false (explicitly approve high memory usage),"frame":id|false? (default: selected frame unless artboard is given),"artboard":id? (place on this artboard, centred on it without center, when no frame is requested),"page":int? (refused for a PDF, whose link would show every page again: place one page with file.placeEmbedded; other files ignore it)}"##,
            can_place,
            |s, p| place(s, p, true)
        ),
        spec!(
            "file.fileInfo",
            "File Info…",
            &["File"],
            Some("Cmd+Alt+Shift+I"),
            concat!(
                r##"{"title":str?,"author":str?,"authorTitle":str?,"description":str?,"keywords":[str]|"a; b"?,"copyright":str?,"copyrightStatus":"unknown|copyrighted|publicDomain"?,"copyrightUrl":str?,"##,
                r##""artist":str?,"album":str?,"genre":str?,"composer":str?,"engineer":str?,"releaseDate":date?,"comments":str?,"numberOfBeats":numeric-str?,"tempo":numeric-str?,"rootNote":str?,"instrument":str?,"##,
                r##""tapeName":str?,"scene":str?,"shotTake":str?,"shotDate":date?,"logComment":str?,"alternateTapeName":str?,"alternateTimecode":str?,"##,
                r##""camera":json?,"history":str?,"gps":json?,"trackNumber":str?,"creationDate":str?,"creatorTool":str?,"sampleRate":str?,"sampleType":str?,"channels":str?,"##,
                r##""durationValue":str?,"durationScale":str?,"audioFormat":str?,"loop":json?,"stretchMode":str?,"frameRate":str?,"compressor":str?,"fieldOrder":str?,"##,
                r##""alphaMode":str?,"frameWidth":str?,"frameHeight":str?,"pixelAspectRatio":str?,"startTimecode":str?} "##,
                r##"(read when no editable keys are provided; the result also has read-only "history":str and "camera":{"make","model","dateTaken","exposure","fNumber","iso","focalLength","focalLength35mm","lens"}, present camera keys only; and "gps":{"position","altitude","imageDirection","destination","bearing","distance","timeStamp","receiverMovement","processingMethod","mapDatum","areaInformation","differentialCorrection","tagVersion"} as display text read from the EXIF GPS directory or the exif:GPS* XMP properties, present keys only) "##,
                "Camera, history, and GPS are read-only and ignored on resubmission. Dates accept full or partial XMP dates. Audio technical metadata (trackNumber through stretchMode) and video technical metadata (frameRate through startTimecode) are read-only. Loop is boolean or null. An editable key whose value equals the stored one is ignored and not validated."
            ),
            has_doc,
            file_info
        ),
        spec!(
            "file.automate.fitImage",
            "Fit Image…",
            &["File", "Automate"],
            None,
            r##"{"width":px,"height":px,"dontEnlarge":bool=false,"resample":"automatic|preserveDetails|bicubicSmoother|bicubicSharper|bicubicAutomatic|bicubic|nearest|bilinear|lanczos"="bicubic"}"##,
            has_doc,
            |s, p| {
                let r = fit_image(s, p)?;
                remember_fit_image(s, p);
                Ok(r)
            }
        ),
        spec!(
            "file.automate.conditionalModeChange",
            "Conditional Mode Change…",
            &["File", "Automate"],
            None,
            r##"{"from":["rgb","grayscale","cmyk","lab","indexed","bitmap",…]|"any"="any","to":"rgb|grayscale|cmyk|lab"}"##,
            has_doc,
            conditional_mode_change
        ),
        spec!(
            "file.automate.batch",
            "Batch…",
            &["File", "Automate"],
            None,
            r##"{"action":name|index|[steps]? (used only when steps is absent; named actions exclude disabled steps),"set":str? (for a named action),"steps":[[commandId,params]|{"command":id,"params":{}}…] (a recorded action; a Save, Save As or Save a Copy step marks the document written to output, in this command's format and options: as the save found it if it was closed or another document is active at the end, else as the action leaves it; with no such step, the active document at the end),"source":"folder|open"="folder" (open runs on live documents; with an output folder the run closes each document whose own copy it wrote and that is still at the revision that copy holds, even one the run left changed, and keeps the tab of one whose step or write failed and of one that was never saved),"input":folder|[paths] (folder source),"errorLog":path? (blank disables it),"suppressOpenOptions":bool=false (use caller RAW defaults and fully supported prior XMP without a dialog; unsupported prior settings or unanswerable profile questions fail the input),"suppressWarnings":bool=false (apply caller opening policy without profile questions; import diagnostics remain in notices),"overrideOpen":bool=false (execute action Open steps with the current input path, retaining other Open options; without an executed Open the input fails),"includeNonImages":bool=false (folder inputs report unsupported files as per-file errors instead of skipping them; arrays are unchanged),"includeSubfolders":bool=false (a folder input also takes the images in its subfolders, up to 32 levels and 100000 files; ordinary outputs are flat; namingComponents can retain subfolders when flatOutput is false),"destination":"folder|saveAndClose"="folder" (Save and Close writes the same source path/format; rejects already-open sources and changed result document identity),"output":folder? (required only for folder; omit for Save and Close),"format":"same|png|jpg|psd|tiff|…"="same" (Save and Close requires same),"quality":0..12?,"jpegFormat":"baseline|optimized|progressive"?,"namingComponents":[{"component":choice}|{"text":str}]? (up to six; the exact filename, with no automatic extension),"compatibility":{"macintosh":bool,"windows":bool,"unix":bool}?,"flatOutput":bool=false (structured naming only; put every result directly under output, dropping its subfolder path; duplicate output names make later results error entries),"overrideSaveAs":bool? (recorded routing; requires a directly represented Save configuration),"stopOnError":bool=false (report the first failed input and stop; earlier outputs remain saved),"naming":string? (blank keeps source names; {name}/{NAME}/{Name}, {serial}/{serial:1..4}, {letter}/{LETTER}, {date} and date formats, {ext}/{EXT}; template determines the whole filename),"startingSerial":1..4294967295=1 (position among the inputs; a folder input the opener refuses by name, with includeNonImages, does not use up a number, while an input that fails later, in its import, action or save, still does),"tiffLayers":bool? (Folder default false; Save and Close default true, with false refused when TIFF layer data would be lost),"tiffCompression":"none|lzw|zip"?,"tiffTransparency":bool?,"tiffPyramid":bool=false,"tgaBits":24|32?,"dpxBits":8|10|12|16? (DPX: bits per sample; unset, 8 for an 8-bit document, else 16),"ddsCompression":"none|bc1|bc2|bc3"="none" (DDS: uncompressed, or block compression; BC1 keeps alpha on or off),"ddsMipmaps":bool=false (DDS: also write the full mip chain),"maximizeCompatibility":bool? (PSD/PSB: write the real merged image; unset, Preferences > File Handling > Maximize PSD and PSB File Compatibility, except that destination saveAndClose keeps the merged image each PSD has or lacks),"pdfSpotPlates":bool=true (PDF: spot channels as overprinting Separation plates after the image; a Multichannel document as plates alone, so false refuses it),"pdfStandard":"none|x1a2001|x3-2002|x4-2008"="none" (PDF: write PDF/X; the document flattened, in the output profile's colour),"pdfOutputProfile":"document|working-cmyk"|id|path? (PDF/X: the CMYK output profile; unset, a CMYK document's own or, untagged, the built-in default; else the working CMYK),"pdfBleedMm":0..50=0 (PDF/X: the bleed already inside the document, outside the trim box),"pdfConvert":bool=true (PDF/X-3 and PDF/X-4: false keeps the colour in the document's profile),"calledActions":[{"name","steps"}…]? (internal action references; default: the session's; a named source is selected from the caller)} → {files, errors, stopped?, skipped?, errorLog?, documents?, plannedOutputs? (every output this run plans to write, including the entries that failed: the planned outputs its error-log guard protects; the run's inputs are protected separately)} (structured naming, includeNonImages and Save and Close refuse duplicate results; ordinary native templates keep the later result)"##,
            native,
            batch
        ),
        spec!(
            "file.scripts.imageProcessor",
            "Image Processor…",
            &["File", "Scripts"],
            None,
            r##"{"source":"folder|current|open"="folder" (current processes a copy of the active document; open processes copies of all open documents, including unsaved edits; originals and history stay unchanged),"input":folder|[paths]? (required for folder source),"openFirstImage":bool=false (folder source only; a first RAW returns {pending:true,rawSettingsRequired:{path}} before writing; the desktop opens RAW Develop and resumes with its chosen settings; action playback requires explicit rawSettings),"rawSettings":json? (run-local {firstPath,settings,defaults,crop?}: RAW Develop settings, workflow defaults and optional normalized {top,left,bottom,right} crop; folder source only, null is unset; requires openFirstImage and the same first input, which must be a RAW; every RAW uses them instead of its sidecar),"includeSubfolders":bool=false (a folder input also takes the images in its subfolders, up to 32 levels and 100000 files; each result keeps its subfolder under output),"output":folder,"format":"jpg|png|psd|tiff|…"="jpg","quality":0..12=8,"jpegFormat":"baseline|optimized|progressive"?,"tiffLayers":bool=false,"tiffCompression":"none|lzw|zip"?,"tiffTransparency":bool?,"tiffPyramid":bool=false,"tgaBits":24|32?,"dpxBits":8|10|12|16? (DPX: bits per sample; unset, 8 for an 8-bit document, else 16),"ddsCompression":"none|bc1|bc2|bc3"="none" (DDS: uncompressed, or block compression; BC1 keeps alpha on or off),"ddsMipmaps":bool=false (DDS: also write the full mip chain),"maximizeCompatibility":bool? (PSD/PSB: write the real merged image; unset, Preferences > File Handling > Maximize PSD and PSB File Compatibility),"pdfSpotPlates":bool=true (PDF: spot channels as overprinting Separation plates after the image; a Multichannel document as plates alone, so false refuses it),"width":px?,"height":px? (fit, never enlarge),"convertToSrgb":bool=false,"action":name|index? (Run Action: plays on each image's working copy before it is resized, converted and saved; a JPEG result sees the flattened image; named actions exclude disabled steps and Save steps; an unknown action or set is an error before any file is written),"set":str? (the set of the named action),"jpeg":{enabled?:bool=true,quality?:1..12=5,convertToSrgb?:bool=false,resize?:bool=false,width?:1..30000=1,height?:1..30000=1}|false?,"psd":{enabled?:bool=true,maximizeCompatibility?:bool=true,resize?:bool=false,width?:1..30000=1,height?:1..30000=1}|false?,"tiff":{enabled?:bool=true,lzw?:bool=false,resize?:bool=false,width?:1..30000=1,height?:1..30000=1}|false?} → {files, errors, notices?} (without format, supplying jpeg/psd/tiff selects per-format mode; omitted, null, false or disabled sections are skipped; at least one must be enabled. Errors in per-format mode identify the format.)"##,
            native,
            image_processor
        ),
        // RAW Develop's Save Images: the window's Save, and the same without the GUI. Not a menu-bar item.
        spec!(
            RAW_SAVE_IMAGES,
            "Save Images",
            &[],
            None,
            r##"{"files":[{"path":str,"settings":json? (RAW Develop settings; default: the defaults),"demosaic":"ahd|mhc|bilinear"="ahd"}…],"options":json? (the Save Options as RAW Develop keeps them: preset, destination "sameLocation|newLocation", folder, parts (up to four name parts), begin, extension "lower|upper", format "jpeg|tiff|psd|png|…", quality, limitSize, limitKb, space "srgb|adobeRgb|proPhoto|displayP3", depth "bits8|bits16", intent, resize, fit "widthHeight|dimensions|longSide|shortSide|megapixels|percentage", width, height, side, megapixels, percent, dontEnlarge, resolution, sharpen, sharpenFor "screen|mattePaper|glossyPaper", amount "low|standard|high"; an unknown option, a format without a writer and the metadata choices are refused)} → {files, errors:[{file, error}], warnings:[{file, warning}], nextBegin, stopped} (each raw is developed with its settings and written under its name; a taken name is never replaced: the file takes the next free _1, _2… name)"##,
            native,
            raw_save_images::raw_save_images
        ),
        spec!(
            "file.scripts.loadFilesIntoStack",
            "Load Files into Stack…",
            &["File", "Scripts"],
            None,
            r##"{"paths":[str]|folder,"align":bool=false (Auto-Align Layers on them first),"createSmartObject":bool=false} → new document with one layer per file (inside one smart object with createSmartObject). Photographic metadata comes from the bottom layer's source file"##,
            native,
            load_files_into_stack
        ),
        spec!(
            "file.scripts.loadMultipleDicomFiles",
            "Load Multiple DICOM Files…",
            &["File", "Scripts"],
            None,
            r##"{} → always an error: its dialog and the document it builds are not specified yet, so the command is unsupported and changes nothing (single DICOM files open with File > Open)"##,
            native,
            |_, _| Err(EngineError::Other("Load Multiple DICOM Files is not supported yet: open DICOM files one at a time with File > Open".into()))
        ),
        spec!("file.scripts.flattenAllLayerEffects", "Flatten All Layer Effects", &["File", "Scripts"], None, "{}", has_doc, |s, _| flatten_all_effects(s)),
        spec!(
            "file.scripts.flattenAllMasks",
            "Flatten All Masks",
            &["File", "Scripts"],
            None,
            "{} (pixel layers; masks on other layer kinds are left)",
            has_doc,
            |s, _| flatten_all_masks(s)
        ),
        spec!(
            "file.export.layersToFiles",
            "Layers to Files…",
            &["File", "Export"],
            None,
            r##"{"dir":folder,"format":"png|jpg|psd|tiff|…"="png","prefix":str=document name,"visibleOnly":bool=true,"trim":bool=false,"iccProfile":bool? (Include ICC Profile: false, no profile in any file; true, the document's profile, or its mode's working profile when it has none, PSD included, and none in a CMYK document's PNG; unset, as before),"quality":0..12?,"jpegFormat":"baseline|optimized|progressive"?,"tiffLayers":bool=false,"tiffCompression":"none|lzw|zip"?,"tiffTransparency":bool?,"tiffPyramid":bool=false,"tgaBits":24|32?,"dpxBits":8|10|12|16? (DPX: bits per sample; unset, 8 for an 8-bit document, else 16),"ddsCompression":"none|bc1|bc2|bc3"="none" (DDS: uncompressed, or block compression; BC1 keeps alpha on or off),"ddsMipmaps":bool=false (DDS: also write the full mip chain),"maximizeCompatibility":bool? (PSD/PSB: write the real merged image; unset, Preferences > File Handling > Maximize PSD and PSB File Compatibility),"pdfSpotPlates":bool=true (PDF: spot channels as overprinting Separation plates after the image; a Multichannel document as plates alone, so false refuses it),"pdfStandard":"none|x1a2001|x3-2002|x4-2008"="none" (PDF: write PDF/X; the document flattened, in the output profile's colour),"pdfOutputProfile":"document|working-cmyk"|id|path? (PDF/X: the CMYK output profile; unset, a CMYK document's own or, untagged, the built-in default; else the working CMYK),"pdfBleedMm":0..50=0 (PDF/X: the bleed already inside the document, outside the trim box),"pdfConvert":bool=true (PDF/X-3 and PDF/X-4: false keeps the colour in the document's profile)} → {files}"##,
            native_doc,
            layers_to_files
        ),
        spec!(
            "file.export.colorLookupTables",
            "Color Lookup Tables…",
            &["File", "Export"],
            None,
            r##"{"path":str? (.cube; omit to return the text),"size":7..256=32,"title":str?,"scope":"all|selected"="all","layers":[id,…]?} (needs an RGB, CMYK or Lab document with a Background and an adjustment layer; all: the whole visible stack over the canvas; selected / layer IDs: those adjustment layers alone, in document stacking, masks omitted; Grain layers are left out and named in `warnings`)"##,
            has_doc,
            color_lookup_tables
        ),
        spec!(
            "view.newGuideLayout",
            "New Guide Layout…",
            &["View"],
            None,
            r##"{"columns":n=0,"width":len?,"gutter":len=0,"rows":n=0,"height":len?,"rowGutter":len=gutter,"margin":len|[top,left,bottom,right]=0,"centerColumns":bool=false,"clearExisting":bool=false,"target":"document|selectedArtboards"="document","color":str?} (color: guide name or "#rrggbb"; defaults to the current guide color. len: pixels, or text with px, in, cm, mm, pt, pc or % as typed in Photoshop, e.g. "1 cm"; % is of the target's width for columns, gutters and left/right margins, its height for rows and top/bottom margins)"##,
            has_doc,
            new_guide_layout
        ),
        spec!(
            "view.newGuidesFromShape",
            "New Guides From Shape",
            &["View"],
            None,
            r##"{"layer":id?} (one layer or the selection, including visible shapes directly in selected groups)"##,
            |s| has_shape(s, None),
            guides_from_shape
        ),
        spec!("view.clearCanvasGuides", "Clear Canvas Guides", &["View"], None, "{}", crate::guide_layout::has_guide, |s, _| clear_canvas_guides(s)),
    ]
}

#[cfg(test)]
#[path = "file_cmds/flatten_effects_clip_base_tests.rs"]
mod flatten_effects_clip_base_tests;

#[cfg(test)]
#[path = "file_cmds/flatten_effects_hidden_tests.rs"]
mod flatten_effects_hidden_tests;

#[cfg(test)]
#[path = "file_cmds/load_dicom_files_tests.rs"]
mod load_dicom_files_tests;

#[cfg(test)]
#[path = "file_cmds/place_indexed_refused_tests.rs"]
mod place_indexed_refused_tests;

#[cfg(test)]
#[path = "file_cmds/place_selection_centre_tests.rs"]
mod place_selection_centre_tests;

#[cfg(test)]
#[path = "file_cmds/new_document_xmp_tests.rs"]
mod new_document_xmp_tests;

#[cfg(test)]
#[path = "file_cmds/save_psd_keeps_merged_choice_tests.rs"]
mod save_psd_keeps_merged_choice_tests;

#[cfg(test)]
#[path = "file_cmds/file_info_history_page_tests.rs"]
mod file_info_history_page_tests;

#[cfg(test)]
#[path = "file_cmds/file_info_media_tests.rs"]
mod file_info_media_tests;

#[cfg(test)]
#[path = "file_cmds/file_info_gps_tests.rs"]
mod file_info_gps_tests;

#[cfg(test)]
#[path = "file_cmds/tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "file_cmds/open_as_wrong_format_tests.rs"]
mod open_as_wrong_format_tests;

#[cfg(test)]
#[path = "file_cmds/batch_log_format_tests.rs"]
mod batch_log_format_tests;

#[cfg(test)]
#[path = "file_cmds/export_clut_cube_header_tests.rs"]
mod export_clut_cube_header_tests;

#[cfg(test)]
#[path = "file_cmds/place_group_stacking_tests.rs"]
mod place_group_stacking_tests;

#[cfg(test)]
#[path = "file_cmds/place_covered_artboard_tests.rs"]
mod place_covered_artboard_tests;

#[cfg(test)]
#[path = "file_cmds/layers_to_files_single_layer_tests.rs"]
mod layers_to_files_single_layer_tests;

#[cfg(test)]
#[path = "file_cmds/layers_to_files_png_names_tests.rs"]
mod layers_to_files_png_names_tests;

#[cfg(test)]
#[path = "file_cmds/open_as_smart_object_unsaved_tests.rs"]
mod open_as_smart_object_unsaved_tests;

#[cfg(test)]
#[path = "file_cmds/layers_to_files_adjustment_tests.rs"]
mod layers_to_files_adjustment_tests;

#[cfg(test)]
#[path = "file_cmds/place_job_tests.rs"]
mod place_job_tests;

#[cfg(test)]
#[path = "file_cmds/place_history_names_tests.rs"]
mod place_history_names_tests;

#[cfg(test)]
#[path = "file_cmds/place_linked_history_names_tests.rs"]
mod place_linked_history_names_tests;

#[cfg(test)]
#[path = "file_cmds/open_as_smart_object_number_tests.rs"]
mod open_as_smart_object_number_tests;

#[cfg(test)]
#[path = "file_cmds/open_as_smart_object_tests.rs"]
mod open_as_smart_object_tests;

#[cfg(test)]
#[path = "file_cmds/open_as_smart_object_guides_tests.rs"]
mod open_as_smart_object_guides_tests;

#[cfg(test)]
#[path = "file_cmds/batch_serial_skip_failed_tests.rs"]
mod batch_serial_skip_failed_tests;

#[cfg(test)]
#[path = "file_cmds/open_as_error_name_tests.rs"]
mod open_as_error_name_tests;

#[cfg(test)]
#[path = "file_cmds/batch_opened_files_close_tests.rs"]
mod batch_opened_files_close_tests;

#[cfg(test)]
#[path = "file_cmds/open_as_raw_options_tests.rs"]
mod open_as_raw_options_tests;

#[cfg(test)]
#[path = "file_cmds/place_resolution_tests.rs"]
mod place_resolution_tests;

#[cfg(test)]
#[path = "file_cmds/raw_defaults_res_unit_tests.rs"]
mod raw_defaults_res_unit_tests;

#[cfg(test)]
#[path = "file_cmds/place_pdf_page_tests.rs"]
mod place_pdf_page_tests;

#[cfg(test)]
mod aces_exr_tests {
    use super::*;

    /// File Handling › "Open color-less EXR as ACEScg": off, an EXR opens on io's linear-sRGB
    /// default; on, it opens as ACEScg — the working space ACES render pipelines write.
    #[test]
    fn exr_aces_cg_preference_retags_the_opened_document() {
        let image = photocraft_codecs::Image::from_f32(
            4,
            4,
            photocraft_codecs::ChannelLayout::Rgb,
            &[
                0.25, 0.5, 0.75, 1.0, 0.25, 0.5, 0.75, 1.0, 0.25, 0.5, 0.75, 1.0, 0.25, 0.5, 0.75, 1.0, 0.25, 0.5, 0.75, 1.0, 0.25, 0.5, 0.75, 1.0, 0.25, 0.5,
                0.75, 1.0, 0.25, 0.5, 0.75, 1.0, 0.25, 0.5, 0.75, 1.0, 0.25, 0.5, 0.75, 1.0, 0.25, 0.5, 0.75, 1.0, 0.25, 0.5, 0.75, 1.0,
            ],
        )
        .unwrap();
        let bytes = photocraft_codecs::encode(&image, photocraft_codecs::Format::OpenExr, &photocraft_codecs::EncodeOptions::default()).unwrap();

        let linear = craft_cms::Builtin::LinearSrgb.profile().to_bytes();
        let aces = craft_cms::Builtin::AcesCg.profile().to_bytes();

        // Off (the default): io's linear-sRGB tagging stays.
        let mut s = crate::session();
        open_bytes_as(&mut s, "shot.exr", &bytes, None, None).unwrap();
        let d = &s.active().unwrap().doc;
        assert_eq!(d.icc_profile.as_deref().map(|v| v.as_slice()), Some(linear.as_slice()));

        // On: the same file opens as ACEScg.
        let mut s = crate::session();
        s.prefs.edit(|p| p.file_handling.exr_aces_cg = true);
        open_bytes_as(&mut s, "shot.exr", &bytes, None, None).unwrap();
        let d = &s.active().unwrap().doc;
        assert_eq!(d.icc_profile.as_deref().map(|v| v.as_slice()), Some(aces.as_slice()));
    }

    /// The desktop app opens files as background jobs (File > Open, drag-drop, Open Recent):
    /// the ACEScg preference applies there too, not only to `file.openAs`.
    #[test]
    fn exr_aces_cg_preference_applies_to_background_opens() {
        use crate::jobs::{OpenSource, Started};
        let image = photocraft_codecs::Image::from_f32(4, 4, photocraft_codecs::ChannelLayout::Rgb, &[0.5; 48]).unwrap();
        let bytes =
            std::sync::Arc::new(photocraft_codecs::encode(&image, photocraft_codecs::Format::OpenExr, &photocraft_codecs::EncodeOptions::default()).unwrap());
        let linear = craft_cms::Builtin::LinearSrgb.profile().to_bytes();
        let aces = craft_cms::Builtin::AcesCg.profile().to_bytes();
        for (on, want) in [(false, &linear), (true, &aces)] {
            let mut s = crate::session();
            s.prefs.edit(|p| p.file_handling.exr_aces_cg = on);
            let v = match s.start_open("shot.exr", OpenSource::Bytes(std::sync::Arc::clone(&bytes))).unwrap() {
                Started::Job(id) => s.wait_job(id).unwrap(),
                Started::Done(v) => v,
            };
            // ACEScg isn't the working space, so Ask When Opening holds it for the prompt, which
            // names the ACEScg profile; linear sRGB (io's HDR default) opens without asking.
            let profile = match v.get("held").and_then(Value::as_u64) {
                Some(held) => {
                    assert!(on, "{v}");
                    assert!(v["color"]["embedded"].as_str().unwrap().starts_with("ACEScg"), "{v}");
                    s.take_held_open(held).unwrap().0.icc_profile
                }
                None => {
                    assert!(v.get("document").is_some(), "{v}");
                    s.active().unwrap().doc.icc_profile.clone()
                }
            };
            assert_eq!(profile.as_deref().map(|v| v.as_slice()), Some(want.as_slice()), "exr_aces_cg = {on}");
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "file_cmds/layers_to_files_icc_tests.rs"]
mod layers_to_files_icc_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "file_cmds/load_stack_order_tests.rs"]
mod load_stack_order_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "file_cmds/load_stack_depth_tests.rs"]
mod load_stack_depth_tests;

#[cfg(test)]
#[path = "../guides_from_several_layers_tests.rs"]
mod guides_from_several_layers_tests;
