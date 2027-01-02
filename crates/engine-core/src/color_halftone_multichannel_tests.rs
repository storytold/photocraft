//! #27381: right after Image > Mode > Multichannel every ink is the target, and Color Halftone runs without a channel
//! picked first. It screens every ink with the same Max. Radius, the first ink at the angle of Channel 1, the second at
//! Channel 2, the third at Channel 3 and the fourth and later ones at Channel 4, and the dots are ink, as they are the
//! dark of a channel in RGB.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const COMMAND: &str = "filter.pixelate.colorHalftone";
const W: i32 = 64;
const H: i32 = 48;
/// How wide the black strip at the bottom and the white column at the right are: wider than a dot reaches.
const EDGE: i32 = 20;
/// How far from its own edge a pixel of the strip or the column is past the reach of the ramp's dots: three cells
/// at Max. Radius 5.
const REACH: i32 = 13;

/// The values every test enters: four different angles, none of them the defaults.
fn entered() -> Value {
    json!({"maxRadius": 5, "channel1": 15, "channel2": 75, "channel3": 0, "channel4": 30})
}

/// A white canvas with ramps in red (across) and green (down), a blue block, a black strip at the bottom (full ink in
/// every ink) and a white column at the right (no ink).
fn picture(s: &mut Session, depth: u32, mode: &str) {
    s.execute("file.new", json!({"width": W, "height": H, "depth": depth, "mode": mode, "background": "white"})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let format = surface.format();
        let mut pixels = Vec::new();
        for y in 0..H {
            for x in 0..W {
                let rgb = if y >= H - EDGE {
                    [0.0, 0.0, 0.0]
                } else if x >= W - EDGE {
                    [1.0, 1.0, 1.0]
                } else {
                    let blue = if (12..36).contains(&x) && (8..20).contains(&y) { 0.3 } else { 0.85 };
                    [x as f32 / (W - EDGE - 1) as f32, 1.0 - y as f32 / (H - EDGE - 1) as f32, blue]
                };
                pixels.extend(photocraft_raster::from_rgba(&format, [rgb[0], rgb[1], rgb[2], 1.0]));
            }
        }
        surface.write_region(Rect::new(0, 0, W, H), &pixels);
        Ok(())
    })
    .unwrap();
}

/// [`picture`] in RGB with an alpha channel holding a square, converted to Multichannel: three inks, then the alpha.
fn converted(depth: u32) -> Session {
    let mut s = crate::session();
    picture(&mut s, depth, "rgb");
    s.execute("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
    s.edit("square", |doc, _| {
        doc.channels[0].surface.fill_rect(Rect::new(6, 6, 30, 22), &[1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.active().unwrap().channel_view.all_inks, "the conversion targets every ink");
    s
}

/// [`picture`] converted to CMYK and then to Multichannel: four inks.
fn four_inks() -> Session {
    let mut s = crate::session();
    picture(&mut s, 8, "rgb");
    s.execute("image.mode.cmyk", json!({})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.channels.len(), 4);
    assert!(s.active().unwrap().channel_view.all_inks);
    s
}

fn channels(s: &Session) -> Vec<Vec<f32>> {
    let doc = &s.active().unwrap().doc;
    doc.channels.iter().map(|c| c.surface.read_region(doc.bounds())).collect()
}

fn steps_of(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// The largest difference between two channels.
fn largest_difference(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

/// The inks are what Color Halftone makes of the RGB picture before the conversion: Channel 1's dots are the first
/// ink's, at Channel 1's angle, and so on. A dot in the dark of a channel is ink after the conversion.
#[test]
fn every_ink_is_screened_at_its_own_channels_angle_as_the_rgb_picture_is() {
    for depth in [8, 16] {
        let mut rgb = crate::session();
        picture(&mut rgb, depth, "rgb");
        rgb.execute(COMMAND, entered()).unwrap();
        rgb.execute("image.mode.multichannel", json!({})).unwrap();
        let expected = channels(&rgb);

        let mut s = converted(depth);
        let before = channels(&s);
        assert!(s.is_enabled(COMMAND), "{depth}-bit: {:?}", s.disabled_reason(COMMAND));
        s.execute(COMMAND, entered()).unwrap_or_else(|e| panic!("{depth}-bit: {e}"));
        let after = channels(&s);
        let level = if depth == 8 { 1.0 / 255.0 } else { 1.0 / 65535.0 };
        for ink in 0..3 {
            assert_ne!(after[ink], before[ink], "{depth}-bit: ink {ink} is screened");
            let off = largest_difference(&after[ink], &expected[ink]);
            assert!(off <= level * 1.01, "{depth}-bit: ink {ink} is off by {off}");
        }
        assert_eq!(after[3], before[3], "{depth}-bit: the alpha channel stays");
        assert!(s.active().unwrap().doc.is_multichannel_inks_only(), "{depth}-bit: the Background row stays empty");
    }
}

/// An area with little ink gets small dots of ink, one with much ink large ones; an area without ink stays empty and a
/// fully inked one stays full.
#[test]
fn the_dots_are_ink_and_empty_and_full_areas_stay_as_they_are() {
    for depth in [8, 16, 32] {
        let mut s = converted(depth);
        s.execute(COMMAND, entered()).unwrap_or_else(|e| panic!("{depth}-bit: {e}"));
        let after = channels(&s);
        let at = |ink: usize, x: i32, y: i32| after[ink][(y * W + x) as usize];
        for ink in 0..3 {
            // The black strip at the bottom is full ink, the white column at the right no ink.
            let full: Vec<f32> = (0..W).flat_map(|x| (H - EDGE + REACH..H).map(move |y| (x, y))).map(|(x, y)| at(ink, x, y)).collect();
            let empty: Vec<f32> = (W - EDGE + REACH..W).flat_map(|x| (0..H - EDGE - REACH).map(move |y| (x, y))).map(|(x, y)| at(ink, x, y)).collect();
            // The full-size dots meet at the cells' corners, where a pixel is half covered: solid black in RGB keeps
            // those pixels too (the filter's dot size, not the inks). Every other pixel stays full.
            let below = full.iter().filter(|v| **v < 0.99).count();
            assert!(below * 20 < full.len(), "{depth}-bit ink {ink}: full stays full but at {below} of {} corners", full.len());
            assert!(full.iter().all(|v| *v > 0.5), "{depth}-bit ink {ink}: a corner is at least half covered");
            assert!(empty.iter().all(|v| *v < 0.01), "{depth}-bit ink {ink}: empty stays empty");
        }
        // The first ink (red's) has little ink at the right of the ramp and much at the left: the dots cover more there.
        let covered = |x0: i32, x1: i32| {
            let inked = (x0..x1).flat_map(|x| (0..H - EDGE - REACH).map(move |y| (x, y))).filter(|(x, y)| at(0, *x, *y) > 0.5).count();
            inked as f32 / ((x1 - x0) * (H - EDGE - REACH)) as f32
        };
        let (much, little) = (covered(0, 10), covered(W - EDGE - 12, W - EDGE));
        assert!(much > 0.6 && little < 0.4 && little > 0.0, "{depth}-bit: much ink covers {much}, little covers {little}");
    }
}

/// Changing one angle changes only the ink of its channel.
#[test]
fn changing_one_angle_changes_only_its_ink() {
    let run = |mut s: Session, key: &str| {
        let mut p = entered();
        if !key.is_empty() {
            p[key] = json!(p[key].as_f64().unwrap() + 40.0);
        }
        s.execute(COMMAND, p).unwrap();
        channels(&s)
    };
    let base = run(four_inks(), "");
    for (ink, key) in ["channel1", "channel2", "channel3", "channel4"].into_iter().enumerate() {
        let changed: Vec<usize> = run(four_inks(), key).iter().zip(&base).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
        assert_eq!(changed, [ink], "{key}");
    }
    // Three inks: Channel 4 has none.
    let base = run(converted(8), "");
    assert_eq!(run(converted(8), "channel4"), base);
}

/// A fifth ink is screened at the angle of Channel 4, as `color_halftone` screens channels past the fourth.
#[test]
fn a_fifth_ink_takes_the_angle_of_channel_4() {
    let five_inks = || {
        let mut s = crate::session();
        picture(&mut s, 8, "rgb");
        s.execute("image.mode.cmyk", json!({})).unwrap();
        s.execute("channel.newSpot", json!({"name": "Spot", "color": "#ff00ff", "solidity": 100})).unwrap();
        s.edit("spot", |doc, _| {
            for x in 0..W {
                doc.channels[0].surface.fill_rect(Rect::new(x, 0, x + 1, H), &[x as f32 / W as f32]);
            }
            Ok(())
        })
        .unwrap();
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        s.execute("image.mode.multichannel", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.channels.len(), 5);
        if !s.active().unwrap().channel_view.all_inks {
            s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        }
        assert!(s.active().unwrap().channel_view.all_inks);
        s
    };
    let mut base = five_inks();
    base.execute(COMMAND, entered()).unwrap();
    let mut turned = five_inks();
    let mut p = entered();
    p["channel4"] = json!(70);
    turned.execute(COMMAND, p).unwrap();
    let changed: Vec<usize> = channels(&turned).iter().zip(&channels(&base)).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
    assert_eq!(changed, [3, 4]);
}

#[test]
fn it_is_one_step_that_one_undo_takes_back_and_every_ink_stays_targeted() {
    for depth in [8, 16] {
        let mut s = converted(depth);
        let (before, count) = (channels(&s), steps_of(&s));
        // `start` is how the dialog's OK runs it.
        s.start(COMMAND, entered()).unwrap();
        assert_eq!((steps_of(&s), s.active().unwrap().history.undo_label()), (count + 1, Some("Color Halftone")), "{depth}-bit");
        assert!(s.active().unwrap().channel_view.all_inks);
        s.undo();
        assert_eq!((channels(&s), steps_of(&s)), (before, count), "{depth}-bit");
        assert!(s.active().unwrap().channel_view.all_inks);
    }
}

/// The dialog, the next scripted call, Last Filter and a recorded action see the four angles entered, not the angle
/// the last ink ran with.
#[test]
fn the_entered_angles_are_kept_not_those_of_the_last_ink() {
    let angles = json!([15.0, 75.0, 0.0, 30.0]);
    let mut s = converted(8);
    s.execute("actions.record", json!({"name": "Screen"})).unwrap();
    let reply = s.execute(COMMAND, entered()).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    assert_eq!(reply["filter"]["angles"], angles, "the reply");
    let run = s.take_filter_run(COMMAND).expect("a run for the dialog");
    for (key, angle) in [("channel1", 15.0), ("channel2", 75.0), ("channel3", 0.0), ("channel4", 30.0)] {
        assert_eq!(run[key].as_f64(), Some(angle), "the dialog's {key}");
    }
    let (_, last) = crate::filters::last_filter(&s).unwrap();
    assert_eq!([&last["channel1"], &last["channel2"], &last["channel3"], &last["channel4"]].map(Value::as_f64), [15.0, 75.0, 0.0, 30.0].map(Some));
    let steps = s.execute("actions.get", json!({"action": "Screen"})).unwrap()["steps"].clone();
    assert_eq!(steps[0][1]["channel1"].as_f64(), Some(15.0), "{steps}");
    assert_eq!(steps[0][1]["channel4"].as_f64(), Some(30.0), "{steps}");
    let reply = s.execute(COMMAND, json!({})).unwrap();
    assert_eq!(reply["filter"]["angles"], angles, "a call without angles takes the entered ones");
}

/// A run that fails on a later ink leaves the values of the run before it, not those the inks before the failure ran
/// with.
#[test]
fn a_run_that_fails_on_a_later_ink_keeps_the_values_of_the_run_before() {
    let mut s = converted(8);
    s.execute(COMMAND, entered()).unwrap();
    s.take_filter_run(COMMAND);
    let other = json!({"maxRadius": 6, "channel1": 50, "channel2": 100, "channel3": 120, "channel4": 140});
    // The document has no channel 99.
    assert!(s.dispatch_on_each_ink(COMMAND, other, &[0, 1, 99]).is_err());
    assert!(s.take_filter_run(COMMAND).is_none_or(|run| run["channel1"].as_f64() == Some(15.0)), "the dialog's values");
    let reply = s.execute(COMMAND, json!({})).unwrap();
    assert_eq!(reply["filter"]["maxRadius"].as_f64(), Some(5.0));
    assert_eq!(reply["filter"]["angles"], json!([15.0, 75.0, 0.0, 30.0]));
}

/// One channel that is targeted or named is screened alone, as before.
#[test]
fn one_targeted_or_named_channel_changes_only_that_channel() {
    for channel in [0usize, 1, 3] {
        for named in [false, true] {
            let mut s = converted(8);
            let before = channels(&s);
            if named {
                let mut p = entered();
                p["target"] = json!({"channel": channel});
                s.execute(COMMAND, p).unwrap();
            } else {
                s.execute("channel.target", json!({"channel": channel})).unwrap();
                s.execute(COMMAND, entered()).unwrap();
            }
            let changed: Vec<usize> = channels(&s).iter().zip(&before).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
            assert_eq!(changed, [channel], "channel {channel}, named: {named}");
        }
    }
}

/// A Multichannel document of one ink, untargeted, screens that ink as ink too: the same as its plate beside an empty
/// second ink, at 8 and 16 bit.
#[test]
fn one_ink_alone_is_screened_as_ink() {
    for depth in [8, 16] {
        let inks = |spot: bool| {
            let mut s = crate::session();
            picture(&mut s, depth, "grayscale");
            if spot {
                s.execute("channel.newSpot", json!({"name": "Spot", "color": "#ff00ff", "solidity": 100})).unwrap();
                s.edit("empty spot", |doc, _| {
                    doc.channels[0].surface.fill_rect(Rect::new(0, 0, W, H), &[0.0]);
                    Ok(())
                })
                .unwrap();
            }
            s.execute("channel.target", json!({"channel": "composite"})).unwrap();
            s.execute("image.mode.multichannel", json!({})).unwrap();
            if !s.active().unwrap().channel_view.all_inks {
                s.execute("channel.target", json!({"channel": "composite"})).unwrap();
            }
            assert!(s.active().unwrap().channel_view.all_inks, "{depth}-bit, spot {spot}: every ink is targeted");
            assert_eq!(s.active().unwrap().doc.channels.len(), 1 + usize::from(spot));
            s
        };
        let mut one = inks(false);
        let before = channels(&one)[0].clone();
        one.execute(COMMAND, entered()).unwrap();
        let mut two = inks(true);
        two.execute(COMMAND, entered()).unwrap();
        let (alone, beside) = (&channels(&one)[0], &channels(&two)[0]);
        assert_ne!(alone, &before, "{depth}-bit: the ink is screened");
        let level = if depth == 8 { 1.0 / 255.0 } else { 1.0 / 65535.0 };
        let off = largest_difference(alone, beside);
        assert!(off <= level * 1.01, "{depth}-bit: alone and beside an empty ink differ by {off}");
    }
}

/// The one ink of a document is screened as ink on every path to it: right after the conversion (every ink is the
/// target), after the view lost "every ink" (the filter preview targets the composite again, and a History jump clears
/// the flag for a single ink), with its row targeted in the Channels panel, and named by the call. Beside an alpha
/// channel too.
#[test]
fn one_ink_is_screened_as_ink_however_it_is_targeted() {
    for alpha in [false, true] {
        let one = || {
            let mut s = crate::session();
            picture(&mut s, 8, "grayscale");
            if alpha {
                s.execute("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
            }
            s.execute("channel.target", json!({"channel": "composite"})).unwrap();
            s.execute("image.mode.multichannel", json!({})).unwrap();
            s
        };
        let mut fresh = one();
        let before = channels(&fresh)[0].clone();
        fresh.execute(COMMAND, entered()).unwrap();
        assert_ne!(channels(&fresh)[0], before, "alpha {alpha}: the ink is screened");
        for path in ["the view lost every ink", "the composite targeted again", "its row targeted", "named by the call", "a History jump"] {
            let mut s = one();
            let mut params = entered();
            match path {
                "the view lost every ink" => s.active_mut().unwrap().channel_view.all_inks = false,
                "the composite targeted again" => drop(s.execute("channel.target", json!({"channel": "composite"})).unwrap()),
                "a History jump" => {
                    let base = steps_of(&s);
                    s.execute(COMMAND, entered()).unwrap();
                    s.execute("history.selectState", json!({"state": base})).unwrap();
                    assert!(!s.active().unwrap().channel_view.all_inks, "the jump leaves the flag off for a single ink");
                }
                "its row targeted" => drop(s.execute("channel.target", json!({"channel": 0})).unwrap()),
                _ => params["target"] = json!({"channel": 0}),
            }
            s.execute(COMMAND, params).unwrap();
            assert_eq!(channels(&s)[0], channels(&fresh)[0], "alpha {alpha}: {path}: screened as ink, as right after the conversion");
        }
    }
}
