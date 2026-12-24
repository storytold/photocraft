//! #18459: the Layer ▸ Smart Objects items follow the whole layer selection, not only the active
//! layer, as observed in the reference application. A selection that mixes smart objects with
//! other layers, in either order, enables Convert to Smart Object, Update All Modified Content,
//! Embed All Linked, Convert to Linked… and Convert to Layers and greys every other item (New Smart
//! Object via Copy and Rasterize included), except two that follow the TOP-MOST selected layer in
//! the Layers stack, whichever layer was clicked last: Edit Contents (enabled when it is a smart
//! object) and Embed Linked (enabled when it is a linked smart object; it then embeds every linked
//! smart object in the selection and skips other layers). New Smart Object via Copy wants exactly
//! one embedded smart object; Rasterize takes one or more smart objects alone. Automation refuses
//! the greyed cases with the reason and changes nothing. A selected group that holds a smart object
//! was not measured: the active layer decides there, as before.
use photocraft_doc::{Layer, LayerContent, LayerId, SmartSource};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const VIA_COPY: &str = "layer.smartObjects.newSmartObjectViaCopy";
const EDIT: &str = "layer.smartObjects.editContents";
const TO_LAYERS: &str = "layer.smartObjects.convertToLayers";
const RASTERIZE: &str = "layer.smartObjects.rasterize";
const EMBED: &str = "layer.smartObjects.convertToEmbedded";
const TO_SMART: &str = "layer.smartObjects.convertToSmartObject";
const UPDATE_ALL: &str = "layer.smartObjects.updateAllModifiedContent";
const EMBED_ALL: &str = "layer.smartObjects.embedAllLinked";
const TO_LINKED: &str = "layer.smartObjects.convertToLinked";
/// The Smart Objects items a mixed selection greys in both stack orders, with the reason each
/// gives (Edit Contents and Embed Linked follow the top-most layer instead).
const GREYED_WHEN_MIXED: &[(&str, &str)] = &[
    (VIA_COPY, "several layers are selected"),
    ("layer.smartObjects.revealInFinder", "mixes smart objects with other layers"),
    ("layer.smartObjects.updateModifiedContent", "mixes smart objects with other layers"),
    ("layer.smartObjects.resetTransform", "several layers are selected"),
    ("layer.smartObjects.relinkToFile", "mixes smart objects with other layers"),
    ("layer.smartObjects.replaceContents", "mixes smart objects with other layers"),
    ("layer.smartObjects.exportContents", "mixes smart objects with other layers"),
    ("layer.smartObjects.stackMode.entropy", "mixes smart objects with other layers"),
    ("layer.smartObjects.stackMode.kurtosis", "mixes smart objects with other layers"),
    ("layer.smartObjects.stackMode.maximum", "mixes smart objects with other layers"),
    ("layer.smartObjects.stackMode.mean", "mixes smart objects with other layers"),
    ("layer.smartObjects.stackMode.median", "mixes smart objects with other layers"),
    ("layer.smartObjects.stackMode.minimum", "mixes smart objects with other layers"),
    ("layer.smartObjects.stackMode.range", "mixes smart objects with other layers"),
    ("layer.smartObjects.stackMode.skewness", "mixes smart objects with other layers"),
    ("layer.smartObjects.stackMode.standardDeviation", "mixes smart objects with other layers"),
    ("layer.smartObjects.stackMode.summation", "mixes smart objects with other layers"),
    ("layer.smartObjects.stackMode.variance", "mixes smart objects with other layers"),
    (RASTERIZE, "mixes smart objects with other layers"),
];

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
fn relinking_multiple_smart_objects_requires_a_named_target() {
    const RELINK: &str = "layer.smartObjects.relinkToFile";
    let mut s = session();
    let a = linked_object(&mut s, "relink-a");
    let b = linked_object(&mut s, "relink-b");
    select(&mut s, &[a, b]);
    refused(&mut s, RELINK, "one smart object");
    assert!(s.is_enabled_with(RELINK, &json!({"layer":a})));

    select(&mut s, &[b]);
    enabled(&s, RELINK);
    let embedded = smart_object(&mut s);
    select(&mut s, &[embedded]);
    enabled(&s, RELINK);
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

/// Both stack orders and both click orders: the five items stay enabled, everything else in the
/// submenu but Edit Contents is greyed (each with its reason, and refused over automation); Edit
/// Contents is enabled only with the smart object on top. An embedded smart object never enables
/// Embed Linked.
#[test]
fn a_mixed_selection_enables_five_items_and_greys_the_rest() {
    for smart_on_top in [false, true] {
        let mut s = session();
        let (smart, pixel) = if smart_on_top {
            let pixel = pixel_layer(&mut s);
            (smart_object(&mut s), pixel)
        } else {
            let smart = smart_object(&mut s);
            (smart, pixel_layer(&mut s))
        };
        for order in [[smart, pixel], [pixel, smart]] {
            select(&mut s, &order);
            for id in [TO_SMART, UPDATE_ALL, EMBED_ALL, TO_LINKED, TO_LAYERS] {
                enabled(&s, id);
            }
            for (id, why) in GREYED_WHEN_MIXED {
                refused(&mut s, id, why);
            }
            if smart_on_top {
                enabled(&s, EDIT);
                refused(&mut s, EMBED, "the top-most selected layer is an embedded smart object, not a linked smart object");
            } else {
                refused(&mut s, EDIT, "the top-most selected layer is a Pixel layer, not a smart object");
                refused(&mut s, EMBED, "the top-most selected layer is a Pixel layer, not a linked smart object");
            }
        }
    }
}

/// Edit Contents follows the top-most selected layer in the stack, not the click order: enabled
/// with a smart object on top (and opens it), greyed with a pixel layer on top.
#[test]
fn edit_contents_follows_the_top_most_selected_layer() {
    let mut s = session();
    let low = smart_object(&mut s);
    let pixel = pixel_layer(&mut s);
    let high = smart_object(&mut s);
    // Pixel layer on top of the smart object, clicked in either order.
    for order in [[low, pixel], [pixel, low]] {
        select(&mut s, &order);
        refused(&mut s, EDIT, "the top-most selected layer is a Pixel layer, not a smart object");
    }
    // Smart object on top of the pixel layer, clicked in either order: it is the one opened.
    for order in [[pixel, high], [high, pixel]] {
        select(&mut s, &order);
        enabled(&s, EDIT);
    }
    // Two smart objects with a pixel layer between them: the top-most one opens.
    select(&mut s, &[high, pixel, low]);
    enabled(&s, EDIT);
    let opened = ran(&mut s, EDIT);
    assert_eq!(opened["parentLayer"], high, "Edit Contents opens the top-most selected smart object (#18464)");
}

#[test]
fn convert_to_layers_takes_the_selected_smart_object_with_a_pixel_layer_active() {
    let mut s = session();
    let smart = smart_object(&mut s);
    let pixel = pixel_layer(&mut s);
    select(&mut s, &[smart, pixel]);
    enabled(&s, TO_LAYERS);
    let states = s.active().unwrap().history.entries().len();
    ran(&mut s, TO_LAYERS);
    assert!(!is_smart(&s, smart), "Convert to Layers converted the selected smart object, not the active pixel layer");
    assert!(layer(&s, pixel).is_some_and(|l| matches!(l.content, LayerContent::Raster(_))), "the pixel layer is untouched");
    assert_eq!(s.active().unwrap().history.entries().len(), states + 1, "one step");
}

#[test]
fn convert_to_linked_takes_the_selected_smart_object_with_a_pixel_layer_active() {
    let mut s = session();
    let smart = smart_object(&mut s);
    let pixel = pixel_layer(&mut s);
    select(&mut s, &[smart, pixel]);
    enabled(&s, TO_LINKED);
    let path = std::env::temp_dir().join(format!("pcraft-18459-{}-mixed-linked.pcraft", std::process::id()));
    s.execute(TO_LINKED, json!({"path": path.to_str().unwrap()})).unwrap();
    assert!(is_linked(&s, smart), "the selected smart object is linked");
    assert!(layer(&s, pixel).is_some_and(|l| matches!(l.content, LayerContent::Raster(_))), "the pixel layer is untouched");
}

#[test]
fn embed_all_linked_and_update_all_run_for_a_mixed_selection() {
    let mut s = session();
    let smart = smart_object(&mut s);
    let pixel = pixel_layer(&mut s);
    select(&mut s, &[smart, pixel]);
    // No linked smart object in the document: enabled, and running it adds its one history state
    // and changes no layer (#18462, measured).
    let (states, doc) = (s.active().unwrap().history.entries().len(), s.active().unwrap().doc.clone());
    assert_eq!(ran(&mut s, EMBED_ALL)["embedded"], json!([]));
    assert_eq!(s.active().unwrap().history.entries().len(), states + 1, "one history state");
    assert!(s.active().unwrap().doc == doc, "nothing changed");
    ran(&mut s, UPDATE_ALL);

    // Without the mix it stays enabled: a smart object in the document is enough (#18462).
    select(&mut s, &[smart]);
    enabled(&s, EMBED_ALL);

    let linked = linked_object(&mut s, "embed-all");
    select(&mut s, &[pixel, smart]);
    ran(&mut s, EMBED_ALL);
    assert!(is_smart(&s, linked) && !is_linked(&s, linked), "the linked smart object is embedded");
}

#[test]
fn convert_to_smart_object_combines_a_mixed_selection_in_either_order() {
    for first_pixel in [false, true] {
        let mut s = session();
        let smart = smart_object(&mut s);
        let pixel = pixel_layer(&mut s);
        let order = if first_pixel { [pixel, smart] } else { [smart, pixel] };
        select(&mut s, &order);
        enabled(&s, TO_SMART);
        let made = ran(&mut s, TO_SMART)["layer"].as_u64().unwrap();
        assert!(is_smart(&s, made) && layer(&s, smart).is_none() && layer(&s, pixel).is_none(), "both layers went into one smart object");
    }
}

#[test]
fn convert_to_layers_on_the_active_smart_object_is_unchanged() {
    let mut s = session();
    let low = smart_object(&mut s);
    let high = smart_object(&mut s);
    select(&mut s, &[high, low]);
    ran(&mut s, TO_LAYERS);
    // Every selected smart object converts in one step (#18470, measured), the active one too.
    assert!(!is_smart(&s, low), "the active smart object converts, as before");
    assert!(!is_smart(&s, high), "the other selected smart object converts too");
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

/// Embed Linked follows the top-most selected layer in the stack, not the click order: enabled when
/// it is a linked smart object, greyed when it is a pixel layer or an embedded smart object.
#[test]
fn embed_linked_follows_the_top_most_selected_layer() {
    let mut s = session();
    let embedded_low = smart_object(&mut s);
    let pixel_low = pixel_layer(&mut s);
    let linked = linked_object(&mut s, "embed-top");
    let pixel_high = pixel_layer(&mut s);
    let embedded_high = smart_object(&mut s);

    select(&mut s, &[embedded_low]);
    refused(&mut s, EMBED, "embedded");
    select(&mut s, &[linked]);
    enabled(&s, EMBED);
    // A linked smart object on top of a pixel layer or an embedded smart object: enabled.
    for order in [[pixel_low, linked], [linked, pixel_low], [embedded_low, linked], [linked, embedded_low]] {
        select(&mut s, &order);
        enabled(&s, EMBED);
    }
    // A pixel layer or an embedded smart object on top of the linked one: greyed.
    for order in [[pixel_high, linked], [linked, pixel_high]] {
        select(&mut s, &order);
        refused(&mut s, EMBED, "the top-most selected layer is a Pixel layer, not a linked smart object");
    }
    for order in [[embedded_high, linked], [linked, embedded_high]] {
        select(&mut s, &order);
        refused(&mut s, EMBED, "the top-most selected layer is an embedded smart object, not a linked smart object");
    }

    // Run with a pixel layer active: the linked smart object on top is embedded, nothing else changes.
    select(&mut s, &[linked, pixel_low]);
    let states = s.active().unwrap().history.entries().len();
    ran(&mut s, EMBED);
    assert!(is_smart(&s, linked) && !is_linked(&s, linked), "the linked smart object is embedded");
    assert!(layer(&s, pixel_low).is_some_and(|l| matches!(l.content, LayerContent::Raster(_))), "the pixel layer is untouched");
    assert_eq!(s.active().unwrap().history.entries().len(), states + 1, "one step");
}

/// Two linked smart objects with a pixel layer and an embedded smart object between them, the
/// top-most linked: Embed Linked embeds both in one step and skips the other layers.
#[test]
fn embed_linked_embeds_every_selected_linked_smart_object() {
    let mut s = session();
    let low = linked_object(&mut s, "embed-low");
    let embedded = smart_object(&mut s);
    let pixel = pixel_layer(&mut s);
    let high = linked_object(&mut s, "embed-high");
    for order in [[low, embedded, pixel, high], [high, pixel, embedded, low]] {
        select(&mut s, &order);
        enabled(&s, EMBED);
    }
    select(&mut s, &[high, low]);
    enabled(&s, EMBED);
    select(&mut s, &[low, embedded, pixel, high]);
    let (states, before_embedded, before_pixel) = (s.active().unwrap().history.entries().len(), layer(&s, embedded), layer(&s, pixel));
    let out = ran(&mut s, EMBED);
    for id in [low, high] {
        assert!(is_smart(&s, id) && !is_linked(&s, id), "{id} is embedded: {out}");
    }
    assert!(layer(&s, embedded) == before_embedded && layer(&s, pixel) == before_pixel, "the other layers are skipped");
    assert_eq!(s.active().unwrap().history.entries().len(), states + 1, "one step");
    assert_eq!(out["layer"], high, "the top-most first: {out}");
    s.execute("edit.undo", json!({})).unwrap();
    assert!(is_linked(&s, low) && is_linked(&s, high), "Undo leaves both linked again");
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

#[test]
fn replace_contents_needs_one_selected_or_explicit_smart_object() {
    const REPLACE: &str = "layer.smartObjects.replaceContents";
    let mut s = session();
    let a = smart_object(&mut s);
    let b = smart_object(&mut s);
    select(&mut s, &[a, b]);
    refused(&mut s, REPLACE, "one smart object");
    assert!(s.is_enabled_with(REPLACE, &json!({"layer":a})));
    select(&mut s, &[b]);
    enabled(&s, REPLACE);
}
