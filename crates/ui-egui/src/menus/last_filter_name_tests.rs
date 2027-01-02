//! #30205: Filter › Last Filter names the filter it repeats (no ellipsis), reads "Last Filter" and is greyed before any
//! filter has run, and the selection right-click menu shows the same name.

use super::*;
use serde_json::json;

fn app() -> Box<crate::PhotocraftApp> {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    // Filters that need pixels refuse an empty layer, so give the new layer some.
    app.run("edit.fill", json!({"color": "#806040"})).unwrap();
    app
}

/// Filter › Last Filter's (label, enabled, shortcut) as the menus and `ui.menu.list` report it.
fn last(app: &crate::PhotocraftApp) -> (String, bool) {
    let row = menu_rows(app).into_iter().find(|r| r.command.id == "filter.lastFilter").expect("Filter › Last Filter");
    (row.label, row.enabled)
}

#[test]
fn before_any_filter_it_reads_last_filter_and_is_greyed() {
    let app = app();
    assert_eq!(last(&app), ("Last Filter".into(), false));
    assert_eq!(last_filter_label(&app), "Last Filter", "the right-click menu's row");
}

#[test]
fn it_names_the_filter_it_repeats_without_an_ellipsis() {
    let mut app = app();
    app.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    assert_eq!(last(&app), ("Gaussian Blur".into(), true));
    assert_eq!(last_filter_label(&app), "Gaussian Blur", "the right-click menu's row");
    // A filter that has a dialog reads without the ellipsis too.
    app.run("filter.other.highPass", json!({"radius": 3})).unwrap();
    assert_eq!(last(&app).0, "High Pass");
    // An adjustment is not a filter.
    app.run("image.adjustments.invert", json!({})).unwrap();
    assert_eq!(last(&app).0, "High Pass");
    app.run("filter.filterGallery", json!({"effects": [{"filter": "spatter", "params": {}}]})).unwrap();
    assert_eq!(last(&app).0, "Filter Gallery");
}

#[test]
fn the_shortcut_is_untouched_and_the_shortcuts_dialog_keeps_the_fixed_name() {
    let mut app = app();
    app.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let shown = menu_rows(&app).into_iter().find(|r| r.command.id == "filter.lastFilter").unwrap();
    let fixed = base_rows(&app).into_iter().find(|r| r.command.id == "filter.lastFilter").unwrap();
    assert_eq!(fixed.label, "Last Filter", "Edit › Keyboard Shortcuts and Edit › Menus");
    assert_eq!(shown.shortcut, fixed.shortcut);
}

#[test]
fn the_name_is_translated_by_the_filters_command_id() {
    // Clouds has no ellipsis, Gaussian Blur does; Despeckle is translated only by its `@id` row.
    let de = crate::i18n::fixture_lang("de", "\tClouds\tWolken\n\tGaussian Blur…\tGaußscher Weichzeichner…\n@id\tfilter.noise.despeckle\tStaub entfernen\n");
    assert_eq!(translated_menu_label(de, "filter.lastFilter", "Clouds"), "Wolken");
    assert_eq!(translated_menu_label(de, "filter.lastFilter", "Gaussian Blur"), "Gaußscher Weichzeichner");
    assert_eq!(translated_menu_label(de, "filter.lastFilter", "Despeckle"), "Staub entfernen");
    assert_eq!(translated_menu_label(crate::i18n::Lang::EN, "filter.lastFilter", "Clouds"), "Clouds");
}

#[test]
fn after_an_undo_it_still_names_the_filter_a_click_runs() {
    let mut app = app();
    app.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    let (label, _) = last(&app);
    let (id, _) = photocraft_engine::filters::last_filter(&app.session).expect("a filter is still the last");
    assert_eq!(id, "filter.blur.gaussianBlur");
    assert_eq!(label, "Gaussian Blur");
}
