//! The manual EV bracket from #14021. The three exposures have identical content, so
//! Remove Ghosts should not be needed to recover the light end of the ramp.

use super::*;

const W: usize = 300;
const H: usize = 200;

fn shot(exposure: f32) -> Vec<[f32; 4]> {
    (0..W * H)
        .map(|i| {
            let (x, y) = (i % W, i / W);
            let rgb = match y {
                0..100 => [((x / 10) as f32 / 29.0 * 255.0).round(); 3],
                100..120 => [128.0; 3],
                120..180 => [[255.0, 0.0, 0.0], [0.0, 255.0, 0.0], [0.0, 0.0, 255.0], [255.0; 3], [0.0; 3]][x / 60],
                _ => [0.0; 3],
            };
            let [r, g, b] = rgb.map(|v| (linear_to_srgb((srgb_to_linear(v / 255.0) * exposure).min(1.0)) * 255.0).round() / 255.0);
            [r, g, b, 1.0]
        })
        .collect()
}

fn bracket(remove_ghosts: bool) -> Vec<[f32; 4]> {
    let frames = [0.25, 1.0, 4.0].map(shot);
    let refs = frames.each_ref().map(Vec::as_slice);
    let opts = MergeOptions { exposures: vec![0.25, 1.0, 4.0], remove_ghosts, ghost_base: None, response: None };
    merge_manual(W, H, &refs, &opts).px
}

#[test]
fn highlights_extend_past_display_white_without_lifting_middle_grey() {
    let px = bracket(false);
    for c in 0..3 {
        let grey = px[110 * W + 150][c];
        let light = px[50 * W + 285][c]; // ramp level 246
        let white = px[150 * W + 210][c];
        assert!((grey - 0.053).abs() <= 0.053 * 0.15, "grey {grey}");
        assert!(white >= 1.0 && light >= 0.9 && white > light, "white {white}, ramp {light}");
    }
}

#[test]
fn four_stops_of_fractional_evs_count_as_a_short_bracket() {
    let frames = [0.25, 1.0, 4.0].map(shot);
    let refs = frames.each_ref().map(Vec::as_slice);
    let white = |top_ev: f64| {
        let exposures = [-2.2, -0.2, top_ev].map(|ev| 2f64.powf(ev)).to_vec();
        let opts = MergeOptions { exposures, remove_ghosts: false, ghost_base: Some(0), response: None };
        merge_manual(W, H, &refs, &opts).px[150 * W + 210][1]
    };
    // The factors of -2.2 and 1.8 EV divide to just over 16 in floating point.
    let (four_stops, wider) = (white(1.8), white(1.81));
    assert!(four_stops >= 1.0 && wider < 0.5, "four stops {four_stops}, wider {wider}");
}

#[test]
fn default_exposure_gamma_recovers_bright_primaries_and_white() {
    let mut px = bracket(true);
    tone_map(&mut px, W, H, &ToneMethod::ExposureGamma { exposure: 0.0, gamma: 1.0 });
    for c in 0..3 {
        let levels = |x: usize, y: usize| (px[y * W + x][c] * 255.0).round();
        assert!((levels(150, 110) - 64.0).abs() <= 6.0);
        assert!(levels(210, 150) >= 250.0);
        assert!(levels(30 + 60 * c, 150) >= 250.0);
    }
}
