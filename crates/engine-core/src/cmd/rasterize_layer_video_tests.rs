//! Rasterize › Layer on a video layer does what Rasterize › Video does (#30592).

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::{EngineError, Session};

/// A document with a blank video layer (active) holding a red rectangle, and its id.
fn with_video() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let id = LayerId(s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("paint", |doc, _| {
        let surf = crate::pixels_mut(doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?)?;
        let red = photocraft_raster::from_rgba(&surf.format(), [1.0, 0.0, 0.0, 1.0]);
        surf.fill_rect(Rect::new(1, 1, 3, 2), &red);
        Ok(())
    })
    .unwrap();
    (s, id)
}

fn layer(s: &Session, id: LayerId) -> photocraft_doc::Layer {
    s.active().unwrap().doc.layer(id).unwrap().clone()
}

fn pixels(s: &Session, id: LayerId) -> Vec<f32> {
    let photocraft_doc::LayerContent::Raster(surf) = layer(s, id).content else { panic!("not a pixel layer") };
    let mut out = Vec::new();
    for y in 0..8 {
        for x in 0..8 {
            out.extend(surf.pixel(x, y));
        }
    }
    out
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

#[test]
fn layer_is_enabled_on_a_video_layer() {
    let (s, _) = with_video();
    assert!(s.is_enabled("layer.rasterize.video"));
    assert!(s.is_enabled("layer.rasterize.layer"));
}

#[test]
fn layer_gives_the_pixels_of_rasterize_video_in_one_undoable_step() {
    let (mut by_video, id) = with_video();
    by_video.execute("layer.rasterize.video", json!({})).unwrap();
    let (mut by_layer, id2) = with_video();
    let before = steps(&by_layer);
    by_layer.execute("layer.rasterize.layer", json!({})).unwrap();
    assert!(layer(&by_layer, id2).video.is_none(), "now a pixel layer");
    assert_eq!(pixels(&by_layer, id2), pixels(&by_video, id));
    assert_eq!(steps(&by_layer), before + 1, "one history state");
    by_layer.execute("edit.undo", json!({})).unwrap();
    let l = layer(&by_layer, id2);
    assert!(l.video.as_ref().is_some_and(|v| !v.frames.is_empty()), "Undo restores the video layer with its frames");
}

#[test]
fn all_layers_still_leaves_video_layers_alone() {
    let (mut s, id) = with_video();
    s.execute("layer.rasterize.allLayers", json!({})).unwrap();
    assert!(layer(&s, id).video.is_some());
}
