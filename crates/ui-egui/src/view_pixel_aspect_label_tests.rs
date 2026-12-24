//! View › Pixel Aspect Ratio writes each factor with the region's decimal mark (#27920).

use serde_json::json;

use crate::PhotocraftApp;

/// The labels the menu shows and the Delete dialog's choices, for the factory D1/DV NTSC entry and a saved ratio.
fn labels(region: &str) -> [String; 4] {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.framework.use_number_region(region);
    app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "view.pixelAspectRatio.custom", json!({"name": "v1.24", "ratio": 1.235})).unwrap();
    let ids = ["view.pixelAspectRatio.d1DvNtsc", "view.pixelAspectRatio.saved.v1.24"];
    let [factory, saved] = ids.map(|id| crate::menus::row(crate::menus::model(&mut app, &ctx).rows(), id).unwrap().label.clone());
    let entries = crate::workspace_ui::pixel_aspect_entries(&app);
    let options = crate::workspace_ui::delete_par_options(&app, &entries);
    let [listed_factory, listed_saved] = ["d1DvNtsc", "saved.v1.24"].map(|key| options.iter().find(|(k, _)| k == key).unwrap().1.clone());
    // The English label with a dot still names the entry, whatever the region.
    crate::menus::invoke(&mut app, &ctx, "view.pixelAspectRatio.delete", json!({"preset": "D1/DV NTSC (0.91)"})).unwrap();
    [factory, saved, listed_factory, listed_saved]
}

#[test]
fn factors_take_the_regions_decimal_mark() {
    assert_eq!(labels("de-DE"), ["D1/DV NTSC (0,91)", "v1.24 (1,24)", "D1/DV NTSC (0,91)", "v1.24 (1,24)"]);
    assert_eq!(labels("en-US"), ["D1/DV NTSC (0.91)", "v1.24 (1.24)", "D1/DV NTSC (0.91)", "v1.24 (1.24)"]);
}

/// A translated label follows the region too, whichever mark the translation is written with.
#[test]
fn only_the_factor_of_a_translated_label_changes() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (region, wide) in [("de-DE", "D1/DV PAL Breitbild (1,46)"), ("en-US", "D1/DV PAL Breitbild (1.46)")] {
        app.framework.use_number_region(region);
        let shown = |english: &str, translated: &str| crate::workspace_ui::region_par_label(&app, english, translated.to_owned());
        for translated in ["D1/DV PAL Breitbild (1,46)", "D1/DV PAL Breitbild (1.46)"] {
            assert_eq!(shown("D1/DV PAL Widescreen (1.46)", translated), wide, "{region}");
        }
        assert_eq!(shown("Anamorphic 2:1 (2)", "Anamorph 2:1 (2)"), "Anamorph 2:1 (2)", "{region}");
    }
}

/// A region with its own digits writes the whole factor in them, not Latin digits around that script's decimal mark.
#[test]
fn a_region_with_its_own_digits_writes_the_whole_factor_in_them() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.framework.use_number_region("ar-EG");
    let i18n = app.framework.host().i18n().unwrap();
    i18n.set_region(&craft::i18n::Region::from_tag("ar-EG"), craft::i18n::Digits::Locale);
    let factor = i18n.format().number_ungrouped(0.91, 2);
    assert!(!factor.contains(|c: char| c.is_ascii_digit()), "{factor}");
    let english = "D1/DV NTSC (0.91)";
    let shown = crate::workspace_ui::region_par_label(&app, english, english.to_owned());
    assert_eq!(shown, format!("D1/DV NTSC ({factor})"));
}
