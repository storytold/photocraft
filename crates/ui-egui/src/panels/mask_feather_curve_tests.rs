//! Vector mask Feather uses the measured positions in both directions (#31395).

use super::{SliderScale, feather_scale};

#[test]
fn vector_feather_round_trips_the_measured_stops() {
    let scale = feather_scale("vector-mask");
    let range = 0.0..=1000.0;
    for (position, pixels) in [(0.0, 0.0), (0.25, 4.6), (0.5, 36.2), (0.75, 159.7), (0.97, 867.1), (1.0, 1000.0)] {
        assert!((scale.value_at(&range, position) - pixels).abs() < 1e-5);
        assert!((scale.position(&range, pixels) - position).abs() < 1e-5);
    }
    for other in ["pixel-mask", "shape-mask"] {
        assert_eq!(feather_scale(other), SliderScale::Power(3.0));
    }
}
