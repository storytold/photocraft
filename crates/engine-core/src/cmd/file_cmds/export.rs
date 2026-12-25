use super::paths::{extension, join, sanitize, stem, write_file};
use super::save::{SaveOpts, encode};
use super::{
    ColorMode, Document, EngineError, Layer, LayerContent, LayerId, PixelFormat, Rect, Result, Session, Surface, Value, from_rgba_into, json, str_param,
};

#[cfg(test)]
#[path = "layers_to_files_index_tests.rs"]
mod layers_to_files_index_tests;

#[cfg(test)]
#[path = "layers_to_files_destination_tests.rs"]
mod layers_to_files_destination_tests;

#[cfg(test)]
#[path = "layers_to_files_tif_tests.rs"]
mod layers_to_files_tif_tests;

#[cfg(test)]
#[path = "export_channels_tests.rs"]
mod export_channels_tests;

// ---------- Export ----------

/// Layers to Files requires another layer when the document only contains a Background.
pub fn layers_to_files_needs_more_layers(doc: &Document) -> bool {
    doc.layers.len() == 1 && doc.background().is_some()
}

pub(super) fn layers_to_files(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export.layersToFiles";
    // The destination (#13969), before the first write: empty asks for one (the files would land
    // in the working folder), and a folder that doesn't exist is refused, never created.
    let dir = str_param(p, "dir", cmd).or_else(|_| str_param(p, "output", cmd)).unwrap_or_default().to_string();
    if dir.trim().is_empty() {
        return Err(EngineError::Other("Please specify destination.".into()));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if matches!(std::path::Path::new(&dir).try_exists(), Ok(false)) {
        return Err(EngineError::Other(format!("Destination does not exist: {dir}")));
    }
    let report = export_layers_report_with(s, p, |name, bytes| write_file(&join(&dir, name), bytes))?;
    let files: Vec<String> = report.files.iter().map(|name| join(&dir, name)).collect();
    Ok(json!({"files": files, "skipped": report.skipped}))
}

/// The bodies of `file.export.layersToFiles`, streamed to `write` as a single-component filename
/// plus its bytes: one file per exported layer (top to bottom, like Photoshop's numbering),
/// encoded but never touched as a path. Automation writes exactly these bytes beneath its write
/// root (#3216), so the two paths cannot drift. Returns the filenames written, in order.
pub fn export_layers_with(s: &Session, p: &Value, write: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<Vec<String>> {
    export_layers_report_with(s, p, write).map(|report| report.files)
}

/// A top-level layer omitted from a successful Layers to Files export.
#[derive(Debug, serde::Serialize)]
pub struct SkippedExportLayer {
    /// Session layer id (names need not be unique).
    pub layer: u64,
    /// Original name, not the sanitized filename component.
    pub name: String,
    /// Why the layer produced no file.
    pub reason: &'static str,
}

/// Filenames written and layers skipped, each in top-to-bottom order.
#[derive(Debug, Default)]
pub struct LayerExportReport {
    pub files: Vec<String>,
    pub skipped: Vec<SkippedExportLayer>,
}

/// A batch exporter's `format` as the extension of every file it writes: leading dots dropped,
/// lower case, and only ASCII letters and digits, so it stays inside the one filename component
/// handed to `write` (a separator or `..` would place files outside the chosen folder). `None`
/// when it is not a bare name.
pub(crate) fn bare_format(raw: &str) -> Option<String> {
    let name = raw.trim_start_matches('.').to_ascii_lowercase();
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric())).then_some(name)
}

/// The same export as [`export_layers_with`], with an explanation for every omitted layer.
/// Groups are walked, as the reference walks them (#13957): a group gets no file, every layer in
/// it does, named `<prefix>_<group index>s_<index in group>_<name>` (one `<index>s_` per level,
/// so two groups deep is `<prefix>_0000s_0000s_0000_<name>`). Art layers and groups are counted
/// separately at each level, top to bottom; a skipped layer keeps its number (#13959). With
/// `visibleOnly`, the layers of a hidden group are skipped; without it they are exported. A
/// layer's file keeps it inside its groups. Encoding and write failures remain errors, never
/// successful skips.
pub fn export_layers_report_with(s: &Session, p: &Value, mut write: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<LayerExportReport> {
    let cmd = "file.export.layersToFiles";
    let Some(format) = bare_format(p.get("format").and_then(Value::as_str).unwrap_or("png")) else {
        return Err(EngineError::BadParams { cmd: cmd.into(), msg: "`format` must be a file extension such as png".into() });
    };
    let trim = p.get("trim").and_then(Value::as_bool).unwrap_or(false);
    let visible_only = p.get("visibleOnly").and_then(Value::as_bool).unwrap_or(true);
    // Callers outside `Session::execute` (headless workspace exports) carry the session's gate
    // into `encode`, so a PSD embeds no file a linked smart object names.
    let _authorization = crate::jobs::render_authorization_scope(s.authorize);
    let mut save = SaveOpts::from_params(s, p, cmd)?;
    // Include ICC Profile (#13973); unset, each file embeds what it did before.
    let icc = super::save::tiff_bool_param(p, "iccProfile", cmd)?;
    save.embed_icc = icc;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if layers_to_files_needs_more_layers(&d.doc) {
        return Err(EngineError::Other("Layers to Files needs a document with multiple layers.".into()));
    }
    let prefix = p.get("prefix").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| stem(&d.doc.name));
    let mut doc = d.doc.clone();
    if icc == Some(true) && doc.icc_profile.is_none() && matches!(doc.mode, ColorMode::Rgb | ColorMode::Grayscale) {
        // Only the exported copy gains a tag; the open document remains untagged.
        let profile = crate::color_cmds::export_working_profile(s, doc.mode)?.to_bytes();
        std::sync::Arc::make_mut(&mut doc).icc_profile = Some(profile);
    }
    let mut report = LayerExportReport::default();
    let mut planned = Vec::new();
    plan_layer_exports(&doc.layers, &mut Vec::new(), "", &format, visible_only, &mut planned, &mut report.skipped)?;
    // PNG file names use dashes for spaces (measured); the other formats keep them.
    let part = |text: &str| if format == "png" { sanitize(text).replace(' ', "-") } else { sanitize(text) };
    // The prefix is optional; only the layer name needs the empty-name fallback.
    let prefix_part = if prefix.is_empty() { String::new() } else { part(&prefix) };
    let extension = if format == "tiff" { "tif" } else { format.as_str() };
    let file_name = |l: &Layer, number: &str| format!("{prefix_part}_{number}_{}.{extension}", part(&l.name));
    // Every name is known before anything is encoded: one that no file system takes (each group level adds
    // 6 bytes, so about 41 nested groups pass 255) fails the export before the first file is written.
    for PlannedLayer { l, number, .. } in &planned {
        let name = file_name(l, number);
        if name.len() > MAX_FILE_NAME_BYTES {
            return Err(EngineError::Other(format!(
                "Layers to Files: the file name for layer \"{}\" is {} bytes, more than the {MAX_FILE_NAME_BYTES} a file name can hold; shorten the layer or prefix name or nest it in fewer groups",
                l.name,
                name.len()
            )));
        }
    }
    for PlannedLayer { l, groups, number } in planned {
        let mut one = (*doc).clone();
        let mut only = l.clone();
        only.visible = true;
        only.clipped = false;
        // The layer stays inside its groups (each shown, holding only the next one in).
        for group in groups.iter().rev() {
            let mut g = (*group).clone();
            g.visible = true;
            g.clipped = false;
            if let Some(children) = g.children_mut() {
                *children = vec![only];
            }
            only = g;
        }
        one.layers = vec![only].into();
        if trim {
            let mut bounds = Rect::EMPTY;
            let _ = photocraft_compose::render_bands(&one, one.bounds(), 0, |band| -> std::result::Result<(), ()> {
                let width = band.rect.width() as usize;
                for (i, rgba) in band.px.iter().enumerate() {
                    if rgba[3] > 0.0 && width > 0 {
                        let x = band.rect.x0 + (i % width) as i32;
                        let y = band.rect.y0 + (i / width) as i32;
                        bounds = bounds.union(&Rect::new(x, y, x + 1, y + 1));
                    }
                }
                Ok(())
            });
            if !bounds.is_empty() && bounds != one.bounds() {
                crate::image_cmds::trim_export_copy(&mut one, cmd, bounds)?;
            }
        }

        let name = file_name(l, &number);
        let mut save = include_icc(&mut one, &format, icc, save);
        // TIFF, BMP and Targa files are flattened on white, as the reference writes them (#13967):
        // a white fill under the layer, and a TIFF without a transparency channel. PNG and PSD
        // keep transparency; other modes and 32-bit documents keep today's output (not measured), and
        // so do 16-bit BMP and Targa files (a 16-bit TIFF is measured).
        let depth = one.depth;
        let flattens = match format.as_str() {
            // ZIP- (and JPEG-) compressed TIFF files are not measured and keep today's output.
            "tif" | "tiff" => {
                depth != photocraft_color::SampleType::F32
                    && matches!(save.tiff_compression, None | Some(photocraft_codecs::TiffCompression::None | photocraft_codecs::TiffCompression::Lzw))
            }
            "bmp" | "tga" | "targa" => depth == photocraft_color::SampleType::U8,
            _ => false,
        };
        if flattens && one.mode == ColorMode::Rgb {
            one.layers.insert(0, Layer::new("Background", LayerContent::Fill(photocraft_doc::Fill::Solid(photocraft_color::Color::WHITE))));
            save.tiff_transparency = Some(false);
        }
        let (bytes, _warnings) = encode(&one, &name, save)?;
        write(&name, &bytes)?;
        report.files.push(name);
    }
    Ok(report)
}

/// Whether `format` (a bare lower-case extension) is a raster image format the channel export can
/// write: a codec PhotoCraft writes, never a layered project or another document format (#23913 review).
fn is_layer_export_image_format(format: &str) -> bool {
    photocraft_formats::from_extension(format)
        .is_some_and(|f| f.raster_codec().is_some() && f.capabilities().write == photocraft_formats::Availability::Available)
}

/// The image format a layer channel export to `path` writes: `format` when given (it must name the
/// same format as the path's extension), otherwise the extension of `path`, else `png`. The file's
/// name and its bytes always agree (#23913 review).
pub fn layer_channel_format(path: &str, format: Option<&str>) -> Result<String> {
    let cmd = "layer.exportChannel";
    let from_format = format
        .map(|raw| bare_format(raw).ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: "`format` must be a file extension such as png".into() }))
        .transpose()?;
    let from_path = extension(path);
    // A layered project or document destination is refused before any encoding, with the
    // wording the writers use, whatever the bytes would be.
    if from_format.is_none()
        && let Some(ext) = from_path.as_deref()
        && super::paths::document_path(&format!("layer.{ext}"))
    {
        return Err(EngineError::BadParams {
            cmd: cmd.into(),
            msg: format!("`{path}` is a layered project or document file; export the channel to an image file instead"),
        });
    }
    match (from_format, from_path) {
        (Some(f), Some(ext))
            if f != ext
                && !(photocraft_formats::from_extension(&f).is_some()
                    && photocraft_formats::from_extension(&f) == photocraft_formats::from_extension(&ext)) =>
        {
            Err(EngineError::BadParams {
                cmd: cmd.into(),
                msg: format!("`format` is `{f}` but `path` ends in `.{ext}`; give a path with the same extension or omit `format`"),
            })
        }
        (Some(f), _) => Ok(f),
        (None, Some(ext)) => Ok(ext),
        (None, None) => Ok("png".into()),
    }
}

/// Export one layer's own channel as a single file, streamed to `write` as one filename (its
/// extension is the format) plus bytes: `kind: "pixels"` (the default) writes the layer's raw
/// pixels with its mask, vector mask, effects, opacity and blend stripped — the layer alone,
/// at its place on the canvas; `kind: "mask"` writes the mask surface's own grayscale values
/// (density not applied) over the whole canvas, the surface's default filling the untouched
/// area. A group has no pixels of its own but its mask exports like any layer's. The file is
/// always a raster image: a layered or document format is refused (#23913). Automation writes
/// exactly these bytes beneath its write root.
pub fn export_layer_channels_with(s: &Session, p: &Value, mut write: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<Vec<String>> {
    let cmd = "layer.exportChannel";
    let layer_id =
        p.get("layer").and_then(Value::as_u64).ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: "`layer` (a layer id) is required".into() })?;
    let kind = match p.get("kind") {
        None => "pixels",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "`kind` must be \"pixels\" or \"mask\"".into() }),
    };
    if kind != "pixels" && kind != "mask" {
        return Err(EngineError::BadParams { cmd: cmd.into(), msg: "`kind` must be \"pixels\" or \"mask\"".into() });
    }
    let raw_format = match p.get("format") {
        None => "png",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "`format` must be a file extension such as png".into() }),
    };
    let format =
        bare_format(raw_format).ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: "`format` must be a file extension such as png".into() })?;
    if !is_layer_export_image_format(&format) {
        return Err(EngineError::BadParams {
            cmd: cmd.into(),
            msg: format!("`format` must be an image format PhotoCraft writes, such as png or jpg (got {format})"),
        });
    }
    let _authorization = crate::jobs::render_authorization_scope(s.authorize);
    let save = SaveOpts::from_params(s, p, cmd)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let target = d.doc.layer(LayerId(layer_id)).ok_or_else(|| EngineError::Other(format!("no layer {layer_id}")))?.clone();
    let mut one = (*d.doc).clone();
    let name = format!("layer.{format}");
    // The isolated layer exports its own pixels or mask only: the document's extra channels
    // (alpha/spot, Quick Mask) must not become extra samples of a TIFF/PSD copy or make it matte
    // the layer's own transparency over white, and the palette, duotone inks and recorded colour
    // indices belong to the document's mode, not to the exported channel.
    one.channels.clear();
    one.quick_mask = None;
    one.quick_mask_unselected = false;
    one.color_indices = None;
    one.color_table = None;
    one.duotone = None;
    if kind == "mask" {
        let mask = target.mask.as_ref().ok_or_else(|| EngineError::Other(format!("layer {} has no mask", target.name)))?;
        // The mask channel is grayscale in the document's depth, so an Indexed palette or
        // Duotone inks are never applied to its values, and the mask surface is read a band of
        // rows at a time into the new tiles: no full-canvas sample buffer is allocated.
        one.mode = ColorMode::Grayscale;
        one.icc_profile = None;
        let fmt = PixelFormat::new(ColorMode::Grayscale, one.depth, true);
        let canvas = one.bounds();
        let surf = mask_export_surface(&mask.surface, fmt, canvas)?;
        let mut only = Layer::new(target.name.clone(), LayerContent::Raster(surf));
        only.id = target.id;
        one.layers = vec![only].into();
    } else {
        if target.children().is_some() {
            return Err(EngineError::Other("a group has no pixels of its own; export a layer inside it, or its mask with kind \"mask\"".into()));
        }
        if matches!(target.content, LayerContent::Adjustment(_)) {
            return Err(EngineError::Other("adjustment layer has no pixels of its own".into()));
        }
        let mut only = target;
        only.visible = true;
        only.clipped = false;
        only.blend = photocraft_color::BlendMode::Normal;
        only.opacity = 1.0;
        only.fill_opacity = 1.0;
        only.excluded_channels = 0;
        only.blend_if = photocraft_doc::BlendIf::default();
        only.mask = None;
        only.vector_mask = None;
        only.effects = photocraft_doc::Effects::default();
        one.layers = vec![only].into();
        // The layer's pixels are stored expanded (RGB/Grayscale); exporting them as the document's
        // Indexed, Bitmap or Duotone mode would apply its palette or inks to them instead.
        one.mode = one.pixel_format().mode;
    }
    let (bytes, _warnings) = encode(&one, &name, save)?;
    write(&name, &bytes)?;
    Ok(vec![name])
}

/// The mask channel of `source` as a grayscale surface at the document's depth: only the tiles
/// the mask actually holds are copied, one tile at a time, so a reveal-all mask or two distant
/// tiles never materialise the canvas between them. The output surface lives until `encode`
/// runs, so its tiles are charged to the memory gate before any is allocated (#23913 review).
fn mask_export_surface(source: &Surface, fmt: PixelFormat, canvas: Rect) -> Result<Surface> {
    let default_value = source.default_pixel().first().copied().unwrap_or(0.0);
    let mut held: Vec<Rect> = source.tiles().map(|(coord, _)| coord.rect().intersect(&canvas)).filter(|r| !r.is_empty()).collect();
    held.sort_by_key(|r| (r.y0, r.x0));
    let need = photocraft_raster::stored_tiles_bytes(held.len() as u64, &fmt);
    // A cap every target enforces (native included), then the web headroom probe: a dense mask
    // whose output would be too big for a working set is refused before any tile is allocated.
    crate::allocation::check_dense_bytes(need, "exporting the layer mask")?;
    crate::memory_gate::ensure("export the layer mask", need)?;
    let mut surf = Surface::with_default(fmt, &[default_value, 1.0]);
    let bpp = fmt.bytes_per_pixel();
    for area in held {
        surf.try_write_rows_with(area, |y, x0, dst| {
            let mut row = vec![0.0f32; dst.len() / bpp];
            source.sample_row_strided(y, x0, 1, 0, &mut row);
            for (v, out) in row.iter().zip(dst.chunks_exact_mut(bpp)) {
                photocraft_raster::encode_pixel(&fmt, &[*v, 1.0], out);
            }
        })
        .map_err(|e| crate::allocation::error("exporting the layer mask", &e.to_string()))?;
    }
    Ok(surf)
}

/// How deep [`plan_layer_exports`] follows groups before refusing the document.
const MAX_GROUP_DEPTH: usize = 128;

/// The longest file name, in bytes, that common file systems (ext4, APFS, NTFS) take.
const MAX_FILE_NAME_BYTES: usize = 255;

/// One layer Layers to Files writes: the layer, its groups (outermost first) and its number
/// (`0000s_0001` for the second art layer of the first group).
struct PlannedLayer<'a> {
    l: &'a Layer,
    groups: Vec<&'a Layer>,
    number: String,
}

/// The layers of `layers` (one level, bottom first as stored) to write, top to bottom, with
/// their groups walked; skips go to `skipped`. `path` is the group part of the number so far.
fn plan_layer_exports<'a>(
    layers: &'a [Layer],
    groups: &mut Vec<&'a Layer>,
    path: &str,
    format: &str,
    visible_only: bool,
    planned: &mut Vec<PlannedLayer<'a>>,
    skipped: &mut Vec<SkippedExportLayer>,
) -> Result<()> {
    if groups.len() > MAX_GROUP_DEPTH {
        return Err(EngineError::Other(format!("Layers to Files: groups nested more than {MAX_GROUP_DEPTH} deep")));
    }
    let (mut art, mut group) = (0usize, 0usize);
    for l in layers.iter().rev() {
        if let Some(children) = l.children() {
            let number = group;
            group += 1;
            if !l.visible && visible_only {
                skip_hidden_group(children, skipped);
                continue;
            }
            groups.push(l);
            let r = plan_layer_exports(children, groups, &format!("{path}{number:04}s_"), format, visible_only, planned, skipped);
            groups.pop();
            r?;
            continue;
        }
        // Every layer takes its index, even one skipped as hidden or as an adjustment, so a file
        // keeps the same number whether Visible Layers Only is on or off (#13959). An adjustment
        // layer has no pixels of its own: for PNG and JPEG it exports like an empty layer under its
        // own number, as measured (#13966); the other formats were not measured and still skip it,
        // leaving its number unused.
        let number = format!("{path}{art:04}");
        art += 1;
        if !l.visible && visible_only {
            skipped.push(SkippedExportLayer { layer: l.id.0, name: l.name.clone(), reason: "hidden by visibleOnly" });
            continue;
        }
        // Only a top-level adjustment whose mask hides nothing was measured: the white mask every
        // new one gets. One whose mask hides something (painted, or made from a selection), that
        // has a vector mask or that sits in a group was not, so it keeps today's skip in every format.
        let masked = l.vector_mask.is_some()
            || l.mask
                .as_ref()
                .is_some_and(|m| m.enabled && (m.surface.default_pixel().first().is_some_and(|v| *v < 1.0) || !m.surface.content_bounds().is_empty()));
        let measured = !masked && groups.is_empty() && matches!(format, "png" | "jpg" | "jpeg");
        if matches!(l.content, LayerContent::Adjustment(_)) && !measured {
            skipped.push(SkippedExportLayer { layer: l.id.0, name: l.name.clone(), reason: "adjustment layer has no pixels of its own" });
            continue;
        }
        planned.push(PlannedLayer { l, groups: groups.clone(), number });
    }
    Ok(())
}

/// Every layer under a group hidden while Visible Layers Only is on, top to bottom, as skipped.
fn skip_hidden_group(layers: &[Layer], skipped: &mut Vec<SkippedExportLayer>) {
    let mut stack: Vec<&Layer> = layers.iter().collect();
    while let Some(l) = stack.pop() {
        match l.children() {
            Some(children) => stack.extend(children.iter()),
            None => skipped.push(SkippedExportLayer { layer: l.id.0, name: l.name.clone(), reason: "hidden by visibleOnly" }),
        }
    }
}

/// Include ICC Profile for one layer file: off, no profile; on, the document's profile, or the one
/// its colours are taken to be in when it has none (PSD included), except that a CMYK document's
/// PNG (written as RGB) carries none, as measured. Unset changes nothing. Off only leaves the
/// profile out of the file (`save.embed_icc`): the document keeps it, since its colours (a CMYK
/// document's conversion to RGB) are read through it.
fn include_icc(one: &mut Document, format: &str, icc: Option<bool>, mut save: SaveOpts) -> SaveOpts {
    match icc {
        Some(true) if format == "png" && one.mode == ColorMode::Cmyk => save.embed_icc = Some(false),
        Some(true) if one.icc_profile.is_none() => one.icc_profile = Some(crate::color_cmds::working_profile(one.mode).to_bytes()),
        _ => {}
    }
    save
}

/// Adjustment layers that can be represented as an RGB-only LUT, in document stack order.
/// A LUT has no spatial coordinates, so masks and clipping geometry are deliberately stripped
/// at bake time. Group adjustments need their enclosing group's compositing semantics and are
/// not silently flattened as independent layers.
fn lut_layers<'a>(doc: &'a Document, ids: Option<&[LayerId]>) -> Result<Vec<&'a Layer>> {
    const CMD: &str = "file.export.colorLookupTables";
    let mut selected = Vec::new();
    if let Some(ids) = ids {
        if ids.is_empty() {
            return Err(EngineError::BadParams { cmd: CMD.into(), msg: "select at least one adjustment layer".into() });
        }
        for id in ids {
            if selected.contains(id) {
                return Err(EngineError::BadParams { cmd: CMD.into(), msg: format!("duplicate layer id {}", id.0) });
            }
            let Some(layer) = doc.layer(*id) else { return Err(EngineError::NoLayer(*id)) };
            if !matches!(layer.content, LayerContent::Adjustment(_)) {
                return Err(EngineError::BadParams { cmd: CMD.into(), msg: format!("layer {} is not an adjustment layer", id.0) });
            }
            if !layer.visible {
                return Err(EngineError::BadParams { cmd: CMD.into(), msg: format!("layer {} is hidden", id.0) });
            }
            if !doc.layers.iter().any(|root| root.id == *id) {
                return Err(EngineError::BadParams {
                    cmd: CMD.into(),
                    msg: format!("layer {} is nested in a group; export top-level adjustment layers", id.0),
                });
            }
            selected.push(*id);
        }
    }
    let mut layers = Vec::new();
    for l in &doc.layers {
        if l.visible && matches!(l.content, LayerContent::Adjustment(_)) && (ids.is_none() || selected.contains(&l.id)) {
            layers.push(l);
        }
    }
    // An explicit list or the selection must name something to export; the default export of a document whose
    // adjustment layers are all hidden is the identity table (#13743), as in RGB.
    if layers.is_empty() && ids.is_some() {
        return Err(EngineError::BadParams { cmd: CMD.into(), msg: "no visible adjustment layers to export".into() });
    }
    Ok(layers)
}

/// Refuses `layers` that hold an adjustment reading other pixels (Clarity and dehaze): a colour
/// table maps each colour alone, and the neighbours in the baked lattice are unrelated colours.
fn refuse_spatial<'a>(layers: impl IntoIterator<Item = &'a Layer>) -> Result<()> {
    if layers.into_iter().any(|l| photocraft_compose::spatial_reach_in(std::slice::from_ref(l)) > 0) {
        return Err(EngineError::BadParams {
            cmd: "file.export.colorLookupTables".into(),
            msg: "a color lookup table can't hold a Clarity and dehaze layer: hide it and export again".into(),
        });
    }
    Ok(())
}

/// Whether `l` is a Grain layer that adds grain. A lookup table maps colours alone, so noise that follows the pixel
/// position would only speckle its entries.
fn adds_grain(l: &Layer) -> bool {
    matches!(&l.content, LayerContent::Adjustment(photocraft_doc::Adjustment::Grain { amount, .. }) if *amount > 0.0)
}

/// `doc` with the grain of its visible Grain layers turned off, and their names; the document itself when it shows none.
/// The layers stay visible, in their blend mode: that mode is a colour change a table can hold, and the layers clipped
/// to a Grain layer are blended with it.
fn without_grain(doc: &Document) -> (std::borrow::Cow<'_, Document>, Vec<String>) {
    fn find(layers: &[Layer], found: &mut Vec<(LayerId, String)>) {
        for l in layers.iter().filter(|l| l.visible) {
            if adds_grain(l) {
                found.push((l.id, l.name.clone()));
            }
            if let Some(children) = l.children() {
                find(children, found);
            }
        }
    }
    let mut found = Vec::new();
    find(&doc.layers, &mut found);
    if found.is_empty() {
        return (std::borrow::Cow::Borrowed(doc), Vec::new());
    }
    let mut plain = doc.clone();
    for (id, _) in &found {
        if let Some(LayerContent::Adjustment(photocraft_doc::Adjustment::Grain { amount, .. })) = plain.layer_mut(*id).map(|l| &mut l.content) {
            *amount = 0.0;
        }
    }
    (std::borrow::Cow::Owned(plain), found.into_iter().map(|(_, name)| name).collect())
}

/// Bake the chosen adjustment stack against an identity RGB lattice.
/// Source order always follows the document stack, even if an explicit list is reversed.
fn bake_cube_layers(size: usize, title: &str, layers: &[&Layer], depth: photocraft_color::SampleType) -> String {
    let n = size;
    let (w, h) = ((n * n) as u32, n as u32);
    let mut lattice = Document::new("lut", photocraft_doc::Size::new(w, h), ColorMode::Rgb, photocraft_color::SampleType::F32);
    let fmt = lattice.pixel_format();
    let step = 1.0 / (n - 1) as f32;
    let mut data = Vec::with_capacity((w * h) as usize * fmt.channels());
    for g in 0..n {
        for b in 0..n {
            for r in 0..n {
                let mut px = [0.0f32; 8];
                let k = from_rgba_into(&fmt, [r as f32 * step, g as f32 * step, b as f32 * step, 1.0], &mut px);
                data.extend_from_slice(&px[..k]);
            }
        }
    }
    let mut surf = Surface::new(fmt);
    surf.write_region(Rect::new(0, 0, w as i32, h as i32), &data);
    lattice.layers.push(Layer::new("Lattice", LayerContent::Raster(surf)));
    for l in layers {
        let mut a = (*l).clone();
        // Masks and clipping are spatial; a LUT is the adjustment stack's colour mapping.
        a.mask = None;
        a.vector_mask = None;
        a.clipped = false;
        lattice.layers.push(a);
    }
    let out = photocraft_compose::flatten(&lattice);
    // The shared writer owns CUBE syntax and precision; baking stays app-local.
    let rows = (0..n).flat_map(|b| (0..n).flat_map(move |g| (0..n).map(move |r| (b, g, r)))).map(|(b, g, r)| {
        let px = out.px[g * w as usize + b * n + r];
        [px[0], px[1], px[2]]
    });
    craft_cms::lutfile::write_cube_export("PhotoCraft", title, n, !matches!(depth, photocraft_color::SampleType::F32), rows)
}

/// How the refusal of a canvas too small for the lattice begins ([`bake_cube`] keeps the adjustment table for it alone).
const CANVAS_TOO_SMALL: &str = "the canvas is too small";

/// Most renders [`bake_cube_stack`] makes: a canvas far smaller than the lattice needs one pass
/// per lattice entry sharing a pixel, and the bake refuses rather than run for minutes.
const MAX_STACK_RENDERS: usize = 1 << 16;

/// Most 256 × 256 tiles one render's lattice surface may hold (64 MiB as F32 RGBA).
const MAX_LATTICE_TILES: usize = 64;

/// A lattice entry in [`bake_cube_stack`]: its lattice column (`b·n + r`), row (`g`) and the
/// canvas pixel it is laid on.
type LatticeEntry = (usize, usize, (usize, usize));

/// The canvas pixel lattice entry (`c`, `g`) is laid on, for an `n`-point table on a `w` × `h` canvas.
/// 64-bit products: `c * w` overflows `usize` on a 32-bit target (wasm32) for a wide canvas and would
/// read the wrong pixel. The quotients are below `w` and `h`, so they fit back.
fn lattice_pos(n: usize, w: usize, h: usize, c: usize, g: usize) -> (usize, usize) {
    let cols = (n * n) as u64;
    ((c as u64 * w as u64 / cols) as usize, (g as u64 * h as u64 / n as u64) as usize)
}

/// How many renders a whole-stack bake needs: a pass renders one entry per canvas pixel, so a pixel
/// shared by `k` entries is in `k` passes, and a row is rendered once per pass that reaches it, the
/// most any of its pixels share. Counted from the entries per pixel alone, so a request over the
/// limit costs no pass allocation.
fn stack_render_rows(n: usize, w: usize, h: usize) -> usize {
    let mut shared: std::collections::HashMap<(usize, usize), usize> = std::collections::HashMap::new();
    for g in 0..n {
        for c in 0..n * n {
            *shared.entry(lattice_pos(n, w, h, c, g)).or_insert(0) += 1;
        }
    }
    let mut per_row: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (&(_, y), &k) in &shared {
        let m = per_row.entry(y).or_insert(0);
        *m = (*m).max(k);
    }
    per_row.values().sum()
}

/// A sample written into the lattice surface allocates its whole tile (1 MiB as F32 RGBA), so a pass
/// whose entries lie in many tiles of a huge canvas (35937 samples at 33 points, one tile each, is 35
/// GiB) is cut into chunks of at most [`MAX_LATTICE_TILES`] tiles, each rendered on its own. Entries
/// are in row order, so a chunk is a run of one row.
fn split_by_tiles(passes: Vec<Vec<LatticeEntry>>) -> Vec<Vec<LatticeEntry>> {
    let tile = photocraft_geom::TILE_SIZE as usize;
    let mut chunks: Vec<Vec<LatticeEntry>> = Vec::new();
    for pass in passes {
        let mut tiles = std::collections::HashSet::new();
        let mut current: Vec<LatticeEntry> = Vec::new();
        for e in pass {
            let t = (e.2.0 / tile, e.2.1 / tile);
            if !tiles.contains(&t) && tiles.len() >= MAX_LATTICE_TILES {
                chunks.push(std::mem::take(&mut current));
                tiles.clear();
            }
            tiles.insert(t);
            current.push(e);
        }
        if !current.is_empty() {
            chunks.push(current);
        }
    }
    chunks
}

/// The visible layers above the Background that a whole-stack table bakes (#13742).
fn stack_layers(doc: &Document) -> Vec<&Layer> {
    let bg = doc.background().map(|l| l.id);
    doc.layers.iter().filter(|l| l.visible && Some(l.id) != bg).collect()
}

/// Bake the document's whole visible stack, as the reference application does (#13742): the
/// lattice image takes the place of the Background's pixels, laid out over the canvas (lattice
/// column `b·n + r`, row `g`, stretched to the canvas size; each entry is read at its block's first
/// pixel), and every visible layer above it is composited over it as the document renders, with
/// opacity, blend mode, masks and clipping. A canvas smaller than the lattice takes several
/// passes. Only the rows holding entries are rendered, so a huge canvas stays cheap.
fn bake_cube_stack(size: usize, title: &str, doc: &Document) -> Result<String> {
    const CMD: &str = "file.export.colorLookupTables";
    let n = size;
    let (w, h) = (doc.size.width as usize, doc.size.height as usize);
    if w == 0 || h == 0 {
        return Err(EngineError::BadParams { cmd: CMD.into(), msg: "the canvas is empty".into() });
    }
    let cols = n * n;
    let at = |c: usize, g: usize| lattice_pos(n, w, h, c, g);
    let too_many =
        || EngineError::BadParams { cmd: CMD.into(), msg: format!("{CANVAS_TOO_SMALL} for a {n}-point table; use fewer grid points or a larger canvas") };
    // The work limit is checked from the entries-per-pixel counts, before any pass is allocated.
    if stack_render_rows(n, w, h) > MAX_STACK_RENDERS {
        return Err(too_many());
    }
    // Entries sharing a canvas pixel go to successive passes.
    let mut seen = std::collections::HashMap::new();
    let mut passes: Vec<Vec<LatticeEntry>> = Vec::new();
    for g in 0..n {
        for c in 0..cols {
            let pos = at(c, g);
            let k = seen.entry(pos).or_insert(0usize);
            if passes.len() <= *k {
                passes.push(Vec::new());
            }
            passes[*k].push((c, g, pos));
            *k += 1;
        }
    }
    let passes = split_by_tiles(passes);
    let rows: usize = passes.iter().map(|p| p.iter().map(|e| e.2.1).collect::<std::collections::BTreeSet<_>>().len()).sum();
    if rows > MAX_STACK_RENDERS {
        return Err(too_many());
    }
    let step = 1.0 / (n - 1) as f32;
    let colour = |c: usize, g: usize| [(c % n) as f32 * step, g as f32 * step, (c / n) as f32 * step];
    // The lattice and the composite in floating point, whatever the document's depth: the
    // reference's tables of 8-bit documents are exact to their 1/32768 steps (mid grey is 0.5).
    let depth = photocraft_color::SampleType::F32;
    let fmt = photocraft_color::PixelFormat::new(ColorMode::Rgb, depth, true);
    let mut out = vec![[0.0f32; 3]; cols * n];
    for pass in &passes {
        let mut surf = Surface::new(fmt);
        for &(c, g, (x, y)) in pass {
            let rgb = colour(c, g);
            // A tile that cannot be allocated is an error of this export, not an abort.
            surf.try_write_region(
                Rect::new(x as i32, y as i32, x as i32 + 1, y as i32 + 1),
                &photocraft_raster::from_rgba(&fmt, [rgb[0], rgb[1], rgb[2], 1.0]),
            )?;
        }
        let mut grid = doc.clone();
        grid.selection = None;
        grid.depth = depth;
        let lattice = Layer::new("Lattice", LayerContent::Raster(surf));
        match grid.layers.iter().position(|l| Some(l.id) == doc.background().map(|b| b.id)) {
            Some(i) => {
                // The lattice takes the Background's place and its identity (locked transparency and position), so a
                // deep-knockout layer above it still knocks out to the lattice.
                let mut lattice = lattice;
                lattice.locks = grid.layers[i].locks;
                grid.layers[i] = lattice;
            }
            None => grid.layers.insert(0, lattice),
        }
        let ys: std::collections::BTreeSet<usize> = pass.iter().map(|e| e.2.1).collect();
        for y in ys {
            let band = photocraft_compose::render(&grid, Rect::new(0, y as i32, w as i32, y as i32 + 1));
            for &(c, g, (x, _)) in pass.iter().filter(|e| e.2.1 == y) {
                let px = band.px[x];
                out[g * cols + c] = [px[0], px[1], px[2]];
            }
        }
    }
    // The shared writer owns CUBE syntax and precision; red changes fastest, then green, then blue.
    let rows = (0..n).flat_map(|b| (0..n).flat_map(move |g| (0..n).map(move |r| (b, g, r)))).map(|(b, g, r)| out[g * cols + b * n + r]);
    Ok(craft_cms::lutfile::write_cube_export("PhotoCraft", title, n, !matches!(doc.depth, photocraft_color::SampleType::F32), rows))
}

/// The table `file.export.colorLookupTables` bakes by default: the whole visible stack of an RGB
/// document (#13742). Other modes, and a canvas too small for the lattice (the bake's own refusal),
/// keep the earlier table of the visible top-level adjustments; any other error of the stack bake,
/// an allocation failure included, is returned rather than hidden behind that table.
pub fn bake_cube(doc: &Document, size: usize, title: &str) -> Result<String> {
    let size = size.clamp(2, craft_cms::lutfile::MAX_SIZE);
    refuse_spatial(&doc.layers)?;
    let (plain, _) = without_grain(doc);
    let doc = plain.as_ref();
    if doc.mode == ColorMode::Rgb {
        match bake_cube_stack(size, title, doc) {
            Ok(cube) => return Ok(cube),
            // Only the work-limit refusal (a canvas too small for the lattice) falls back: an empty canvas, an
            // allocation failure and the rest are the caller's.
            Err(EngineError::BadParams { msg, .. }) if msg.starts_with(CANVAS_TOO_SMALL) => {}
            Err(e) => return Err(e),
        }
    }
    let layers: Vec<&Layer> = doc.layers.iter().filter(|l| l.visible && matches!(l.content, LayerContent::Adjustment(_))).collect();
    Ok(bake_cube_layers(size, title, &layers, doc.depth))
}

/// The grid points `file.export.colorLookupTables` writes, measured on the reference application
/// (#13749): 32 by default, 7 to 256 accepted. These are the export's own bounds and deliberately
/// not the reader's `craft_cms::lutfile::MAX_SIZE`: a CUBE written here may hold a grid that
/// `image.adjustments.colorLookup` will not load.
const GRID_POINTS_DEFAULT: u64 = 32;
const GRID_POINTS_MIN: u64 = 7;
const GRID_POINTS_MAX: u64 = 256;

/// The `size` param as grid points: the default when the row is unset, decimals truncated rather
/// than rounded (the reference exports 9.6 as 9 points), and the 7..=256 range above. A value that
/// is not a number keeps today's message; one outside the range is a bad param, never a panic.
/// The form's Grid Size row keeps a typed fraction as it is, so 9.6 typed there exports 9 as well.
fn grid_points(size: Option<&Value>) -> Result<u64> {
    const CMD: &str = "file.export.colorLookupTables";
    let Some(size) = size.filter(|size| !size.is_null()) else { return Ok(GRID_POINTS_DEFAULT) };
    let Some(typed) = size.as_f64() else {
        return Err(EngineError::BadParams { cmd: CMD.into(), msg: "size must be an integer".into() });
    };
    let points = typed.trunc();
    // The range is checked on the number itself, before any cast, so nothing that does not fit a
    // `u64` grid ever reaches one.
    if !(GRID_POINTS_MIN as f64..=GRID_POINTS_MAX as f64).contains(&points) {
        return Err(EngineError::BadParams { cmd: CMD.into(), msg: format!("size must be {GRID_POINTS_MIN}..={GRID_POINTS_MAX}") });
    }
    Ok(points as u64)
}

/// Export either the whole visible stack (backward-compatible default), the Layers panel's
/// current selection, or an explicit list supplied by scripts/CLI/automation.
pub(super) fn color_lookup_tables(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "file.export.colorLookupTables";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    super::color_lookup_check(&d.doc).map_err(EngineError::Other)?;
    let size = grid_points(p.get("size"))?;
    let scope = match p.get("scope") {
        None | Some(Value::Null) => "all",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err(EngineError::BadParams { cmd: CMD.into(), msg: "scope must be all or selected".into() }),
    };
    if !matches!(scope, "all" | "selected") {
        return Err(EngineError::BadParams { cmd: CMD.into(), msg: "scope must be all or selected".into() });
    }
    if p.get("layers").is_some() && scope == "selected" {
        return Err(EngineError::BadParams { cmd: CMD.into(), msg: "use either layers or scope=selected, not both".into() });
    }
    let explicit: Option<Vec<LayerId>> = if let Some(v) = p.get("layers") {
        let Some(a) = v.as_array() else { return Err(EngineError::BadParams { cmd: CMD.into(), msg: "layers must be an array of layer IDs".into() }) };
        let mut out = Vec::with_capacity(a.len());
        for id in a {
            let Some(id) = id.as_u64() else { return Err(EngineError::BadParams { cmd: CMD.into(), msg: "layer IDs must be unsigned integers".into() }) };
            out.push(LayerId(id));
        }
        Some(out)
    } else if scope == "selected" {
        Some(d.selected_layers().to_vec())
    } else {
        None
    };
    let title = p.get("title").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| stem(&d.doc.name));
    // The default bakes the whole visible stack of an RGB document (#13742); an explicit list or
    // the selection, and other modes, keep the adjustment-only table.
    let (cube, count, left_out) = if explicit.is_none() && d.doc.mode == ColorMode::Rgb {
        refuse_spatial(&d.doc.layers)?;
        let (plain, left_out) = without_grain(&d.doc);
        let count = stack_layers(&d.doc).into_iter().filter(|l| !adds_grain(l)).count();
        (bake_cube_stack(size as usize, &title, &plain)?, count, left_out)
    } else {
        let chosen = lut_layers(&d.doc, explicit.as_deref())?;
        refuse_spatial(chosen.iter().copied())?;
        let (grain, layers): (Vec<&Layer>, Vec<&Layer>) = chosen.into_iter().partition(|l| adds_grain(l));
        if layers.is_empty() && explicit.is_some() {
            return Err(EngineError::BadParams { cmd: CMD.into(), msg: "a lookup table cannot hold grain; select another adjustment layer".into() });
        }
        (bake_cube_layers(size as usize, &title, &layers, d.doc.depth), layers.len(), grain.iter().map(|l| l.name.clone()).collect())
    };
    let mut result = match p.get("path").and_then(Value::as_str) {
        Some(path) => {
            write_file(path, cube.as_bytes())?;
            json!({"path": path, "size": size, "layerCount": count})
        }
        None => json!({"cube": cube, "size": size, "layerCount": count}),
    };
    if !left_out.is_empty() {
        let warnings: Vec<String> =
            left_out.iter().map(|name| format!("layer \"{name}\": a lookup table cannot hold grain, so the grain was left out")).collect();
        result["warnings"] = json!(warnings);
    }
    Ok(result)
}

// ---------- guides ----------

pub(super) fn push_unique(v: &mut Vec<f64>, x: f64) {
    if !v.iter().any(|g| (g - x).abs() < 0.01) {
        v.push(x);
    }
}

#[cfg(test)]
#[path = "export_clut_stack_tests.rs"]
mod export_clut_stack_tests;

#[cfg(test)]
#[path = "export_clut_checks_tests.rs"]
mod export_clut_checks_tests;

#[cfg(test)]
#[path = "export_clut_grid_tests.rs"]
mod export_clut_grid_tests;

#[cfg(test)]
#[path = "layers_to_files_groups_tests.rs"]
mod layers_to_files_groups_tests;

#[cfg(test)]
#[path = "layers_to_files_flatten_tests.rs"]
mod layers_to_files_flatten_tests;
