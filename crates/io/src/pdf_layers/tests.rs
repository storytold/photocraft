use super::*;
use crate::{ImportOptions, pdf_import::PdfOpenOptions};
use craft_psd::tiff::ByteOrder;
use photocraft_color::{ColorMode as DocColorMode, SampleType};
use photocraft_doc::{Document, Layer, PdfImportMode};
use photocraft_geom::{Rect, Size};

/// Serializes fixture objects with a cross-reference table and object 1 as the document catalog.
fn pdf(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        bytes.extend_from_slice(object);
        bytes.extend_from_slice(b"\nendobj\n");
    }
    let xref = bytes.len();
    bytes.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for offset in offsets {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    bytes
}

/// Wraps raw fixture bytes in a length-delimited stream with the supplied dictionary attributes.
fn stream(data: &[u8], attributes: &str) -> Vec<u8> {
    let mut bytes = format!("<< /Length {} {attributes} >>\nstream\n", data.len()).into_bytes();
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(b"\nendstream");
    bytes
}

/// Builds a Photoshop-preserved PDF with supplied layer blocks, composite depth, and optional ICC profile.
fn preserved(blocks: &[u8], depth: u16, profile: Option<&[u8]>, resources: &str, filter: &str) -> Vec<u8> {
    let color = if profile.is_some() { "[/ICCBased 7 0 R]" } else { "/DeviceRGB" };
    preserved_with_color(blocks, depth, color, profile, resources, filter)
}

/// Supplies the composite colour-space declaration independently of the layer bytes.
fn preserved_with_color(blocks: &[u8], depth: u16, color: &str, profile: Option<&[u8]>, resources: &str, filter: &str) -> Vec<u8> {
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 3 2] /Resources << >> /PieceInfo << /AdobePhotoshop << /Private 4 0 R >> >> >>".to_vec(),
        format!("<< /StandardImageFileData 5 0 R /CompositeImage 6 0 R {resources} >>").into_bytes(),
        stream(blocks, filter),
        stream(&[], &format!("/Type /XObject /Subtype /Image /Width 3 /Height 2 /BitsPerComponent {depth} /ColorSpace {color}")),
    ];
    if let Some(profile) = profile {
        objects.push(stream(profile, "/N 3"));
    }
    pdf(&objects)
}

/// Combines generated preserved and ordinary pages without decoding or importing their appearance.
/// Every page is three by two points; `None` paints green, while preserved pages paint nothing.
#[cfg(not(target_arch = "wasm32"))]
fn multipage(pages: &[Option<&[u8]>]) -> Vec<u8> {
    multipage_with_depth(pages, 8)
}

/// Changes the private composite depth without changing the generated page tree.
#[cfg(not(target_arch = "wasm32"))]
fn multipage_with_depth(pages: &[Option<&[u8]>], depth: u16) -> Vec<u8> {
    let kids = (0..pages.len()).map(|index| format!("{} 0 R", 3 + index * 5)).collect::<Vec<_>>().join(" ");
    let mut objects = vec![b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(), format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()).into_bytes()];
    for (index, blocks) in pages.iter().enumerate() {
        let id = 3 + index * 5;
        let metadata = if blocks.is_some() { format!("/PieceInfo << /AdobePhotoshop << /Private {} 0 R >> >>", id + 1) } else { String::new() };
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 3 2] /Resources << >> /Contents {} 0 R {metadata} >>", id + 4).into_bytes());
        objects.push(format!("<< /StandardImageFileData {} 0 R /CompositeImage {} 0 R >>", id + 2, id + 3).into_bytes());
        objects.push(stream(blocks.unwrap_or(&[]), ""));
        objects.push(stream(&[], &format!("/Type /XObject /Subtype /Image /Width 3 /Height 2 /BitsPerComponent {depth} /ColorSpace /DeviceRGB")));
        objects.push(stream(if blocks.is_some() { b"" } else { b"0 1 0 rg 0 0 3 2 re f" }, ""));
    }
    pdf(&objects)
}

/// Opens artboards without the dialog's single-page projection.
#[cfg(not(target_arch = "wasm32"))]
fn artboard_options(range: Option<(u32, u32)>) -> ImportOptions {
    ImportOptions { pdf_pages: range, pdf_dpi: 72.0, ..Default::default() }
}

/// Checks editable page content in document coordinates, not merely the number of page groups.
#[cfg(not(target_arch = "wasm32"))]
fn authored_artboard(document: &Document, index: usize, page: usize, x: i32, expected: &[u8]) {
    let layer = &document.layers[index];
    assert_eq!(layer.name, format!("Page {page}"));
    let photocraft_doc::LayerContent::Group(group) = &layer.content else { panic!("page must be an artboard") };
    assert_eq!(group.artboard.as_ref().unwrap().rect, Rect::new(x, 0, x + 3, 2));
    assert_eq!(group.children[0].name, "Authored layer");
    assert_eq!(group.children[0].surface().unwrap().to_interleaved(Rect::new(x, 0, x + 3, 2)), expected);
}

/// Creates a one-point green page without Photoshop preservation metadata.
fn ordinary() -> Vec<u8> {
    ordinary_with_page_metadata("")
}

/// Creates a green page with caller-supplied page metadata for preservation discovery tests.
fn ordinary_with_page_metadata(metadata: &str) -> Vec<u8> {
    pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 1 1] /Resources << >> /Contents 4 0 R {metadata} >>").into_bytes(),
        stream(b"0 1 0 rg 0 0 1 1 re f", ""),
    ])
}

/// Selects a PDF layer policy at one pixel per point, leaving other import settings at their defaults.
fn options(mode: PdfImportMode) -> ImportOptions {
    ImportOptions { pdf: Some(PdfOpenOptions { layer_mode: mode, resolution: 72.0, ..Default::default() }), ..Default::default() }
}

/// Creates a three-by-two RGB document with one named, partially transparent layer at the requested depth.
fn source(depth: SampleType) -> Document {
    source_in_mode(DocColorMode::Rgb, depth)
}

/// Builds the same authored pixels in a three-channel document of the given colour mode.
fn source_in_mode(mode: DocColorMode, depth: SampleType) -> Document {
    let mut document = Document::new("source", Size::new(3, 2), mode, depth);
    document.layers.push(Layer::raster("Authored layer", document.pixel_format()));
    document.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 3, 2), &[0.125, 0.5, 0.875, 0.5]);
    document
}

/// Encodes a document as big-endian Photoshop image-source blocks without the outer signature.
fn blocks(document: &Document) -> Vec<u8> {
    let psd = crate::document_to_psd(document).unwrap();
    let (source, _) = ImageSourceData::from_psd(&psd).to_bytes(ByteOrder::Big).unwrap();
    source[SIGNATURE.len()..].to_vec()
}

/// Restores authored layer names, pixels, and sample depth without flattening in both preservation modes.
#[test]
fn preserved_layers_keep_pixels_and_depth_in_auto_and_layers_modes() {
    for (sample, bits) in [(SampleType::U8, 8), (SampleType::U16, 16), (SampleType::F32, 32)] {
        let original = source(sample);
        let expected = original.layers[0].surface().unwrap().to_interleaved(Rect::new(0, 0, 3, 2));
        let bytes = preserved(&blocks(&original), bits, None, "", "");
        let plain = crate::import("layers.pdf", &bytes).unwrap();
        assert_eq!(plain.document.depth, sample);
        assert_eq!(plain.document.layers[0].name, "Authored layer");
        assert_eq!(plain.document.layers[0].surface().unwrap().to_interleaved(Rect::new(0, 0, 3, 2)), expected);
        assert!(plain.source_read_only);
        for mode in [PdfImportMode::Auto, PdfImportMode::Layers] {
            let imported = crate::import_with_options("layers.pdf", &bytes, &options(mode)).unwrap();
            assert!(imported.source_read_only);
            assert!(!imported.preview_only);
            assert_eq!(imported.document.depth, sample);
            assert_eq!(imported.document.size, Size::new(3, 2));
            assert_eq!(imported.document.layers[0].name, "Authored layer");
            assert_eq!(imported.document.layers[0].surface().unwrap().to_interleaved(Rect::new(0, 0, 3, 2)), expected);
        }
    }
}

/// Recovering the first page must not return early or flatten subsequent preserved pages.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_recover_first_and_later_preservation_with_rendered_pages_between() {
    let original = source(SampleType::U8);
    let expected = original.layers[0].surface().unwrap().to_interleaved(original.bounds());
    let tagged = blocks(&original);
    let bytes = multipage(&[Some(&tagged), None, Some(&tagged)]);
    for opts in [ImportOptions::default(), artboard_options(None)] {
        let imported = crate::import_with_options("pages.pdf", &bytes, &opts).unwrap();
        assert!(imported.source_read_only);
        assert!(!imported.preview_only);
        assert_eq!(imported.document.size, Size::new(169, 2));
        authored_artboard(&imported.document, 0, 1, 0, &expected);
        authored_artboard(&imported.document, 2, 3, 166, &expected);
        let rendered = &imported.document.layers[1].children().unwrap()[0];
        assert_eq!(rendered.surface().unwrap().pixel(83, 0), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(rendered.surface().unwrap().pixel(0, 0), [0.0; 4]);
    }
}

/// Later preservation is inspected even when the first page is ordinary.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_recover_later_preserved_layers_without_rasterizing_them() {
    let original = source(SampleType::U8);
    let expected = original.layers[0].surface().unwrap().to_interleaved(original.bounds());
    let tagged = blocks(&original);
    let bytes = multipage(&[None, Some(&tagged)]);
    let imported = crate::import_with_options("later.pdf", &bytes, &artboard_options(None)).unwrap();
    assert_eq!(imported.document.size, Size::new(86, 2));
    authored_artboard(&imported.document, 1, 2, 83, &expected);
    assert_eq!(imported.document.layers[1].children().unwrap()[0].surface().unwrap().pixel(0, 0), [0.0; 4]);
}

/// Higher-depth private layers keep their encoded samples even when ordinary pages precede them.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_preserve_native_sample_depth_in_mixed_imports() {
    for (sample, depth) in [(SampleType::U16, 16), (SampleType::F32, 32)] {
        let original = source(sample);
        let expected = original.layers[0].surface().unwrap().to_interleaved(original.bounds());
        let tagged = blocks(&original);
        let bytes = multipage_with_depth(&[None, Some(&tagged)], depth);
        let imported = crate::import_with_options("depth.pdf", &bytes, &artboard_options(None)).unwrap();
        assert_eq!(imported.document.depth, sample);
        authored_artboard(&imported.document, 1, 2, 83, &expected);
        assert_eq!(imported.document.layers[0].children().unwrap()[0].surface().unwrap().format().sample, sample);
    }
}

/// Corruption in any selected page is terminal, independent of earlier preservation or rendering.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_reject_corrupt_later_preservation() {
    let tagged = blocks(&source(SampleType::U8));
    let corrupt = b"8BIMLayr\0\0\0\x10";
    for first in [None, Some(tagged.as_slice())] {
        let bytes = multipage(&[first, Some(corrupt)]);
        assert!(
            matches!(crate::import_with_options("corrupt-later.pdf", &bytes, &artboard_options(None)), Err(IoError::Pdf(message)) if message.contains("corrupt or unsupported"))
        );
    }
}

/// Ranges recover all selected pages and ignore corruption outside the range; one page stays native.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_preservation_honors_ranges_and_single_page_selection() {
    let original = source(SampleType::U8);
    let expected = original.layers[0].surface().unwrap().to_interleaved(original.bounds());
    let tagged = blocks(&original);
    let corrupt = b"8BIMLayr\0\0\0\x10";
    let bytes = multipage(&[Some(corrupt), Some(&tagged), Some(&tagged), Some(corrupt)]);
    let imported = crate::import_with_options("range.pdf", &bytes, &artboard_options(Some((2, 3)))).unwrap();
    assert_eq!(imported.document.size, Size::new(86, 2));
    authored_artboard(&imported.document, 0, 2, 0, &expected);
    authored_artboard(&imported.document, 1, 3, 83, &expected);
    assert!(imported.warnings.iter().any(|warning| warning.contains("imported pages 2-3")));
    let single = crate::import_with_options("range.pdf", &bytes, &artboard_options(Some((3, 3)))).unwrap();
    assert_eq!(single.document.layers[0].name, "Authored layer");
    assert_eq!(single.document.size, original.size);
    assert!(single.warnings.iter().any(|warning| warning.contains("imported pages 3-3")));
    assert!(matches!(crate::import_with_options("range.pdf", &bytes, &artboard_options(Some((3, 0)))), Err(IoError::Pdf(_))));
}

/// The existing sixteen-page cap applies before preservation decoding, including ranged imports.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_preservation_respects_the_page_cap_before_decoding() {
    let original = source(SampleType::U8);
    let expected = original.layers[0].surface().unwrap().to_interleaved(original.bounds());
    let tagged = blocks(&original);
    let mut pages = vec![Some(tagged.as_slice()); 16];
    pages.push(Some(b"8BIMLayr\0\0\0\x10"));
    let bytes = multipage(&pages);
    let imported = crate::import_with_options("capped.pdf", &bytes, &artboard_options(Some((1, 0)))).unwrap();
    authored_artboard(&imported.document, 15, 16, 15 * 83, &expected);
    assert_eq!(imported.document.size, Size::new(16 * 3 + 15 * 80, 2));
    assert!(imported.warnings.iter().any(|warning| warning.contains("imported pages 1-16 (the page limit is 16)")));
}

/// Translation keeps masks and vector geometry editable, including after a PSD round trip.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_translate_preserved_masks_shapes_and_text() {
    use photocraft_doc::{LayerContent, LayerMask, ShapeLayer, TextLayer};
    use photocraft_geom::Affine;

    let mut original = source(SampleType::U8);
    let mut mask = LayerMask::hide_all();
    mask.surface.fill_rect(Rect::new(1, 0, 3, 2), &[1.0]);
    original.layers[0].mask = Some(mask);
    original.layers.push(Layer::new(
        "Editable shape",
        LayerContent::Shape(ShapeLayer {
            path: photocraft_vector::shapes::rect(1.0, 0.0, 2.0, 1.0),
            fill: Some(photocraft_doc::Fill::Solid(photocraft_color::Color::rgb(1.0, 0.0, 0.0))),
            ..Default::default()
        }),
    ));
    original.layers.push(Layer::new(
        "Editable text",
        LayerContent::Text(TextLayer { text: "A".into(), size_pt: 1.0, transform: Affine::translate(1.0, 1.0), ..Default::default() }),
    ));
    let tagged = blocks(&original);
    let bytes = multipage(&[None, Some(&tagged)]);
    let imported = crate::import_with_options("geometry.pdf", &bytes, &artboard_options(None)).unwrap();
    let children = imported.document.layers[1].children().unwrap();
    assert_eq!(children[0].mask.as_ref().unwrap().surface.pixel(84, 0)[0], 1.0);
    assert_eq!(children[0].mask.as_ref().unwrap().surface.pixel(1, 0)[0], 0.0);
    let LayerContent::Shape(shape) = &children[1].content else { panic!("shape must stay editable") };
    let (x0, y0, x1, y1) = shape.path.control_bounds().unwrap();
    assert!((x0 - 84.0).abs() < 1e-5 && y0.abs() < 1e-5 && (x1 - 86.0).abs() < 1e-5 && (y1 - 1.0).abs() < 1e-5);
    let LayerContent::Text(text) = &children[2].content else { panic!("text must stay editable") };
    assert_eq!(text.transform.m[4], 84.0);
    let exported = crate::document_to_psd(&imported.document).unwrap();
    let (round_trip, _, _, _) = crate::psd_import::psd_to_document_owned(exported, &Interrupt::NONE, None, true).unwrap();
    let text = round_trip.layers[1]
        .children()
        .unwrap()
        .iter()
        .find_map(|layer| match &layer.content {
            LayerContent::Text(text) => Some(text),
            _ => None,
        })
        .unwrap();
    assert_eq!(text.transform.m[4], 84.0, "the preserved TySh must move with the editable text");
}

/// Pattern resources from every page are retained rather than accidentally using the first page's.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_keep_each_pages_pattern_resources() {
    use photocraft_doc::{Fill, LayerContent, Pattern};
    use photocraft_raster::Surface;

    let mut pages = Vec::new();
    for (name, color) in [("red", [1.0, 0.0, 0.0, 1.0]), ("blue", [0.0, 0.0, 1.0, 1.0])] {
        let mut document = source(SampleType::U8);
        let mut surface = Surface::new(document.pixel_format());
        surface.fill_rect(Rect::new(0, 0, 1, 1), &color);
        let pattern = Pattern::new(name, surface, 1, 1);
        document.layers.push(Layer::new(
            "Editable pattern",
            LayerContent::Fill(Fill::Pattern { name: pattern.name.clone(), id: pattern.id.clone(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) }),
        ));
        document.patterns.push(pattern);
        pages.push(blocks(&document));
    }
    let bytes = multipage(&[Some(&pages[0]), Some(&pages[1])]);
    let imported = crate::import_with_options("patterns.pdf", &bytes, &artboard_options(None)).unwrap();
    let image = photocraft_compose::flatten(&imported.document);
    assert_eq!(image.px[0], [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(image.px[83], [0.0, 0.0, 1.0, 1.0]);
    assert!(matches!(imported.document.layers[1].children().unwrap()[1].content, LayerContent::Fill(Fill::Pattern { .. })));
}

/// An editable native source whose pixels differ from the placed object's cached preview.
#[cfg(not(target_arch = "wasm32"))]
fn artboard_linked_file(uuid: &str, grey: f32) -> crate::linked::LinkedFile {
    let mut contents = source(SampleType::U8);
    contents.layers[0].name = format!("Editable {uuid}");
    let bounds = contents.bounds();
    contents.layers[0].surface_mut().unwrap().fill_rect(bounds, &[grey, grey, grey, 1.0]);
    crate::linked::LinkedFile {
        uuid: uuid.into(),
        file_name: format!("{uuid}.pcraft"),
        bytes: photocraft_format::save_to_bytes(&contents, &Default::default()).unwrap(),
    }
}

/// Keep metadata beyond the embedded payload, not just the decoded filename and file bytes.
#[cfg(not(target_arch = "wasm32"))]
fn artboard_linked_record(file: &crate::linked::LinkedFile) -> Vec<u8> {
    let mut record = crate::linked::encode_linked_file(file);
    let length = u64::from_be_bytes(record[..8].try_into().unwrap()) as usize;
    record[8 + length - 1] = 1; // Version 7 asset-locked flag.
    record
}

/// Both PSD and big-endian ImageSourceData must retain the linked records before testing merge.
#[cfg(not(target_arch = "wasm32"))]
fn artboard_linked_page(key: [u8; 4], files: &[&crate::linked::LinkedFile]) -> Vec<u8> {
    use photocraft_doc::{LayerContent, SmartObject, SmartSource};
    use photocraft_geom::Affine;
    use std::sync::Arc;

    let mut document = source(SampleType::U8);
    let records: Vec<_> = files.iter().flat_map(|file| artboard_linked_record(file)).collect();
    document.metadata.psd_global_blocks.push((*b"8BIM", key, Arc::new(records.clone())));
    for file in files {
        let smart = SmartObject::new(SmartSource::Linked { path: file.uuid.clone() }, Affine::IDENTITY, document.layers[0].surface().cloned());
        document.layers.push(Layer::new(format!("Placed {}", file.uuid), LayerContent::Smart(smart)));
    }
    let psd = crate::document_to_psd(&document).unwrap();
    let psd = craft_psd::PsdFile::from_bytes(&psd.to_bytes().unwrap()).unwrap();
    assert_eq!(psd.global_blocks.iter().find(|block| block.key == key).unwrap().data, records, "PSD must keep the source records intact");
    let (encoded, warnings) = ImageSourceData::from_psd(&psd).to_bytes(ByteOrder::Big).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let (decoded, warnings) = ImageSourceData::from_bytes(&encoded).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(decoded.global_blocks.iter().find(|block| block.key == key).unwrap().data, records, "ImageSourceData must keep the source records intact");
    encoded[SIGNATURE.len()..].to_vec()
}

/// Every placed UUID must resolve to editable source bytes, rather than merely keeping its preview.
#[cfg(not(target_arch = "wasm32"))]
fn assert_artboard_linked_sources(document: &Document, pages: &[&[&crate::linked::LinkedFile]]) {
    use photocraft_doc::{LayerContent, SmartSource};

    for (index, files) in pages.iter().enumerate() {
        let children = document.layers[index].children().unwrap();
        for file in *files {
            let smart = children
                .iter()
                .find_map(|layer| match &layer.content {
                    LayerContent::Smart(smart) if matches!(&smart.source, SmartSource::Linked { path } if *path == file.uuid) => Some(smart),
                    _ => None,
                })
                .unwrap();
            let (name, bytes) = crate::linked::embedded_payload(&document.metadata, &file.uuid).expect("placed UUID must retain its source");
            assert_eq!(name, file.file_name);
            assert_eq!(bytes, file.bytes);
            let contents = crate::import_smart_object_source(&name, bytes, 0).unwrap().document;
            assert_eq!(contents.layers[0].name, format!("Editable {}", file.uuid));
            assert_ne!(contents.layers[0].surface().unwrap().pixel(0, 0), smart.cache.as_ref().unwrap().pixel(index as i32 * 83, 0));
            let records: Vec<_> = document
                .metadata
                .psd_global_blocks
                .iter()
                .filter(|(_, key, _)| craft_psd::smart::is_linked_layer_key(key))
                .flat_map(|(_, _, data)| craft_psd::smart::iter_linked_records(data))
                .filter(|record| record.uuid == Some(file.uuid.as_bytes()))
                .collect();
            assert_eq!(records.len(), 1, "shared UUIDs must not duplicate records");
            assert_eq!(records[0].raw, artboard_linked_record(file), "the entire source record must survive");
        }
    }
}

/// Distinct and shared sources survive multi-page recovery and a native save, under every embedded key.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_keep_each_pages_linked_smart_object_contents() {
    let red = artboard_linked_file("red-source", 0.25);
    let shared = artboard_linked_file("shared-source", 0.5);
    let blue = artboard_linked_file("blue-source", 0.75);
    let first = [&red, &shared];
    let second = [&shared, &blue];
    for (first_key, second_key) in [(*b"lnk2", *b"lnk2"), (*b"lnk3", *b"lnk3"), (*b"lnkD", *b"lnkD"), (*b"lnk2", *b"lnkD")] {
        let first_page = artboard_linked_page(first_key, &first);
        let second_page = artboard_linked_page(second_key, &second);
        let bytes = multipage(&[Some(&first_page), Some(&second_page), Some(&first_page)]);
        let imported = crate::import_with_options("smart-pages.pdf", &bytes, &artboard_options(None)).unwrap();
        assert_artboard_linked_sources(&imported.document, &[&first, &second, &first]);
        let saved = crate::export(&imported.document, "smart-pages.pcraft", &crate::ExportOptions::default()).unwrap();
        let reopened = crate::import("smart-pages.pcraft", &saved.bytes).unwrap();
        assert_artboard_linked_sources(&reopened.document, &[&first, &second, &first]);
    }
}

/// Unused records cannot create false conflicts; repeated records inside one page are deduplicated too.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_merge_only_referenced_linked_records_without_duplicates() {
    let first = artboard_linked_file("first-source", 0.25);
    let second = artboard_linked_file("second-source", 0.75);
    let unused = artboard_linked_file("first-source", 0.5);
    let first_page = artboard_linked_page(*b"lnk2", &[&first]);
    let mut encoded = SIGNATURE.to_vec();
    encoded.extend(artboard_linked_page(*b"lnk3", &[&second]));
    let (mut private, _) = ImageSourceData::from_bytes(&encoded).unwrap();
    let data = &mut private.global_blocks.iter_mut().find(|block| &block.key == b"lnk3").unwrap().data;
    data.extend(artboard_linked_record(&unused));
    data.extend(artboard_linked_record(&second));
    let (second_page, _) = private.to_bytes(ByteOrder::Big).unwrap();
    let bytes = multipage(&[Some(&first_page), Some(&second_page[SIGNATURE.len()..])]);
    let imported = crate::import_with_options("unused-smart-record.pdf", &bytes, &artboard_options(None)).unwrap();
    assert_artboard_linked_sources(&imported.document, &[&[&first], &[&second]]);
}

/// A readable UUID in a cut-short record must not silently leave an editable layer without contents.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_reject_truncated_referenced_linked_contents() {
    let file = artboard_linked_file("truncated-source", 0.25);
    let mut encoded = SIGNATURE.to_vec();
    encoded.extend(artboard_linked_page(*b"lnkD", &[&file]));
    let (mut private, _) = ImageSourceData::from_bytes(&encoded).unwrap();
    let data = &mut private.global_blocks.iter_mut().find(|block| &block.key == b"lnkD").unwrap().data;
    let length = data.len() as u64 + 100;
    data[..8].copy_from_slice(&length.to_be_bytes());
    let (page, _) = private.to_bytes(ByteOrder::Big).unwrap();
    let bytes = multipage(&[None, Some(&page[SIGNATURE.len()..])]);
    assert!(matches!(
        crate::import_with_options("truncated-smart-record.pdf", &bytes, &artboard_options(None)),
        Err(IoError::Pdf(message)) if message.contains("PDF page 2") && message.contains("truncated selected PSD linked-layer record")
    ));
}

/// An ambiguous UUID must fail explicitly, even when the colliding records use different global keys.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_reject_conflicting_linked_smart_object_contents() {
    let first = artboard_linked_file("same-source", 0.25);
    let second = artboard_linked_file("same-source", 0.75);
    let first_page = artboard_linked_page(*b"lnk2", &[&first]);
    for key in [*b"lnk2", *b"lnk3", *b"lnkD"] {
        let second_page = artboard_linked_page(key, &[&second]);
        let bytes = multipage(&[Some(&first_page), Some(&second_page)]);
        assert!(matches!(
            crate::import_with_options("conflicting-smart-pages.pdf", &bytes, &artboard_options(None)),
            Err(IoError::Pdf(message)) if message.contains("PDF page 2") && message.contains("conflicting smart-object source UUID same-source")
        ));
        let single = crate::import_with_options("conflicting-smart-pages.pdf", &bytes, &artboard_options(Some((2, 2)))).unwrap();
        assert_eq!(crate::linked::embedded_payload(&single.document.metadata, &second.uuid).unwrap().1, second.bytes);
    }
}

/// A cumulative allowance must reject the second page even when either page fits on its own.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_charge_preserved_pages_to_one_pixel_allowance() {
    let tagged = blocks(&source(SampleType::U8));
    let bytes = multipage(&[Some(&tagged), Some(&tagged)]);
    let pdf = crate::pdf_import::load(&bytes, None).unwrap();
    let mut estimate = crate::psd_budget::PsdMemoryEstimate::default();
    let opts = artboard_options(None);
    let snapshot = crate::memory::MemorySnapshot { available_ram: Some(12 << 30), swap_free: None, commit_headroom: None };
    crate::memory::with_mock_memory(snapshot, || {
        import_artboard_page("first", &pdf.pages()[0], &opts, &Interrupt::NONE, &mut estimate).unwrap();
        let limited = ImportOptions { psd_max_pixel_bytes: estimate.total_bytes, ..opts };
        assert!(
            matches!(crate::import_with_options("budget.pdf", &bytes, &limited), Err(IoError::PsdImportBudget { required, limit, .. }) if required > limit)
        );
        assert!(!crate::psd_gate::is_holding_admission());
    });
}

/// A nested multi-page recovery spends the cumulative peak once, not again for every page.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_nested_admission_charges_only_the_increase_in_peak() {
    let tagged = blocks(&source(SampleType::U8));
    let bytes = multipage(&[Some(&tagged), Some(&tagged)]);
    let pdf = crate::pdf_import::load(&bytes, None).unwrap();
    let opts = artboard_options(None);
    let mut estimate = crate::psd_budget::PsdMemoryEstimate::default();
    let snapshot = crate::memory::MemorySnapshot { available_ram: Some(12 << 30), swap_free: None, commit_headroom: None };
    crate::memory::with_mock_memory(snapshot, || {
        for page in pdf.pages().iter() {
            import_artboard_page("page", page, &opts, &Interrupt::NONE, &mut estimate).unwrap();
        }
        let outer = crate::psd_gate::acquire_decode_admission(&Interrupt::NONE).unwrap();
        crate::psd_gate::set_active_attempt_budget(estimate.total_bytes);
        let imported = crate::import_with_options("nested.pdf", &bytes, &opts).unwrap();
        assert_eq!(imported.document.size, Size::new(86, 2));
        assert_eq!(crate::psd_gate::active_attempt_remaining(), Some(0));
        drop(outer);
        assert!(!crate::psd_gate::is_holding_admission());
    });
}

/// Rendering a companion page still observes the caller's flat-pixel limit.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_mixed_imports_honor_the_flat_pixel_allowance() {
    let tagged = blocks(&source(SampleType::U8));
    let bytes = multipage(&[Some(&tagged), None]);
    let opts = ImportOptions { flat_max_pixel_bytes: 1, ..artboard_options(None) };
    assert!(matches!(crate::import_with_options("limited.pdf", &bytes, &opts), Err(IoError::Unsupported(message)) if message.contains("pixel memory")));
    assert!(!crate::psd_gate::is_holding_admission());
}

/// Unsupported preserved geometry fails explicitly rather than rendering or misplacing that page.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_refuse_rotated_preservation_without_flattening() {
    let tagged = blocks(&source(SampleType::U8));
    let bytes = multipage(&[None, Some(&tagged)]);
    let mut pdf = lopdf::Document::load_mem(&bytes).unwrap();
    let second = pdf.get_pages()[&2];
    pdf.get_object_mut(second).unwrap().as_dict_mut().unwrap().set("Rotate", 90);
    let mut bytes = Vec::new();
    pdf.save_to(&mut bytes).unwrap();
    assert!(
        matches!(crate::import_with_options("rotated.pdf", &bytes, &artboard_options(None)), Err(IoError::Pdf(message)) if message.contains("rotated preserved pages"))
    );
    let single = crate::import_with_options("rotated.pdf", &bytes, &artboard_options(Some((2, 2)))).unwrap();
    assert_eq!(single.document.layers[0].name, "Authored layer", "single-page recovery retains its established behavior");
}

/// A huge ordinary companion cannot bypass renderer or union bounds because another page has layers.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn artboards_mixed_imports_keep_the_document_pixel_limit() {
    let tagged = blocks(&source(SampleType::U8));
    let bytes = multipage(&[None, Some(&tagged)]);
    let mut pdf = lopdf::Document::load_mem(&bytes).unwrap();
    let first = pdf.get_pages()[&1];
    pdf.get_object_mut(first).unwrap().as_dict_mut().unwrap().set("MediaBox", lopdf::Object::Array(vec![0.into(), 0.into(), 300_000_000.into(), 1.into()]));
    let mut bytes = Vec::new();
    pdf.save_to(&mut bytes).unwrap();
    assert!(
        matches!(crate::import_with_options("huge.pdf", &bytes, &artboard_options(None)), Err(IoError::Pdf(message)) if message.contains("document pixel limit"))
    );
}

/// A page whose visible appearance is only its composite must still open its preserved layers,
/// and corrupt preservation must not silently turn into a native-image open or skip the dialog.
#[test]
fn scan_like_pages_preserve_layers_and_never_bypass_corruption() {
    use std::sync::Arc;

    let valid = blocks(&source(SampleType::U8));
    for (tagged, corrupt) in [(valid.as_slice(), false), (b"8BIMLayr\0\0\0\x10".as_slice(), true)] {
        let bytes = pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 3 2] /Resources << /XObject << /X0 6 0 R >> >> /Contents 7 0 R /PieceInfo << /AdobePhotoshop << /Private 4 0 R >> >> >>".to_vec(),
            b"<< /StandardImageFileData 5 0 R /CompositeImage 6 0 R >>".to_vec(),
            stream(tagged, ""),
            stream(&[128; 18], "/Type /XObject /Subtype /Image /Width 3 /Height 2 /BitsPerComponent 8 /ColorSpace /DeviceRGB"),
            stream(b"q 3 0 0 2 0 0 cm /X0 Do Q", ""),
        ]);
        let bytes = Arc::new(bytes);
        assert!(!crate::pdf_import::opens_as_image(&bytes, None, &Interrupt::NONE));
        let snapshot = crate::pdf_import::dialog_snapshot(&bytes, &Interrupt::NONE).unwrap().expect("preserved PDFs need the dialog");
        assert!(Arc::ptr_eq(&snapshot.bytes, &bytes), "the snapshot shares the verified source buffer");
        let plain = crate::import("scan.pdf", &bytes);
        let direct = crate::pdf_import::import_pdf("scan.pdf", &bytes, &PdfOpenOptions::default(), &Interrupt::NONE);
        for result in [plain, direct] {
            if corrupt {
                assert!(matches!(result, Err(IoError::Pdf(message)) if message.contains("corrupt or unsupported")));
            } else {
                let result = result.unwrap();
                assert_eq!(result.document.layers[0].name, "Authored layer");
                assert!(result.source_read_only);
            }
        }
        let rendered = crate::import_with_options("scan.pdf", &bytes, &options(PdfImportMode::Render)).unwrap();
        assert_eq!(rendered.document.layers[0].name, "Layer 1", "Render must not use the native-image shortcut");
        assert!(rendered.source_read_only);
    }
}

/// Restores the composite image's ICC profile when no image-resources profile copy exists.
#[test]
fn composite_icc_profile_survives_without_an_image_resources_copy() {
    let original = source(SampleType::U8);
    let profile = craft_cms::Builtin::Srgb.profile().to_bytes();
    let bytes = preserved(&blocks(&original), 8, Some(&profile), "", "");
    let imported = crate::import("profile.pdf", &bytes).unwrap();
    assert_eq!(imported.document.icc_profile.as_deref().map(Vec::as_slice), Some(profile.as_slice()));
}

/// Both PDF representations must recover editable Lab channels rather than reinterpret them as RGB.
#[test]
fn lab_composites_recover_native_layers_with_or_without_an_icc_profile() {
    let original = source_in_mode(DocColorMode::Lab, SampleType::U8);
    let tagged = blocks(&original);
    let expected = original.layers[0].surface().unwrap().to_interleaved(Rect::new(0, 0, 3, 2));
    let lab = craft_cms::Builtin::LabD50.profile().to_bytes();
    for (color, profile) in [("[/Lab << /WhitePoint [0.9642 1 0.8249] >>]", None), ("[/ICCBased 7 0 R]", Some(lab.as_slice()))] {
        let bytes = preserved_with_color(&tagged, 8, color, profile, "", "");
        for mode in [PdfImportMode::Auto, PdfImportMode::Layers] {
            let doc = crate::import_with_options("lab.pdf", &bytes, &options(mode)).unwrap().document;
            assert_eq!(doc.mode, DocColorMode::Lab);
            assert_eq!(doc.icc_profile.as_deref().map(Vec::as_slice), profile);
            assert_eq!(doc.layers[0].name, original.layers[0].name);
            assert_eq!(doc.layers[0].surface().unwrap().to_interleaved(Rect::new(0, 0, 3, 2)), expected);
        }
    }
}

/// Missing or contradictory profile data must not turn three unknown channels into RGB.
#[test]
fn invalid_icc_data_space_requires_explicit_rendering() {
    let tagged = blocks(&source(SampleType::U8));
    let gray = craft_cms::Builtin::GrayGamma22.profile().to_bytes();
    for profile in [&gray[..16], gray.as_slice()] {
        let bytes = preserved(&tagged, 8, Some(profile), "", "");
        let error = crate::import("invalid.pdf", &bytes).unwrap_err();
        assert!(matches!(&error, IoError::Pdf(message) if message.contains("ICC") && message.contains("render mode")), "{error}");
    }
}

/// Decodes Flate-compressed preservation blocks through the bounded path without changing layer pixels.
#[test]
fn flate_preserved_layers_use_bounded_stream_decoder() {
    use std::io::Write;
    let original = source(SampleType::U16);
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&blocks(&original)).unwrap();
    let bytes = preserved(&encoder.finish().unwrap(), 16, None, "", "/Filter /FlateDecode");
    let imported = crate::import("compressed.pdf", &bytes).unwrap();
    assert_eq!(
        imported.document.layers[0].surface().unwrap().to_interleaved(Rect::new(0, 0, 3, 2)),
        original.layers[0].surface().unwrap().to_interleaved(Rect::new(0, 0, 3, 2))
    );
}

/// Renders ordinary PDFs in auto mode but refuses them when editable layers are explicitly required.
#[test]
fn absent_layers_fall_back_only_in_auto_mode() {
    let bytes = ordinary();
    let imported = crate::import_with_options("ordinary.pdf", &bytes, &options(PdfImportMode::Auto)).unwrap();
    assert_eq!(imported.document.size, Size::new(1, 1));
    assert_eq!(imported.document.layers[0].surface().unwrap().pixel(0, 0), [0.0, 1.0, 0.0, 1.0]);
    assert!(imported.source_read_only);
    assert!(matches!(crate::import_with_options("ordinary.pdf", &bytes, &options(PdfImportMode::Layers)), Err(IoError::Pdf(_))));
}

/// Treats an omitted optional private entry as absent layers, allowing fallback only in auto mode.
#[test]
fn absent_optional_private_entry_falls_back_only_in_auto_mode() {
    for adobe in ["<< >>", "<< /LastModified (D:20261105000000Z) >>"] {
        let bytes = ordinary_with_page_metadata(&format!("/PieceInfo << /AdobePhotoshop {adobe} >>"));
        assert!(matches!(layered_result("metadata.pdf", &bytes, 1, None, &Interrupt::NONE), Err(LayeredPdfError::Absent)));
        let imported = crate::import_with_options("metadata.pdf", &bytes, &options(PdfImportMode::Auto)).unwrap();
        assert_eq!(imported.document.size, Size::new(1, 1));
        assert_eq!(imported.document.layers[0].surface().unwrap().pixel(0, 0), [0.0, 1.0, 0.0, 1.0]);
        assert!(imported.source_read_only);
        assert!(matches!(crate::import_with_options("metadata.pdf", &bytes, &options(PdfImportMode::Layers)), Err(IoError::Pdf(message))
                if message.contains("no Photoshop editable layer data")));
    }
}

/// Treats a present malformed private entry as corruption unless rendering is explicitly requested.
#[test]
fn present_malformed_private_entry_is_terminal_in_auto_and_layers_modes() {
    for private in ["null", "42", "[]", "<< >>"] {
        let bytes = ordinary_with_page_metadata(&format!("/PieceInfo << /AdobePhotoshop << /Private {private} >> >>"));
        assert!(matches!(layered_result("malformed.pdf", &bytes, 1, None, &Interrupt::NONE), Err(LayeredPdfError::Corrupt(_))));
        for mode in [PdfImportMode::Auto, PdfImportMode::Layers] {
            assert!(matches!(crate::import_with_options("malformed.pdf", &bytes, &options(mode)), Err(IoError::Pdf(message))
                    if message.contains("corrupt or unsupported")));
        }
        let rendered = crate::import_with_options("malformed.pdf", &bytes, &options(PdfImportMode::Render)).unwrap();
        assert_eq!(rendered.document.layers[0].surface().unwrap().pixel(0, 0), [0.0, 1.0, 0.0, 1.0]);
    }
}

/// Refuses damaged preserved channels without auto-flattening, while explicit rendering bypasses layer data.
#[test]
fn damaged_channels_are_terminal_but_explicit_render_still_opens_the_page() {
    let mut psd = crate::document_to_psd(&source(SampleType::U8)).unwrap();
    psd.layers_mut()[0].channels[0].data.clear();
    let (tagged, _) = ImageSourceData::from_psd(&psd).to_bytes(ByteOrder::Big).unwrap();
    let bytes = preserved(&tagged[SIGNATURE.len()..], 8, None, "", "");
    assert!(matches!(layered_result("damaged.pdf", &bytes, 1, None, &Interrupt::NONE), Err(LayeredPdfError::Corrupt(_))));
    for mode in [PdfImportMode::Auto, PdfImportMode::Layers] {
        assert!(matches!(crate::import_with_options("damaged.pdf", &bytes, &options(mode)), Err(IoError::Pdf(_))));
    }
    let rendered = crate::import_with_options("damaged.pdf", &bytes, &options(PdfImportMode::Render)).unwrap();
    assert_eq!(rendered.document.size, Size::new(3, 2));
    assert_eq!(rendered.document.layers[0].surface().unwrap().pixel(0, 0), [0.0, 0.0, 0.0, 0.0]);
}

/// Materializes distinct layer and render projections for embedded or stored linked PDFs without filesystem reads.
#[test]
fn smart_pdf_export_materializes_each_projection_without_reading_links() {
    use photocraft_doc::{LayerContent, SmartContentsId, SmartObject, SmartSource};
    use photocraft_geom::Affine;
    use std::sync::Arc;

    let original = source(SampleType::U8);
    let bytes = Arc::new(preserved(&blocks(&original), 8, None, "", ""));
    for embedded in [true, false] {
        let mut document = Document::new("placed", original.size, original.mode, original.depth);
        let source = if embedded {
            SmartSource::Embedded { file_name: "layers.pdf".into(), bytes: bytes.clone() }
        } else {
            let file = crate::linked::LinkedFile { uuid: "preserved-pdf".into(), file_name: "layers.pdf".into(), bytes: bytes.as_ref().clone() };
            document.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(crate::linked::encode_linked_file(&file))));
            SmartSource::Linked { path: file.uuid }
        };
        let contents_id = SmartContentsId::fresh();
        for mode in [PdfImportMode::Layers, PdfImportMode::Render] {
            let mut smart = SmartObject::new(source.clone(), Affine::IDENTITY, original.layers[0].surface().cloned());
            smart.contents_id = contents_id;
            smart.pdf_import = Some(options(mode).pdf.unwrap().projection().into());
            document.layers.push(Layer::new(format!("{mode:?}"), LayerContent::Smart(smart)));
        }
        let (file, warnings) = crate::document_to_psd_with(&document, &crate::PsdExportOptions { read_linked_files: false, ..Default::default() }).unwrap();
        assert!(!warnings.iter().any(|warning| warning.contains("smart object written as pixels")), "{warnings:?}");
        let payloads: Vec<_> =
            file.global_blocks.iter().filter(|block| &block.key == b"lnk2").flat_map(|block| crate::linked::parse_linked_files(&block.data)).collect();
        assert_eq!(payloads.len(), 2, "different projections must not share a converted source");
        let mut nested_names = Vec::new();
        for payload in payloads {
            assert!(payload.file_name.ends_with(".psb"), "the PDF projection must be materialized");
            let nested = crate::import(&payload.file_name, &payload.bytes).unwrap().document;
            nested_names.push(nested.layers[0].name.clone());
        }
        nested_names.sort();
        assert_eq!(nested_names, ["Authored layer", "Layer 1"]);
    }
}

/// Classifies invalid layer blocks or image resources as corruption instead of silently rendering in auto mode.
#[test]
fn present_invalid_preservation_metadata_never_silently_flattens() {
    let valid = blocks(&source(SampleType::U8));
    for bytes in [preserved(b"8BIMLr16\0\0\0\x10", 16, None, "", ""), preserved(&valid, 8, None, "/ImageResources 42", "")] {
        assert!(matches!(layered_result("invalid.pdf", &bytes, 1, None, &Interrupt::NONE), Err(LayeredPdfError::Corrupt(_))));
        assert!(matches!(crate::import_with_options("invalid.pdf", &bytes, &options(PdfImportMode::Auto)), Err(IoError::Pdf(_))));
    }
}

/// Keeps invalid input, page selection, source size, and cancellation distinct from preservation corruption.
#[test]
fn input_page_and_size_errors_are_not_preservation_corruption() {
    assert!(matches!(layered_result("bad.pdf", b"%PDF-not a document", 1, None, &Interrupt::NONE), Err(LayeredPdfError::Pdf(_))));
    let bytes = ordinary();
    for page in [0, 2] {
        assert!(matches!(layered_result("page.pdf", &bytes, page, None, &Interrupt::NONE), Err(LayeredPdfError::Pdf(_))));
    }
    assert!(matches!(validate_pdf_size_len(MAX_PDF_BYTES + 1), Err(LayeredPdfError::Pdf(_))));
    assert!(matches!(layered_result("cancelled.pdf", &bytes, 1, None, &Interrupt::new(&|| true, &|_| {})), Err(LayeredPdfError::Cancelled)));
}

/// Render uses the same reader, so changing modes cannot recover an oversized input.
#[test]
fn source_pdf_size_limit_does_not_suggest_rendering() {
    assert!(validate_pdf_size_len(MAX_PDF_BYTES).is_ok());
    for len in [MAX_PDF_BYTES + 1, usize::MAX] {
        let error = validate_pdf_size_len(len).unwrap_err().into_io().to_string();
        assert!(error.contains("MiB") && !error.to_lowercase().contains("render"), "{error}");
    }
}

/// Names preserved documents from the source file stem, matching ordinary page import.
#[test]
fn preserved_layers_are_named_like_a_rendered_page() {
    let bytes = preserved(&blocks(&source(SampleType::U8)), 8, None, "", "");
    let imported = crate::import_with_options("/home/me/scans/layers.pdf", &bytes, &options(PdfImportMode::Layers)).unwrap();
    assert_eq!(imported.document.name, "layers", "the file stem, as page_name gives an ordinary page");
}

/// Refuses preserved layers above the caller's pixel allowance and releases decode admission.
#[test]
fn preserved_layers_honor_the_callers_pixel_allowance() {
    let bytes = preserved(&blocks(&source(SampleType::U8)), 8, None, "", "");
    let snapshot = crate::memory::MemorySnapshot { available_ram: Some(12 << 30), swap_free: None, commit_headroom: None };
    crate::memory::with_mock_memory(snapshot, || {
        let mut opts = options(PdfImportMode::Layers);
        opts.psd_max_pixel_bytes = 1;
        assert!(matches!(crate::import_with_options("limited.pdf", &bytes, &opts), Err(IoError::PsdImportBudget { limit: 1, .. })));
        assert!(!crate::psd_gate::is_holding_admission());
    });
}

/// Requires typed memory approval and enforces its estimate and pixel bounds before channel decoding.
#[test]
#[cfg(all(not(target_arch = "wasm32"), target_pointer_width = "64"))]
fn preserved_layers_keep_typed_approval_and_apply_approved_bounds() {
    let mut psd = crate::document_to_psd(&source(SampleType::U8)).unwrap();
    // Only the declaration is large: the original channel bytes remain tiny and invalid for it.
    // Approval must be requested before those channels are decoded.
    psd.layers_mut()[0].rect = craft_psd::Rect::from_xywh(0, 0, 30_000, 30_000);
    let (tagged, _) = ImageSourceData::from_psd(&psd).to_bytes(ByteOrder::Big).unwrap();
    let bytes = preserved(&tagged[SIGNATURE.len()..], 8, None, "", "");
    let (layers, _) = ImageSourceData::from_bytes(&tagged).unwrap();
    let file = layers.into_psd(Header::new(craft_psd::Version::Psd, 3, 2, 3, 8, ColorMode::Rgb), Vec::new(), ImageData::new(Compression::Raw, Vec::new()));
    let required = crate::psd_budget::estimate(&file).unwrap().total_bytes;
    assert!(required > 1 << 30);
    let snapshot = crate::memory::MemorySnapshot { available_ram: Some(required * 2 - 1), swap_free: None, commit_headroom: None };
    crate::memory::with_mock_memory(snapshot, || {
        let mut opts = options(PdfImportMode::Layers);
        assert!(
            matches!(crate::import_with_options("approval.pdf", &bytes, &opts), Err(IoError::PsdApprovalRequired { required: actual, .. }) if actual == required)
        );
        assert!(!crate::psd_gate::is_holding_admission());
        opts.psd_high_memory_approved = true;
        opts.psd_approved_estimate = Some(required - 1);
        assert!(matches!(crate::import_with_options("approval.pdf", &bytes, &opts), Err(IoError::PsdApprovalRequired { .. })));
        opts.psd_approved_estimate = Some(required);
        opts.psd_max_pixel_bytes = required - 1;
        assert!(matches!(crate::import_with_options("approval.pdf", &bytes, &opts), Err(IoError::PsdImportBudget { .. })));
        opts.psd_max_pixel_bytes = 0;
        // Authorization reaches channel decoding, which rejects the deliberately truncated data.
        assert!(matches!(crate::import_with_options("approval.pdf", &bytes, &opts), Err(IoError::Pdf(_))));
        assert!(!crate::psd_gate::is_holding_admission());
    });
}

/// Rechecks available memory after decode admission and releases the gate when capacity has fallen.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn preserved_layers_recheck_memory_after_acquiring_admission() {
    use std::{cell::Cell, rc::Rc};
    let bytes = preserved(&blocks(&source(SampleType::U8)), 8, None, "", "");
    let queries = Rc::new(Cell::new(0));
    let provider = {
        let queries = queries.clone();
        Rc::new(move || {
            let count = queries.get();
            queries.set(count + 1);
            crate::memory::MemorySnapshot { available_ram: Some(if count == 0 { 12 << 30 } else { 0 }), swap_free: None, commit_headroom: None }
        })
    };
    crate::memory::with_mock_memory_provider(provider, || {
        assert!(matches!(crate::import_with_options("drop.pdf", &bytes, &options(PdfImportMode::Layers)), Err(IoError::PsdImportBudget { .. })));
        assert!(!crate::psd_gate::is_holding_admission());
    });
    assert!(queries.get() >= 2, "capacity must be checked before and after acquiring the gate");
}

/// A plain group uses its page canvas for the gradient, even with Align with Layer on.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn artboards_refuse_to_change_a_plain_groups_gradient_stroke_frame() {
    use photocraft_doc::{Effect, FxCommon, FxPaint, Gradient, StrokeFx, StrokePosition};

    let mut doc = source(SampleType::U8);
    doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 3, 1), &[0.0; 4]);
    let stroke = Effect::Stroke(StrokeFx {
        common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
        size: 1.0,
        position: StrokePosition::Inside,
        paint: FxPaint::Gradient(Gradient { align: true, ..Default::default() }),
        overprint: false,
        fill: Default::default(),
    });
    doc.layers[0].effects.items.push(stroke);
    let raster = blocks(&doc);
    let mut pixels = doc.layers.pop().unwrap();
    let effects = std::mem::take(&mut pixels.effects);
    let mut group = Layer::group("Holder", vec![pixels]);
    group.effects = effects;
    doc.layers.push(group);
    let grouped = blocks(&doc);
    let bytes = multipage(&[Some(&grouped), Some(&raster)]);
    let single = crate::import_with_options("stroke.pdf", &bytes, &artboard_options(Some((1, 1)))).unwrap();
    assert!(matches!(&single.document.layers[0].effects.items[0], Effect::Stroke(s) if matches!(&s.paint, FxPaint::Gradient(g) if g.align)));
    let error = crate::import_with_options("stroke.pdf", &bytes, &artboard_options(None)).unwrap_err();
    assert!(matches!(&error, IoError::Pdf(msg) if msg.contains("group gradient strokes") && msg.contains("page 1")), "{error}");
    let safe = multipage(&[None, Some(&raster)]);
    let imported = crate::import_with_options("raster.pdf", &safe, &artboard_options(None)).unwrap();
    assert!(matches!(&imported.document.layers[1].children().unwrap()[0].effects.items[0], Effect::Stroke(_)));
}
