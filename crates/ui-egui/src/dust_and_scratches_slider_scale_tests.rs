//! Dust & Scratches' Radius and Threshold sliders give small values most of the track (#29536).

use craft::ui::patterns::form_dialogs::ParamKind;
use craft::ui::value_drag::SliderScale;

use crate::PhotocraftApp;
use crate::dialogs::filter_dialog::params;

/// The range and track scale of `command`'s slider `key`.
fn slider(command: &str, spec: &str, key: &str) -> Option<(f64, f64, SliderScale)> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    params(&mut app, command, spec).into_iter().find_map(|p| match p.kind {
        ParamKind::Range { min, max, scale, .. } if p.key == key => Some((min, max, scale)),
        _ => None,
    })
}

#[test]
fn small_values_get_most_of_the_track() {
    let spec = r##"{"radius":1..500=1,"threshold":0..255=0}"##;
    for (key, low, high, knee) in [("radius", 1.0, 500.0, 100.0), ("threshold", 0.0, 255.0, 128.0)] {
        let found = slider("filter.noise.dustAndScratches", spec, key);
        assert!(found.is_some(), "no {key} slider");
        let Some((min, max, scale)) = found else { return };
        assert_eq!((min, max), (low, high), "{key}");
        let range = min..=max;
        assert!(scale.position(&range, low).abs() < 1e-6, "{key} left end");
        assert!((scale.position(&range, high) - 1.0).abs() < 1e-6, "{key} right end");
        let at_knee = scale.position(&range, knee);
        assert!(at_knee > 0.5 && at_knee > SliderScale::Linear.position(&range, knee) + 0.1, "{key}: values up to {knee} get most of the track");
        // Linear at first: an eighth and a quarter of the track are equal steps.
        let (eighth, quarter) = (scale.value_at(&range, 0.125), scale.value_at(&range, 0.25));
        assert!(((quarter - eighth) - (eighth - low)).abs() < 1e-6, "{key}: {eighth} {quarter}");
        // Compressed above: the last quarter of the track covers more than the first.
        assert!(high - scale.value_at(&range, 0.75) > quarter - low, "{key}");
    }
}

#[test]
fn median_radius_keeps_its_linear_slider() {
    let found = slider("filter.noise.median", r##"{"radius":1..500=1}"##, "radius");
    assert!(matches!(found, Some((_, _, SliderScale::Linear))), "{found:?}");
}
