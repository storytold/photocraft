//! One targeted ink, spot or alpha channel shares a foreground/background pair, every ink together
//! has another, and both are apart from the pixel pair (#28469).

use serde_json::json;

use crate::{Session, ToolState};

const PIXELS: [[f32; 4]; 2] = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]];
const SINGLE: [[f32; 4]; 2] = [[0.25, 0.25, 0.25, 1.0], [0.75, 0.75, 0.75, 1.0]];
const SEVERAL: [[f32; 4]; 2] = [[0.5, 0.5, 0.5, 1.0], [0.125, 0.125, 0.125, 1.0]];

fn pair(s: &Session) -> [[f32; 4]; 2] {
    [s.tools.foreground, s.tools.background]
}

fn run(s: &mut Session, id: &str, params: serde_json::Value) {
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn set(s: &mut Session, [foreground, background]: [[f32; 4]; 2]) {
    run(s, "tools.setColors", json!({"foreground": foreground, "background": background}));
}

#[test]
fn a_single_channel_and_every_ink_have_their_own_pairs_in_every_document() {
    let mut s = crate::session();
    // Tab 0: RGB with a spot and an alpha channel. Tab 1: Multichannel.
    run(&mut s, "file.new", json!({"width": 8, "height": 8}));
    set(&mut s, PIXELS);
    run(&mut s, "channel.new", json!({"name": "Alpha 1"}));
    run(&mut s, "channel.newSpot", json!({"name": "Ink", "color": "#000000", "solidity": 0}));
    run(&mut s, "channel.target", json!({"channel": "Ink"}));
    run(&mut s, "tools.defaultColors", json!({}));
    assert_eq!(pair(&s), ToolState::MASK_COLORS, "D on one spot channel");
    run(&mut s, "tools.swapColors", json!({}));
    let [white, black] = ToolState::MASK_COLORS;
    assert_eq!(pair(&s), [black, white], "X swaps the shown pair");
    set(&mut s, SINGLE);
    run(&mut s, "channel.target", json!({"channel": "Alpha 1"}));
    assert_eq!(pair(&s), SINGLE, "an alpha channel shares the spot channel's pair");
    run(&mut s, "channel.target", json!({"channel": "composite"}));
    assert_eq!(pair(&s), PIXELS);

    run(&mut s, "file.new", json!({"width": 8, "height": 8}));
    run(&mut s, "image.mode.multichannel", json!({}));
    run(&mut s, "channel.target", json!({"channel": 1}));
    assert_eq!(pair(&s), SINGLE, "one ink shares it too, in another document");
    run(&mut s, "channel.target", json!({"channel": "composite"}));
    assert!(s.active().unwrap().channel_view.all_inks);
    assert_eq!(pair(&s), ToolState::PIXEL_COLORS, "every ink starts black over white");
    set(&mut s, SEVERAL);

    // Quick Mask keeps its own pair, and leaving it targets every ink again.
    run(&mut s, "select.editInQuickMaskMode", json!({"on": true}));
    assert_eq!(pair(&s), ToolState::MASK_COLORS);
    assert_eq!(s.tools.outer_pair().0, PIXELS, "the stored pair is the pixel pair");
    run(&mut s, "select.editInQuickMaskMode", json!({"on": false}));
    assert_eq!(pair(&s), SEVERAL);
    assert_eq!(s.tools.outer_pair().0, PIXELS, "also with every ink targeted");

    s.set_active(0);
    assert_eq!(pair(&s), PIXELS, "the RGB document's composite");
    s.set_active(1);
    assert_eq!(pair(&s), SEVERAL);
    run(&mut s, "tools.defaultColors", json!({}));
    assert_eq!(pair(&s), ToolState::PIXEL_COLORS, "D on every ink");
    run(&mut s, "channel.target", json!({"channel": 0}));
    assert_eq!(pair(&s), SINGLE, "D on every ink left the single-channel pair alone");
}

#[test]
fn a_grayscale_document_converted_to_multichannel_has_one_ink_on_the_single_channel_pair() {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 8, "height": 8, "mode": "grayscale", "depth": 8}));
    set(&mut s, PIXELS);
    run(&mut s, "image.mode.multichannel", json!({}));
    let st = s.active().unwrap();
    assert!(st.channel_view.all_inks, "the conversion targets every ink, which is one");
    assert_eq!(st.doc.channels.iter().filter(|c| c.spot.is_some()).count(), 1);
    run(&mut s, "tools.defaultColors", json!({}));
    assert_eq!(pair(&s), ToolState::MASK_COLORS, "D on the lone ink gives white over black");
    set(&mut s, SINGLE);
    run(&mut s, "channel.target", json!({"channel": 0}));
    assert_eq!(pair(&s), SINGLE, "targeting that ink keeps the same pair");
    run(&mut s, "tools.defaultColors", json!({}));
    assert_eq!(pair(&s), ToolState::MASK_COLORS);
}

#[test]
fn each_pair_keeps_the_model_it_was_picked_in() {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 8, "height": 8}));
    run(&mut s, "channel.newSpot", json!({"name": "Ink", "color": "#000000", "solidity": 0}));
    run(&mut s, "file.new", json!({"width": 8, "height": 8}));
    run(&mut s, "image.mode.multichannel", json!({}));
    run(&mut s, "file.new", json!({"width": 8, "height": 8}));
    // Black in every pair, so only the kept hue tells them apart.
    let pick = |s: &mut Session, hue: f32| run(s, "tools.setColors", json!({"foreground": "#000000", "foregroundHsb": [hue, 100.0, 0.0]}));
    let picked = |s: &Session| s.tools.picked_role_model(0).map(|(_, values)| values[0]);
    let quick_mask = |s: &mut Session, on: bool| run(s, "select.editInQuickMaskMode", json!({"on": on}));

    pick(&mut s, 10.0);
    s.set_active(0);
    run(&mut s, "channel.target", json!({"channel": "Ink"}));
    assert_eq!(picked(&s), None, "the single-channel pair has no pick of its own yet");
    pick(&mut s, 20.0);
    run(&mut s, "channel.target", json!({"channel": "composite"}));
    assert_eq!(picked(&s), Some(10.0), "the image's pick is back after one spot channel");

    s.set_active(1);
    assert_eq!(picked(&s), None);
    pick(&mut s, 30.0);
    quick_mask(&mut s, true);
    assert_eq!(picked(&s), None);
    pick(&mut s, 40.0);
    quick_mask(&mut s, false);
    assert_eq!(picked(&s), Some(30.0), "every ink");

    // Target changes while Quick Mask holds the current pair move the pairs that are aside.
    s.set_active(2);
    quick_mask(&mut s, true);
    assert_eq!(picked(&s), Some(40.0));
    assert!(s.tools.target_mask(true));
    assert_eq!(picked(&s), Some(40.0));
    quick_mask(&mut s, false);
    assert_eq!(picked(&s), Some(20.0), "the mask pair is the single-channel one");
    assert!(s.tools.target_mask(false));
    assert_eq!(picked(&s), Some(10.0));
}
