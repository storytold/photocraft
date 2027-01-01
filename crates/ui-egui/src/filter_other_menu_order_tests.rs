//! #30328: Filter › Other lists Custom, High Pass, HSB/HSL, Maximum, Minimum and Offset, as in the reference
//! application, with PhotoCraft's own Color to Alpha still last; every entry runs the same command.

use crate::PhotocraftApp;
use crate::menus::menu_rows;

#[test]
fn filter_other_lists_high_pass_before_hsb_hsl() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let rows: Vec<(String, String)> =
        menu_rows(&app).into_iter().filter(|r| r.path == ["Filter", "Other"]).map(|r| (r.label.clone(), r.command.id.clone())).collect();
    let ids: Vec<&str> = rows.iter().map(|(_, id)| id.as_str()).collect();
    assert_eq!(
        ids[..6],
        ["filter.other.custom", "filter.other.highPass", "filter.other.hsbHsl", "filter.other.maximum", "filter.other.minimum", "filter.other.offset"],
        "{rows:?}"
    );
    let labels: Vec<&str> = rows.iter().take(6).map(|(label, _)| label.as_str()).collect();
    assert_eq!(labels, ["Custom…", "High Pass…", "HSB/HSL", "Maximum…", "Minimum…", "Offset…"]);
    assert!(rows.last().is_some_and(|(label, _)| label.starts_with("Color to Alpha")), "Color to Alpha stays last: {rows:?}");
}
