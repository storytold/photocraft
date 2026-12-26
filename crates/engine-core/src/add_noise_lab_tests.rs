//! #27284: Add Noise with Monochromatic on changes only the lightness of a Lab document, so a
//! neutral gray gets no coloured grain.

use photocraft_doc::{ColorMode, LayerContent};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::channel_cmds::ChannelTarget;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 32, y1: 32 };
const MIDDLE: f32 = 128.0 / 255.0;

/// A half transparent layer with `MIDDLE` in every colour channel: in Lab a neutral gray.
fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("gray", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let mut pixel = vec![MIDDLE; surface.channels()];
        *pixel.last_mut().unwrap() = 0.5;
        surface.fill_rect(CANVAS, &pixel);
        Ok(())
    })
    .unwrap();
    s
}

/// The active layer's channels, alpha last, each as its own list of samples.
fn planes(s: &Session) -> Vec<Vec<f32>> {
    let state = s.active().unwrap();
    let surface = state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap();
    let pixels = surface.read_region(CANVAS);
    (0..surface.channels()).map(|c| pixels.iter().skip(c).step_by(surface.channels()).copied().collect()).collect()
}

fn add_noise(s: &mut Session, distribution: &str, monochromatic: bool, target: Option<Value>) {
    let mut params = json!({"amount": 25, "distribution": distribution, "monochromatic": monochromatic, "seed": 3});
    if let Some(target) = target {
        params["target"] = target;
    }
    s.execute("filter.noise.addNoise", params).unwrap();
}

#[test]
fn monochromatic_noise_in_lab_changes_only_the_lightness() {
    for depth in [8, 16] {
        for distribution in ["uniform", "gaussian"] {
            let mut s = session("lab", depth);
            let before = planes(&s);
            add_noise(&mut s, distribution, true, None);
            let after = planes(&s);
            assert_ne!(after[0], before[0], "{depth}-bit {distribution}: the lightness is noisy");
            assert_eq!(after[1..], before[1..], "{depth}-bit {distribution}: a, b and the alpha stay");
        }
    }
}

#[test]
fn coloured_noise_in_lab_still_changes_every_channel_on_its_own() {
    let mut s = session("lab", 8);
    let before = planes(&s);
    add_noise(&mut s, "uniform", false, None);
    let after = planes(&s);
    for c in 0..3 {
        assert_ne!(after[c], before[c], "channel {c}");
    }
    assert_ne!(after[1], after[2], "a and b have their own noise");
    assert_eq!(after[3], before[3], "the alpha stays");
}

/// Without L among the targeted channels there is no lightness to change. The noise then goes into
/// the channels that are targeted, the same in each, as before.
#[test]
fn a_targeted_a_or_b_channel_still_gets_the_monochromatic_noise() {
    for depth in [8, 16] {
        let mut whole = session("lab", depth);
        add_noise(&mut whole, "uniform", true, None);
        let noise = &planes(&whole)[0];
        for (target, noisy) in [(json!({"color": 1}), [1].as_slice()), (json!({"color": 2}), &[2]), (json!({"colors": [1, 2]}), &[1, 2])] {
            let mut s = session("lab", depth);
            let before = planes(&s);
            add_noise(&mut s, "uniform", true, Some(target.clone()));
            for (c, plane) in planes(&s).iter().enumerate() {
                assert_eq!(plane, if noisy.contains(&c) { noise } else { &before[c] }, "{depth}-bit {target}: channel {c}");
            }
        }
        // Targeted in the Channels panel instead of named in the call.
        let mut s = session("lab", depth);
        s.active_mut().unwrap().channel_view.target = ChannelTarget::Color(1);
        add_noise(&mut s, "uniform", true, None);
        let after = planes(&s);
        assert!(after[1] == *noise && after[0].iter().chain(&after[2]).all(|v| (v - MIDDLE).abs() < 1e-4), "{depth}-bit");
    }
}

/// With L targeted together with a or b, only L gets the noise: the same as on the whole layer.
#[test]
fn a_targeted_lightness_with_a_or_b_gets_the_noise_in_the_lightness_alone() {
    for depth in [8, 16] {
        let mut whole = session("lab", depth);
        add_noise(&mut whole, "uniform", true, None);
        let noise = &planes(&whole)[0];
        for target in [json!({"colors": [0, 1]}), json!({"colors": [0, 2]}), json!({"colors": [0, 1, 2]})] {
            let mut s = session("lab", depth);
            let before = planes(&s);
            add_noise(&mut s, "uniform", true, Some(target.clone()));
            let after = planes(&s);
            assert_ne!(after[0], before[0], "{depth}-bit {target}: the lightness is noisy");
            assert_eq!(after[0], *noise, "{depth}-bit {target}: the lightness gets what it gets on the whole layer");
            assert_eq!(after[1..], before[1..], "{depth}-bit {target}: a, b and the alpha stay");
        }
    }
}

#[test]
fn the_other_modes_keep_one_noise_for_every_colour_channel() {
    for mode in ["rgb", "grayscale", "cmyk"] {
        let mut s = session(mode, 8);
        let before = planes(&s);
        add_noise(&mut s, "gaussian", true, None);
        let after = planes(&s);
        let (alpha, colours) = after.split_last().unwrap();
        assert_ne!(colours[0], before[0], "{mode}");
        assert!(colours.iter().all(|c| *c == colours[0]), "{mode}: the same noise in every channel");
        assert_eq!(Some(alpha), before.last(), "{mode}: the alpha stays");
    }
}

/// A smart filter runs in the document's own mode.
#[test]
fn a_monochromatic_smart_filter_in_lab_changes_only_the_lightness() {
    let mut s = session("lab", 8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let rendered = |s: &Session| {
        let state = s.active().unwrap();
        let LayerContent::Smart(object) = &state.doc.layer(state.active_layer.unwrap()).unwrap().content else { panic!("not a smart object") };
        let surface = object.cache.as_ref().unwrap();
        assert_eq!(surface.format().mode, ColorMode::Lab);
        (object.smart_filters.len(), surface.read_region(CANVAS))
    };
    let (_, before) = rendered(&s);
    add_noise(&mut s, "uniform", true, None);
    let (filters, after) = rendered(&s);
    assert_eq!(filters, 1);
    let channel = |pixels: &[f32], c: usize| pixels.iter().skip(c).step_by(4).copied().collect::<Vec<f32>>();
    assert_ne!(channel(&after, 0), channel(&before, 0), "the lightness is noisy");
    assert!((1..4).all(|c| channel(&after, c) == channel(&before, c)), "a, b and the alpha stay");
}
