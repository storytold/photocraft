use super::*;

fn document(width: u32, height: u32) -> Document {
    Document::new("size estimate", photocraft_geom::Size::new(width, height), ColorMode::Rgb, SampleType::U8)
}

fn color_overlay_document() -> Document {
    let mut doc = document(8, 8);
    let mut layer = Layer::raster("Paint", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(1, 1, 5, 5), &[0.0, 0.0, 0.0, 1.0]);
    layer.effects.enabled = true;
    layer.effects.items.push(photocraft_doc::Effect::ColorOverlay {
        common: photocraft_doc::FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
        color: photocraft_color::Color::rgb(1.0, 0.0, 0.0),
    });
    doc.layers.push(layer);
    doc
}

fn written_psd(doc: &Document) -> PsdFile {
    let out = crate::export(doc, "effects.psd", &crate::ExportOptions::default()).unwrap();
    PsdFile::from_bytes(&out.bytes).unwrap()
}

#[test]
fn effects_export_aligns_layer_blocks() {
    let mut doc = color_overlay_document();
    let format = doc.pixel_format();
    doc.layers.push(Layer::group("Group", vec![Layer::raster("Child", format)]));
    let file = written_psd(&doc);
    assert!(file.layers().iter().any(|layer| layer.block(b"lfx2").is_some()));
    for layer in file.layers() {
        for block in &layer.blocks {
            assert!(block.data.len().is_multiple_of(4), "{}: {:?} has {} bytes", layer.name(), block.key, block.data.len());
            assert!(block.padding.is_none());
        }
    }
}

#[test]
fn effects_export_flags_layers_and_groups_with_disabled_styles() {
    let mut doc = color_overlay_document();
    let mut group = Layer::group("Group", vec![Layer::raster("Child", doc.pixel_format())]);
    group.effects = doc.layers[0].effects.clone();
    group.effects.enabled = false;
    doc.layers.push(group);
    let file = written_psd(&doc);
    let layers = file.layers();
    assert!(layers.iter().any(|layer| layer.block(b"lfxs").is_some()));
    for layer in layers {
        assert_eq!(layer.flags.0 & 0x20 != 0, layer.block(b"lfx2").is_some() || layer.block(b"lfxs").is_some(), "{}", layer.name());
    }
}

#[test]
fn effects_export_drops_a_legacy_block_when_writing_modern_effects() {
    let mut doc = color_overlay_document();
    let mut group = Layer::group("Group", vec![Layer::raster("Child", doc.pixel_format())]);
    group.effects = doc.layers[0].effects.clone();
    doc.layers.push(group);
    let mut file = written_psd(&doc);
    let legacy = vec![0; 4];
    for layer in &mut file.layer_info.as_mut().unwrap().layers {
        if layer.block(b"lfx2").is_some() || layer.block(b"lfxs").is_some() {
            layer.blocks.push(TaggedBlock::new(*b"lrFX", legacy.clone()));
        }
    }
    let mut opened = crate::import("effects.psd", &file.to_bytes().unwrap()).unwrap().document;
    // Native documents saved before the import fix can still carry both blocks.
    for layer in &mut doc.layers {
        layer.psd_blocks.push((*b"lrFX", std::sync::Arc::new(legacy.clone())));
    }
    let file = written_psd(&doc);
    for name in ["Paint", "Group"] {
        let layer = file.layers().iter().find(|l| l.name() == name).unwrap();
        assert!(layer.block(b"lfx2").is_some() || layer.block(b"lfxs").is_some());
        assert!(layer.block(b"lrFX").is_none(), "{name}");
    }
    for layer in &mut opened.layers {
        layer.effects = Default::default();
    }
    assert!(written_psd(&opened).layers().iter().all(|l| l.block(b"lrFX").is_none()));
}

fn legacy_bevel_and_shadow() -> Vec<u8> {
    // Version 0, two records: a bevel the importer skips, then a drop shadow.
    let mut legacy = vec![0, 0, 0, 2];
    legacy.extend_from_slice(b"8BIMbevl");
    legacy.extend_from_slice(&6u32.to_be_bytes());
    legacy.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
    legacy.extend_from_slice(b"8BIMdsdw");
    let mut rec = Vec::new();
    rec.extend_from_slice(&2u32.to_be_bytes());
    rec.extend_from_slice(&(7u32 << 16).to_be_bytes());
    rec.extend_from_slice(&0u32.to_be_bytes());
    rec.extend_from_slice(&(90u32 << 16).to_be_bytes());
    rec.extend_from_slice(&(4u32 << 16).to_be_bytes());
    rec.extend_from_slice(&[0, 0, 0xff, 0xff, 0, 0, 0, 0, 0, 0]);
    rec.extend_from_slice(b"8BIMmul ");
    rec.extend_from_slice(&[1, 1, 128]);
    rec.extend_from_slice(&[0; 10]);
    legacy.extend_from_slice(&(rec.len() as u32).to_be_bytes());
    legacy.extend(rec);
    legacy
}

#[test]
fn effects_export_writes_a_copied_shadow_even_if_the_group_has_the_same_legacy_block() {
    let mut doc = document(8, 8);
    let legacy = legacy_bevel_and_shadow();
    let mut group = Layer::group("Group", vec![Layer::raster("Child", doc.pixel_format())]);
    group.psd_blocks.push((*b"lrFX", std::sync::Arc::new(legacy.clone())));
    let (enabled, items) = crate::effects_map::parse_lrfx(&legacy).unwrap();
    // Copying the style copies the parsed effects and leaves the group's own blocks.
    group.effects.enabled = enabled;
    group.effects.items = items;
    doc.layers.push(group);
    let file = written_psd(&doc);
    let reopened = crate::import("effects.psd", &file.to_bytes().unwrap()).unwrap().document;
    let group = reopened.layers.iter().find(|layer| layer.is_group()).unwrap();
    assert_eq!(group.effects.items.len(), 1, "group styles must survive reopening");
    assert!(file.layers().iter().any(|layer| layer.block(b"lfxs").is_some()));
    assert!(file.layers().iter().all(|layer| layer.block(b"lrFX").is_none()));
}

#[test]
fn effects_export_keeps_an_unedited_legacy_block_with_unreadable_effects() {
    let legacy = legacy_bevel_and_shadow();
    let (enabled, items) = crate::effects_map::parse_lrfx(&legacy).unwrap();
    assert_eq!(items.len(), 1);

    let mut doc = document(8, 8);
    let mut layer = Layer::raster("Paint", doc.pixel_format());
    layer.effects.enabled = enabled;
    layer.effects.items = items;
    layer.psd_blocks.push((*b"lrFX", std::sync::Arc::new(legacy.clone())));
    doc.layers.push(layer);
    let file = written_psd(&doc);
    let paint = file.layers().iter().find(|l| l.name() == "Paint").unwrap();
    let kept = paint.block(b"lrFX").expect("legacy block kept");
    assert_eq!(&kept.data[..legacy.len()], legacy.as_slice());

    // Reopening an unchanged file must not lose the unsupported bevel to a generated modern style.
    let mut reopened = crate::import("effects.psd", &file.to_bytes().unwrap()).unwrap().document;
    let again = written_psd(&reopened);
    let paint = again.layers().iter().find(|l| l.name() == "Paint").unwrap();
    assert_eq!(&paint.block(b"lrFX").unwrap().data[..legacy.len()], legacy.as_slice());

    // Clearing a legacy-only style must not bring back its shadow on the next import.
    doc.layers[0].effects = Default::default();
    let cleared = written_psd(&doc);
    assert!(cleared.layers().iter().all(|l| l.block(b"lrFX").is_none()));
    let cleared = crate::import("effects.psd", &cleared.to_bytes().unwrap()).unwrap().document;
    assert!(cleared.layers[0].effects.items.is_empty());

    // Editing the style replaces the legacy block.
    reopened.layers[0].effects.items.clear();
    reopened.layers[0].effects.items.push(photocraft_doc::Effect::ColorOverlay {
        common: photocraft_doc::FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
        color: photocraft_color::Color::rgb(1.0, 0.0, 0.0),
    });
    let file = written_psd(&reopened);
    let paint = file.layers().iter().find(|l| l.name() == "Paint").unwrap();
    assert!(paint.block(b"lrFX").is_none());
    assert!(paint.block(b"lfx2").is_some());
}

#[test]
fn effects_export_drops_a_stale_legacy_block_after_clearing_a_modern_style() {
    let mut doc = color_overlay_document();
    let raw = crate::effects_map::write_lfx2(true, &doc.layers[0].effects.items);
    let layer = &mut doc.layers[0];
    layer.effects.psd_raw = Some(std::sync::Arc::new(raw));
    layer.psd_blocks.push((*b"lrFX", std::sync::Arc::new(vec![0; 4])));
    layer.effects.items.clear();
    let file = written_psd(&doc);
    let paint = file.layers().iter().find(|l| l.name() == "Paint").unwrap();
    assert!(paint.block(b"lrFX").is_none());
    assert!(paint.block(b"lfx2").is_none());
}

/// Photoshop opens a PSD's bottom layer as its Background only when that layer has no
/// transparency channel (measured on Photoshop 27.11: with the channel written, re-exported
/// files reopened with the Background as an ordinary layer).
#[test]
fn a_background_is_written_without_a_transparency_channel() {
    use photocraft_color::Color;
    let size = photocraft_geom::Size::new(8, 6);
    let mut doc = Document::with_background("bg", size, ColorMode::Rgb, SampleType::U8, Color::rgb(0.2, 0.4, 0.6));
    doc.layers.push(Layer::raster("Layer 1", doc.pixel_format()));
    let file = document_to_psd(&doc).unwrap();
    let layers = &file.layer_info.as_ref().unwrap().layers;
    let ids = |i: usize| layers[i].channels.iter().map(|c| c.id).collect::<Vec<_>>();
    assert_eq!(ids(0), vec![0, 1, 2], "the Background has no -1 channel");
    assert_eq!(layers[0].flags.0, LayerFlags::BIT4_USEFUL | LayerFlags::TRANSPARENCY_PROTECTED, "as Photoshop writes it");
    assert!(ids(1).contains(&-1), "other layers keep their transparency");
    // It comes back as the same locked, opaque Background.
    let back = crate::import("bg.psd", &file.to_bytes().unwrap()).unwrap().document;
    let bg = &back.layers[0];
    assert!(bg.locks.transparency && bg.locks.position, "{:?}", bg.locks);
    assert_eq!(bg.surface().unwrap().read_region(back.bounds()), doc.layers[0].surface().unwrap().read_region(doc.bounds()));
    // A bottom layer with transparency (or unlocked) is not a Background.
    let mut holey = doc.clone();
    holey.layers[0].surface_mut().unwrap().write_pixel(2, 2, &[0.0, 0.0, 0.0, 0.0]);
    assert!(document_to_psd(&holey).unwrap().layer_info.unwrap().layers[0].channels.iter().any(|c| c.id == -1));
    let mut unlocked = doc.clone();
    unlocked.layers[0].locks.position = false;
    assert!(document_to_psd(&unlocked).unwrap().layer_info.unwrap().layers[0].channels.iter().any(|c| c.id == -1));
}

/// A flat 1-bit Bitmap file (no layers) opens in Photoshop as its Background; so does it in
/// PhotoCraft, and it is written back as one (no transparency channel).
#[test]
fn a_flat_bitmap_file_opens_and_saves_as_a_background() {
    let file = craft_psd::testgen::merged_only(Version::Psd, PsdMode::Bitmap, 1, Compression::Raw, 8, 4);
    let doc = crate::import("flat.psd", &file.to_bytes().unwrap()).unwrap().document;
    let bg = &doc.layers[0];
    assert!(bg.name == "Background" && bg.locks.transparency && bg.locks.position, "{:?}", bg.locks);
    // Bitmap has no layers in Photoshop (#4814): the file is saved flat in Bitmap mode, without
    // a layer section, and opens as a Background again.
    let out = document_to_psd(&doc).unwrap();
    assert_eq!(out.header.color_mode, PsdMode::Bitmap);
    assert!(out.layer_info.as_ref().is_none_or(|li| li.layers.is_empty()));
    let back = crate::import("flat.psd", &out.to_bytes().unwrap()).unwrap().document;
    let bg = &back.layers[0];
    assert!(back.layers.len() == 1 && bg.name == "Background" && bg.locks.transparency && bg.locks.position, "{:?}", bg.locks);
}

/// A layered document with a spot and an alpha channel. Each channel holds 100 %, 25 %, 75 %
/// and 0 % in four columns, the layout of the Photoshop spot oracles.
fn spot_and_alpha_document() -> Document {
    let mut doc = document(4, 1);
    doc.layers.push(Layer::group("Group", vec![Layer::raster("Layer 1", doc.pixel_format())]));
    let channel = |name: &str| {
        let mut s = Surface::new(PixelFormat::GRAY8);
        s.write_interleaved(doc.bounds(), &[255, 64, 191, 0]);
        photocraft_doc::AlphaChannel::new(name, s)
    };
    let mut spot = channel("Spot Color 1");
    spot.spot = Some((photocraft_doc::Color::rgb(0.0, 0.6, 1.0), 0.0));
    let alpha = channel("Alpha 1");
    doc.channels.extend([spot, alpha]);
    doc
}

/// The extra planes after the colour channels (and the merged transparency) of `file`.
fn extra_planes(file: &PsdFile, count: usize) -> Vec<u8> {
    let planes = file.decode_merged().unwrap();
    let plane = (file.header.width * file.header.height) as usize * usize::from(file.header.depth / 8);
    planes[planes.len() - count * plane..].to_vec()
}

/// Resource 1053's identifiers.
fn alpha_ids(file: &PsdFile) -> Option<Vec<u32>> {
    file.resource(crate::channel_map::ALPHA_IDENTIFIERS).map(|r| r.data.as_chunks::<4>().0.iter().map(|c| u32::from_be_bytes(*c)).collect())
}

/// A PSD stores spot ink as Photoshop's own PSDs do (0 = solid ink: the 100, 25, 75 and 0 %
/// columns are 0, 191, 64, 255) and an alpha channel straight (255 = selected). The global
/// layer mask stays empty and flag bit 3 stays on the layers only, not on the group's closing
/// divider: Photoshop opens those as they are, and 509 of the corpus's 721 Photoshop PSDs have
/// an empty mask too. Opening the file gives the same ink back.
#[test]
fn psd_stores_spot_ink_as_photoshop_does() {
    let doc = spot_and_alpha_document();
    let file = PsdFile::from_bytes(&document_to_psd(&doc).unwrap().to_bytes().unwrap()).unwrap();
    assert_eq!(extra_planes(&file, 2), [0, 191, 64, 255, 255, 64, 191, 0], "spot, then alpha");
    assert_eq!(file.global_layer_mask.as_ref().map(|m| m.data.len()), Some(0));
    let flags: Vec<u8> = file.layers().iter().map(|l| l.flags.0 & LayerFlags::BIT4_USEFUL).collect();
    assert_eq!(flags, [0, LayerFlags::BIT4_USEFUL, LayerFlags::BIT4_USEFUL], "closing divider, layer, group");
    let back = crate::import("spot.psd", &file.to_bytes().unwrap()).unwrap().document;
    assert!(back.channels[0].spot.is_some() && back.channels[1].spot.is_none());
    for c in &back.channels {
        assert_eq!(c.surface.to_interleaved(back.bounds()), [255, 64, 191, 0], "{}", c.name);
    }
}

/// Resource 1053 numbers the extra channels as Photoshop 27.11 does in a new document: 3, 4, 5
/// in every colour mode, after 0 for the merged transparency when there is one (its
/// transparent PSD lists `0, 3, 4, 5`). A Quick Mask is an extra channel too. Without extra
/// channels there is none.
#[test]
fn psd_alpha_identifiers_number_the_channels_as_photoshop_does() {
    use photocraft_color::Color;
    let size = photocraft_geom::Size::new(4, 1);
    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Grayscale, ColorMode::Lab] {
        let mut doc = Document::with_background("bg", size, mode, SampleType::U8, Color::rgb(1.0, 1.0, 1.0));
        assert_eq!(alpha_ids(&document_to_psd(&doc).unwrap()), None, "{mode:?} without channels");
        doc.channels = spot_and_alpha_document().channels;
        let file = document_to_psd(&doc).unwrap();
        assert!(!file.merged_has_alpha(), "{mode:?}");
        assert_eq!(alpha_ids(&file), Some(vec![3, 4]), "{mode:?}");
        doc.quick_mask = Some(photocraft_doc::AlphaChannel::new("Quick Mask", Surface::new(PixelFormat::GRAY8)));
        assert_eq!(alpha_ids(&document_to_psd(&doc).unwrap()), Some(vec![3, 4, 5]), "{mode:?} with a Quick Mask");
    }
    // The empty layer leaves the composite transparent.
    let file = document_to_psd(&spot_and_alpha_document()).unwrap();
    assert!(file.merged_has_alpha());
    assert_eq!(alpha_ids(&file), Some(vec![0, 3, 4]));
}

/// A save writes one fresh 1053 for the channels the document has. A Photoshop file's own is
/// not kept on open (it would be new metadata after every round trip), and one a document
/// carries anyway (kept by an earlier version) is never written: next to the fresh one it
/// would be a second, and without channels it would list channels that are gone. The
/// identifiers here, 3 and 2, are those of psd-tools' `cmyk-alpha-spot.psd` (Photoshop 24.7).
#[test]
fn a_kept_alpha_identifiers_resource_is_not_written() {
    let kept = || (crate::channel_map::ALPHA_IDENTIFIERS, String::new(), std::sync::Arc::new([0, 0, 0, 3, 0, 0, 0, 2].to_vec()));
    let mut file = document_to_psd(&spot_and_alpha_document()).unwrap();
    file.resources.retain(|r| r.id != crate::channel_map::ALPHA_IDENTIFIERS);
    file.resources.push(ImageResource::new(kept().0, kept().2.to_vec()));
    let mut opened = crate::import("ps.psd", &file.to_bytes().unwrap()).unwrap().document;
    assert!(!opened.metadata.psd_resources.iter().any(|(id, ..)| *id == crate::channel_map::ALPHA_IDENTIFIERS));
    opened.metadata.psd_resources.push(kept());
    let again = PsdFile::from_bytes(&crate::export(&opened, "x.psd", &crate::ExportOptions::default()).unwrap().bytes).unwrap();
    assert_eq!(again.resources.iter().filter(|r| r.id == crate::channel_map::ALPHA_IDENTIFIERS).count(), 1);
    assert_eq!(alpha_ids(&again), Some(vec![0, 3, 4]));
    opened.channels.clear();
    assert_eq!(alpha_ids(&document_to_psd(&opened).unwrap()), None, "no channels left");
}

#[test]
fn group_divider_id_wraps_without_colliding_with_imported_layer_ids() {
    let mut doc = document(8, 8);
    let mut group = Layer::group("Imported group", vec![Layer::raster("Child", doc.pixel_format())]);
    group.psd_id = Some(u32::MAX);
    doc.layers.push(group);

    let file = document_to_psd(&doc).unwrap();
    let ids: Vec<u32> = file.layers().iter().filter_map(|layer| layer.layer_id()).collect();
    let unique: std::collections::HashSet<u32> = ids.iter().copied().collect();
    assert_eq!(ids.len(), 3, "group, child and closing divider");
    assert_eq!(unique.len(), ids.len(), "no generated ID may collide");
    assert!(unique.contains(&u32::MAX), "preserve the imported group ID");
    assert!(unique.contains(&1), "reuse the first unused positive ID on wrap");

    let encoded = file.to_bytes().unwrap();
    let parsed = PsdFile::from_bytes(&encoded).unwrap();
    let reloaded_ids: std::collections::HashSet<u32> = parsed.layers().iter().filter_map(|layer| layer.layer_id()).collect();
    assert_eq!(unique, reloaded_ids);
}

/// #5068: Photoshop won't open a file whose `Lr32` comes before the `Mt32` marker it keeps for
/// a 32-bit document's merged transparency (verified in Photoshop 2026 on psd-tools'
/// `transparentbg.psd` re-saved both ways). The layer block follows a kept marker.
#[test]
fn layer_block_follows_a_kept_merged_transparency_marker() {
    for (depth, key, marker) in [
        (SampleType::F32, *b"Lr32", *b"Mt32"),
        (SampleType::U16, *b"Lr16", *b"Mt16"),
        (SampleType::F32, *b"Lr32", *b"Mtrn"),
        (SampleType::F32, *b"Lr32", *b"MTrn"),
    ] {
        let mut doc = Document::new("t", photocraft_geom::Size::new(8, 6), ColorMode::Rgb, depth);
        let mut s = Surface::new(doc.pixel_format());
        s.fill_rect(photocraft_geom::Rect::new(1, 1, 5, 4), &[0.5, 0.2, 0.9, 1.0]);
        doc.layers.push(Layer::new("Layer 1", LayerContent::Raster(s)));
        doc.metadata.psd_global_blocks = vec![(*b"8BIM", *b"Patt", std::sync::Arc::new(Vec::new())), (*b"8BIM", marker, std::sync::Arc::new(Vec::new()))];
        let saved = PsdFile::from_bytes(&document_to_psd(&doc).unwrap().to_bytes().unwrap()).unwrap();
        let LayerInfoPlacement::GlobalBlock { index, key: written, .. } = saved.layer_info_placement else { panic!("{depth:?}: a global layer block") };
        assert_eq!(written, key);
        let at = saved.global_blocks.iter().position(|b| b.key == marker).expect("the marker is kept");
        assert!(at < index, "{depth:?}: {marker:?} at {at}, the layer block at {index}");
    }
    // Without a marker the layer block stays first.
    let mut doc = Document::new("t", photocraft_geom::Size::new(8, 6), ColorMode::Rgb, SampleType::F32);
    doc.layers.push(Layer::new("Layer 1", LayerContent::Raster(Surface::new(doc.pixel_format()))));
    doc.metadata.psd_global_blocks = vec![(*b"8BIM", *b"Patt", std::sync::Arc::new(Vec::new()))];
    let saved = PsdFile::from_bytes(&document_to_psd(&doc).unwrap().to_bytes().unwrap()).unwrap();
    assert!(matches!(saved.layer_info_placement, LayerInfoPlacement::GlobalBlock { index: 0, .. }));
}

/// #31542: a paragraph's kinsoku set is read from the text block alone, so the export adds one, and the set comes back.
#[test]
fn a_kinsoku_set_brings_a_text_block_and_survives_a_save() {
    use photocraft_doc::text::{Kinsoku, Mojikumi, ParagraphRun, ParagraphStyle};
    let mut doc = Document::new("t", photocraft_geom::Size::new(80, 60), ColorMode::Rgb, SampleType::U8);
    let style = ParagraphStyle { kinsoku: Kinsoku::JisMaximum, mojikumi: Mojikumi::Set2, ..Default::default() };
    let paragraphs = vec![ParagraphRun { len: 4, style: ParagraphStyle::default() }, ParagraphRun { len: 3, style: style.clone() }];
    let mut text = photocraft_doc::TextLayer { text: "One\nTwo".into(), paragraphs, ..Default::default() };
    text.sync_summary();
    text.psd_raw = photocraft_text::psd::build_tysh(&text, 72.0, None).map(std::sync::Arc::new);
    doc.layers.push(Layer::new("T", LayerContent::Text(text)));
    let file = document_to_psd(&doc).unwrap();
    assert!(file.global_blocks.iter().any(|b| b.key == *b"Txt2"));
    let (back, _) = crate::psd_import::psd_to_document(&PsdFile::from_bytes(&file.to_bytes().unwrap()).unwrap());
    let LayerContent::Text(t) = &back.layers.last().unwrap().content else { panic!("not type") };
    let sets: Vec<_> = t.paragraph_runs().into_iter().map(|p| (p.style.kinsoku, p.style.mojikumi)).collect();
    assert_eq!(sets, [(Kinsoku::None, Mojikumi::None), (style.kinsoku, style.mojikumi)]);
}

/// #31542: a block that splits one paragraph run of the file by its sets leaves the later paragraphs their styles.
#[test]
fn a_paragraph_run_split_by_its_sets_leaves_later_styles_in_place() {
    use photocraft_doc::text::{Kinsoku, ParagraphRun, ParagraphStyle, TextAlign};
    use photocraft_text::engine_data::Value as E;
    let mut doc = Document::new("t", photocraft_geom::Size::new(80, 60), ColorMode::Rgb, SampleType::U8);
    let centered = ParagraphStyle { align: TextAlign::Center, style_sheet: Some(2), ..Default::default() };
    let attrs = photocraft_doc::text_styles::diff_attrs(&ParagraphStyle { style_sheet: None, ..centered.clone() }, &ParagraphStyle::default());
    let def = photocraft_doc::text_styles::ParagraphStyleDef { id: 2, name: "Centered".into(), para_attrs: attrs, ..Default::default() };
    doc.text_styles.paragraph.push(def);
    let weak = ParagraphStyle { kinsoku: Kinsoku::JisWeak, ..Default::default() };
    let paragraphs = vec![ParagraphRun { len: 8, style: weak }, ParagraphRun { len: 3, style: centered }];
    let mut text = photocraft_doc::TextLayer { text: "One\nTwo\nSix".into(), paragraphs, ..Default::default() };
    text.sync_summary();
    text.psd_raw = photocraft_text::psd::build_tysh(&text, 72.0, None).map(std::sync::Arc::new);
    doc.layers.push(Layer::new("T", LayerContent::Text(text)));
    let mut file = document_to_psd(&doc).unwrap();
    let block = file.global_blocks.iter_mut().find(|b| b.key == *b"Txt2").unwrap();
    let mut e = photocraft_text::psd::parse_txt2(&block.data).unwrap();
    let Some(E::Array(objects)) = e.get_mut("1").and_then(|o| o.get_mut("1")) else { panic!("objects") };
    let Some(E::Array(runs)) = objects[0].get_mut("0").and_then(|m| m.get_mut("5")).and_then(|p| p.get_mut("0")) else { panic!("runs") };
    runs[1].get_mut("0").and_then(|r| r.get_mut("0")).and_then(|r| r.get_mut("5")).unwrap().set("27", E::Name("nil".into()));
    let E::Dict(items) = e else { panic!("block") };
    block.data = photocraft_text::engine_data::write_bare(&items);
    let (back, _) = crate::psd_import::psd_to_document(&PsdFile::from_bytes(&file.to_bytes().unwrap()).unwrap());
    let LayerContent::Text(t) = &back.layers.last().unwrap().content else { panic!("not type") };
    let read: Vec<_> = t.paragraph_runs().into_iter().map(|p| (p.len, p.style.kinsoku, p.style.style_sheet.is_some())).collect();
    assert_eq!(read, [(4, Kinsoku::JisWeak, false), (4, Kinsoku::None, false), (3, Kinsoku::None, true)]);
}

/// #9563: a `Txt2` kept from the opened file is dropped once no type layer is left (Photoshop
/// drops it too); with a type layer the block is still written.
#[test]
fn a_kept_txt2_goes_with_the_last_type_layer() {
    let mut doc = Document::new("t", photocraft_geom::Size::new(8, 6), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::new("Layer 1", LayerContent::Raster(Surface::new(doc.pixel_format()))));
    doc.metadata.psd_global_blocks = vec![(*b"8BIM", *b"Txt2", std::sync::Arc::new(b"<< /0 << /1 (stale) >> >>".to_vec()))];
    let file = document_to_psd(&doc).unwrap();
    assert!(!file.global_blocks.iter().any(|b| b.key == *b"Txt2"), "no type layers: no Txt2");

    doc.layers.push(Layer::new("T", LayerContent::Text(photocraft_doc::TextLayer::default())));
    let file = document_to_psd(&doc).unwrap();
    assert!(file.global_blocks.iter().any(|b| b.key == *b"Txt2"), "a type layer keeps its Txt2");
}

/// A merged-transparency marker kept from the opened file describes that file's composite.
/// Saved with an opaque composite, it would make the first alpha channel read back as the
/// merged transparency, and the channel would be gone: the save drops it.
#[test]
fn an_opaque_save_drops_a_kept_merged_transparency_marker() {
    for (depth, marker) in [(SampleType::U8, *b"MTrn"), (SampleType::U8, *b"Mtrn"), (SampleType::U16, *b"Mt16"), (SampleType::F32, *b"Mt32")] {
        let case = format!("{depth:?} {}", String::from_utf8_lossy(&marker));
        let mut doc = Document::new("t", photocraft_geom::Size::new(8, 6), ColorMode::Rgb, depth);
        let mut s = Surface::new(doc.pixel_format());
        s.fill_rect(photocraft_geom::Rect::new(0, 0, 8, 6), &[0.5, 0.2, 0.9, 1.0]);
        doc.layers.push(Layer::new("Layer 1", LayerContent::Raster(s)));
        doc.channels.push(photocraft_doc::AlphaChannel::new("Alpha 1", Surface::new(PixelFormat::GRAY8)));
        doc.metadata.psd_global_blocks = vec![(*b"8BIM", marker, std::sync::Arc::new(Vec::new()))];
        let file = document_to_psd(&doc).unwrap();
        assert!(!file.global_blocks.iter().any(TaggedBlock::is_merged_transparency_marker), "{case}");
        assert!(!file.merged_has_alpha(), "{case}");
        let back = crate::import("a.psd", &file.to_bytes().unwrap()).unwrap().document;
        let names: Vec<&str> = back.channels.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Alpha 1"], "{case}");
    }
}

#[test]
fn unreadable_lr16_warns_on_import_and_is_not_saved_twice() {
    // #2700: a 16-bit file whose Lr16 block claims five layers but holds none.
    let mut file = craft_psd::testgen::merged_only(Version::Psd, PsdMode::Rgb, 16, Compression::Raw, 8, 6);
    file.global_layer_mask = Some(GlobalLayerMask::default());
    file.global_blocks.push(TaggedBlock::new(*b"Lr16", vec![0, 5, 0, 0]));
    let imported = crate::import("broken.psd", &file.to_bytes().unwrap()).unwrap();
    assert!(imported.warnings.iter().any(|w| w.contains("Lr16") && w.contains("could not be read")), "{:?}", imported.warnings);

    let saved = PsdFile::from_bytes(&document_to_psd(&imported.document).unwrap().to_bytes().unwrap()).unwrap();
    let ours = matches!(saved.layer_info_placement, LayerInfoPlacement::GlobalBlock { key, .. } if key == *b"Lr16");
    let kept = saved.global_blocks.iter().filter(|b| b.key == *b"Lr16").count();
    assert_eq!((ours, kept), (true, 0), "exactly one Lr16 block: the document's own layers");
    assert_eq!(saved.layers().len(), 1);
}

#[test]
fn photo_filter_psd_is_four_byte_aligned_and_round_trips() {
    let color = [60000u16, 30000, 0].map(|x| x as f32 / 65535.0);
    let adjustment = photocraft_doc::Adjustment::PhotoFilter { color, density: 0.14, preserve_luminosity: true };
    let mut doc =
        Document::with_background("Photo Filter PSD", photocraft_geom::Size::new(32, 24), ColorMode::Rgb, SampleType::U8, photocraft_doc::Color::WHITE);
    let mut layer = Layer::new("Warming Filter", LayerContent::Adjustment(adjustment.clone()));
    doc.layers.push(layer.clone());

    let assert_phfl = |file: &PsdFile| {
        let records = &file.layer_info.as_ref().unwrap().layers;
        let data = records.iter().flat_map(|r| r.blocks.iter()).find(|b| b.key == *b"phfl").map(|b| b.data.as_slice()).expect("Photo Filter adjustment data");
        assert_eq!(data.len(), 20, "PSD layer block length includes four-byte padding");
        assert_eq!(&data[0..2], &[0, 2], "version 2 RGB Photo Filter");
        assert_eq!(&data[17..], &[0, 0, 0], "three padding bytes after the 17-byte payload");
    };

    let exported = document_to_psd(&doc).unwrap();
    assert_phfl(&exported);
    let encoded = exported.to_bytes().unwrap();
    let parsed = PsdFile::from_bytes(&encoded).unwrap();
    assert_phfl(&parsed);
    let (restored, _) = crate::psd_import::psd_to_document(&parsed);
    assert!(restored.layers.iter().any(|l| l.content == LayerContent::Adjustment(adjustment.clone())));

    // Importing a legacy 18-byte block must still work; saving it again should repair it
    // even when the adjustment values have not changed (normally raw blocks are reused).
    let mut legacy = crate::adjust_map::write(&adjustment)[0].1.clone();
    legacy.truncate(18);
    layer.psd_blocks = vec![(*b"phfl", std::sync::Arc::new(legacy))];
    doc.layers.pop();
    doc.layers.push(layer);
    let repaired = document_to_psd(&doc).unwrap();
    assert_phfl(&repaired);
    let repaired_bytes = repaired.to_bytes().unwrap();
    assert_phfl(&PsdFile::from_bytes(&repaired_bytes).unwrap());
}

#[test]
fn photo_filter_version_3_is_kept_until_edited() {
    // The #3777 block (Photoshop CS2, XYZ colour): saved back byte-exact while unchanged.
    let v3 = vec![0, 3, 0, 0, 0x5e, 0x7f, 0, 0, 0x61, 0xaa, 0, 0, 0x0e, 0xf3, 0, 0, 0, 0x3f, 1, 0];
    let adjustment = crate::adjust_map::parse(b"phfl", &v3, None, crate::adjust_map::Channels::Rgb);
    let photocraft_doc::Adjustment::PhotoFilter { color, .. } = adjustment else { panic!("{adjustment:?}") };
    let mut doc = Document::with_background("Photo Filter v3", photocraft_geom::Size::new(8, 8), ColorMode::Rgb, SampleType::U8, photocraft_doc::Color::WHITE);
    let mut layer = Layer::new("Photo Filter 1", LayerContent::Adjustment(adjustment.clone()));
    layer.psd_blocks = vec![(*b"phfl", std::sync::Arc::new(v3.clone()))];
    doc.layers.push(layer);
    let phfl = |doc: &Document| {
        let file = PsdFile::from_bytes(&document_to_psd(doc).unwrap().to_bytes().unwrap()).unwrap();
        let records = &file.layer_info.as_ref().unwrap().layers;
        records.iter().flat_map(|r| r.blocks.iter()).find(|b| b.key == *b"phfl").map(|b| b.data.clone()).expect("Photo Filter adjustment data")
    };
    assert_eq!(phfl(&doc), v3);
    // Once edited it is written as version 2 (RGB), and the colour survives.
    let edited = photocraft_doc::Adjustment::PhotoFilter { color, density: 0.5, preserve_luminosity: true };
    if let Some(l) = doc.layers.last_mut() {
        l.content = LayerContent::Adjustment(edited.clone());
    }
    let saved = phfl(&doc);
    assert_eq!(&saved[..2], &[0, 2]);
    let reread = crate::adjust_map::parse(b"phfl", &saved, None, crate::adjust_map::Channels::Rgb);
    let photocraft_doc::Adjustment::PhotoFilter { color: back, density, .. } = reread else { panic!("{reread:?}") };
    assert!(back.iter().zip(color).all(|(b, c)| (b - c).abs() <= 1.0 / 65535.0), "{back:?} vs {color:?}");
    assert_eq!(density, 0.5);
}

#[test]
fn light_adjustment_is_kept_verbatim_and_warned() {
    // #6542: Photoshop 2026's Light layer is a `brit` block whose `CgEd` descriptor carries
    // more than Brightness/Contrast. Synthetic block: the extra key names are placeholders.
    use craft_psd::descriptor::{Descriptor, Value, VersionedDescriptor};
    let brit = vec![0, 0, 0xff, 0xfe, 0, 127, 0, 0];
    let d = Descriptor::new("null")
        .with("Vrsn", Value::Integer(1))
        .with("Brgh", Value::Integer(0))
        .with("Cntr", Value::Integer(-2))
        .with("Exps", Value::Double(-2.3))
        .with("Hghl", Value::Integer(-64))
        .with("useLegacy", Value::Boolean(false));
    let mut cged = VersionedDescriptor::new(d).to_bytes();
    let adjustment = crate::adjust_map::parse(b"brit", &brit, Some(&cged), crate::adjust_map::Channels::Rgb);
    assert_eq!(adjustment, photocraft_doc::Adjustment::Unsupported { psd_key: "brit".into(), raw: brit.clone().into() });
    let mut doc = Document::with_background("Light", photocraft_geom::Size::new(8, 8), ColorMode::Rgb, SampleType::U8, photocraft_doc::Color::WHITE);
    let mut layer = Layer::new("Light 1", LayerContent::Adjustment(adjustment));
    layer.psd_blocks = vec![(*b"brit", std::sync::Arc::new(brit.clone())), (*b"CgEd", std::sync::Arc::new(cged.clone()))];
    doc.layers.push(layer);
    let block = |file: &PsdFile, key: &[u8; 4]| {
        let records = &file.layer_info.as_ref().unwrap().layers;
        records.iter().flat_map(|r| r.blocks.iter()).find(|b| b.key == *key).map(|b| b.data.clone())
    };
    let file = PsdFile::from_bytes(&document_to_psd(&doc).unwrap().to_bytes().unwrap()).unwrap();
    let (restored, warnings) = crate::psd_import::psd_to_document(&file);
    assert!(warnings.iter().any(|w| w.contains("\"Light 1\"") && w.contains("Light settings") && w.contains("a setting is missing")), "{warnings:?}");
    // Saving again preserves both payloads and includes zero padding in the CgEd length.
    let again = PsdFile::from_bytes(&document_to_psd(&restored).unwrap().to_bytes().unwrap()).unwrap();
    cged.resize(cged.len().next_multiple_of(4), 0);
    assert_eq!(block(&again, b"brit").as_deref(), Some(&brit[..]));
    assert_eq!(block(&again, b"CgEd").as_deref(), Some(&cged[..]));
    // A plain Brightness/Contrast descriptor still reads as Brightness/Contrast.
    let plain = crate::adjust_map::write(&photocraft_doc::Adjustment::BrightnessContrast { brightness: 5.0, contrast: -2.0, legacy: false });
    assert!(!crate::adjust_map::is_extended_brit(Some(&plain[1].1)));
}

/// A 1024² RGB document with one full-canvas layer: flat colour (packs to a few KB) or noise
/// (RLE can't pack it). Its raw planes (layer RGBA + merged RGB) are 7 MiB either way.
fn sized_document(noise: bool, depth: SampleType) -> Document {
    const SIDE: u32 = 1024;
    let mut doc = Document::new("size limit", photocraft_geom::Size::new(SIDE, SIDE), ColorMode::Rgb, depth);
    let mut layer = Layer::raster("Layer 1", doc.pixel_format());
    let rect = photocraft_geom::Rect::new(0, 0, SIDE as i32, SIDE as i32);
    let surface = layer.surface_mut().unwrap();
    if noise {
        let mut state = 0x2545_f491_u32;
        let data: Vec<f32> = (0..SIDE * SIDE * 4)
            .map(|i| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                if i % 4 == 3 { 1.0 } else { (state >> 24) as f32 / 255.0 }
            })
            .collect();
        surface.write_region(rect, &data);
    } else {
        surface.fill_rect(rect, &[0.2, 0.4, 0.6, 1.0]);
    }
    doc.layers.push(layer);
    doc
}

const SIZED_RAW_BYTES: u64 = 1024 * 1024 * (4 + 3);
/// Under the raw size, so only the encoded size can keep a document PSD.
const SIZED_LIMIT: u64 = 4 * 1024 * 1024;
const _: () = assert!(SIZED_RAW_BYTES > SIZED_LIMIT);

fn export_sized(doc: &Document, limit: u64) -> (PsdFile, Vec<String>) {
    document_to_psd_sized(doc, &PsdExportOptions::default(), 0, &Interrupt::NONE, limit).unwrap()
}

/// #5285: a document whose raw pixels are over the PSD limit but whose encoded file fits is
/// saved as PSD (the raw-size estimate used to make it a PSB).
#[test]
fn a_file_that_fits_after_compression_stays_psd() {
    let doc = sized_document(false, SampleType::U8);
    let (file, warnings) = export_sized(&doc, SIZED_LIMIT);
    assert_eq!(file.written_version(), Version::Psd);
    assert!(warnings.iter().all(|w| !w.contains("PSB")), "{warnings:?}");
    let bytes = file.to_bytes().unwrap();
    assert!(bytes.len() as u64 + PSD_SAVE_HEADROOM <= SIZED_LIMIT, "{} bytes", bytes.len());
    let (back, _) = crate::psd_to_document(&PsdFile::from_bytes(&bytes).unwrap());
    assert_eq!(back.layers[0].surface().unwrap().pixel(700, 300), doc.layers[0].surface().unwrap().pixel(700, 300));
}

/// #5285: a document whose encoded file is over the limit becomes a PSB, byte for byte the
/// one a forced PSB save writes, and reads back. 8 bits keep the layers in the layer section,
/// 16 bits in a global `Lr16` block.
#[test]
fn a_file_over_the_limit_after_compression_is_psb() {
    for depth in [SampleType::U8, SampleType::U16] {
        let doc = sized_document(true, depth);
        let (file, warnings) = export_sized(&doc, SIZED_LIMIT);
        assert_eq!(file.written_version(), Version::Psb, "{depth:?}");
        assert!(warnings.iter().any(|w| w == "encoded size exceeds 2 GB; written as PSB"), "{warnings:?}");
        let bytes = file.to_bytes().unwrap();
        assert!(bytes.len() as u64 > SIZED_LIMIT);
        let forced = document_to_psd_with(&doc, &PsdExportOptions { force_psb: true, ..Default::default() }).unwrap().0;
        let forced = forced.to_bytes().unwrap();
        assert!(bytes == forced, "{depth:?}: the promoted PSB differs from a PSB written directly");
        let back_file = PsdFile::from_bytes(&bytes).unwrap();
        assert_eq!(back_file.header.version, Version::Psb, "{depth:?}");
        // The promoted model itself stays a consistent PSD for every reader.
        assert_eq!(file.header.version, Version::Psd);
        assert_eq!(crate::psd_to_document(&file).0.layers[0].surface().unwrap().pixel(511, 777), doc.layers[0].surface().unwrap().pixel(511, 777));
        let (back, _) = crate::psd_to_document(&back_file);
        for (x, y) in [(0, 0), (1023, 0), (511, 777), (1023, 1023)] {
            assert_eq!(back.layers[0].surface().unwrap().pixel(x, y), doc.layers[0].surface().unwrap().pixel(x, y), "{depth:?} ({x}, {y})");
        }
    }
}

/// The limit is the exact written length plus the save's headroom: one byte less is a PSB.
#[test]
fn the_size_limit_is_the_exact_encoded_length() {
    let doc = sized_document(false, SampleType::U8);
    let len = export_sized(&doc, u64::MAX).0.to_bytes().unwrap().len() as u64;
    assert_eq!(export_sized(&doc, len + PSD_SAVE_HEADROOM).0.written_version(), Version::Psd);
    assert_eq!(export_sized(&doc, len + PSD_SAVE_HEADROOM - 1).0.written_version(), Version::Psb);
    // The real limit: a small document stays PSD, a forced one is PSB.
    let small = document(1, 1);
    assert_eq!(document_to_psd(&small).unwrap().written_version(), Version::Psd);
    assert_eq!(document_to_psd_with(&small, &PsdExportOptions { force_psb: true, ..Default::default() }).unwrap().0.written_version(), Version::Psb);
    assert_eq!(psd_version(&document(30_001, 1), false), Version::Psb);
}

/// A Multichannel document follows the same rule.
#[test]
fn a_multichannel_file_over_the_limit_is_psb() {
    let mut doc = document(64, 64);
    doc.mode = ColorMode::Multichannel;
    doc.channels.push(photocraft_doc::AlphaChannel::new("Cyan", photocraft_raster::Surface::new(PixelFormat::GRAY8)));
    let (file, _) = export_sized(&doc, u64::MAX);
    assert_eq!(file.written_version(), Version::Psd);
    let len = file.to_bytes().unwrap().len() as u64;
    let (file, warnings) = export_sized(&doc, len + PSD_SAVE_HEADROOM - 1);
    assert_eq!(file.written_version(), Version::Psb);
    assert!(warnings.iter().any(|w| w.contains("written as PSB")), "{warnings:?}");
    let back = PsdFile::from_bytes(&file.to_bytes().unwrap()).unwrap();
    assert_eq!(back.header.version, Version::Psb);
    assert_eq!(back.decode_merged().unwrap(), PsdFile::from_bytes(&export_sized(&doc, u64::MAX).0.to_bytes().unwrap()).unwrap().decode_merged().unwrap());
}

/// Indexed Color and Bitmap (written without layers, #4816), Multichannel and RGB follow the
/// encoded-size rule, and a file turned into PSB by its size writes its global blocks with
/// 8-byte lengths as `8B64` (#7937), whatever signature they were kept with; a file that fits
/// stays a PSD with `8BIM` throughout.
#[test]
fn every_mode_promoted_by_size_signs_long_blocks_8b64() {
    let white = photocraft_color::Color::rgba(1.0, 1.0, 1.0, 1.0);
    let mut docs = Vec::new();
    for (mode, psd_mode) in [(ColorMode::Indexed, PsdMode::Indexed), (ColorMode::Bitmap, PsdMode::Bitmap), (ColorMode::Rgb, PsdMode::Rgb)] {
        let mut doc = Document::with_background("modes", photocraft_geom::Size::new(64, 64), ColorMode::Rgb, SampleType::U8, white);
        doc.mode = mode;
        doc.color_table = Some(photocraft_doc::ColorTable { colors: vec![[255, 255, 255], [0, 0, 0]], transparent: None });
        docs.push((doc, psd_mode));
    }
    let mut multichannel = document(64, 64);
    multichannel.mode = ColorMode::Multichannel;
    multichannel.channels.push(photocraft_doc::AlphaChannel::new("Cyan", photocraft_raster::Surface::new(PixelFormat::GRAY8)));
    docs.push((multichannel, PsdMode::Multichannel));
    for (mut doc, psd_mode) in docs {
        doc.metadata.psd_global_blocks = vec![
            (*b"8BIM", *b"cinf", std::sync::Arc::new(vec![0, 0, 0, 16, 0, 0, 0, 0])),
            (*b"8BIM", *b"pths", std::sync::Arc::new(vec![0, 0, 0, 16, 0, 0, 0, 0])),
            (*b"8B64", *b"FMsk", std::sync::Arc::new(vec![0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 50])),
            (*b"8BIM", *b"Patt", std::sync::Arc::new(Vec::new())),
        ];
        let written = |limit| {
            let (file, warnings) = export_sized(&doc, limit);
            let bytes = file.to_bytes().unwrap();
            let back = PsdFile::from_bytes(&bytes).unwrap();
            let blocks = back.global_blocks.iter().map(|b| (b.signature, b.key)).collect::<Vec<_>>();
            (bytes.len() as u64, back, blocks, warnings)
        };
        let (len, small, blocks, _) = written(u64::MAX);
        assert_eq!((small.header.version, small.header.color_mode), (Version::Psd, psd_mode), "{psd_mode:?}");
        assert_eq!(blocks, vec![(*b"8BIM", *b"cinf"), (*b"8BIM", *b"pths"), (*b"8BIM", *b"FMsk"), (*b"8BIM", *b"Patt")], "{psd_mode:?}: a PSD keeps 8BIM");
        // One byte short of the encoded length: the same document is written as PSB.
        let (_, big, blocks, warnings) = written(len + PSD_SAVE_HEADROOM - 1);
        assert_eq!((big.header.version, big.header.color_mode), (Version::Psb, psd_mode), "{psd_mode:?}: {warnings:?}");
        assert!(warnings.iter().any(|w| w == "encoded size exceeds 2 GB; written as PSB"), "{psd_mode:?}: {warnings:?}");
        assert_eq!(blocks, vec![(*b"8B64", *b"cinf"), (*b"8B64", *b"pths"), (*b"8B64", *b"FMsk"), (*b"8BIM", *b"Patt")], "{psd_mode:?}: a PSB signs 8B64");
        assert_eq!(big.decode_merged().unwrap(), small.decode_merged().unwrap(), "{psd_mode:?}");
        // Without `size_limit_psb` no mode is promoted by its size, the layerless ones included.
        let opts = PsdExportOptions { size_limit_psb: false, ..PsdExportOptions::default() };
        let (kept, warnings) = document_to_psd_sized(&doc, &opts, 0, &Interrupt::NONE, len + PSD_SAVE_HEADROOM - 1).unwrap();
        assert_eq!((kept.written_version(), kept.header.color_mode), (Version::Psd, psd_mode), "{psd_mode:?}: {warnings:?}");
        assert!(!warnings.iter().any(|w| w.contains("written as PSB")), "{psd_mode:?}: {warnings:?}");
    }
}

#[test]
fn kept_psb_blocks_are_written_as_8bim_in_a_psd() {
    // Photoshop 27.11 refuses a PSD holding `8B64` blocks ("not compatible with this
    // version"); they came from re-saving a PSB as PSD with its global FMsk and cinf kept.
    let mut doc = document(4, 4);
    doc.metadata.psd_global_blocks =
        vec![(*b"8B64", *b"FMsk", std::sync::Arc::new(vec![0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 50])), (*b"8BIM", *b"Patt", std::sync::Arc::new(Vec::new()))];
    let signatures = |force_psb| {
        let opts = PsdExportOptions { force_psb, ..PsdExportOptions::default() };
        let bytes = document_to_psd_with(&doc, &opts).unwrap().0.to_bytes().unwrap();
        let file = PsdFile::from_bytes(&bytes).unwrap();
        file.global_blocks.iter().map(|b| (b.signature, b.key)).collect::<Vec<_>>()
    };
    assert_eq!(signatures(false), vec![(*b"8BIM", *b"FMsk"), (*b"8BIM", *b"Patt")]);
    assert_eq!(signatures(true), vec![(*b"8B64", *b"FMsk"), (*b"8BIM", *b"Patt")], "a PSB keeps 8B64");
}

/// A PSB writes every global block with an 8-byte length as `8B64`, the way Photoshop does:
/// kept from a PSD source, `lnk2`, `pths` and `cinf` arrive as `8BIM`, and with that signature
/// and the PSB's 8-byte length Photoshop 27.11 refused the whole file (#7937). Blocks with a
/// 4-byte length keep `8BIM`, and a PSD keeps `8BIM` throughout.
#[test]
fn psb_writes_long_length_blocks_as_8b64() {
    let mut doc = document(4, 4);
    doc.metadata.psd_global_blocks = vec![
        (*b"8BIM", *b"cinf", std::sync::Arc::new(vec![0, 0, 0, 16, 0, 0, 0, 0])),
        (*b"8BIM", *b"pths", std::sync::Arc::new(vec![0, 0, 0, 16, 0, 0, 0, 0])),
        (*b"8BIM", *b"Patt", std::sync::Arc::new(Vec::new())),
    ];
    let written = |force_psb| {
        let opts = PsdExportOptions { force_psb, ..PsdExportOptions::default() };
        let bytes = document_to_psd_with(&doc, &opts).unwrap().0.to_bytes().unwrap();
        let file = PsdFile::from_bytes(&bytes).unwrap();
        let blocks = file.global_blocks.iter().map(|b| (b.signature, b.key, b.data.len())).collect::<Vec<_>>();
        (bytes, blocks)
    };
    let (bytes, blocks) = written(true);
    assert_eq!(blocks, vec![(*b"8B64", *b"cinf", 8), (*b"8B64", *b"pths", 8), (*b"8BIM", *b"Patt", 0)]);
    // On disk: the signature, the key, then the 8-byte length.
    let at = bytes.windows(8).position(|w| w == b"8B64cinf").expect("8B64cinf in the file");
    assert_eq!(bytes.get(at + 8..at + 16), Some(&[0u8, 0, 0, 0, 0, 0, 0, 8][..]));
    assert!(!bytes.windows(8).any(|w| w == b"8BIMcinf" || w == b"8BIMpths"));
    let (_, blocks) = written(false);
    assert_eq!(blocks, vec![(*b"8BIM", *b"cinf", 8), (*b"8BIM", *b"pths", 8), (*b"8BIM", *b"Patt", 0)], "a PSD keeps 8BIM");
}

/// A document with every channel it can have keeps them all in a PSD, with or without
/// transparency in the merged image, which takes no channel's room (#29077).
#[test]
fn a_full_document_keeps_every_alpha_channel() {
    for transparent in [false, true] {
        let mut doc = document(4, 4);
        let mut layer = Layer::raster("Layer 1", doc.pixel_format());
        let area = if transparent { photocraft_geom::Rect::new(1, 1, 2, 2) } else { doc.bounds() };
        layer.surface_mut().unwrap().fill_rect(area, &[1.0, 0.0, 0.0, 1.0]);
        doc.layers.push(layer);
        let names: Vec<String> = (1..=photocraft_doc::MAX_CHANNELS - 3).map(|n| format!("Alpha {n}")).collect();
        for (i, name) in names.iter().enumerate() {
            let mut surface = photocraft_raster::Surface::new(PixelFormat::GRAY8);
            surface.write_pixel(i as i32 % 4, 0, &[1.0]);
            doc.channels.push(photocraft_doc::AlphaChannel::new(name.clone(), surface));
        }
        let (file, warnings) = document_to_psd_with(&doc, &PsdExportOptions::default()).unwrap();
        assert_eq!((file.merged_has_alpha(), warnings), (transparent, Vec::new()));
        let back = crate::import("full.psd", &file.to_bytes().unwrap()).unwrap().document;
        assert_eq!(back.channels.iter().map(|c| c.name.clone()).collect::<Vec<_>>(), names, "transparent: {transparent}");
        let last = names.len() - 1;
        assert_eq!(back.channels[last].surface.pixel(last as i32 % 4, 0), vec![1.0], "transparent: {transparent}");
    }
}

/// A layered document with transparency in the merged image and an alpha channel: the name
/// and DisplayInfo resources hold one entry per extra channel, the merged transparency first,
/// as in every file Photoshop opens (one short, Photoshop 27.11 refused the file with "Could
/// not import the clipboard because an unexpected end-of-file was encountered"). The alpha
/// channel keeps its own name and options on the way back.
#[test]
fn alpha_names_count_the_merged_transparency() {
    let mut doc = document(8, 6);
    let mut layer = Layer::raster("Layer 1", doc.pixel_format());
    layer.surface_mut().unwrap().write_pixel(1, 1, &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    let mut a = photocraft_doc::AlphaChannel::new("Alpha 1", photocraft_raster::Surface::new(PixelFormat::GRAY8));
    a.opacity = 0.5;
    doc.channels.push(a);
    let file = document_to_psd(&doc).unwrap();
    let header_extra = usize::from(file.header.channels) - 3;
    let names = |id| file.resources.iter().find(|r| r.id == id).map(|r| r.data.clone()).unwrap();
    let pascal = names(1006);
    let (mut count, mut i) = (0, 0);
    while i < pascal.len() {
        count += 1;
        i += 1 + usize::from(pascal[i]);
    }
    assert_eq!((header_extra, count), (2, 2), "transparency + Alpha 1");
    assert_eq!(names(crate::channel_map::DISPLAY_INFO).len(), 4 + 2 * 13);
    let back = crate::import("a.psd", &file.to_bytes().unwrap()).unwrap().document;
    assert_eq!(back.channels.len(), 1);
    assert_eq!(back.channels[0].name, "Alpha 1");
    assert!((back.channels[0].opacity - 0.5).abs() < 1e-6);
}

/// A writer for `doc` with nothing else set, for testing its channel encoding on its own.
fn writer(doc: &Document) -> Ex<'static> {
    Ex {
        ctl: photocraft_raster::Interrupt::NONE,
        stage: None,
        fmt: doc.pixel_format(),
        dpi: 72.0,
        document: None,
        read_linked_files: false,
        text_styles: Default::default(),
        text_index: Default::default(),
        mask_fmt: PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false),
        cc: 3,
        cmyk: false,
        version: Version::Psd,
        uncompressed: false,
        next_id: 0,
        used_ids: Default::default(),
        layer_ids: Default::default(),
        canvas: doc.bounds(),
        records: Vec::new(),
        warnings: Vec::new(),
        guides: Default::default(),
        comps: None,
        timeline_deleted: false,
        smart: SmartOut::new(doc, 8),
        patterns: Vec::new(),
        pattern_space: photocraft_compose::pattern::PatternSpace::of_pixels(doc),
        background: None,
        index_layer_locks: None,
    }
}

/// #8612: a channel that can't be encoded, even raw, is an error, not a raw plane of the wrong
/// size that this reader rejects (the layer would reopen empty without a word). A zero-sized
/// channel and a channel of the right size still encode.
#[test]
fn a_channel_that_cannot_be_encoded_is_an_error_not_a_wrong_raw_plane() {
    let doc = document(4, 4);
    let ex = writer(&doc);
    assert!(ex.encode(0, &[1, 2, 3], 10, 10).is_err(), "3 bytes are not a 10×10 plane");
    assert!(ex.encode(0, &[7; 16], 4, 4).is_ok());
    assert_eq!(ex.empty_channels().len(), 4, "transparency and three colours, each empty");
}

/// #8612: a layer wider than a PSD layer may be (the reader's 300000 px) is saved without its
/// pixels and says so, instead of a rect the reader refuses. One within the limit keeps them.
#[test]
fn a_layer_past_the_psd_size_limit_is_saved_without_its_pixels() {
    use photocraft_geom::Rect;
    let doc = document(4, 4);
    let ex = writer(&doc);
    let fmt = doc.pixel_format();
    let one = vec![1.0; fmt.channels()];
    let mut wide = Surface::new(fmt);
    wide.write_region(Rect::new(0, 0, 1, 1), &one);
    wide.write_region(Rect::new(300_000, 0, 300_001, 1), &one);
    let (rect, _, warnings) = ex.pixel_channels(&wide, None, "Wide");
    assert_eq!(rect, PsdRect::default());
    assert!(warnings.iter().any(|w| w.contains("\"Wide\"") && w.contains("saved without its pixels")), "{warnings:?}");
    let mut small = Surface::new(fmt);
    small.write_region(Rect::new(0, 0, 2, 1), &[one.clone(), one].concat());
    let (rect, channels, warnings) = ex.pixel_channels(&small, None, "Small");
    assert_eq!((rect.width(), rect.height(), channels.len(), warnings.len()), (2, 1, 4, 0));
    assert!(within_psd_limit(Rect::new(0, 0, 300_000, 300_000)) && !within_psd_limit(Rect::new(0, 0, 1, 300_001)));
}

/// #8612 review: a value PSD stores as a byte survives the extremes. A broken opacity counts as
/// full, since `as u8` turns NaN into 0, which would save the layer invisible, and the limit rect
/// is checked at exactly 300000 px and one past it.
#[test]
fn a_byte_value_and_the_layer_limit_hold_at_their_extremes() {
    use photocraft_geom::Rect;
    assert_eq!((q255(0.0), q255(0.5), q255(1.0)), (0, 128, 255));
    assert_eq!(q255(f32::NAN), 255, "not a number is full, never invisible");
    assert_eq!((q255(f32::INFINITY), q255(f32::NEG_INFINITY)), (255, 0));
    assert_eq!((q255(-1.0), q255(2.0)), (0, 255), "out of range clamps");
    // A layer this wide or tall is still a PSD layer; one pixel more is not.
    assert!(within_psd_limit(Rect::new(0, 0, 300_000, 1)) && within_psd_limit(Rect::new(0, 0, 1, 300_000)));
    assert!(!within_psd_limit(Rect::new(0, 0, 300_001, 1)) && !within_psd_limit(Rect::new(0, 0, 1, 300_001)));
    // The limit is the span, not the coordinates: a layer far from the origin fits too.
    assert!(within_psd_limit(Rect::new(1_000_000, 0, 1_300_000, 1)));
}

/// A mask is held to the PSD size limit: one past 300000 px is an error (the caller saves the
/// layer without the mask). A small mask still writes its channel.
#[test]
fn a_mask_past_the_size_limits_is_an_error() {
    use photocraft_geom::Rect;
    let doc = document(4, 4);
    let ex = writer(&doc);
    let mask = |points: &[(i32, i32)]| {
        let mut m = photocraft_doc::LayerMask::hide_all();
        for &(x, y) in points {
            m.surface.write_region(Rect::new(x, y, x + 1, y + 1), &[1.0]);
        }
        m
    };
    assert!(ex.mask(&mask(&[(0, 0), (300_000, 0)]), None).is_err(), "past 300000 px");
    let (_, channel) = ex.mask(&mask(&[(0, 0), (1, 1)]), None).unwrap();
    assert!(channel.is_some());
}

/// autocraft-bot on #10262: a dense mask past the gather size is written band by band, as a layer
/// is, to the bytes of one written whole. A sparse or edge-only mask (a vignette, a frame) past
/// that size is written the same way, not refused.
#[test]
fn a_dense_mask_past_the_gather_size_is_written_band_by_band() {
    use photocraft_geom::Rect;
    let doc = document(203, 157);
    let ex = writer(&doc);
    let mut m = photocraft_doc::LayerMask::hide_all();
    let r = Rect::new(0, 0, 203, 157);
    let values: Vec<f32> = (0..203 * 157).map(|i| if (i / 40) % 3 == 0 { 0.5 } else { (i % 251) as f32 / 250.0 }).collect();
    m.surface.write_region(r, &values);
    let (_, whole) = ex.mask(&m, None).unwrap();
    let whole = whole.expect("a mask channel");
    for rows in [1usize, 7, 1000] {
        banded::BANDS_DONE.set(0);
        banded::BANDS_FOR_TESTS.set(Some((0, rows * 203 + 3)));
        let banded_mask = ex.mask(&m, None);
        banded::BANDS_FOR_TESTS.set(None);
        let (_, channel) = banded_mask.unwrap_or_else(|e| panic!("{rows} rows a band: {e}"));
        assert!(banded::BANDS_DONE.get() > 0, "{rows} rows a band: written in bands");
        assert_eq!(channel.expect("a mask channel"), whole, "{rows} rows a band: the bytes of one written whole");
    }
}

#[test]
fn an_edge_only_mask_past_the_gather_size_is_written_band_by_band() {
    use photocraft_geom::Rect;
    let doc = document(600, 600);
    let ex = writer(&doc);
    // A frame: a reveal-all mask with only a border painted, so its tiles cover little of the box.
    let mut m = photocraft_doc::LayerMask::reveal_all();
    let (w, b) = (600, 8);
    for r in [Rect::new(0, 0, w, b), Rect::new(0, w - b, w, w), Rect::new(0, b, b, w - b), Rect::new(w - b, b, w, w - b)] {
        let n = (r.width() * r.height()) as usize;
        m.surface.write_region(r, &vec![0.25; n]);
    }
    let (_, whole) = ex.mask(&m, None).unwrap();
    banded::BANDS_DONE.set(0);
    banded::BANDS_FOR_TESTS.set(Some((0, 50 * 600 + 3)));
    let banded_mask = ex.mask(&m, None);
    banded::BANDS_FOR_TESTS.set(None);
    let (_, channel) = banded_mask.expect("a sparse mask is written, not refused");
    assert!(banded::BANDS_DONE.get() > 0, "written in bands");
    assert_eq!(channel, whole, "the bytes of one written whole");
}

/// The layer record of a layer whose user mask is past the limits: the mask is left out (no
/// `-2` channel) with a warning, and the vector mask's density and feather are still written,
/// as the parameters-only mask record.
#[test]
fn a_layer_whose_mask_is_left_out_keeps_its_vector_mask_parameters() {
    use photocraft_geom::Rect;
    let doc = document(4, 4);
    let mut ex = writer(&doc);
    let mut l = Layer::raster("Masked", doc.pixel_format());
    let mut m = photocraft_doc::LayerMask::hide_all();
    m.surface.write_region(Rect::new(0, 0, 1, 1), &[1.0]);
    m.surface.write_region(Rect::new(300_000, 0, 300_001, 1), &[1.0]);
    l.mask = Some(m);
    l.vector_mask = Some(photocraft_doc::VectorMask { path: Default::default(), enabled: true, linked: true, density: 0.5, feather: 3.0 });
    let rec = ex.record(&l, Vec::new(), None);
    assert!(ex.warnings.iter().any(|w| w.contains("\"Masked\"") && w.contains("layer mask could not be encoded")), "{:?}", ex.warnings);
    assert!(rec.channels.iter().all(|c| c.id != -2), "no user mask channel");
    let MaskData::Mask(written) = &rec.mask else { panic!("a parameters-only mask record: {:?}", rec.mask) };
    let p = written.parameters.as_ref().expect("mask parameters");
    assert!(p.vector_density.is_some() && p.vector_feather.is_some(), "{p:?}");
}

/// A linked smart object whose path names a FIFO is not read (#8601): opening a FIFO for
/// reading blocks until a writer appears, and a device such as `/dev/zero` never ends, so the
/// export would hang or run out of memory. The export finishes and writes the layer as pixels,
/// saying why. The export runs on its own thread so that a regression fails here instead of
/// hanging the test run.
#[cfg(unix)]
#[test]
fn a_linked_fifo_is_not_read() {
    let dir = std::env::temp_dir().join(format!("photocraft-linked-fifo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fifo = dir.join("link.png");
    let _ = std::fs::remove_file(&fifo);
    assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success(), "mkfifo failed");
    let mut doc = document(8, 6);
    let smart = photocraft_doc::SmartObject {
        contents_id: SmartContentsId::fresh(),
        source: photocraft_doc::SmartSource::Linked { path: fifo.to_string_lossy().into_owned() },
        source_size: None,
        transform: photocraft_geom::Affine::IDENTITY,
        smart_filters: vec![],
        cache: Some(Surface::new(doc.pixel_format())),
        psd_raw: None,
        filters_enabled: true,
        filter_mask: None,
        filter_mask_deleted: false,
        warp: None,
        stack_mode: None,
        interpolation: Default::default(),
        drawn_interpolation: None,
        perspective: None,
        vector_preview: None,
        pdf_page: None,
        pdf_dpi: None,
        svgz_as_vector: false,
    };
    doc.layers.push(Layer::new("Linked", LayerContent::Smart(smart)));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(document_to_psd_with(&doc, &PsdExportOptions::default()).unwrap().1));
    let warnings = rx.recv_timeout(std::time::Duration::from_secs(30)).expect("the export blocked reading the FIFO");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(warnings.iter().any(|w| w.contains("smart object written as pixels") && w.contains("not a regular file")), "{warnings:?}");
}

/// #5333: with staging on, every large encoded channel and the merged image are parked on the
/// scratch disk as they are encoded, and the file written from that model is the same, byte for
/// byte, as one assembled in memory: as PSD, as PSB, and as a PSD promoted to PSB on the way out.
#[test]
fn staged_channels_write_the_same_file_as_in_memory_ones() {
    let dir = std::env::temp_dir().join(format!("pc-psd-stage-{}", std::process::id()));
    stage::DIR_FOR_TESTS.with(|d| *d.borrow_mut() = Some(dir.clone()));
    let doc = sized_document(true, SampleType::U8);
    let ctl = Interrupt::NONE;
    for (force_psb, limit) in [(false, PSD_MAX_FILE_SIZE), (true, PSD_MAX_FILE_SIZE), (false, SIZED_LIMIT)] {
        let plain = PsdExportOptions { force_psb, ..Default::default() };
        let staged = PsdExportOptions { stage_on_scratch_from: Some(0), ..plain.clone() };
        let (want, _) = document_to_psd_sized(&doc, &plain, 0, &ctl, limit).unwrap();
        let (file, _) = document_to_psd_sized(&doc, &staged, 0, &ctl, limit).unwrap();
        let layer = &file.layers()[0];
        // The opaque alpha packs to a few KB and stays in memory; the noise colour channels go.
        assert!(layer.channels.iter().filter(|c| c.id >= 0).all(|c| c.stored.is_some() && c.data.is_empty()), "every noise channel is staged");
        assert!(layer.channels.iter().filter(|c| c.id == -1).all(|c| c.stored.is_none()), "the short alpha stays in memory");
        assert!(file.image_data.stored.is_some() && file.image_data.data.is_empty(), "the merged image is staged");
        assert_eq!(file.write_as_psb, want.write_as_psb);
        let bytes = want.to_bytes().unwrap();
        assert!(file.to_bytes().unwrap() == bytes, "psb {force_psb}, limit {limit}: staged bytes differ");
        let mut w = std::io::Cursor::new(Vec::new());
        file.write_to(&mut w).unwrap();
        assert!(w.into_inner() == bytes, "psb {force_psb}, limit {limit}: streamed staged bytes differ");
    }
    // Under the threshold, or with no stage asked for, nothing is staged.
    let (file, _) =
        document_to_psd_sized(&doc, &PsdExportOptions { stage_on_scratch_from: Some(u64::MAX), ..Default::default() }, 0, &ctl, PSD_MAX_FILE_SIZE).unwrap();
    assert!(file.layers()[0].channels.iter().all(|c| c.stored.is_none()) && file.image_data.stored.is_none());
    stage::DIR_FOR_TESTS.with(|d| *d.borrow_mut() = None);
    #[cfg(unix)]
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "the stage file has no name on disk");
    let _ = std::fs::remove_dir(&dir);
}

/// Short channels stay in memory, and a stage that cannot be written keeps the data in memory.
#[test]
fn staging_keeps_short_or_unwritable_data_in_memory() {
    let dir = std::env::temp_dir().join(format!("pc-psd-stage-short-{}", std::process::id()));
    stage::DIR_FOR_TESTS.with(|d| *d.borrow_mut() = Some(dir.clone()));
    let stage = stage::Stage::for_document(1, Some(0)).unwrap();
    stage::DIR_FOR_TESTS.with(|d| *d.borrow_mut() = None);
    let short = stage.channel(ChannelData::new(0, Some(Compression::Raw), vec![1; 100]));
    assert!(short.stored.is_none() && short.data.len() == 100);
    let long = stage.channel(ChannelData::new(0, Some(Compression::Raw), vec![2; 1 << 17]));
    assert!(long.stored.is_some() && long.data.is_empty());
    assert_eq!(long.encoded().unwrap().as_ref(), &vec![2u8; 1 << 17][..]);
    assert_eq!(stage.len(), 1 << 17);
    assert!(stage::Stage::for_document(10, Some(11)).is_none(), "under the threshold");
    assert!(stage::Stage::for_document(10, None).is_none(), "not asked for");
    let _ = std::fs::remove_dir(&dir);
}

/// The first layer's channels, decoded.
fn decoded_channels(file: &PsdFile) -> Vec<Vec<u8>> {
    let layer = &file.layers()[0];
    let (w, h) = (layer.rect.width() as usize, layer.rect.height() as usize);
    layer.channels.iter().map(|c| c.decode(w, h, file.header.depth, file.header.version).unwrap()).collect()
}

/// A noisy, translucent layer inset from the canvas: `w`×`h` px in `mode`/`depth`.
fn banding_document(mode: ColorMode, depth: SampleType, w: u32, h: u32) -> Document {
    let mut doc = Document::new("banded", photocraft_geom::Size::new(w, h), mode, depth);
    let mut layer = Layer::raster("Layer 1", doc.pixel_format());
    let rect = photocraft_geom::Rect::new(5, 3, w as i32 - 7, h as i32 - 2);
    let surface = layer.surface_mut().unwrap();
    let ch = surface.channels();
    let mut state = 0x2545_f491_u32;
    let n = rect.width() as usize * rect.height() as usize * ch;
    let data: Vec<f32> = (0..n)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            // Runs as well as noise, so RLE packs both kinds of row.
            let v = if (i / (ch * 40)).is_multiple_of(3) { 0.5 } else { (state >> 20) as f32 / 4095.0 };
            if i % ch == ch - 1 { v.max(0.25) } else { v }
        })
        .collect();
    surface.write_region(rect, &data);
    doc.layers.push(layer);
    doc
}

/// Exports `doc` with layers past `banded` bytes saved in bands of `rows` rows.
fn export_banded(doc: &Document, options: &PsdExportOptions, banded: Option<usize>) -> (PsdFile, Vec<String>) {
    let row_bytes = doc.size.width as usize * doc.pixel_format().bytes_per_pixel();
    banded::BANDS_FOR_TESTS.set(banded.map(|rows| (0, rows * row_bytes + 3)));
    let out = document_to_psd_sized(doc, options, 0, &Interrupt::NONE, PSD_MAX_FILE_SIZE).unwrap();
    banded::BANDS_FOR_TESTS.set(None);
    out
}

/// #5333: a layer saved band by band (here every layer, in bands of a few rows) writes the bytes
/// of one gathered whole (ZIP with prediction, 32-bit, the same pixels); RGB, CMYK and Lab; PSD, PSB and a PSD
/// promoted to PSB; in memory and staged on the scratch disk (then also streamed).
///
/// One test per mode and depth so the test runner can run them in parallel. Each needs its own
/// scratch folder, because `cargo test` runs them as threads of one process.
fn banded_layers_write_the_bytes_of_whole_ones(mode: ColorMode, depth: SampleType) {
    let dir = std::env::temp_dir().join(format!("pc-psd-banded-{mode:?}-{depth:?}-{}", std::process::id()));
    let doc = banding_document(mode, depth, 203, 157);
    for force_psb in [false, true] {
        for staged in [false, true] {
            stage::DIR_FOR_TESTS.with(|d| *d.borrow_mut() = staged.then(|| dir.clone()));
            let options = PsdExportOptions { force_psb, stage_on_scratch_from: staged.then_some(0), ..Default::default() };
            let (want, want_warnings) = export_banded(&doc, &options, None);
            for rows in [1, 7, 1000] {
                let what = format!("{mode:?} {depth:?}, psb {force_psb}, staged {staged}, {rows} rows a band");
                let (file, warnings) = export_banded(&doc, &options, Some(rows));
                assert_eq!(warnings, want_warnings, "{what}");
                let layer = &file.layers()[0];
                assert_eq!(layer.rect, want.layers()[0].rect, "{what}");
                if staged {
                    assert!(layer.channels.iter().all(|c| c.stored.is_some() && c.data.is_empty()), "{what}: banded channels are staged");
                }
                if depth == SampleType::F32 {
                    // One zlib stream fed band by band packs differently from one fed whole
                    // (the encoder sees a different amount of input ahead), so the ZIP
                    // channels are compared decoded, here and as the streamed file reads back.
                    let mut w = std::io::Cursor::new(Vec::new());
                    file.write_to(&mut w).unwrap();
                    let back = PsdFile::from_bytes(&w.into_inner()).unwrap();
                    assert_eq!(decoded_channels(&back), decoded_channels(&want), "{what}: banded ZIP channels differ");
                    assert!(back.image_data.encoded().unwrap() == want.image_data.encoded().unwrap(), "{what}");
                    continue;
                }
                let bytes = want.to_bytes().unwrap();
                assert!(file.to_bytes().unwrap() == bytes, "{what}: banded bytes differ");
                let mut w = std::io::Cursor::new(Vec::new());
                file.write_to(&mut w).unwrap();
                assert!(w.into_inner() == bytes, "{what}: streamed banded bytes differ");
                if !force_psb {
                    let (mut promoted, mut whole) = (file.clone(), want.clone());
                    promoted.promote_to_psb().unwrap();
                    whole.promote_to_psb().unwrap();
                    let mut w = std::io::Cursor::new(Vec::new());
                    promoted.write_to(&mut w).unwrap();
                    assert!(w.into_inner() == whole.to_bytes().unwrap(), "{what}: promoted banded bytes differ");
                }
            }
        }
    }
    stage::DIR_FOR_TESTS.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn banded_layers_write_the_bytes_of_whole_ones_rgb_8() {
    banded_layers_write_the_bytes_of_whole_ones(ColorMode::Rgb, SampleType::U8);
}

#[test]
fn banded_layers_write_the_bytes_of_whole_ones_rgb_16() {
    banded_layers_write_the_bytes_of_whole_ones(ColorMode::Rgb, SampleType::U16);
}

#[test]
fn banded_layers_write_the_bytes_of_whole_ones_rgb_32() {
    banded_layers_write_the_bytes_of_whole_ones(ColorMode::Rgb, SampleType::F32);
}

#[test]
fn banded_layers_write_the_bytes_of_whole_ones_cmyk_8() {
    banded_layers_write_the_bytes_of_whole_ones(ColorMode::Cmyk, SampleType::U8);
}

#[test]
fn banded_layers_write_the_bytes_of_whole_ones_lab_16() {
    banded_layers_write_the_bytes_of_whole_ones(ColorMode::Lab, SampleType::U16);
}

/// #5333: a layer past the gather size is saved with its pixels (it used to be saved empty, with a
/// warning), and they come back on import.
#[test]
fn banded_layers_round_trip() {
    let dir = std::env::temp_dir().join(format!("pc-psd-banded-rt-{}", std::process::id()));
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let doc = banding_document(ColorMode::Rgb, depth, 181, 133);
        for staged in [false, true] {
            stage::DIR_FOR_TESTS.with(|d| *d.borrow_mut() = staged.then(|| dir.clone()));
            let options = PsdExportOptions { stage_on_scratch_from: staged.then_some(0), ..Default::default() };
            let (file, warnings) = export_banded(&doc, &options, Some(5));
            assert!(warnings.is_empty(), "{warnings:?}");
            let mut w = std::io::Cursor::new(Vec::new());
            file.write_to(&mut w).unwrap();
            let back = PsdFile::from_bytes(&w.into_inner()).unwrap();
            let (read, _) = crate::psd_import::psd_to_document(&back);
            let full = photocraft_geom::Rect::new(0, 0, doc.size.width as i32, doc.size.height as i32);
            let want = doc.layers[0].surface().unwrap().read_region(full);
            let got = read.layers[0].surface().unwrap().read_region(full);
            assert!(got == want, "{depth:?}, staged {staged}: pixels differ after the round trip");
        }
    }
    stage::DIR_FOR_TESTS.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #5333: a save cancelled while a layer is saved in bands stops at the next band (it neither
/// finishes the layer nor encodes it again raw) and reports the cancel, so it never reaches its
/// commit point and the target is never written: RLE and ZIP, PSD and PSB, in memory and staged.
#[test]
fn a_cancelled_save_stops_between_the_bands_of_a_layer() {
    let dir = std::env::temp_dir().join(format!("pc-psd-banded-cancel-{}", std::process::id()));
    let this = std::thread::current().id();
    // Cancelled once two bands are done (they are counted on this thread).
    let after_two = || std::thread::current().id() == this && banded::BANDS_DONE.get() >= 2;
    let ctl = Interrupt::cancel_only(&after_two);
    for depth in [SampleType::U8, SampleType::F32] {
        // The inset layer has 33 rows, so cancellation interrupts a multi-band write.
        let doc = banding_document(ColorMode::Rgb, depth, 109, 38);
        let row_bytes = doc.size.width as usize * doc.pixel_format().bytes_per_pixel();
        let bands = |ctl: &Interrupt, run: &dyn Fn(&Interrupt)| {
            banded::BANDS_DONE.set(0);
            banded::BANDS_FOR_TESTS.set(Some((0, row_bytes + 3)));
            run(ctl);
            banded::BANDS_FOR_TESTS.set(None);
            banded::BANDS_DONE.get()
        };
        for force_psb in [false, true] {
            for staged in [false, true] {
                let what = format!("{depth:?}, psb {force_psb}, staged {staged}");
                stage::DIR_FOR_TESTS.with(|d| *d.borrow_mut() = staged.then(|| dir.clone()));
                let options = PsdExportOptions { force_psb, stage_on_scratch_from: staged.then_some(0), ..Default::default() };
                let export = |ctl: &Interrupt| drop(document_to_psd_sized(&doc, &options, 0, ctl, PSD_MAX_FILE_SIZE).unwrap());
                assert_eq!(bands(&Interrupt::NONE, &export), 33, "{what}: one band per row");
                assert_eq!(bands(&ctl, &export), 2, "{what}: stops at the band after the cancel");
            }
        }
        stage::DIR_FOR_TESTS.with(|d| *d.borrow_mut() = None);
        // The save sees the cancel, so it returns before its commit point and writes nothing.
        let name = format!("banded-cancel-{depth:?}.psd");
        let save = |ctl: &Interrupt| {
            let r = crate::encode_with(&doc, &name, &crate::ExportOptions::default(), ctl);
            assert!(matches!(r, Err(crate::IoError::Cancelled)), "{depth:?}: {:?}", r.err());
        };
        assert_eq!(bands(&ctl, &save), 2, "{depth:?}: the save stops at the band after the cancel");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A type layer whose `TySh` can't be rebuilt (here an unrepresentable transform, which the
/// shared writer refuses) is written as pixels: the block imported with it describes the text
/// before the edit, so it must not be saved back in its place.
#[test]
fn a_type_layer_without_a_writable_tysh_drops_its_imported_block() {
    let mut doc = Document::new("t", photocraft_geom::Size::new(8, 6), ColorMode::Rgb, SampleType::U8);
    let mut text = photocraft_doc::TextLayer { text: "edited".into(), ..Default::default() };
    text.transform = photocraft_geom::Affine { m: [1.0, 0.0, 0.0, 1.0, 1.0e300, 0.0] };
    assert!(text.psd_raw.is_none() && photocraft_text::psd::build_tysh(&text, 72.0, None).is_none());
    let mut layer = Layer::new("T", LayerContent::Text(text));
    let stale = photocraft_text::psd::build_tysh(&photocraft_doc::TextLayer { text: "before".into(), ..Default::default() }, 72.0, None).unwrap();
    layer.psd_blocks = vec![(*b"TySh", std::sync::Arc::new(stale))];
    doc.layers.push(layer);
    let (file, warnings) = document_to_psd_with(&doc, &PsdExportOptions::default()).unwrap();
    let written = file.layer_info.as_ref().unwrap().layers.iter().find(|l| l.name == b"T").unwrap();
    assert!(!written.blocks.iter().any(|b| b.key == *b"TySh"), "the stale imported TySh is dropped");
    assert!(warnings.iter().any(|w| w.contains("no TySh data")), "{warnings:?}");
}

/// `embed_icc: false` leaves the ICC profile resource out of the file (the document keeps it);
/// on (the default), the file carries it.
#[test]
fn embed_icc_off_writes_no_profile_resource() {
    let mut doc = Document::new("icc", photocraft_geom::Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::raster("Layer 1", doc.pixel_format()));
    doc.icc_profile = Some(std::sync::Arc::new(craft_cms::Builtin::Srgb.profile().to_bytes().to_vec()));
    let has = |opts: &PsdExportOptions| document_to_psd_with(&doc, opts).unwrap().0.resources.iter().any(|r| r.id == ids::ICC_PROFILE);
    assert!(has(&PsdExportOptions::default()));
    assert!(!has(&PsdExportOptions { embed_icc: false, ..Default::default() }));
    assert!(doc.icc_profile.is_some());
}

/// An Indexed Color document is written over its colour table (`palette_map`): `embed_icc: false`
/// leaves its RGB profile out there too, as PSD and as PSB (CodeRabbit on #16653).
#[test]
fn embed_icc_off_writes_no_profile_resource_for_an_indexed_document() {
    let white = photocraft_color::Color::rgba(1.0, 1.0, 1.0, 1.0);
    let mut doc = Document::with_background("indexed", photocraft_geom::Size::new(4, 4), ColorMode::Rgb, SampleType::U8, white);
    doc.mode = ColorMode::Indexed;
    doc.color_table = Some(photocraft_doc::ColorTable { colors: vec![[255, 255, 255], [0, 0, 0]], transparent: None });
    doc.icc_profile = Some(std::sync::Arc::new(craft_cms::Builtin::Srgb.profile().to_bytes().to_vec()));
    for force_psb in [false, true] {
        let written = |embed_icc| document_to_psd_with(&doc, &PsdExportOptions { embed_icc, force_psb, ..Default::default() }).unwrap().0;
        let on = written(true);
        assert_eq!(on.header.color_mode, PsdMode::Indexed, "psb {force_psb}");
        assert!(on.resources.iter().any(|r| r.id == ids::ICC_PROFILE), "psb {force_psb}: on");
        let off = written(false);
        assert_eq!((off.header.color_mode, off.header.version == Version::Psb), (PsdMode::Indexed, force_psb));
        assert!(!off.resources.iter().any(|r| r.id == ids::ICC_PROFILE), "psb {force_psb}: off");
    }
}

/// Copies of a smart object share their contents: the scan for video layers reads each once, however many copies hold it.
#[test]
fn the_scan_for_video_in_smart_objects_reads_shared_contents_once() {
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let mut doc = Document::new("contents", photocraft_geom::Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    doc.layers = vec![photocraft_doc::Layer::raster("a", fmt)].into();
    for _ in 0..4 {
        let bytes = std::sync::Arc::new(photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap());
        let copy = |_| {
            let source = photocraft_doc::SmartSource::Embedded { file_name: "contents.pcraft".into(), bytes: bytes.clone() };
            photocraft_doc::Layer::new("smart", LayerContent::Smart(photocraft_doc::SmartObject::new(source, photocraft_geom::Affine::IDENTITY, None)))
        };
        doc.layers = (0..6).map(copy).collect::<Vec<_>>().into();
    }
    let mut scan = super::document::VideoScan::new(&Interrupt::NONE);
    assert!(!scan.inside(&doc, 0));
    assert_eq!(scan.seen.len(), 4, "one read per level, not one per copy");

    let cancelled = || true;
    let ctl = Interrupt::cancel_only(&cancelled);
    let mut scan = super::document::VideoScan::new(&ctl);
    assert!(!scan.inside(&doc, 0) && scan.seen.is_empty(), "a cancelled export reads nothing");
}

/// #26779: PSD export of a smart object placed from one page of a multi-page PDF with smart
/// filters honors `pdf_page` in both `SoLd` source geometry and `FEid` unfiltered pixels.
#[test]
fn filtered_multipage_pdf_smart_object_exports_only_its_placed_page() {
    let make_pdf = |pages: &[(u32, u32, &str)]| -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        let mut object = |out: &mut Vec<u8>, n: usize, body: String| {
            offsets.push((n, out.len()));
            out.extend_from_slice(format!("{n} 0 obj\n{body}\nendobj\n").as_bytes());
        };
        let n = pages.len();
        object(&mut out, 1, "<< /Type /Catalog /Pages 2 0 R >>".into());
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i)).collect();
        object(&mut out, 2, format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")));
        for (i, (w, h, _)) in pages.iter().enumerate() {
            object(&mut out, 3 + i, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << >> /Contents {} 0 R >>", 3 + n + i));
        }
        for (i, (w, h, rgb)) in pages.iter().enumerate() {
            let paint = format!("{rgb} rg 0 0 {w} {h} re f");
            object(&mut out, 3 + n + i, format!("<< /Length {} >>\nstream\n{paint}\nendstream", paint.len()));
        }
        offsets.sort();
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
        for (_, at) in &offsets {
            out.extend_from_slice(format!("{at:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
        out
    };
    let pdf = make_pdf(&[(100, 40, "1 0 0"), (40, 40, "0 0 1")]);
    let mut doc = Document::new("deck", photocraft_geom::Size::new(600, 600), ColorMode::Rgb, SampleType::U8);
    let fmt = doc.pixel_format();
    let mut cache = Surface::new(fmt);
    cache.fill_rect(photocraft_geom::Rect::new(0, 0, 167, 167), &[0.0, 0.0, 1.0, 1.0]);
    let mut sm = photocraft_doc::SmartObject::new(
        photocraft_doc::SmartSource::Embedded { file_name: "deck.pdf".into(), bytes: std::sync::Arc::new(pdf) },
        photocraft_geom::Affine::IDENTITY,
        Some(cache),
    );
    sm.pdf_page = Some(2);
    sm.smart_filters.push(photocraft_doc::SmartFilter {
        command: "filter.blur.gaussian".into(),
        params: serde_json::json!({"radius": 1.0}),
        blend: photocraft_color::BlendMode::Normal,
        opacity: 1.0,
        visible: true,
    });
    doc.layers = vec![photocraft_doc::Layer::new("Page 2", LayerContent::Smart(sm))].into();

    let (psd, _) = document_to_psd_with(&doc, &PsdExportOptions::default()).unwrap();
    let layer = psd.layers().iter().find(|l| l.name == b"Page 2").expect("exported smart layer");
    let sold = layer.blocks.iter().find(|b| &b.key == b"SoLd").expect("SoLd block");
    let parsed = crate::smart_map::parse_sold(&sold.data).expect("valid SoLd");
    let (w, h) = crate::smart_map::stored_size(&parsed.descriptor).expect("stored size");
    assert!((w / h - 1.0).abs() < 0.05, "SoLd size should be square page 2, got {w}x{h}");

    let feid = psd.global_blocks.iter().find(|b| &b.key == b"FEid").expect("FEid global block");
    let effects = craft_psd::filter_effects::FilterEffects::parse(&feid.data).expect("valid FEid");
    let item = effects.items.iter().find(|i| i.id == parsed.placed).expect("FEid item for placed layer");
    let unfiltered = crate::smart_map::unfiltered_from_item(item, fmt).expect("unfiltered pixels");
    let bounds = unfiltered.covered_bounds();
    let aspect = f64::from(bounds.width()) / f64::from(bounds.height());
    assert!((aspect - 1.0).abs() < 0.05, "FEid unfiltered covered bounds should be square page 2, got {bounds:?}");
    let px = unfiltered.pixel((bounds.x0 + bounds.x1) / 2, (bounds.y0 + bounds.y1) / 2);
    assert!(px[2] > 0.8 && px[0] < 0.2 && px[3] > 0.8, "FEid unfiltered pixel should be blue page 2, got {px:?}");
    let beyond = unfiltered.pixel(bounds.x1 + 20, (bounds.y0 + bounds.y1) / 2);
    assert!(beyond[3] < 0.1, "area past page 2 should be transparent (not page 1 + page 2 side by side), got {beyond:?}");
}

/// #26779: PSD export writes `PgNm` / `totalPages` and `Rslt` for placed PDF pages and PSD import
/// restores `pdf_page` & `pdf_dpi`, distinguishing selected page 1 (`PgNm=1, totalPages=2`) from
/// a whole-file placement (`PgNm=1, totalPages=1`).
#[test]
fn multipage_pdf_page_selection_persists_across_psd_roundtrip() {
    let make_pdf = |pages: &[(u32, u32)]| -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        let mut object = |out: &mut Vec<u8>, n: usize, body: String| {
            offsets.push((n, out.len()));
            out.extend_from_slice(format!("{n} 0 obj\n{body}\nendobj\n").as_bytes());
        };
        object(&mut out, 1, "<< /Type /Catalog /Pages 2 0 R >>".into());
        let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 3 + i)).collect();
        object(&mut out, 2, format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()));
        for (i, (w, h)) in pages.iter().enumerate() {
            object(&mut out, 3 + i, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << >> >>"));
        }
        offsets.sort();
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
        for (_, at) in &offsets {
            out.extend_from_slice(format!("{at:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
        out
    };
    let pdf = std::sync::Arc::new(make_pdf(&[(100, 40), (72, 72)]));
    let mut doc = Document::new("deck", photocraft_geom::Size::new(400, 400), ColorMode::Rgb, SampleType::U8);
    let fmt = doc.pixel_format();
    let make_layer = |name: &str, page: Option<u32>, dpi: Option<f32>| {
        let mut cache = Surface::new(fmt);
        cache.fill_rect(photocraft_geom::Rect::new(0, 0, 40, 40), &[0.2, 0.4, 0.8, 1.0]);
        let mut sm = photocraft_doc::SmartObject::new(
            photocraft_doc::SmartSource::Embedded { file_name: "deck.pdf".into(), bytes: pdf.clone() },
            photocraft_geom::Affine::IDENTITY,
            Some(cache),
        );
        sm.pdf_page = page;
        sm.pdf_dpi = dpi;
        photocraft_doc::Layer::new(name, LayerContent::Smart(sm))
    };
    doc.layers =
        vec![make_layer("Page 2 at 72", Some(2), Some(72.0)), make_layer("Page 1 selected", Some(1), Some(72.0)), make_layer("Whole PDF", None, None)].into();

    let (psd, _) = document_to_psd_with(&doc, &PsdExportOptions::default()).unwrap();
    let bytes = psd.to_bytes().unwrap();
    let reopened = crate::import_with_options("deck.psd", &bytes, &crate::ImportOptions::default()).unwrap().document;
    let find = |name: &str| {
        reopened
            .walk()
            .into_iter()
            .find_map(|(_, _, l)| match &l.content {
                LayerContent::Smart(sm) if l.name == name => Some(sm.clone()),
                _ => None,
            })
            .expect(name)
    };
    let p2 = find("Page 2 at 72");
    assert_eq!(p2.pdf_page, Some(2));
    assert_eq!(p2.pdf_dpi, Some(72.0));
    let p1 = find("Page 1 selected");
    assert_eq!(p1.pdf_page, Some(1), "selected page 1 of a 2-page PDF is preserved");
    assert_eq!(p1.pdf_dpi, Some(72.0));
    let whole = find("Whole PDF");
    assert_eq!(whole.pdf_page, None, "whole-file placement stays None");
    assert_eq!(whole.pdf_dpi, None);
}
