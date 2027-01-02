use craft_psd::resources::encode_resource_name;

use super::PSD_MAX_FILE_SIZE;
use super::estimate::{MERGED_RENDERED, MERGED_WEIGHT, fit_psd_size, psd_version, sign_global_blocks};
use super::merged::{cmyk_of, merged_planes, placeholder_planes, staged_merged_planes};
use super::resources::{
    global_block, global_layer_mask, guides_resource, imported_clipping_flatness_edit, imported_resource_data, keep_imported_resource, pascal_names_resource,
    path_resources, unicode_names_resource,
};
use super::smart::{SmartOut, link_group_resource};
use super::{
    ColorMode, Compression, Document, Ex, Header, ImageData, ImageResource, Interrupt, LayerContent, LayerInfo, LayerInfoPlacement, MaskParameters,
    PixelFormat, PsdExportOptions, PsdFile, PsdMode, ResolutionInfo, SampleType, TaggedBlock, deinterleave, ids, psd_background, psd_depth, psd_mode, q255,
    version_info_resource,
};

/// Converts a document to a PSD file model (see [`document_to_psd_with`]).
/// Pattern export failures return an error because this API cannot report omissions as warnings.
/// Other representation warnings retain the convenience API's existing policy of being omitted.
pub fn document_to_psd(doc: &Document) -> Result<PsdFile, crate::IoError> {
    document_to_psd_with_pattern_limit(doc, photocraft_doc::pattern::MAX_WORKING_BYTES)
}

fn document_to_psd_with_pattern_limit(doc: &Document, limit: u64) -> Result<PsdFile, crate::IoError> {
    let patterns = crate::pattern_map::export_global_blocks_with_limit(doc, limit).map_err(crate::IoError::Unsupported)?;
    Ok(document_to_psd_sized_with_patterns(doc, &PsdExportOptions::default(), 0, &Interrupt::NONE, PSD_MAX_FILE_SIZE, Some(&patterns))?.0)
}

/// Converts a document to a PSD/PSB file model, returning warnings about
/// anything that could not be represented. The merged composite is rendered
/// with `photocraft_compose::flatten`, unless `keep_opened_merged` is on and the document still
/// shows what the PSD it was opened from showed: then that file's stored merged image is written
/// back as it was (raw when `uncompressed_channels` is on), whatever `merged_matte` and `merged_compression` say.
pub fn document_to_psd_with(doc: &Document, opts: &PsdExportOptions) -> Result<(PsdFile, Vec<String>), crate::IoError> {
    document_to_psd_sized(doc, opts, 0, &Interrupt::NONE, PSD_MAX_FILE_SIZE)
}

/// [`document_to_psd_with`] for a background save (#3389): reports progress through `ctl` after
/// each layer record and each band of the merged composite. Once `ctl` is cancelled it stops
/// early and returns an **incomplete** model: callers check `ctl` and discard it.
pub(crate) fn document_to_psd_interruptible(doc: &Document, opts: &PsdExportOptions, ctl: &Interrupt) -> Result<(PsdFile, Vec<String>), crate::IoError> {
    document_to_psd_sized(doc, opts, 0, ctl, PSD_MAX_FILE_SIZE)
}

/// [`document_to_psd_with`] for a document embedded `depth` smart objects deep.
pub(super) fn document_to_psd_nested(doc: &Document, opts: &PsdExportOptions, depth: u32, ctl: &Interrupt) -> Result<(PsdFile, Vec<String>), crate::IoError> {
    document_to_psd_sized(doc, opts, depth, ctl, PSD_MAX_FILE_SIZE)
}

/// Export with a caller-selected PSD size limit; the test suite lowers it to exercise promotion.
pub(super) fn document_to_psd_sized(
    doc: &Document,
    opts: &PsdExportOptions,
    depth: u32,
    ctl: &Interrupt,
    size_limit: u64,
) -> Result<(PsdFile, Vec<String>), crate::IoError> {
    document_to_psd_sized_with_patterns(doc, opts, depth, ctl, size_limit, None)
}

fn document_to_psd_sized_with_patterns(
    doc: &Document,
    opts: &PsdExportOptions,
    depth: u32,
    ctl: &Interrupt,
    size_limit: u64,
    patterns: Option<&[photocraft_doc::PsdGlobalBlock]>,
) -> Result<(PsdFile, Vec<String>), crate::IoError> {
    let (file, mut warnings, layered) = document_to_psd_by_mode(doc, opts, depth, ctl, size_limit, patterns)?;
    warnings.extend(crate::text_styles_map::unsaved_style_warnings(doc, layered));
    // A PSD holds one image of a video layer, the frame it shows, in its layer record or, in the modes written
    // without a layer section, in the merged image. The timeline is still written.
    if doc.walk().iter().any(|(_, _, l)| l.video.is_some()) {
        warnings.push("video layers are saved as their current frame; save as .pcraft to keep every frame".into());
    } else if !layered && VideoScan::new(ctl).inside(doc, depth) {
        // The layered writer converts the contents of a smart object, which warns; these modes write only its pixels.
        warnings.push("video layers inside smart objects are saved as their current frame; save as .pcraft to keep every frame".into());
    }
    Ok((file, warnings))
}

/// Looks for video layers in the native contents embedded in smart objects. Copies of a smart object, at any depth,
/// share their contents, so each is read once.
pub(super) struct VideoScan<'a> {
    ctl: &'a Interrupt<'a>,
    hasher: std::hash::RandomState,
    /// Whether contents hold a video layer, by hash, length and depth.
    pub(super) seen: std::collections::HashMap<(u64, usize, u32), bool>,
}

impl<'a> VideoScan<'a> {
    pub(super) fn new(ctl: &'a Interrupt<'a>) -> Self {
        Self { ctl, hasher: Default::default(), seen: Default::default() }
    }

    /// Whether a smart object of `doc`, itself `depth` smart objects deep, holds a video layer. Once cancelled it
    /// reads no more: the caller discards the export.
    pub(super) fn inside(&mut self, doc: &Document, depth: u32) -> bool {
        depth < super::MAX_NESTING
            && doc.walk().iter().any(|(_, _, l)| match &l.content {
                LayerContent::Smart(sm) => match &sm.source {
                    photocraft_doc::SmartSource::Embedded { bytes, .. } => photocraft_format::is_pcraft(bytes) && self.contents(bytes, depth + 1),
                    _ => false,
                },
                _ => false,
            })
    }

    fn contents(&mut self, bytes: &[u8], depth: u32) -> bool {
        use std::hash::BuildHasher;
        if self.ctl.cancelled() {
            return false;
        }
        let key = (self.hasher.hash_one(bytes), bytes.len(), depth);
        if let Some(known) = self.seen.get(&key) {
            return *known;
        }
        let holds = photocraft_format::load_from_bytes(bytes).is_ok_and(|doc| doc.walk().iter().any(|(_, _, l)| l.video.is_some()) || self.inside(&doc, depth));
        self.seen.insert(key, holds);
        holds
    }
}

/// The PSD model of `doc`, its warnings, and whether it has a layer section (the Indexed, Bitmap
/// and Multichannel writers have none, so they write no type layers).
fn document_to_psd_by_mode(
    doc: &Document,
    opts: &PsdExportOptions,
    depth: u32,
    ctl: &Interrupt,
    size_limit: u64,
    patterns: Option<&[photocraft_doc::PsdGlobalBlock]>,
) -> Result<(PsdFile, Vec<String>, bool), crate::IoError> {
    let layerless_limit = opts.size_limit_psb.then_some(size_limit);
    if doc.mode == ColorMode::Multichannel {
        let (file, warnings) = crate::multichannel_map::document_to_psd(doc, opts.force_psb, layerless_limit, patterns, opts.uncompressed_channels)?;
        return Ok((file, warnings, false));
    }
    if let Some(mut file) = crate::palette_map::document_to_psd(doc, opts.force_psb, layerless_limit, patterns, opts.uncompressed_channels)? {
        // An Indexed document's RGB profile is written there too; Include ICC Profile off leaves it out.
        if !opts.embed_icc {
            file.0.resources.retain(|r| r.id != ids::ICC_PROFILE);
        }
        return Ok((file.0, file.1, false));
    }
    let fmt = doc.pixel_format();
    let (file, warnings) = export_supported_document(doc, opts, depth, ctl, fmt, size_limit, patterns)?;
    Ok((file, warnings, true))
}

/// The Duotone a PSD of `doc` is written with. Photoshop has only 8-bit Duotone: it refuses to open a 16-bit one.
fn written_duotone(doc: &Document) -> Option<&photocraft_doc::Duotone> {
    let fmt = doc.pixel_format();
    doc.duotone.as_ref().filter(|d| !d.inks.is_empty() && doc.mode == ColorMode::Duotone && fmt.mode == ColorMode::Grayscale && fmt.sample == SampleType::U8)
}

/// Whether a PSD of `doc` holds the real merged image even when the save asks for a placeholder
/// ([`PsdExportOptions::maximize_compatibility`] off): a Duotone needs it, and a file without layers holds nothing else.
pub fn psd_always_has_merged_image(doc: &Document) -> bool {
    doc.mode == ColorMode::Multichannel
        || crate::palette_map::is_written(doc)
        || written_duotone(doc).is_some()
        || doc.layers.iter().all(|l| matches!(l.content, LayerContent::Filter(_)))
}

fn export_supported_document(
    doc: &Document,
    opts: &PsdExportOptions,
    depth: u32,
    ctl: &Interrupt,
    fmt: PixelFormat,
    size_limit: u64,
    patterns: Option<&[photocraft_doc::PsdGlobalBlock]>,
) -> Result<(PsdFile, Vec<String>), crate::IoError> {
    // A Duotone is written over its grey plate with its inks: the block it was imported with,
    // verbatim, while the inks are unedited, else one made from them (`duotone_map`).
    let duotone_inks: Option<Vec<u8>> = written_duotone(doc).map(|d| d.psd_raw.as_deref().map_or_else(|| crate::duotone_map::write(d), <[u8]>::to_vec));
    let sample = fmt.sample;
    let cc = fmt.mode.color_channels();
    let big = doc.size.width > 30_000 || doc.size.height > 30_000;
    let version = psd_version(doc, opts.force_psb);
    let index_layer_locks = doc.layers.first().and_then(|layer| match &layer.content {
        LayerContent::Raster(s) if crate::palette_map::index_layer_has_transparency(doc, s) => {
            Some((layer.id, crate::palette_map::index_layer_locks_for_rgb(layer.locks)))
        }
        _ => None,
    });
    let mut ex = Ex {
        ctl: *ctl,
        fmt,
        dpi: doc.resolution_dpi,
        document: opts.document_path.clone(),
        read_linked_files: opts.read_linked_files,
        text_styles: doc.text_styles.clone(),
        text_index: Default::default(),
        mask_fmt: PixelFormat::new(ColorMode::Grayscale, sample, false),
        cc,
        cmyk: fmt.mode == ColorMode::Cmyk,
        version,
        uncompressed: opts.uncompressed_channels,
        next_id: 0,
        used_ids: Default::default(),
        layer_ids: Default::default(),
        canvas: doc.bounds(),
        records: Vec::new(),
        warnings: Vec::new(),
        guides: doc.guides.clone(),
        comps: (!crate::comps_map::comps_unchanged(doc)).then(|| (doc.layer_comps.clone(), doc.last_document_state.clone())),
        timeline_deleted: crate::timeline_map::deleted(doc),
        smart: SmartOut::new(doc, depth),
        patterns: doc.patterns.clone(),
        pattern_space: photocraft_compose::pattern::PatternSpace::of_pixels(doc),
        background: if index_layer_locks.is_none() { psd_background(doc) } else { None },
        index_layer_locks,
        stage: {
            let raw = doc.size.area().saturating_mul(fmt.bytes_per_pixel() as u64).saturating_mul(doc.walk().len() as u64 + 1);
            super::stage::Stage::for_document(raw, opts.stage_on_scratch_from)
        },
    };
    add_format_warnings(doc, opts, fmt, big, duotone_inks.is_some(), &mut ex.warnings);
    index_layer_ids_and_text(doc, &mut ex);
    // Progress: one unit per layer record, then the merged composite (#3389).
    let records = doc.walk().len() as f32;
    let units = records + MERGED_WEIGHT;
    let layers_share = records / units;
    let mut done = 0.0f32;
    let mut tick = || {
        done += 1.0;
        ctl.progress(done / units);
        !ctl.cancelled()
    };
    let space = photocraft_compose::cmyk_space(doc);
    photocraft_color::convert::with_cmyk_space(space.as_ref(), || ex.emit(&doc.layers, &mut tick));
    ctl.progress(layers_share);

    let merged = prepare_merged_planes(doc, &mut ex, opts, ctl, fmt, duotone_inks.is_some(), layers_share);
    let MergedExport { header, image_data, extra, has_alpha, quick_mask_id, real_merged } = merged;

    // Resources.
    let mut resources = vec![
        // hRes/vRes are always pixels per inch. The display unit written here is inches.
        ImageResource::new(ids::RESOLUTION_INFO, ResolutionInfo::from_dpi(f64::from(doc.resolution_dpi)).to_bytes()),
        ImageResource::new(ids::GLOBAL_ANGLE, (doc.global_light.angle.round() as i32).to_be_bytes().to_vec()),
        ImageResource::new(ids::GLOBAL_ALTITUDE, (doc.global_light.altitude.round() as i32).to_be_bytes().to_vec()),
    ];
    if let Some(icc) = doc.icc_profile.as_ref().filter(|_| opts.embed_icc) {
        resources.push(ImageResource::new(ids::ICC_PROFILE, icc.to_vec()));
    }
    if !doc.guides.horizontal.is_empty() || !doc.guides.vertical.is_empty() {
        resources.push(ImageResource::new(1032, guides_resource(doc)));
    }
    if !extra.is_empty() {
        // One entry per extra channel, the merged transparency included (as in every file
        // Photoshop opens; one short, Photoshop refuses the file with "unexpected end-of-file").
        let names: Vec<&str> = has_alpha.then_some("Transparency").into_iter().chain(extra.iter().map(|a| a.name.as_str())).collect();
        resources.push(ImageResource::new(1006, pascal_names_resource(&names)));
        resources.push(ImageResource::new(1045, unicode_names_resource(&names)));
        resources.push(ImageResource::new(crate::channel_map::DISPLAY_INFO, crate::channel_map::display_info(&extra, has_alpha)));
        // Photoshop writes 1053 in every file with an extra channel. Its absence is how a file from
        // an earlier PhotoCraft is told apart (`psd_import::earlier_photocraft_spot_planes`).
        resources.push(ImageResource::new(crate::channel_map::ALPHA_IDENTIFIERS, crate::channel_map::alpha_identifiers(has_alpha, extra.len())));
    }
    if let Some(id) = quick_mask_id {
        let mut data = id.to_be_bytes().to_vec();
        data.push(0);
        resources.push(ImageResource::new(crate::channel_map::QUICK_MASK_INFO, data));
    }
    resources.extend(path_resources(doc, &mut ex.warnings));
    if let Some(groups) = link_group_resource(&doc.layers) {
        resources.push(ImageResource::new(ids::LAYER_GROUP_INFO, groups));
    }
    // The pixels are saved as they are shown: never let a reader rotate them again. The XMP and
    // EXIF resolution follow the ResolutionInfo resource, so no copy contradicts it (#1691).
    let ppi = Some((doc.resolution_dpi, doc.resolution_dpi)).filter(|d| d.0 > 0.0);
    if let Some(x) = &doc.metadata.xmp {
        resources.push(ImageResource::new(ids::XMP, photocraft_codecs::export_xmp(x, ppi).as_bytes().to_vec()));
    }
    if let Some(e) = &doc.metadata.exif {
        resources.push(ImageResource::new(ids::EXIF, photocraft_codecs::export_exif(e, ppi).into_owned()));
    }
    let mut global_blocks = Vec::new();
    // The warning-free entry point has already encoded every pattern successfully.
    // Reuse those blocks rather than allocating and converting the library a second time.
    let patterns = patterns.map_or_else(|| crate::pattern_map::export_global_blocks_with_warnings(doc, &mut ex.warnings), <[_]>::to_vec);
    let preserved = ex.smart.finish(crate::annotations_map::export_blocks(doc, patterns)?);
    // The type layers' `Txt2` is regenerated (the auto-kern modes live there, and a preserved
    // block goes stale as text is edited): one object per `TextIndex`, at the slot each layer's
    // `TySh` names (an unused slot of a block of our own holds an empty text, up to a bound, past which the export warns; see
    // `photocraft_text::psd::build_txt2`). The block
    // it replaces is handed over so a kept object keeps everything the file held beyond its text
    // and style runs (Photoshop's `/21 /1` glyph pen positions, …).
    let text_layers: Vec<(i32, &photocraft_doc::TextLayer)> = doc
        .walk()
        .into_iter()
        .filter_map(|(_, _, l)| match &l.content {
            LayerContent::Text(t) => Some((ex.text_index.get(&l.id).copied().unwrap_or(0), t)),
            _ => None,
        })
        .collect();
    let previous = (!text_layers.is_empty()).then(|| preserved.iter().find(|(_, key, _)| key == b"Txt2").map(|(_, _, data)| data.to_vec())).flatten();
    // A fresh document of ordinary (Metrics) text with no Txt2-only OpenType settings has nothing
    // to put in `Txt2`, and Photoshop never writes its empty `<< /0 << >> >>` stub — readers such
    // as Photopea reject it (#3514). Keep the block when the file had one (round-trip its pen
    // positions/extras), a layer is Optical (#1348), or a layer carries stylistic sets, a kinsoku
    // set (#31542) or other Txt2-only features (#10308).
    // A restyle that would lose a style's fill colour is refused: the file's own block stays as it
    // was, with the hyphenation settings brought up to date, and the export says so.
    // A layer whose hyphenation settings the block cannot take (its paragraph runs are too large or
    // too many to split) is written without them; the other layers' objects are written as usual.
    let hyphenation_warning = |refused: usize| {
        format!(
            "the hyphenation settings of {refused} type layer(s) were not written to the file's text block (no object for the layer, or its paragraph runs are too large or too many to split): capitalized words may hyphenate again on reopen"
        )
    };
    // A custom set whose name a PSD reads as no set or a built-in set (or not at all) cannot come back as itself, whatever the
    // block holds; a command refuses such a name, but a project file or a sampled paragraph can carry one.
    let unreadable_sets = text_layers.iter().filter(|(_, layer)| photocraft_text::psd::has_unreadable_set_name(layer)).count();
    if unreadable_sets > 0 {
        ex.warnings.push(format!(
            "the kinsoku or mojikumi of {unreadable_sets} type layer(s) name a custom set that a PSD reads back as another set or none: it is not kept on reopen"
        ));
    }
    // A paragraph run too large to split between paragraphs of different kinsoku or mojikumi, or past what a save may copy,
    // keeps no set in the block: Photoshop reads them from the block when the file has one.
    let sets_warning = |lost: usize| {
        format!(
            "the kinsoku or mojikumi of {lost} type layer(s) were not written to the file's text block (a paragraph run is too large or too many to split between paragraphs with different choices): Photoshop may open those paragraphs without them"
        )
    };
    let txt2 = (previous.is_some() || photocraft_text::psd::needs_txt2(&text_layers)).then(|| {
        match photocraft_text::psd::build_txt2_full(&text_layers, previous.as_deref(), ex.dpi) {
            Ok((block, counts)) => {
                if counts.refused > 0 {
                    ex.warnings.push(hyphenation_warning(counts.refused));
                }
                if counts.sets_lost > 0 {
                    ex.warnings.push(sets_warning(counts.sets_lost));
                }
                if counts.unfilled > 0 {
                    let unfilled = counts.unfilled;
                    ex.warnings.push(format!(
                        "the file's text block has {unfilled} empty place(s) (the text layers are numbered far apart): Photoshop may refuse to open the file"
                    ));
                }
                block
            }
            Err(e) => {
                ex.warnings.push(format!("type styles were not updated in the file's text block: {e}"));
                let (block, counts) = photocraft_text::psd::keep_txt2_full(&text_layers, previous.as_deref());
                if counts.refused > 0 {
                    ex.warnings.push(hyphenation_warning(counts.refused));
                }
                if counts.sets_lost > 0 {
                    ex.warnings.push(sets_warning(counts.sets_lost));
                }
                block
            }
        }
    });
    // Only add a names-only block to layered PSD/PSB saves with Maximize Compatibility on.
    // Layered TIFF embeds this model with size-based PSB promotion turned off.
    let add_plain_paths = opts.size_limit_psb && opts.maximize_compatibility && !ex.records.is_empty();
    let preserved = crate::path_symmetry_map::with_block(doc, preserved, add_plain_paths);
    for (sig, key, data) in preserved {
        // With no type layers left the opened file's `Txt2` describes text that is gone (fonts and
        // layout caches, often most of the file): Photoshop drops it, and so does the save (#9563).
        if key == *b"Txt2" && (txt2.is_some() || text_layers.is_empty()) {
            continue;
        }
        // A kept layer block (one the import could not read, #2700) describes layers the
        // document doesn't have. The document's own layers are written below, and a file holds
        // one layer list: a second `Lr16`/`Lr32` would contradict it.
        if !ex.records.is_empty() && matches!(&key, b"Lr16" | b"Lr32" | b"Layr") {
            continue;
        }
        let block = global_block(sig, key, &data);
        // A kept merged-transparency marker describes the opened file's composite. Over an opaque
        // one it would make the first alpha channel read back as the transparency, and vanish.
        if !has_alpha && block.is_merged_transparency_marker() {
            continue;
        }
        global_blocks.push(block);
    }
    if let Some(txt2) = txt2 {
        let mut tb = TaggedBlock::new(*b"Txt2", txt2.clone());
        tb.signature = *b"8BIM";
        tb.padding = Some(vec![0; (4 - txt2.len() % 4) % 4]);
        global_blocks.push(tb);
    }
    // Resources regenerated from the document (`Some(None)`: dropped) replace their preserved
    // copies: layer comps and slices while edited, the timeline while the preserved one no longer
    // reads as the document's.
    let comps_resource = ex.comps.is_some().then(|| crate::comps_map::write_comps_resource(doc));
    let (slices_resource, slices_warning) = crate::slices_map::export_resource(doc, &ex.layer_ids);
    if let Some(warning) = slices_warning {
        ex.warnings.push(warning);
    }
    let regenerated: Vec<(u16, Option<Vec<u8>>)> = [
        (crate::comps_map::LAYER_COMPS, comps_resource),
        (crate::slices_map::SLICES, slices_resource),
        (crate::timeline_map::TIMELINE, crate::timeline_map::export_resource(doc)),
    ]
    .into_iter()
    .filter_map(|(id, r)| Some((id, r?)))
    .collect();
    let clipping_flatness = imported_clipping_flatness_edit(doc);
    for (id, name, data) in &doc.metadata.psd_resources {
        if regenerated.iter().any(|(r, _)| r == id) || !keep_imported_resource(doc, *id, data) {
            continue;
        }
        // 1053 is written afresh with the extra channels. A kept copy (from a Multichannel file, or
        // a document saved by an earlier version) would be a second one, or list channels that
        // are gone.
        if *id == crate::channel_map::ALPHA_IDENTIFIERS {
            continue;
        }
        let mut r = ImageResource::new(*id, imported_resource_data(*id, data, clipping_flatness));
        r.name = encode_resource_name(name);
        resources.push(r);
    }
    if let Some(data) = crate::annotations_map::fresh_scale_resource(doc) {
        resources.push(ImageResource::new(crate::annotations_map::MEASUREMENT_SCALE, data));
    }
    resources.extend(crate::annotations_map::fresh_count_resource(doc, &mut ex.warnings));
    resources.extend(regenerated.into_iter().filter_map(|(id, data)| Some(ImageResource::new(id, data?))));
    resources.push(version_info_resource(real_merged));

    let has_layers = !ex.records.is_empty();
    // Photoshop writes a merged-transparency marker (`Mtrn`, `Mt16`, `Mt32`; `MTrn` in a TIFF)
    // before the layer block, and won't open a file whose `Lr32` comes first (#5068): the layer
    // block goes right after the last kept marker, else first.
    let index = global_blocks.iter().rposition(TaggedBlock::is_merged_transparency_marker).map_or(0, |i| i + 1);
    let placement = match (has_layers, sample) {
        (true, SampleType::U16) => LayerInfoPlacement::GlobalBlock { index, signature: *b"8BIM", key: *b"Lr16", padding: None },
        (true, SampleType::F32) => LayerInfoPlacement::GlobalBlock { index, signature: *b"8BIM", key: *b"Lr32", padding: None },
        _ => LayerInfoPlacement::Section,
    };
    let records = std::mem::take(&mut ex.records);
    let mut layer_info = has_layers.then_some(LayerInfo { merged_alpha: has_alpha, layers: records, padding: None });
    if let Some(info) = &mut layer_info {
        // Photoshop pads the layer info to 4 bytes (an even pad misaligns readers after a global
        // `Lr16`/`Lr32` block, #200). A length that cannot be computed keeps the even default.
        // A global block's length is the exact data length and its padding to 4 follows the block:
        // readers that check that length exactly (Unity's PSD Importer) reject it otherwise (#4654).
        if matches!(placement, LayerInfoPlacement::GlobalBlock { .. }) {
            info.padding = Some(Vec::new());
        } else if info.pad_to(version, 4).is_err() {
            info.padding = None;
        }
    }
    // 32-bit files carry Photoshop's HDR toning records as Color Mode Data; Photoshop will not
    // open a 32-bit file without them (#291).
    let color_mode_data = match duotone_inks {
        Some(raw) => raw,
        None => craft_psd::hdr::color_mode_data_for_depth(header.depth),
    };
    let mut file = PsdFile {
        header,
        color_mode_data,
        resources,
        layer_info,
        layer_info_placement: placement,
        // A document without layers still keeps its mask display options; one written flat by its
        // mode (Bitmap) has no masks to show them on and keeps its shape.
        global_layer_mask: (has_layers || !global_blocks.is_empty() || (doc.layers.is_empty() && doc.mask_overlay.is_some())).then(|| global_layer_mask(doc)),
        global_blocks,
        layer_mask_trailing: Vec::new(),
        image_data,
        write_as_psb: false,
    };
    if opts.size_limit_psb
        && let Some(warning) = fit_psd_size(&mut file, size_limit)
    {
        ex.warnings.push(warning);
    }
    sign_global_blocks(&mut file);
    Ok((file, ex.warnings))
}

fn add_format_warnings(doc: &Document, opts: &PsdExportOptions, fmt: PixelFormat, big: bool, has_duotone: bool, warnings: &mut Vec<String>) {
    if big && !opts.force_psb {
        warnings.push("document exceeds 30000 px; written as PSB".into());
    }
    if fmt.mode != doc.mode && !has_duotone {
        warnings.push(format!("{:?} document written as {:?}", doc.mode, fmt.mode));
    }
}

struct MergedExport<'a> {
    header: Header,
    image_data: ImageData,
    extra: Vec<&'a photocraft_doc::AlphaChannel>,
    has_alpha: bool,
    quick_mask_id: Option<u16>,
    real_merged: bool,
}

fn prepare_merged_planes<'a>(
    doc: &'a Document,
    ex: &mut Ex<'_>,
    opts: &PsdExportOptions,
    ctl: &Interrupt,
    fmt: PixelFormat,
    duotone: bool,
    layers_share: f32,
) -> MergedExport<'a> {
    let sample = fmt.sample;
    let cc = fmt.mode.color_channels();
    let real_merged = opts.maximize_compatibility || ex.records.is_empty() || duotone;
    if real_merged
        && opts.keep_opened_merged
        && let Some(kept) = kept_merged_image(doc, ex, fmt)
    {
        ctl.progress(1.0);
        return kept;
    }
    if real_merged && let Some(staged) = staged_merged_image(doc, ex, opts, ctl, fmt, duotone, layers_share) {
        ctl.progress(1.0);
        return staged;
    }
    let (mut planes, has_alpha) = merged_image(doc, opts, ctl, &fmt, real_merged, layers_share);
    if !has_alpha {
        planes.truncate(cc * doc.size.area() as usize * sample.bytes());
    }
    let (extra, quick_mask_id) = append_extra_channels(doc, ex, &mut planes, has_alpha, sample);
    let channels = (cc + usize::from(has_alpha) + extra.len()) as u16;
    let mode = if duotone { PsdMode::Duotone } else { psd_mode(fmt.mode) };
    let header = Header::new(ex.version, doc.size.width, doc.size.height, channels, psd_depth(sample), mode);
    // With Maximize Compatibility off the merged image is the white placeholder: it keeps today's compression
    // (not measured with the setting on, #25917), as a full-canvas white plane stores almost nothing as RLE. A block
    // that also holds real planes (alpha, spot or Quick Mask channels) is written raw.
    let compression = if sample == SampleType::F32 {
        Compression::Raw
    } else if ex.uncompressed && !real_merged && !has_alpha && extra.is_empty() {
        PsdExportOptions::default().merged_compression
    } else {
        opts.merged_compression
    };
    let image_data = ImageData::encode(compression, &planes, &header).or_else(|_| ImageData::encode(Compression::Raw, &planes, &header)).unwrap_or(ImageData {
        compression: Compression::Raw,
        data: planes,
        stored: None,
    });
    let image_data = match &ex.stage {
        Some(stage) => stage.image(image_data),
        None => image_data,
    };
    ctl.progress(1.0);
    MergedExport { header, image_data, extra, has_alpha, quick_mask_id, real_merged }
}

/// The rendered merged image encoded band by band on the save's stage; `None` without a stage or
/// when the image has to be encoded whole (see [`staged_merged_planes`]).
fn staged_merged_image<'a>(
    doc: &'a Document,
    ex: &mut Ex<'_>,
    opts: &PsdExportOptions,
    ctl: &Interrupt,
    fmt: PixelFormat,
    duotone: bool,
    layers_share: f32,
) -> Option<MergedExport<'a>> {
    let stage = ex.stage.clone()?;
    let sample = fmt.sample;
    let compression = if sample == SampleType::F32 { Compression::Raw } else { opts.merged_compression };
    let merged_end = layers_share + (1.0 - layers_share) * MERGED_RENDERED;
    let mut planes =
        crate::with_span(ctl, layers_share, merged_end, |ctl| staged_merged_planes(doc, &fmt, ex.version, compression, opts.merged_matte, &stage, ctl))?;
    // As in `merged_image`: translucent pixels that all round to opaque are written unmatted.
    if !planes.has_alpha && planes.translucent && opts.merged_matte {
        planes = staged_merged_planes(doc, &fmt, ex.version, compression, false, &stage, &Interrupt::cancel_only(&|| ctl.cancelled()))?;
    }
    let has_alpha = planes.has_alpha;
    let warnings = ex.warnings.len();
    let mut extra_planes = Vec::new();
    let (extra, quick_mask_id) = append_extra_channels(doc, ex, &mut extra_planes, has_alpha, sample);
    let channels = (ex.cc + usize::from(has_alpha) + extra.len()) as u16;
    let mode = if duotone { PsdMode::Duotone } else { psd_mode(fmt.mode) };
    let header = Header::new(ex.version, doc.size.width, doc.size.height, channels, psd_depth(sample), mode);
    let layout = craft_psd::compression::PlaneLayout { planes: extra.len(), ..ImageData::layout(&header) };
    let Ok(image_data) = planes.finish(&extra_planes, &layout, &stage) else {
        ex.warnings.truncate(warnings);
        return None;
    };
    Some(MergedExport { header, image_data, extra, has_alpha, quick_mask_id, real_merged: true })
}

/// The merged image of the file the document was opened from, written back as it was stored
/// while the document still shows what it showed then (#4089): the composite the file's author
/// saw, where our render of the same layers can differ, and the image other programs show. Any
/// edit since, or a save to another version, depth or mode, renders it again. The extra channels
/// are written from the document, so the kept ones must be the same planes. The import checked
/// only the stored image's sizes when it had no extra channels to read from it, so the image must
/// decode here: one that does not is rendered again, as a save did before.
fn kept_merged_image<'a>(doc: &'a Document, ex: &mut Ex<'_>, fmt: PixelFormat) -> Option<MergedExport<'a>> {
    let kept = photocraft_doc::PsdMergedImage::for_unchanged(doc)?;
    let (mode, depth) = (psd_mode(fmt.mode), psd_depth(fmt.sample));
    if fmt.mode != doc.mode || kept.version != ex.version.as_u16() || kept.depth != depth || kept.mode != mode.as_u16() {
        return None;
    }
    // With compression on, a 32-bit merged image is written raw only, as the render does. With it off, a compressed
    // one is decoded below and written raw, so it can be kept.
    if fmt.sample == SampleType::F32 && !ex.uncompressed && Compression::from_u16(kept.compression) != Compression::Raw {
        return None;
    }
    let has_alpha = kept.has_alpha;
    let warnings = ex.warnings.len();
    let mut extra_planes = Vec::new();
    let (extra, quick_mask_id) = append_extra_channels(doc, ex, &mut extra_planes, has_alpha, fmt.sample);
    let channels = ex.cc + usize::from(has_alpha) + extra.len();
    let image_data = ImageData::new(Compression::from_u16(kept.compression), kept.data.to_vec());
    // Decoded once: the same planes check the kept image and, with the setting on, become the raw one.
    let decoded = u16::try_from(channels).ok().filter(|&n| n == kept.channels).and_then(|n| {
        let header = Header::new(ex.version, doc.size.width, doc.size.height, n, depth, mode);
        let planes = image_data.decode(&header).ok()?;
        planes.ends_with(&extra_planes).then_some((header, planes))
    });
    let Some((header, planes)) = decoded else {
        ex.warnings.truncate(warnings);
        return None;
    };
    // Disable Compression of PSD and PSB Files (#25917): the stored pixels, written raw.
    let image_data = if ex.uncompressed && image_data.compression != Compression::Raw { ImageData::new(Compression::Raw, planes) } else { image_data };
    let image_data = match &ex.stage {
        Some(stage) => stage.image(image_data),
        None => image_data,
    };
    Some(MergedExport { header, image_data, extra, has_alpha, quick_mask_id, real_merged: true })
}

fn append_extra_channels<'a>(
    doc: &'a Document,
    ex: &mut Ex<'_>,
    planes: &mut Vec<u8>,
    has_alpha: bool,
    sample: SampleType,
) -> (Vec<&'a photocraft_doc::AlphaChannel>, Option<u16>) {
    let cc = ex.cc;
    // The merged transparency is stored beside a document's channels and takes none of their room (#29077).
    let max_extra = photocraft_doc::MAX_CHANNELS.saturating_sub(cc);
    if doc.channels.len() > max_extra {
        ex.warnings.push(format!("only {max_extra} alpha channels fit in PSD; the rest were dropped"));
    }
    let mut extra: Vec<_> = doc.channels.iter().take(max_extra).collect();
    let quick_mask_id = match &doc.quick_mask {
        Some(q) if extra.len() < max_extra => {
            extra.push(q);
            Some((cc + usize::from(has_alpha) + extra.len() - 1) as u16)
        }
        Some(_) => {
            ex.warnings.push("Quick Mask was dropped because the PSD channel limit was reached".into());
            None
        }
        None => None,
    };
    let canvas = doc.bounds();
    for channel in &extra {
        let surface = if channel.surface.format() != ex.mask_fmt { channel.surface.convert(ex.mask_fmt) } else { channel.surface.clone() };
        let mut bytes = surface.to_interleaved(canvas);
        if channel.spot.is_some() {
            crate::channel_map::photoshop_spot_plane(&mut bytes, sample);
        }
        planes.extend(deinterleave(&bytes, 1, sample, &[false]).remove(0));
    }
    (extra, quick_mask_id)
}

fn merged_image(doc: &Document, opts: &PsdExportOptions, ctl: &Interrupt, fmt: &PixelFormat, real_merged: bool, layers_share: f32) -> (Vec<u8>, bool) {
    if !real_merged {
        return (placeholder_planes(doc, fmt), false);
    }
    // Merged composite, rendered and encoded in bands (no full-size float composite). Matting
    // against white only changes pixels with alpha < 1; if some are slightly translucent but
    // all round to opaque (so no alpha channel is written), encode once more without the matte.
    let merged_end = layers_share + (1.0 - layers_share) * MERGED_RENDERED;
    let (mut planes, has_alpha, translucent) =
        crate::with_span(ctl, layers_share, merged_end, |ctl| merged_planes(doc, fmt, cmyk_of(fmt), opts.merged_matte, ctl));
    if !has_alpha && translucent && opts.merged_matte {
        planes = merged_planes(doc, fmt, cmyk_of(fmt), false, &Interrupt::cancel_only(&|| ctl.cancelled())).0;
    }
    (planes, has_alpha)
}

fn index_layer_ids_and_text(doc: &Document, ex: &mut Ex<'_>) {
    // Assign layer ids up front (stable across round trips): keep unique
    // `psd_id`s, number the rest after them; dividers come after all.
    {
        let walk = doc.walk();
        let mut used = std::collections::HashSet::new();
        for (_, _, l) in &walk {
            if let Some(id) = l.psd_id
                && used.insert(id)
            {
                ex.layer_ids.insert(l.id, id);
            }
        }
        let mut next = 1u32;
        for (_, _, l) in &walk {
            if let std::collections::hash_map::Entry::Vacant(e) = ex.layer_ids.entry(l.id) {
                while used.contains(&next) {
                    next += 1;
                }
                used.insert(next);
                e.insert(next);
            }
        }
        ex.next_id = used.iter().copied().max().unwrap_or(0);
        ex.used_ids = used;
        // Text objects' number in the generated `Txt2` (#1348): a preserved `TySh` keeps the
        // number it already names — its `Txt2` object must sit at that slot for `apply_txt2` —
        // and new layers get numbers past every kept one and every object in the file's `Txt2`.
        // Kept numbers are claimed first: a layer added below others must not take a number a
        // layer above it keeps, or each of those would be renumbered onto its neighbour's object
        // and take its style (#7773); nor may it land on a deleted layer's object.
        let mut used_txt = std::collections::HashSet::new();
        ex.text_index = Default::default();
        let mut fresh = Vec::new();
        for (_, _, l) in &walk {
            let LayerContent::Text(t) = &l.content else {
                continue;
            };
            match t.psd_raw.as_deref().and_then(|d| photocraft_text::psd::text_index(d)) {
                Some(i) if used_txt.insert(i) => {
                    ex.text_index.insert(l.id, i);
                }
                _ => fresh.push(l.id),
            }
        }
        let objects =
            doc.metadata.psd_global_blocks.iter().find(|(_, key, _)| key == b"Txt2").map_or(0, |(_, _, d)| photocraft_text::psd::txt2_object_count(d));
        let mut next_txt = used_txt.iter().max().map_or(0, |m| m + 1).max(i32::try_from(objects).unwrap_or(i32::MAX));
        if next_txt.saturating_add(fresh.len() as i32) > photocraft_text::psd::MAX_TEXT_INDEX + 1 {
            next_txt = 0;
        }
        for id in fresh {
            while used_txt.contains(&next_txt) {
                next_txt += 1;
            }
            used_txt.insert(next_txt);
            ex.text_index.insert(id, next_txt);
        }
    }
}

/// PSD mask parameters for a user mask's and a vector mask's (density, feather); `None` when
/// every value is the default (density 1, feather 0).
pub(super) fn mask_parameters(user: Option<(f32, f32)>, vector: Option<(f32, f32)>) -> Option<MaskParameters> {
    let density = |v: Option<(f32, f32)>| v.and_then(|(d, _)| (d < 1.0).then(|| q255(d)));
    let feather = |v: Option<(f32, f32)>| v.and_then(|(_, f)| (f.is_finite() && f > 0.0).then_some(f64::from(f)));
    let p =
        MaskParameters { flags: 0, user_density: density(user), user_feather: feather(user), vector_density: density(vector), vector_feather: feather(vector) };
    let flags = u8::from(p.user_density.is_some())
        | u8::from(p.user_feather.is_some()) << 1
        | u8::from(p.vector_density.is_some()) << 2
        | u8::from(p.vector_feather.is_some()) << 3;
    (flags != 0).then_some(MaskParameters { flags, ..p })
}

#[cfg(test)]
mod pattern_failure_tests {
    use super::*;
    use photocraft_doc::Pattern;
    use photocraft_geom::Size;
    use photocraft_raster::Surface;
    use std::sync::Arc;

    #[test]
    fn warning_free_export_refuses_shared_pattern_budget_loss_in_every_export_path() {
        // Each tiny pattern takes 16 dense bytes. The second fits by itself but cannot
        // share a 16-byte file allowance with the first: no huge allocation is needed.
        for mode in [ColorMode::Rgb, ColorMode::Multichannel, ColorMode::Bitmap] {
            let mut doc = Document::new("Pattern admission", Size::new(1, 1), mode, SampleType::U8);
            for name in ["Retained first", "Refused second"] {
                let mut surface = Surface::new(PixelFormat::RGBA8);
                surface.fill_rect(photocraft_geom::Rect::new(0, 0, 2, 2), &[0.25, 0.5, 0.75, 1.]);
                doc.patterns.push(Pattern { id: name.into(), name: name.into(), width: 2, height: 2, source_mode: None, source_table: None, surface });
            }
            let before = doc.clone();
            let error = document_to_psd_with_pattern_limit(&doc, 16).unwrap_err();
            assert!(matches!(error, crate::IoError::Unsupported(_)), "{mode:?}: {error}");
            let error = error.to_string();
            assert!(error.contains("Refused second") && error.contains("memory budget"), "{mode:?}: {error}");
            assert_eq!(doc, before, "refusal must leave every native pattern intact");

            let file = document_to_psd_with_pattern_limit(&doc, 32).unwrap();
            let mut restored = doc.clone();
            restored.metadata.psd_global_blocks = file.global_blocks.iter().map(|b| (b.signature, b.key, Arc::new(b.data.clone()))).collect();
            assert_eq!(crate::pattern_map::from_global_blocks(&restored), doc.patterns, "{mode:?}: sufficient allowance keeps both patterns");

            // The public warning-enabled API continues to return a complete model when
            // these ordinary patterns fit the production allowance.
            let (_, warnings) = document_to_psd_with(&doc, &PsdExportOptions::default()).unwrap();
            assert!(!warnings.iter().any(|warning| warning.contains("omitted from PSD/PSB")), "{mode:?}: {warnings:?}");
        }
    }
}
