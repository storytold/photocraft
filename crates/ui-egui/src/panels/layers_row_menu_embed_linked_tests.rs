//! A linked smart object's row menu offers Embed Linked in place of Convert to Linked… (#26925).

use photocraft_doc::{LayerContent, LayerId, SmartSource};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{menu_position as at, row_menu_values as menu};

const EMBED: &str = "layer.smartObjects.convertToEmbedded";
const TO_LINKED: &str = "layer.smartObjects.convertToLinked";

fn smart_object_linked_to(path: &str) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "SO"})).unwrap();
    app.session
        .edit("setup", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(2, 2, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let id = LayerId(app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().expect("smart object id"));
    app.session
        .edit("link", |doc, _| {
            let Some(LayerContent::Smart(sm)) = doc.layer_mut(id).map(|l| &mut l.content) else { panic!("smart object") };
            sm.source = SmartSource::Linked { path: path.to_string() };
            Ok(())
        })
        .unwrap();
    (app, id)
}

fn has(menu: &[Option<(String, bool)>], id: &str) -> bool {
    menu.iter().any(|e| e.as_ref().is_some_and(|(v, _)| v == id))
}

#[test]
fn linked_row_offers_embed_linked_instead_of_convert_to_linked() {
    let (app, id) = smart_object_linked_to("elsewhere.png");
    let m = menu(&app, id);
    assert!(!has(&m, TO_LINKED), "a linked smart object is already linked");
    let embed = at(&m, EMBED);
    assert_eq!(embed + 1, at(&m, "layer.smartObjects.convertToLayers"), "Embed Linked stands directly before Convert to Layers");
    assert_eq!(m[embed].as_ref().map(|(_, on)| *on), Some(true), "Embed Linked is enabled");
}

#[test]
fn a_file_embedded_in_the_opened_psd_counts_as_embedded() {
    let uuid = "01234567-89ab-cdef-0123-456789abcdef";
    let (mut app, id) = smart_object_linked_to(uuid);
    app.session
        .edit("psd block", |doc, _| {
            doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", embedded_record(uuid).into()));
            Ok(())
        })
        .unwrap();
    let m = menu(&app, id);
    assert!(has(&m, TO_LINKED), "the file is inside the document");
    assert!(!has(&m, EMBED));
}

#[test]
fn a_library_graphic_row_has_no_embed_linked() {
    let uuid = "01234567-89ab-cdef-0123-456789abcdef";
    let (mut app, id) = smart_object_linked_to(uuid);
    let link = photocraft_io::linked::LibraryLink {
        element_reference: "cloud-asset://library.example/assets/graphic".into(),
        name: "Logo".into(),
        library_name: "Brand assets".into(),
        date_modified: None,
    };
    app.session
        .edit("psd block", |doc, _| {
            doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", photocraft_io::linked::encode_library_linked_file(uuid, "Logo.png", &link).into()));
            Ok(())
        })
        .unwrap();
    let m = menu(&app, id);
    assert!(!has(&m, EMBED), "there is no file to embed");
    assert!(has(&m, TO_LINKED), "the row keeps the entries it had");
}

/// One `liFD` (embedded file) item of a PSD linked-layer block: length, type, version, Pascal id,
/// Unicode name, file type, creator, data length, no descriptor, then the data.
fn embedded_record(uuid: &str) -> Vec<u8> {
    let mut item = Vec::new();
    item.extend_from_slice(b"liFD");
    item.extend_from_slice(&2u32.to_be_bytes());
    item.push(uuid.len() as u8);
    item.extend_from_slice(uuid.as_bytes());
    let name: Vec<u16> = "a.png".encode_utf16().collect();
    item.extend_from_slice(&(name.len() as u32).to_be_bytes());
    name.iter().for_each(|c| item.extend_from_slice(&c.to_be_bytes()));
    item.extend_from_slice(b"png ");
    item.extend_from_slice(b"8BIM");
    item.extend_from_slice(&1u64.to_be_bytes());
    item.push(0);
    item.push(0x89);
    let mut block = (item.len() as u64).to_be_bytes().to_vec();
    block.extend_from_slice(&item);
    while !block.len().is_multiple_of(4) {
        block.push(0);
    }
    block
}
