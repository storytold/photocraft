//! A light taper has room on the left half of Path Blur's slider (#31527).

use craft::ui::patterns::form_dialogs::ParamKind;
use craft::ui::value_drag::SliderScale;

#[test]
fn the_midpoint_is_twenty_percent_for_taper_only() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let rows = crate::dialogs::filter_dialog::params(&mut app, "filter.blurGallery.pathBlur", r##"{"speedPercent":0..500=50,"taper":0..100=0}"##);
    let slider = |key: &str| {
        let row = rows.iter().find(|p| p.key == key).unwrap();
        let ParamKind::Range { min, max, scale, .. } = &row.kind else { panic!("expected a range") };
        (*min..=*max, *scale)
    };
    let (range, scale) = slider("taper");
    for (position, value) in [(0.0, 0.0), (0.5, 20.0), (1.0, 100.0)] {
        assert_eq!(scale.value_at(&range, position), value);
        assert_eq!(scale.position(&range, value), position);
    }
    assert_eq!(scale.value_at(&range, 0.333), 13.0);
    assert_eq!(scale.value_at(&range, 0.663), 46.0);
    assert_eq!(slider("speedPercent").1, SliderScale::Linear);
}
