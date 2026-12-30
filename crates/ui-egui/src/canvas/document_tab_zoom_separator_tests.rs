//! #27811: a fractional zoom in the document tab's title is written with the number region's decimal separator.

use serde_json::json;

use super::{fmt_zoom, tab_title_at};

#[test]
fn zoom_label_uses_the_regions_decimal_separator() {
    for (region, two_thirds, third) in [("de-DE", "66,7", "33,3"), ("en-US", "66.7", "33.3")] {
        let i18n = crate::i18n::framework_i18n_in_number_region(region);
        assert_eq!(fmt_zoom(&i18n, 66.7), two_thirds, "{region}");
        assert_eq!(fmt_zoom(&i18n, 100.0 / 3.0), third, "{region}");
        assert_eq!(fmt_zoom(&i18n, 100.0), "100", "{region}");
        assert_eq!(fmt_zoom(&i18n, 602.0), "602", "{region}");
    }
}

#[test]
fn whole_and_fractional_zooms_use_the_same_digits() {
    let i18n = crate::i18n::framework_i18n_in_number_region("ar-EG");
    i18n.set_region(&craft::i18n::Region::from_tag("ar-EG"), craft::i18n::Digits::Locale);
    for pct in [100.0, 66.7, 1600.0] {
        let zoom = fmt_zoom(&i18n, pct);
        assert!(!zoom.chars().any(|c| c.is_ascii_digit()), "{pct}: {zoom}");
    }
}

#[test]
fn tab_title_writes_the_zoom_as_the_system_region_does() {
    // The title and the expected zoom both read the shared number format, which another test sets for its own run.
    let _format = crate::i18n::lock_shared_number_format();
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "name": "doc"})).unwrap();
    app.sync_views();
    let zoom = fmt_zoom(crate::i18n::framework_i18n(), 66.7);
    let title = tab_title_at(&app, 0, 66.7);
    assert!(title.starts_with(&format!("doc @ {zoom}% (")), "{title}");
}
