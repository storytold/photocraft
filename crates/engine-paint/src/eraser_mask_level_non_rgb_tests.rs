//! #28505: erasing on a layer mask in an 8-bit Grayscale, Duotone, CMYK or Lab document writes the background
//! colour's level in the working gray space. The expected levels are measured in the reference application.

use craft_cms::Builtin;
use serde_json::{Value, json};

use super::LiveStroke;
use crate::Session;
use crate::color_cmds::ColorExt;

/// An 8- or 16-bit document made under the working gray `gray`.
fn document(mode: &str, depth: u32, gray: Builtin) -> Session {
    let mut s = crate::session();
    s.color_mut().settings.working_gray = gray.id().into();
    let made = if mode == "duotone" { "grayscale" } else { mode };
    s.execute("file.new", json!({"width": 32, "height": 32, "mode": made, "depth": depth, "background": "white"})).unwrap();
    if mode == "duotone" {
        s.execute("image.mode.duotone", json!({"type": "duotone"})).unwrap();
    }
    s
}

fn with_mask(mut s: Session, layer: &str) -> Session {
    s.execute(layer, json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s
}

/// The levels (of 255) in the middle of one Eraser click with background 0,200,0, and outside of it. The live stroke
/// must show what the command commits.
fn erase(s: &mut Session, target: Value) -> (f32, f32) {
    s.tools.background = [0.0, 200.0 / 255.0, 0.0, 1.0];
    let p = json!({"points": [[12, 12]], "size": 9, "hardness": 1.0, "opacity": 1.0, "flow": 1.0, "erase": true, "target": target, "seed": 5});
    let sample = |s: &Session, doc: &photocraft_doc::Document, x| {
        crate::channel_cmds::read_target_surface(doc, s.active().unwrap().active_layer, &p).unwrap().sample_channel(x, 12, 0) * 255.0
    };
    let live = LiveStroke::begin_with(s, "paint.stroke", &p).unwrap();
    let preview = sample(s, &live.doc, 12);
    s.execute("paint.stroke", p.clone()).unwrap();
    let doc = &s.active().unwrap().doc;
    let committed = sample(s, doc, 12);
    assert_eq!(preview, committed, "live and committed pixels");
    (committed, sample(s, doc, 28))
}

#[track_caller]
fn assert_level(got: f32, want: f32, what: &str) {
    assert!((got - want).abs() <= 1.01, "{what}: want {want}, got {got}");
}

#[test]
fn a_layer_mask_takes_the_level_in_the_working_gray() {
    let dot_gain = ["duotone", "cmyk", "lab"].map(|mode| (mode, Builtin::DotGain20Compat, 153.0));
    let gamma = ["grayscale", "duotone", "cmyk", "lab"].map(|mode| (mode, Builtin::GrayGamma22, 171.0));
    let rgb = [Builtin::DotGain20Compat, Builtin::GrayGamma22].map(|gray| ("rgb", gray, 118.0));
    for (mode, gray, want) in dot_gain.into_iter().chain(gamma).chain(rgb) {
        let mut s = with_mask(document(mode, 8, gray), "layer.new.layer");
        let (inside, outside) = erase(&mut s, json!("mask"));
        assert_level(inside, want, &format!("{mode}, {}", gray.id()));
        assert_eq!(outside, 255.0, "{mode}: outside the click");
    }
}

/// The cases the reference was not measured in keep the level they had before #28505.
#[test]
fn unmeasured_cases_keep_their_level() {
    let gamma = Builtin::GrayGamma22;
    let mut s = with_mask(document("grayscale", 8, Builtin::DotGain20Compat), "layer.new.layer");
    assert_level(erase(&mut s, json!("mask")).0, 173.0, "Grayscale in Dot Gain 20 %");

    let mut s = with_mask(document("grayscale", 8, gamma), "layer.new.layer");
    s.execute("edit.assignProfile", json!({"profile": gamma.id()})).unwrap();
    s.color_mut().settings.working_gray = Builtin::DotGain20Compat.id().into();
    assert_level(erase(&mut s, json!("mask")).0, 118.0, "Grayscale in another profile than the working gray");

    for mode in ["cmyk", "lab"] {
        let mut s = with_mask(document(mode, 16, gamma), "layer.new.layer");
        assert_level(erase(&mut s, json!("mask")).0, 118.0, &format!("{mode}, 16 bit"));

        let mut s = with_mask(document(mode, 8, gamma), "layer.new.group");
        assert_level(erase(&mut s, json!("mask")).0, 118.0, &format!("{mode}, group mask"));

        let mut s = document(mode, 8, gamma);
        s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
        assert_level(erase(&mut s, json!({"channel": 0})).0, 118.0, &format!("{mode}, alpha channel"));

        let mut s = document(mode, 8, gamma);
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        assert_level(erase(&mut s, json!("quickMask")).0, 118.0, &format!("{mode}, Quick Mask"));
    }
}
