//! #18459: the Layer ▸ Smart Objects items follow the whole layer selection, not only the active
//! layer, as measured in the reference application. New Smart Object via Copy wants exactly one
//! embedded smart object; Edit Contents and Convert to Layers take any selected smart object,
//! whichever layer is active; Rasterize is greyed when the selection mixes a smart object with
//! other layers; Embed Linked takes any selected linked smart object. Automation refuses the greyed
//! cases with the reason and changes nothing. A selected group that holds a smart object was not
//! measured: the active layer decides there, as before.

use photocraft_doc::{Layer, LayerContent, LayerId, SmartSource};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const VIA_COPY: &str = "layer.smartObjects.newSmartObjectViaCopy";
const EDIT: &str = "layer.smartObjects.editContents";
const TO_LAYERS: &str = "layer.smartObjects.convertToLayers";
const RASTERIZE: &str = "layer.smartObjects.rasterize";
const EMBED: &str = "layer.smartObjects.convertToEmbedded";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    s
}

/// Adds a painted pixel layer on top and returns its id.
fn pixel_layer(s: &mut Session) -> u64 {
    let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.edit("setup", |doc, _| {
        doc.layer_mut(LayerId(id)).unwrap().surface_mut().unwrap().fill_rect(Rect::new(2, 2, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

/// Adds an embedded smart object on top and returns its id.
fn smart_object(s: &mut Session) -> u64 {
    pixel_layer(s);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap()
}

/// Adds a smart object on top, linked to a file written for it, and returns its id.
fn linked_object(s: &mut Session, tag: &str) -> u64 {
    let id = smart_object(s);
    let path = std::env::temp_dir().join(format!("pcraft-18459-{}-{tag}.pcraft", std::process::id()));
    s.execute("layer.smartObjects.convertToLinked", json!({"layer": id, "path": path.to_str().unwrap()})).unwrap();
    assert!(is_linked(s, id), "the fixture is linked");
    id
}

/// Selects `ids`, the last one as the active layer.
fn select(s: &mut Session, ids: &[u64]) {
    for (i, id) in ids.iter().enumerate() {
        s.execute("layer.select", if i == 0 { json!({"layer": id}) } else { json!({"layer": id, "mode": "add"}) }).unwrap();
    }
    let st = s.active().unwrap();
    assert_eq!(st.active_layer, ids.last().map(|id| LayerId(*id)));
    assert_eq!(st.selected_layers().len(), ids.len(), "the fixture selects {ids:?}");
}

fn layer(s: &Session, id: u64) -> Option<Layer> {
    s.active().unwrap().doc.layer(LayerId(id)).cloned()
}

fn is_smart(s: &Session, id: u64) -> bool {
    layer(s, id).is_some_and(|l| matches!(l.content, LayerContent::Smart(_)))
}

fn is_linked(s: &Session, id: u64) -> bool {
    layer(s, id).is_some_and(|l| matches!(&l.content, LayerContent::Smart(sm) if matches!(sm.source, SmartSource::Linked { .. })))
}

/// Greyed with the reason, and the command run anyway (automation, a script) is refused with that
/// reason and leaves the document and its History as they were.
#[track_caller]
fn refused(s: &mut Session, id: &str, why: &str) {
    assert!(!s.is_enabled(id), "{id} is greyed");
    let reason = s.disabled_reason(id).unwrap_or_default();
    assert!(reason.contains(why), "{id}: the reason says why: {reason:?}");
    let (states, doc, documents) = (s.active().unwrap().history.entries().len(), s.active().unwrap().doc.clone(), s.documents().len());
    let err = s.execute(id, json!({})).unwrap_err().to_string();
    assert!(err.contains(why), "{id}: the error says why: {err}");
    assert_eq!(s.active().unwrap().history.entries().len(), states, "{id}: no history state");
    assert!(s.active().unwrap().doc == doc, "{id}: nothing changed");
    assert_eq!(s.documents().len(), documents, "{id}: no document opened");
}

#[track_caller]
fn enabled(s: &Session, id: &str) {
    assert!(s.is_enabled(id), "{id} is enabled: {:?}", s.disabled_reason(id));
}

fn ran(s: &mut Session, id: &str) -> Value {
    s.execute(id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"))
}

#[test]
fn via_copy_wants_exactly_one_embedded_smart_object() {
    let mut s = session();
    let a = smart_object(&mut s);
    let b = smart_object(&mut s);
    select(&mut s, &[a]);
    enabled(&s, VIA_COPY);

    select(&mut s, &[a, b]);
    refused(&mut s, VIA_COPY, "several layers are selected");

    let pixel = pixel_layer(&mut s);
    select(&mut s, &[pixel, a]);
    refused(&mut s, VIA_COPY, "several layers are selected");

    let linked = linked_object(&mut s, "via-copy");
    select(&mut s, &[linked]);
    refused(&mut s, VIA_COPY, "linked");

    select(&mut s, &[b]);
    let copy = ran(&mut s, VIA_COPY);
    assert!(is_smart(&s, copy["layer"].as_u64().unwrap()), "one embedded smart object still copies: {copy}");
}

#[test]
fn edit_contents_and_convert_to_layers_take_any_selected_smart_object() {
    let mut s = session();
    let smart = smart_object(&mut s);
    let pixel = pixel_layer(&mut s);
    select(&mut s, &[smart, pixel]);
    enabled(&s, EDIT);
    enabled(&s, TO_LAYERS);

    let opened = ran(&mut s, EDIT);
    assert_eq!(opened["parentLayer"], smart, "Edit Contents opens the selected smart object");
    let parent = s.documents().iter().position(|d| d.doc.layer(LayerId(smart)).is_some()).unwrap();
    s.set_active(parent);
    select(&mut s, &[smart, pixel]);

    let states = s.active().unwrap().history.entries().len();
    ran(&mut s, TO_LAYERS);
    assert!(!is_smart(&s, smart), "Convert to Layers converted the selected smart object, not the active pixel layer");
    assert!(layer(&s, pixel).is_some_and(|l| matches!(l.content, LayerContent::Raster(_))), "the pixel layer is untouched");
    assert_eq!(s.active().unwrap().history.entries().len(), states + 1, "one step");
}

#[test]
fn convert_to_layers_on_the_active_smart_object_is_unchanged() {
    let mut s = session();
    let low = smart_object(&mut s);
    let high = smart_object(&mut s);
    select(&mut s, &[high, low]);
    ran(&mut s, TO_LAYERS);
    assert!(!is_smart(&s, low), "the active smart object converts, as before");
    assert!(is_smart(&s, high), "the other stays a smart object");
}

#[test]
fn edit_contents_and_convert_to_layers_are_greyed_without_a_smart_object() {
    let mut s = session();
    let a = pixel_layer(&mut s);
    let b = pixel_layer(&mut s);
    select(&mut s, &[a, b]);
    refused(&mut s, EDIT, "not a smart object");
    refused(&mut s, TO_LAYERS, "not a smart object");
}

#[test]
fn rasterize_is_greyed_for_a_mixed_selection() {
    let mut s = session();
    let a = smart_object(&mut s);
    let b = smart_object(&mut s);
    let pixel = pixel_layer(&mut s);

    select(&mut s, &[pixel, a]);
    refused(&mut s, RASTERIZE, "mixes smart objects with other layers");
    select(&mut s, &[a, pixel]);
    refused(&mut s, RASTERIZE, "mixes smart objects with other layers");

    select(&mut s, &[a]);
    enabled(&s, RASTERIZE);
    select(&mut s, &[a, b]);
    enabled(&s, RASTERIZE);
    ran(&mut s, RASTERIZE);
    assert!(!is_smart(&s, a) && !is_smart(&s, b), "both selected smart objects are rasterized");
}

#[test]
fn embed_linked_takes_any_selected_linked_smart_object() {
    let mut s = session();
    let embedded = smart_object(&mut s);
    let linked = linked_object(&mut s, "embed");
    let pixel = pixel_layer(&mut s);

    select(&mut s, &[pixel, embedded]);
    refused(&mut s, EMBED, "embedded");

    select(&mut s, &[linked, pixel]);
    enabled(&s, EMBED);
    select(&mut s, &[linked, embedded]);
    enabled(&s, EMBED);
    ran(&mut s, EMBED);
    assert!(is_smart(&s, linked) && !is_linked(&s, linked), "the selected linked smart object is embedded");
}

#[test]
fn a_selected_group_holding_a_smart_object_keeps_todays_state() {
    let mut s = session();
    let smart = smart_object(&mut s);
    s.execute("layer.select", json!({"layer": smart})).unwrap();
    let group = s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap();
    let pixel = pixel_layer(&mut s);
    // The pixel layer active: today's rule reads the active layer only.
    select(&mut s, &[group, pixel]);
    for id in [EDIT, TO_LAYERS, RASTERIZE, VIA_COPY] {
        assert!(!s.is_enabled(id), "{id} keeps today's state (the active layer decides)");
    }
}

/// A PSD placed layer is `Linked` to the uuid of its file; when the file is embedded in the PSD (a
/// global `lnk2` block) the object is embedded, and New Smart Object via Copy stays enabled.
#[test]
fn via_copy_takes_a_psd_placed_layer_whose_file_is_embedded_in_the_psd() {
    let mut s = session();
    let inner = photocraft_doc::Document::with_background(
        "in",
        photocraft_geom::Size::new(4, 4),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::rgba(0.0, 1.0, 0.0, 1.0),
    );
    let png = photocraft_io::export(&inner, "png", &Default::default()).unwrap().bytes;
    let lnk2 = photocraft_io::linked::encode_linked_file(&photocraft_io::linked::LinkedFile { uuid: "uuid-1".into(), file_name: "in.png".into(), bytes: png });
    s.edit("place", |doc, active| {
        doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", std::sync::Arc::new(lnk2)));
        let sm = photocraft_doc::SmartObject::new(SmartSource::Linked { path: "uuid-1".into() }, photocraft_geom::Affine::IDENTITY, None);
        *active = Some(doc.insert_above(*active, Layer::new("placed", LayerContent::Smart(sm))));
        Ok(())
    })
    .unwrap();
    let placed = s.active().unwrap().active_layer.unwrap().0;
    select(&mut s, &[placed]);
    enabled(&s, VIA_COPY);
    let copy = ran(&mut s, VIA_COPY);
    assert!(is_smart(&s, copy["layer"].as_u64().unwrap()), "the placed layer copies: {copy}");

    let linked = linked_object(&mut s, "via-copy-psd");
    select(&mut s, &[linked]);
    refused(&mut s, VIA_COPY, "linked");
}
