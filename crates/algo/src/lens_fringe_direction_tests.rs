use super::*;

#[test]
fn positive_fringe_settings_shrink_the_selected_channel_about_the_center() {
    let frame = Rect::new(0, 0, 800, 600);
    for amount in [-100.0, 100.0] {
        for red in [true, false] {
            let lc = if red {
                LensCorrection { red_cyan: amount, ..Default::default() }
            } else {
                LensCorrection { blue_yellow: amount, ..Default::default() }
            };
            let map = LensMap::new(&lc, frame);
            let center = map.sample(400.0, 300.0).unwrap();
            assert_eq!(center.pr, center.p);
            assert_eq!(center.pb, center.p);
            let line = map.sample(50.0, 300.0).unwrap();
            let (adjusted, other) = if red { (line.pr, line.pb) } else { (line.pb, line.pr) };
            assert_eq!(other, line.p);
            // The inverse map reaches farther out to draw the line closer to the center.
            assert!((line.p[0] - adjusted[0]) * amount > 0.0);

            let scaled = LensMap::new(&LensCorrection { scale: auto_scale(&lc, frame), ..lc }, frame);
            for x in [0.5, 799.5] {
                for y in [0.5, 599.5] {
                    let s = scaled.sample(x, y).unwrap();
                    for [u, v] in [s.p, s.pr, s.pb] {
                        assert!((0.5..=799.5).contains(&u) && (0.5..=599.5).contains(&v));
                    }
                }
            }
        }
    }
}

#[test]
fn profile_only_correction_keeps_its_direction_and_scale() {
    let frame = Rect::new(0, 0, 800, 600);
    let lc = LensCorrection {
        profile: Some(LensProfile { ca_red: 0.004, ca_blue: -0.004, ..Default::default() }),
        ..Default::default()
    };
    let s = LensMap::new(&lc, frame).sample(50.0, 300.0).unwrap();
    assert!(s.pr[0] < s.p[0] && s.p[0] < s.pb[0]);
    assert_eq!(auto_scale(&lc, frame), lc.scale);
}
