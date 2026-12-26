//! #29585: Dust & Scratches on a pixel layer with nothing on it is refused, without a step.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;
use crate::filters::DUST_AND_SCRATCHES_EMPTY;

const ID: &str = "filter.noise.dustAndScratches";
const LAST: &str = "filter.lastFilter";

/// A white Background, a layer with a red square and an empty layer, which is active. Returns the
/// square's and the empty layer's ids.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    let mut ids = Vec::new();
    for name in ["Square", "Empty"] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        ids.push(s.active().unwrap().active_layer.unwrap());
    }
    s.edit("paint", |doc, _| {
        doc.layer_mut(ids[0]).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    (s, ids[0], ids[1])
}

fn select(s: &mut Session, layer: LayerId) {
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
}

/// `command` stops with the message and changes nothing, Last Filter's filter included.
fn refused(s: &mut Session, command: &str, params: Value) {
    let st = s.active().unwrap();
    let before = (st.doc.clone(), st.history.past_len(), crate::filters::last_filter(s));
    let error = s.execute(command, params).unwrap_err().to_string();
    assert_eq!(error, DUST_AND_SCRATCHES_EMPTY);
    let st = s.active().unwrap();
    assert!(st.doc == before.0 && st.history.past_len() == before.1, "{command} changed the document");
    assert_eq!(crate::filters::last_filter(s), before.2, "{command}: the filter to repeat stays");
}

#[test]
fn an_empty_layer_is_refused_and_last_filter_stays() {
    let (mut s, square, empty) = session();
    select(&mut s, square);
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    select(&mut s, empty);
    refused(&mut s, ID, json!({"radius": 2, "threshold": 0}));
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 8, "height": 8})).unwrap();
    refused(&mut s, ID, json!({}));

    select(&mut s, square);
    s.execute(ID, json!({})).expect("a layer with pixels");
    select(&mut s, empty);
    refused(&mut s, LAST, json!({}));
}

#[test]
fn a_layer_is_empty_when_no_pixel_shows() {
    let (mut s, _, _) = session();
    let replace = |s: &mut Session, make: fn(&Surface) -> Surface| {
        s.edit("pixels", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            *surface = make(surface);
            Ok(())
        })
        .unwrap();
    };
    replace(&mut s, |old| {
        let mut clear = Surface::new(old.format());
        clear.fill_rect(Rect::new(4, 4, 20, 20), &[1.0, 0.0, 0.0, 0.0]);
        clear
    });
    refused(&mut s, ID, json!({}));
    replace(&mut s, |old| Surface::with_default(old.format(), &[1.0, 0.0, 0.0, 1.0]));
    s.execute(ID, json!({})).expect("a red layer without stored pixels");
}

#[test]
fn a_named_layer_is_judged_and_a_floating_selection_keeps_floating() {
    let (mut s, square, empty) = session();
    s.execute(ID, json!({"layer": square.0})).expect("the named layer has pixels");
    select(&mut s, square);
    s.execute("select.rect", json!({"x": 6, "y": 6, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    refused(&mut s, ID, json!({"layer": empty.0}));
    assert!(s.active().unwrap().floating.is_some());
}

#[test]
fn the_channels_and_the_mask_of_an_empty_layer_run() {
    let (mut s, _, _) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    for target in [json!("mask"), json!({"channel": 0}), json!({"color": 0})] {
        s.execute(ID, json!({"target": target})).unwrap_or_else(|e| panic!("{target}: {e}"));
    }
}

/// What the check says about the active layer. The command itself may not be there in 32-bit documents.
fn message(s: &Session) -> Option<&'static str> {
    crate::filters::empty_layer_message(s, ID, &json!({}))
}

#[test]
fn a_negative_zero_alpha_is_clear_in_32_bit() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "depth": 32, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    let replace = |s: &mut Session, make: fn(&Surface) -> Surface| {
        s.edit("pixels", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            *surface = make(surface);
            Ok(())
        })
        .unwrap();
    };
    replace(&mut s, |old| {
        let mut clear = Surface::new(old.format());
        clear.fill_rect(Rect::new(4, 4, 20, 20), &[1.0, 0.0, 0.0, -0.0]);
        clear
    });
    assert_eq!(message(&s), Some(DUST_AND_SCRATCHES_EMPTY));
    replace(&mut s, |old| Surface::with_default(old.format(), &[1.0, 0.0, 0.0, -0.0]));
    assert_eq!(message(&s), Some(DUST_AND_SCRATCHES_EMPTY));
    replace(&mut s, |old| {
        let mut clear = Surface::with_default(old.format(), &[1.0, 0.0, 0.0, -0.0]);
        clear.fill_rect(Rect::new(4, 4, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
        clear
    });
    assert_eq!(message(&s), None, "a layer with a visible square");
}

#[test]
fn far_apart_negative_zero_pixels_are_judged_from_the_stored_tiles() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "depth": 32, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    let put = |s: &mut Session, alpha: f32| {
        s.edit("pixels", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            *surface = Surface::new(surface.format());
            for p in [(0, 0), (299_999, 299_999)] {
                surface.fill_rect(Rect::new(p.0, p.1, p.0 + 1, p.1 + 1), &[1.0, 0.0, 0.0, alpha]);
            }
            Ok(())
        })
        .unwrap();
    };
    put(&mut s, -0.0);
    assert_eq!(message(&s), Some(DUST_AND_SCRATCHES_EMPTY));
    put(&mut s, f32::NAN);
    assert_eq!(message(&s), None, "a NaN alpha counts as content");
}
