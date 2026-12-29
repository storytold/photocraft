//! #29484: Diffuse on an empty pixel layer stops with the reference's message, in every mode, before it edits anything:
//! no history state, the document unchanged, a floating selection left floating, and Last Filter keeps the filter used
//! before. Last Filter repeating a Diffuse on an empty layer is refused the same way. A named `"layer"` is judged, not
//! the active one. A layer the Eraser cleared is empty; a layer with pixels, an opaque default pixel and no stored
//! tile, a targeted alpha channel and targeted colour channels work as before.

use serde_json::{Value, json};

use crate::Session;
use crate::filters::DIFFUSE_EMPTY;
use photocraft_doc::LayerId;

const DIFFUSE: &str = "filter.stylize.diffuse";

/// A white RGB document (its Background holds pixels) with an empty pixel layer "Empty" above it, active.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    s
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn background(s: &Session) -> LayerId {
    s.active().unwrap().doc.layers[0].id
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// `id` with `params` is refused with Diffuse's message and changes nothing.
fn refused(s: &mut Session, id: &str, params: Value) {
    let (before, past) = (s.active().unwrap().doc.clone(), steps(s));
    let err = s.execute(id, params.clone()).expect_err(&format!("{id} {params}: refused")).to_string();
    assert!(err.ends_with(DIFFUSE_EMPTY), "{id} {params}: {err}");
    assert_eq!(steps(s), past, "{id} {params}: no history state");
    assert!(s.active().unwrap().doc == before, "{id} {params}: the document is unchanged");
}

#[test]
fn every_mode_is_refused_on_an_empty_layer() {
    for mode in ["normal", "darkenOnly", "lightenOnly", "anisotropic"] {
        let mut s = session();
        refused(&mut s, DIFFUSE, json!({"mode": mode}));
    }
}

#[test]
fn last_filter_keeps_the_filter_used_before() {
    let mut s = session();
    let bg = background(&s);
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2, "layer": bg.0})).unwrap();
    refused(&mut s, DIFFUSE, json!({}));
    assert_eq!(crate::filters::last_filter(&s).map(|(id, _)| id).as_deref(), Some("filter.blur.gaussianBlur"));
}

#[test]
fn last_filter_repeating_diffuse_on_an_empty_layer_is_refused() {
    let mut s = session();
    let bg = background(&s);
    s.execute(DIFFUSE, json!({"layer": bg.0})).unwrap();
    refused(&mut s, "filter.lastFilter", json!({}));
}

#[test]
fn a_named_layer_is_judged_not_the_active_one() {
    let mut s = session();
    let (empty, bg) = (active(&s), background(&s));
    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
    assert_eq!(active(&s), bg);
    refused(&mut s, DIFFUSE, json!({"layer": empty.0}));
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    let past = steps(&s);
    s.execute(DIFFUSE, json!({"layer": bg.0})).unwrap();
    assert_eq!(steps(&s), past + 1, "a named layer with pixels runs from an empty active layer");
}

#[test]
fn a_layer_with_pixels_and_a_targeted_alpha_channel_work_as_before() {
    let mut s = session();
    let bg = background(&s);
    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
    let past = steps(&s);
    s.execute(DIFFUSE, json!({})).unwrap();
    assert_eq!(steps(&s), past + 1, "a layer with pixels");
    let mut s = session();
    s.execute("channel.new", json!({})).unwrap();
    let past = steps(&s);
    s.execute(DIFFUSE, json!({})).unwrap();
    assert_eq!(steps(&s), past + 1, "an alpha channel targeted on an empty layer");
}

#[test]
fn targeted_colour_channels_on_an_empty_layer_work_as_before() {
    for params in [json!({"target": {"color": 0}}), json!({"target": {"colors": [0, 2]}})] {
        let mut s = session();
        let past = steps(&s);
        s.execute(DIFFUSE, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
        assert_eq!(steps(&s), past + 1, "{params}");
    }
    // Selected in the Channels panel, the call names no target.
    let mut s = session();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    let past = steps(&s);
    s.execute(DIFFUSE, json!({})).unwrap();
    assert_eq!(steps(&s), past + 1, "one colour channel selected in the panel");
}

#[test]
fn a_moved_floating_selection_stays_floating() {
    let mut s = session();
    // An empty layer's pixels cannot float (#27188); its mask can.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 3, "target": "mask"})).unwrap();
    let float = crate::float_cmds::floating(s.active().unwrap()).expect("the moved piece floats").clone();
    refused(&mut s, DIFFUSE, json!({}));
    let pending = crate::float_cmds::floating(s.active().unwrap()).expect("the piece still floats");
    assert_eq!((pending.layer, pending.offset), (float.layer, float.offset));
}

/// Replaces the surface of the layer `id` with `surface`.
fn set_surface(s: &mut Session, id: LayerId, surface: photocraft_raster::Surface) {
    s.edit("setup", |doc, _| {
        *doc.layer_mut(id).unwrap().surface_mut().unwrap() = surface;
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_layer_the_eraser_cleared_is_refused() {
    let mut s = session();
    let id = active(&s);
    // Stored colour with alpha 0: what the Eraser leaves behind.
    s.edit("setup", |doc, _| {
        let b = doc.bounds();
        let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data: Vec<_> = (0..b.width() * b.height()).flat_map(|_| photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 0.0])).collect();
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    assert!(!s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds().is_empty(), "the colour bytes are stored");
    refused(&mut s, DIFFUSE, json!({}));
}

#[test]
fn a_layer_with_an_opaque_default_pixel_and_no_tile_runs() {
    let mut s = session();
    let id = active(&s);
    let fmt = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().format();
    set_surface(&mut s, id, photocraft_raster::Surface::with_default(fmt, &[0.2, 0.4, 0.6, 1.0]));
    let past = steps(&s);
    s.execute(DIFFUSE, json!({})).unwrap();
    assert_eq!(steps(&s), past + 1);
}
