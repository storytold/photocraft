//! #27303: right after Image > Mode > Multichannel, Add Noise runs on every ink as one step, with a pattern for each.

use serde_json::{Value, json};

use super::box_blur_multichannel_tests::{channels, converted, doc, steps_of};
use crate::Session;

const ADD_NOISE: &str = "filter.noise.addNoise";

/// What a run added to each channel: the three inks, then the alpha channel. On a mid-grey picture nothing is cut off.
fn added(s: &mut Session, params: Value) -> Vec<Vec<f32>> {
    let before = channels(s);
    s.execute(ADD_NOISE, params).unwrap();
    channels(s).iter().zip(&before).map(|(after, before)| after.iter().zip(before).map(|(a, b)| a - b).collect()).collect()
}

fn gray(depth: u32) -> Session {
    let mut s = converted(depth);
    s.edit("grey", |doc, _| {
        let bounds = doc.bounds();
        for channel in &mut doc.channels {
            channel.surface.fill_rect(bounds, &[0.5]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// How alike two patterns are: 1 for the same, about 0 for independent ones.
fn likeness(a: &[f32], b: &[f32]) -> f32 {
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()
}

#[test]
fn every_ink_gets_its_own_pattern_or_one_for_all_with_monochromatic() {
    for depth in [8, 16, 32] {
        for distribution in ["uniform", "gaussian"] {
            for seed in [json!({}), json!({"seed": 0}), json!({"seed": 7}), json!({"seed": u32::MAX})] {
                for monochromatic in [false, true] {
                    let mut s = gray(depth);
                    let steps = steps_of(&s);
                    let mut params = json!({"amount": 10, "distribution": distribution, "monochromatic": monochromatic});
                    params.as_object_mut().unwrap().extend(seed.as_object().unwrap().clone());
                    let case = format!("{depth} bit {params}");
                    let noise = added(&mut s, params.clone());
                    for (a, b) in [(0, 1), (0, 2), (1, 2)] {
                        let like = likeness(&noise[a], &noise[b]);
                        assert!(if monochromatic { like > 0.999 } else { like.abs() < 0.2 }, "{case}: inks {a} and {b}: {like}");
                    }
                    let strength = |v: &[f32]| (v.iter().map(|v| v * v).sum::<f32>() / v.len() as f32).sqrt();
                    assert!((0..3).all(|ink| (strength(&noise[ink]) / strength(&noise[0]) - 1.0).abs() < 0.2 && strength(&noise[ink]) > 0.04), "{case}");
                    assert!(noise[3].iter().all(|v| *v == 0.0), "{case}: the alpha channel stays");
                    assert_eq!(steps_of(&s), steps + 1, "{case}: one step");
                    assert!(s.active().unwrap().channel_view.all_inks, "{case}: every ink is still targeted");
                    assert!(doc(&s).layers[0].surface().is_none_or(|surface| surface.content_bounds().is_empty()), "{case}: the Background row stays empty");
                    // The recorded step holds what the caller gave, not the seed of the last ink.
                    assert_eq!(s.journal.last().unwrap(), &(ADD_NOISE.to_string(), params), "{case}");
                    s.undo();
                    assert!(channels(&s).iter().flatten().all(|v| (v - 0.5).abs() < 0.01), "{case}: one undo");
                }
            }
        }
    }
}

#[test]
fn an_explicit_seed_repeats_and_a_run_without_one_does_not() {
    let twice = |params: Value| [added(&mut gray(8), params.clone()), added(&mut gray(8), params)];
    let [a, b] = twice(json!({"amount": 20, "seed": 7}));
    assert_eq!(a, b);
    let [a, b] = twice(json!({"amount": 20}));
    assert!((0..3).all(|ink| a[ink] != b[ink]));
    // Last Filter repeats the settings with a new pattern.
    let mut s = gray(8);
    let first = added(&mut s, json!({"amount": 20}));
    s.undo();
    let before = channels(&s);
    s.execute("filter.lastFilter", json!({})).unwrap();
    let again = channels(&s);
    assert!((0..3).all(|ink| again[ink] != before[ink]));
    assert_ne!(again[0].iter().zip(&before[0]).map(|(a, b)| a - b).collect::<Vec<_>>(), first[0]);
}

#[test]
fn one_targeted_channel_changes_alone_with_the_pattern_of_its_seed() {
    for channel in [0, 1, 3] {
        // A whole number above 2147483647 reads differently as 3000000000 and as 3000000000.0.
        for seed in [json!(7), json!(3_000_000_000_u32), json!(3e9)] {
            let mut s = gray(8);
            s.execute("channel.target", json!({"channel": channel})).unwrap();
            let noise = added(&mut s, json!({"amount": 20, "seed": seed}));
            let changed: Vec<usize> = (0..4).filter(|&i| noise[i].iter().any(|v| *v != 0.0)).collect();
            assert_eq!(changed, [channel], "seed {seed}");
            // The first ink has the same pattern alone as in a run on every ink.
            assert_eq!(noise[channel], added(&mut gray(8), json!({"amount": 20, "seed": seed}))[0], "seed {seed}");
        }
    }
}

#[test]
fn it_is_enabled_right_after_the_conversion() {
    assert!(converted(8).is_enabled(ADD_NOISE));
}
