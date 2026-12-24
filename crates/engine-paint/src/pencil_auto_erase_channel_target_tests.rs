//! #28558: with one or two colour channels targeted, Pencil Auto Erase compares only those channels and paints
//! the background's value for them. The expected 8-bit levels are measured in the reference application.

use photocraft_doc::Document;
use serde_json::{Value, json};

use super::LiveStroke;
use crate::Session;

const RED: &str = "#dc1e1e"; // 220, 30, 30
const WHITE: &str = "#ffffff";
/// Differs from white in every component of every mode: it takes some of all four inks.
const BROWN: &str = "#503c28";

/// A white document of `mode` and `depth` with an opaque pixel layer filled with `fill`.
fn session(mode: &str, depth: u32, fill: &str, foreground: &str, background: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": fill})).unwrap();
    s.execute("tools.setColors", json!({"foreground": foreground, "background": background})).unwrap();
    s
}

/// The stored components in the middle of the stroke, transparency last.
fn stored(s: &Session, doc: &Document) -> Vec<f32> {
    doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().pixel(12, 12)
}

/// One Auto Erase click on `target` (`None`: what the Channels panel targets). The live stroke must show what
/// the command commits.
fn click(s: &mut Session, target: Option<&Value>) -> Vec<f32> {
    let mut p = json!({"points": [[12, 12]], "size": 3, "autoErase": true});
    if let Some(target) = target {
        p["target"] = target.clone();
    }
    let live = LiveStroke::begin_with(s, "paint.pencil", &p).unwrap();
    let preview = stored(s, &live.doc);
    s.execute("paint.pencil", p).unwrap();
    let committed = stored(s, &s.active().unwrap().doc);
    assert_eq!(preview, committed, "live and committed pixels");
    committed
}

fn levels(px: &[f32]) -> Vec<u8> {
    px.iter().take(3).map(|v| (v * 255.0).round() as u8).collect()
}

fn three_clicks(s: &mut Session, target: Option<&Value>) -> [Vec<u8>; 3] {
    [(); 3].map(|()| levels(&click(s, target)))
}

#[test]
fn one_rgb8_channel_switches_between_the_grey_levels() {
    let mut s = session("rgb", 8, WHITE, RED, WHITE);
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    assert_eq!(three_clicks(&mut s, None), [[87, 255, 255], [255, 255, 255], [87, 255, 255]]);
    // The background is painted as its grey level too, so a stroke after a swap finds it.
    let mut s = session("rgb", 8, WHITE, RED, "#1e78c8");
    let target = json!({"color": 0});
    assert_eq!(three_clicks(&mut s, Some(&target)), [[87, 255, 255], [102, 255, 255], [87, 255, 255]]);
    click(&mut s, Some(&target));
    s.execute("tools.setColors", json!({"foreground": "#1e78c8", "background": RED})).unwrap();
    assert_eq!(levels(&click(&mut s, Some(&target))), [87, 255, 255]);
}

#[test]
fn two_rgb8_channels_switch_between_the_components() {
    let mut s = session("rgb", 8, WHITE, RED, WHITE);
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    s.execute("channel.target", json!({"channel": "green", "extend": true})).unwrap();
    assert_eq!(three_clicks(&mut s, None), [[220, 30, 255], [255, 255, 255], [220, 30, 255]]);
}

#[test]
fn both_targeted_channels_must_match() {
    let target = json!({"colors": [0, 1]});
    // Red matches, Green is one level off: the foreground is painted.
    let mut s = session("rgb", 8, "#dc1f00", RED, WHITE);
    assert_eq!(levels(&click(&mut s, Some(&target))), [220, 30, 0]);
    // Both match, Blue does not count.
    assert_eq!(levels(&click(&mut s, Some(&target))), [255, 255, 0]);
}

#[test]
fn lab8_a_and_b_switch() {
    let mut s = session("lab", 8, WHITE, RED, WHITE);
    let ab = three_clicks(&mut s, Some(&json!({"colors": [1, 2]}))).map(|px| [px[1], px[2]]);
    assert_eq!(ab, [[197, 180], [128, 128], [197, 180]]);
}

/// What the Pencil without Auto Erase writes with `colour` into a white layer's `target`.
fn plain(mode: &str, depth: u32, colour: &str, target: &Value) -> Vec<f32> {
    let mut s = session(mode, depth, WHITE, colour, WHITE);
    s.execute("paint.pencil", json!({"points": [[12, 12]], "size": 3, "target": target})).unwrap();
    stored(&s, &s.active().unwrap().doc)
}

/// The levels of #28557 with Auto Erase on, and the background's level in the same scale.
#[test]
fn one_channel_outside_rgb8_switches_between_the_grey_levels() {
    for (mode, depth, full, want) in [("rgb", 16, 65535.0, 22360.0), ("rgb", 32, 1.0, 0.3412), ("lab", 8, 255.0, 87.0), ("lab", 16, 65535.0, 22360.0)] {
        let mut s = session(mode, depth, WHITE, RED, "#1e78c8");
        let target = json!({"color": 0});
        let [first, second, third] = [(); 3].map(|()| click(&mut s, Some(&target)));
        assert!((first[0] * full - want).abs() <= full * 0.0002, "{mode}/{depth}: {}", first[0] * full);
        assert_eq!(second, plain(mode, depth, "#1e78c8", &target), "{mode}/{depth}: the background's level");
        assert_eq!(third, first, "{mode}/{depth}");
    }
}

/// The live stroke decides in the document's own CMYK profile, as the command does.
#[test]
fn a_cmyk_document_with_its_own_profile_switches() {
    for target in [None, Some(json!({"color": 0})), Some(json!({"colors": [0, 1]}))] {
        let mut s = session("cmyk", 8, WHITE, BROWN, WHITE);
        let untagged = click(&mut s, target.as_ref());
        let mut s = session("cmyk", 8, WHITE, BROWN, WHITE);
        std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = Some(craft_cms::Builtin::CoatedFogra39.profile().to_bytes());
        let [first, second, third] = [(); 3].map(|()| click(&mut s, target.as_ref()));
        // One ink holds a level in the working gray, whatever the profile.
        if target != Some(json!({"color": 0})) {
            assert_ne!(first, untagged, "{target:?}: the profile gives other inks");
        }
        assert_ne!(second, first, "{target:?}: the second click");
        assert_eq!(third, first, "{target:?}: the third click");
    }
}

#[test]
fn other_modes_and_depths_switch_and_keep_the_untargeted_components() {
    let one = |n: usize| (0..n).map(|i| vec![i]).collect::<Vec<_>>();
    let cases = [
        ("rgb", 16, [one(3), vec![vec![0, 1]]].concat()),
        ("rgb", 32, [one(3), vec![vec![1, 2]]].concat()),
        ("cmyk", 8, [one(4), vec![vec![0, 1], vec![1, 3]]].concat()),
        ("cmyk", 16, [one(4), vec![vec![0, 1]]].concat()),
        ("cmyk", 32, [one(4), vec![vec![0, 1]]].concat()),
        ("lab", 8, one(3)),
        ("lab", 16, one(3)),
        ("lab", 32, one(3)),
    ];
    for (mode, depth, targets) in cases {
        for colors in targets {
            let what = format!("{mode}/{depth} {colors:?}");
            let mut s = session(mode, depth, WHITE, BROWN, WHITE);
            let white = stored(&s, &s.active().unwrap().doc);
            let target = json!({"colors": colors});
            let [first, second, third] = [(); 3].map(|()| click(&mut s, Some(&target)));
            for (i, start) in white.iter().enumerate() {
                assert_eq!(first[i] != *start, colors.contains(&i), "{what}: component {i} after the first click");
            }
            assert_eq!(second, plain(mode, depth, WHITE, &target), "{what}: what the background colour writes there");
            assert_ne!(second, first, "{what}: the second click");
            assert_eq!(third, first, "{what}: the foreground colour again");
        }
    }
}

#[test]
fn the_composite_masks_and_three_of_four_channels_compare_the_whole_pixel() {
    let mut s = session("rgb", 8, WHITE, RED, WHITE);
    assert_eq!(three_clicks(&mut s, None), [[220, 30, 30], [255, 255, 255], [220, 30, 30]]);
    // Only Blue differs from the foreground.
    let mut s = session("rgb", 8, "#dc1eff", RED, WHITE);
    assert_eq!(levels(&click(&mut s, None)), [220, 30, 30]);
    // Not measured: with three of the four inks the untargeted one still counts.
    let mut s = session("cmyk", 8, WHITE, BROWN, WHITE);
    let target = json!({"colors": [0, 1, 2]});
    let first = click(&mut s, Some(&target));
    assert_eq!(click(&mut s, Some(&target)), first);

    for target in ["mask", "alpha"] {
        let mut s = session("rgb", 8, WHITE, RED, WHITE);
        let target = if target == "mask" {
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            json!("mask")
        } else {
            s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
            json!({"channel": 0})
        };
        // Masks and channels keep a colour pair of their own.
        s.execute("tools.setColors", json!({"foreground": RED, "background": WHITE})).unwrap();
        let mut paint = || {
            s.execute("paint.pencil", json!({"points": [[12, 12]], "size": 3, "autoErase": true, "target": target})).unwrap();
            let st = s.active().unwrap();
            crate::channel_cmds::read_target_surface(&st.doc, st.active_layer, &json!({"target": target})).unwrap().sample_channel(12, 12, 0)
        };
        let [first, second, third] = [(); 3].map(|()| paint());
        assert!(first < 1.0, "{target}: the foreground");
        assert_eq!((second, third), (1.0, first), "{target}");
    }
}
