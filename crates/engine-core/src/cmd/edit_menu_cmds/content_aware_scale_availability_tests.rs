//! #30944: when Content-Aware Scale is available, by the layer's locks, a targeted layer mask and an Indexed Color
//! document, measured in the reference application.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::channel_cmds::ChannelTarget;

const SCALE: &str = "edit.contentAwareScale";
const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 200, y1: 100 };

/// The issue's document: 200 x 100 px, RGB, 8 bit, white Background; layer "L" (active) with a red square
/// 20,20-80,80 and a blue one 120,20-180,80.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "L"})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        let surface = doc.layer_mut(layer).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(20, 20, 80, 80), &[1.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(120, 20, 180, 80), &[0.0, 0.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    (s, layer)
}

fn lock(s: &mut Session, locks: Value) {
    s.execute("layer.lockLayers", locks).unwrap();
}

fn select(s: &mut Session) {
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 80, "height": 80})).unwrap();
}

fn pixels(s: &Session, id: LayerId) -> Vec<f32> {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().read_region(CANVAS)
}

/// The menu entry is greyed, and the command (with and without the open box's `layer`) refuses with `reason` in its
/// message, leaving the pixels and the history as they were.
fn assert_refused(s: &mut Session, id: LayerId, reason: &str, case: &str) {
    let why = s.disabled_reason(SCALE).unwrap_or_else(|| panic!("{case}: the entry is greyed"));
    assert!(why.contains(reason), "{case}: the reason says {reason:?}: {why}");
    let (before, steps) = (pixels(s, id), s.active().unwrap().history.entries());
    for params in [json!({"scaleX": 50}), json!({"scaleX": 50, "layer": id.0})] {
        let error = s.execute(SCALE, params.clone()).unwrap_err().to_string();
        assert!(error.contains(reason), "{case} {params}: the refusal says {reason:?}: {error}");
        assert_eq!(pixels(s, id), before, "{case} {params}: pixels unchanged");
        assert_eq!(s.active().unwrap().history.entries(), steps, "{case} {params}: no history step");
    }
}

/// The menu entry is live and both the command and the open box's commit (naming the layer) scale the layer, each on
/// a fresh copy of the issue's document that `setup` prepares.
fn assert_scales(setup: impl Fn(&mut Session), case: &str) {
    for params in [json!({"scaleX": 50}), json!({"scaleX": 50, "layer": null})] {
        let (mut s, id) = session();
        setup(&mut s);
        assert!(s.is_enabled(SCALE), "{case}: the entry is live: {:?}", s.disabled_reason(SCALE));
        let mut params = params.clone();
        if params.get("layer").is_some() {
            params["layer"] = json!(id.0);
        }
        let (before, steps) = (pixels(&s, id), s.active().unwrap().history.entries().len());
        s.execute(SCALE, params.clone()).unwrap_or_else(|e| panic!("{case} {params}: {e}"));
        assert_ne!(pixels(&s, id), before, "{case} {params}: the layer is scaled");
        assert_eq!(s.active().unwrap().history.entries().len(), steps + 1, "{case} {params}: one history step");
    }
}

#[test]
fn lock_position_without_a_selection_is_refused() {
    let (mut s, id) = session();
    lock(&mut s, json!({"position": true}));
    assert_refused(&mut s, id, "locked", "Lock position");
}

#[test]
fn lock_image_pixels_without_a_selection_scales() {
    assert_scales(|s| lock(s, json!({"pixels": true})), "Lock image pixels");
}

#[test]
fn lock_transparent_pixels_stays_available() {
    assert_scales(|s| lock(s, json!({"transparency": true})), "Lock transparent pixels");
    assert_scales(
        |s| {
            lock(s, json!({"transparency": true}));
            select(s);
        },
        "Lock transparent pixels, selection",
    );
}

#[test]
fn lock_all_stays_refused() {
    let (mut s, id) = session();
    lock(&mut s, json!({"all": true}));
    assert_refused(&mut s, id, "locked", "Lock all");
    select(&mut s);
    assert_refused(&mut s, id, "locked", "Lock all, selection");
}

/// Not measured with a selection: the locks keep today's states, which are Warp's and Free Transform's (#28136).
#[test]
fn with_a_selection_the_locks_keep_their_states() {
    let (mut s, id) = session();
    select(&mut s);
    lock(&mut s, json!({"pixels": true}));
    assert_refused(&mut s, id, "locked", "Lock image pixels, selection");
    assert_scales(
        |s| {
            select(s);
            lock(s, json!({"position": true}));
        },
        "Lock position, selection",
    );
}

#[test]
fn a_targeted_layer_mask_is_refused_and_the_pixels_of_a_masked_layer_scale() {
    let (mut s, id) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.active_mut().unwrap().channel_view.target = ChannelTarget::LayerMask;
    assert_refused(&mut s, id, "mask", "mask targeted");
    assert_scales(
        |s| {
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            s.active_mut().unwrap().channel_view.target = ChannelTarget::Composite;
        },
        "mask on the layer, pixels targeted",
    );
}

#[test]
fn an_indexed_color_document_is_refused_with_or_without_a_selection() {
    let (mut s, _) = session();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    assert_refused(&mut s, id, "Indexed Color", "Indexed Color");
    select(&mut s);
    assert_refused(&mut s, id, "Indexed Color", "Indexed Color, selection");
}

/// What this issue doesn't touch: a plain layer scales, with a selection too.
#[test]
fn an_unlocked_layer_keeps_scaling() {
    assert_scales(|_| {}, "no lock");
    assert_scales(select, "no lock, selection");
}

/// The Background keeps its rule, which this issue doesn't touch: Lock image pixels refuses it with or without a
/// selection, its own position lock doesn't stop a scale of selected pixels.
#[test]
fn the_background_keeps_its_lock_rule() {
    let (mut s, _) = session();
    let background = s.active().unwrap().doc.layers[0].id;
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    select(&mut s);
    assert!(s.is_enabled(SCALE), "a selection on the Background: {:?}", s.disabled_reason(SCALE));
    s.execute(SCALE, json!({"scaleX": 50})).unwrap();
    s.edit("lock", |doc, _| {
        doc.layer_mut(background).unwrap().locks.pixels = true;
        Ok(())
    })
    .unwrap();
    assert_refused(&mut s, background, "locked", "Background, Lock image pixels, selection");
    s.execute("select.deselect", json!({})).unwrap();
    assert_refused(&mut s, background, "locked", "Background, Lock image pixels");
}
