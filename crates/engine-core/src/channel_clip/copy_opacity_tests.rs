//! A channel copied from a partly transparent layer pastes as strong as the layer is opaque (#29304).

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const SQUARE: Rect = Rect { x0: 20, y0: 10, x1: 40, y1: 30 };
const RED: f32 = 0.4;
const GREEN: f32 = 0.8;

fn run(s: &mut Session, id: &str, params: Value) {
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// An active layer `Top` that holds only a half transparent `SQUARE`.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 60, "height": 40, "depth": depth}));
    run(&mut s, "layer.new.layer", json!({"name": "Top"}));
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(SQUARE, &[RED, GREEN, 0.2, 0.5]);
        Ok(())
    })
    .unwrap();
    s
}

fn copy_all(s: &mut Session, target: Value) {
    run(s, "channel.target", target);
    run(s, "select.all", json!({}));
    run(s, "edit.copy", json!({}));
    run(s, "select.deselect", json!({}));
}

fn layer_pixel(s: &Session) -> Vec<f32> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().pixel(30, 20)
}

fn assert_near(got: f32, want: f32, what: &str) {
    assert!((got - want).abs() < 0.01, "{what}: {got}, expected {want}");
}

#[test]
fn a_half_transparent_layer_mixes_into_an_alpha_channel_by_half() {
    for depth in [8, 16, 32] {
        for (fill, old) in [("white", 1.0), ("black", 0.0)] {
            let mut s = session(depth);
            copy_all(&mut s, json!({"channel": "red"}));
            run(&mut s, "channel.new", json!({"fill": fill}));
            run(&mut s, "edit.paste", json!({}));
            let doc = &s.active().unwrap().doc;
            let what = format!("depth {depth}, into {fill}");
            assert_near(doc.channels[0].surface.sample_channel(30, 20, 0), (RED + old) / 2.0, &what);
            assert_near(doc.channels[0].surface.sample_channel(2, 2, 0), old, &what);
            assert_near(doc.selection.as_ref().unwrap().sample_channel(30, 20, 0), 0.5, &format!("{what}, selection"));
        }
    }
}

#[test]
fn a_half_transparent_layer_mixes_into_a_colour_channel_by_half() {
    let mut s = session(8);
    copy_all(&mut s, json!({"channel": "red"}));
    run(&mut s, "channel.target", json!({"channel": "green"}));
    run(&mut s, "edit.paste", json!({}));
    let p = layer_pixel(&s);
    assert_near(p[1], (RED + GREEN) / 2.0, "green");
    assert_near(p[3], 0.5, "the layer's own opacity stays");
}

#[test]
fn several_channels_of_a_half_transparent_layer_mix_in_by_half() {
    let mut s = session(8);
    copy_all(&mut s, json!({"colors": [0, 1]}));
    run(&mut s, "layer.new.layer", json!({}));
    crate::tests::fill_active(&mut s, None, "#000000");
    run(&mut s, "channel.target", json!({"colors": [0, 1]}));
    run(&mut s, "edit.paste", json!({}));
    let p = layer_pixel(&s);
    assert_near(p[0], RED / 2.0, "red");
    assert_near(p[1], GREEN / 2.0, "green");
}
