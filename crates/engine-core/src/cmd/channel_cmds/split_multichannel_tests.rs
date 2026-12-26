//! Split Channels in a Multichannel document: one document per channel of the panel (#32103).

use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// A Multichannel document "Plate" made from an RGB one: Cyan, Magenta and Yellow.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"name": "Plate", "width": 8, "height": 6, "background": "white"})).unwrap();
    s.edit("wash", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 6), &[0.8, 0.5, 0.2, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s
}

/// The names of the documents the split opens. Each is grayscale with the pixels of its channel, and the last one is active.
fn split(s: &mut Session) -> Vec<String> {
    let source = s.active().unwrap().doc.clone();
    s.execute("channel.split", json!({})).unwrap();
    assert_eq!(s.active_index(), Some(s.documents().len() - 1));
    let documents: Vec<_> = s.documents().iter().map(|d| d.doc.clone()).collect();
    assert_eq!(documents.len(), source.channels.len(), "the original closes");
    for (doc, channel) in documents.iter().zip(&source.channels) {
        assert_eq!(doc.mode, ColorMode::Grayscale);
        for x in [1, 6] {
            let (gray, ink) = (doc.layers[0].surface().unwrap().pixel(x, 2)[0], channel.surface.pixel(x, 2)[0]);
            assert!((gray - ink).abs() < 0.003, "{} at {x}: {gray}, the channel holds {ink}", doc.name);
        }
    }
    documents.iter().map(|d| d.name.clone()).collect()
}

#[test]
fn a_multichannel_document_gives_one_document_per_channel() {
    assert_eq!(split(&mut session()), ["Plate_Cyan", "Plate_Magenta", "Plate_Yellow"]);
    let mut s = session();
    s.execute("channel.delete", json!({"channel": 1})).unwrap();
    s.execute("channel.new", json!({"name": "Mask"})).unwrap();
    assert_eq!(split(&mut s), ["Plate_Cyan", "Plate_Yellow", "Plate_Mask"]);
}

#[test]
fn a_single_channel_is_refused_as_in_grayscale() {
    let mut s = session();
    s.execute("channel.delete", json!({"channel": 2})).unwrap();
    s.execute("channel.delete", json!({"channel": 1})).unwrap();
    assert_eq!(s.disabled_reason("channel.split").as_deref(), Some("only one channel to split"));
    assert!(s.execute("channel.split", json!({})).is_err());
    assert_eq!(s.documents().len(), 1);
}

#[track_caller]
fn refused(s: &mut Session, why: &str) {
    let before = s.active().unwrap().doc.clone();
    let reply = s.execute("channel.split", json!({}));
    assert!(reply.as_ref().is_err_and(|e| e.to_string().contains(why)), "{reply:?}");
    assert!(s.documents().len() == 1 && s.active().unwrap().doc == before, "it stays open as it was");
}

/// The split closes the document, and none of the new ones would hold what is on the layer.
#[test]
fn a_document_with_a_layer_of_its_own_is_refused() {
    let layered = |alone: bool| {
        let mut s = session();
        s.edit("layer", |doc, active| {
            let mut layer = photocraft_doc::Layer::raster("Stamp", doc.pixel_format());
            layer.surface_mut().unwrap().fill_rect(Rect::new(1, 1, 3, 3), &[1.0, 0.0, 0.0, 1.0]);
            *active = Some(layer.id);
            if alone {
                doc.layers = vec![layer].into();
            } else {
                doc.layers.push(layer);
            }
            Ok(())
        })
        .unwrap();
        s
    };
    // Flattened, the layer is in the pixels of the Background, but still in no channel.
    let mut flattened = layered(false);
    flattened.execute("layer.flattenImage", json!({})).unwrap();
    assert_eq!(flattened.active().unwrap().doc.layers.len(), 1);
    for mut s in [layered(false), layered(true), flattened] {
        assert!(s.disabled_reason("channel.split").is_some_and(|why| why.contains("in none of its channels")));
        refused(&mut s, "in none of its channels");
    }
}

/// Its channels are empty tiles, but the split reads them whole.
#[test]
fn a_canvas_past_the_working_memory_is_refused() {
    let mut s = session();
    s.edit("enlarge", |doc, _| {
        doc.size = photocraft_geom::Size::new(300_000, 300_000);
        Ok(())
    })
    .unwrap();
    refused(&mut s, "MB");
}

/// The document Calculations makes has no layer at all.
#[test]
fn a_document_without_layers_splits_too() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    s.execute("image.calculations", json!({"blending": "multiply", "result": "newDocument", "name": "Plate"})).unwrap();
    s.execute("channel.new", json!({"name": "Mask"})).unwrap();
    s.close(0);
    assert_eq!(split(&mut s), ["Plate_Alpha 1", "Plate_Mask"]);
}
