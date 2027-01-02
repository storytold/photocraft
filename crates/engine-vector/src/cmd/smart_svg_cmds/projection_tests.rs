use super::*;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Artboard, Group, PdfImportMode, PdfImportOptions, VectorPreview};
use photocraft_geom::Affine;

const RED: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="6"><rect width="8" height="6" fill="red"/></svg>"#;

/// Use the PDF exporter's existing artboard-to-page path to generate distinct pages.
fn two_page_pdf() -> Vec<u8> {
    let mut doc = Document::new("pages", Size::new(16, 6), ColorMode::Rgb, SampleType::U8);
    doc.resolution_dpi = 72.0;
    for (rect, color) in [(Rect::new(0, 0, 8, 6), [1.0, 0.0, 0.0, 1.0]), (Rect::new(8, 0, 16, 6), [0.0, 0.0, 1.0, 1.0])] {
        let mut pixels = Layer::raster("Pixels", doc.pixel_format());
        pixels.surface_mut().unwrap().fill_rect(rect, &color);
        let group = Group { children: vec![pixels], expanded: true, artboard: Some(Artboard::new(rect)), frame_stroke: None };
        doc.layers.push(Layer::new("Page", LayerContent::Group(group)));
    }
    photocraft_io::export(&doc, "pages.pdf", &Default::default()).unwrap().bytes
}

fn session() -> (Session, LayerId, Vec<u8>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    let bytes = two_page_pdf();
    let placed =
        crate::file_cmds::place_bytes(&mut s, "pages.pdf", bytes.clone(), None, &json!({"layers": "render", "page": 2, "resolution": 72, "fit": false}))
            .unwrap();
    (s, LayerId(placed["layer"].as_u64().unwrap()), bytes)
}

#[test]
fn projected_pdf_external_export_and_updates_refuse_the_whole_family_without_editing() {
    for sibling_projection in [false, true] {
        for image in [None, Some(1)] {
            let (mut s, id, bytes) = session();
            {
                let doc = Arc::make_mut(s.active_mut().unwrap().doc_mut());
                let projection = Arc::new(PdfImportOptions { mode: PdfImportMode::Render, page: 2, dpi: 72.0, image, ..Default::default() });
                if sibling_projection {
                    let mut sibling = doc.layer(id).unwrap().duplicate();
                    let LayerContent::Smart(sm) = &mut sibling.content else { panic!("smart object") };
                    sm.pdf_import = Some(projection);
                    let LayerContent::Smart(target) = &mut doc.layer_mut(id).unwrap().content else { panic!("smart object") };
                    target.pdf_import = None;
                    doc.layers.push(Layer::group("Sibling", vec![sibling]));
                } else {
                    let LayerContent::Smart(target) = &mut doc.layer_mut(id).unwrap().content else { panic!("smart object") };
                    target.pdf_import = Some(projection);
                }
            }
            let state = s.active().unwrap();
            let before = state.doc.clone();
            let revision = state.revision;
            let history = state.history.past_len();
            let selection = state.selected_layers().to_owned();
            let journal = s.journal.clone();
            let sm = smart(&before, id).unwrap();
            let fingerprint = blake3::hash(&bytes).to_hex().to_string();
            let svg = json!({"document": before.id.0, "layer": id.0, "contentsId": sm.contents_id.0, "fingerprint": fingerprint, "svg": RED});
            let vector = json!({
                "document": before.id.0, "layer": id.0, "contentsId": sm.contents_id.0, "fingerprint": fingerprint,
                "extension": "pdf", "sourceBase64": base64::engine::general_purpose::STANDARD.encode([bytes.as_slice(), b"\n% saved\n"].concat()),
                "previewSvg": RED,
            });
            for (command, params) in [(EXPORT, json!({"layer": id.0})), (UPDATE, svg), (UPDATE_VECTOR, vector)] {
                let error = s.execute(command, params).unwrap_err();
                assert!(error.to_string().contains("require PhotoCraft's internal editor"), "{command}: {error}");
                let state = s.active().unwrap();
                assert_eq!(state.doc, before);
                assert_eq!(state.revision, revision);
                assert_eq!(state.history.past_len(), history);
                assert_eq!(state.selected_layers(), selection);
                assert_eq!(s.journal, journal);
            }
        }
    }
}

#[test]
fn page_two_canvas_ignores_unscoped_vector_preview_and_matches_exported_psd_contents() {
    let (mut s, id, bytes) = session();
    let doc = Arc::make_mut(s.active_mut().unwrap().doc_mut());
    let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("smart object") };
    sm.transform = Affine::IDENTITY;
    // A matching source hash says nothing about which page this preview represents.
    sm.vector_preview = Some(VectorPreview { source_hash: *blake3::hash(&bytes).as_bytes(), svg: Arc::new(RED.as_bytes().to_vec()) });
    assert!(crate::smart_cmds::refresh(doc, id).unwrap());
    let sm = smart(doc, id).unwrap();
    let canvas = sm.cache.as_ref().unwrap();
    assert_eq!(canvas.rgba(4, 3), [0.0, 0.0, 1.0, 1.0]);

    let psd = photocraft_io::export(doc, "projected.psd", &Default::default()).unwrap();
    let reopened = photocraft_io::import("projected.psd", &psd.bytes).unwrap().document;
    let placed = reopened
        .walk()
        .into_iter()
        .find_map(|(_, _, layer)| match &layer.content {
            LayerContent::Smart(sm) => Some(sm),
            _ => None,
        })
        .unwrap();
    let (name, payload) = match &placed.source {
        SmartSource::Embedded { file_name, bytes } => (file_name.clone(), bytes.as_slice()),
        SmartSource::Linked { path } => photocraft_io::linked::embedded_payload(&reopened.metadata, path).unwrap(),
    };
    let contents = crate::smart_cmds::decode_source(&name, payload, placed.pdf_selection()).unwrap();
    assert_eq!(contents.size, Size::new(8, 6));
    let exported = photocraft_compose::render(&contents, contents.bounds());
    for y in 0..6 {
        for x in 0..8 {
            assert!(canvas.rgba(x, y).iter().zip(exported.get(x, y)).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0), "pixel {x},{y}");
        }
    }

    // Legacy native vectors still use their external-editor preview.
    let mut legacy = sm.clone();
    legacy.pdf_import = None;
    assert_eq!(crate::smart_cmds::render(doc, &legacy).unwrap().unwrap().rgba(4, 3), [1.0, 0.0, 0.0, 1.0]);
}
