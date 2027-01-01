//! #18290: Layer › Smart Objects › Stack Mode lists None first, then a separator, then the eleven
//! modes (Entropy … Variance) in alphabetical order, with `layer.smartObjects.stackMode.none` in
//! `CATALOG` so parity counts it.

use crate::PhotocraftApp;
use crate::menu_catalog::CATALOG;
use crate::menus::menu_rows;

const STACK_MODE_PATH: &[&str] = &["Layer", "Smart Objects", "Stack Mode"];

const EXPECTED: [(&str, &str); 13] = [
    ("None", "layer.smartObjects.stackMode.none"),
    ("---", "---"),
    ("Entropy", "layer.smartObjects.stackMode.entropy"),
    ("Kurtosis", "layer.smartObjects.stackMode.kurtosis"),
    ("Maximum", "layer.smartObjects.stackMode.maximum"),
    ("Mean", "layer.smartObjects.stackMode.mean"),
    ("Median", "layer.smartObjects.stackMode.median"),
    ("Minimum", "layer.smartObjects.stackMode.minimum"),
    ("Range", "layer.smartObjects.stackMode.range"),
    ("Skewness", "layer.smartObjects.stackMode.skewness"),
    ("Standard Deviation", "layer.smartObjects.stackMode.standardDeviation"),
    ("Summation", "layer.smartObjects.stackMode.summation"),
    ("Variance", "layer.smartObjects.stackMode.variance"),
];

#[test]
fn stack_mode_flyout_lists_none_then_separator_then_eleven_modes() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let rows: Vec<_> = menu_rows(&app).into_iter().filter(|r| r.path == STACK_MODE_PATH).collect();
    let got: Vec<(String, String)> =
        rows.iter().map(|r| if r.label == "---" { ("---".to_string(), "---".to_string()) } else { (r.label.clone(), r.command.id.clone()) }).collect();
    let want: Vec<(String, String)> = EXPECTED.iter().map(|(l, id)| ((*l).to_string(), (*id).to_string())).collect();
    assert_eq!(got, want, "Stack Mode flyout order");

    for row in rows.iter().filter(|r| r.label != "---") {
        assert!(row.shortcut.is_none(), "{} should have no shortcut", row.command.id);
        assert!(!row.label.ends_with('…') && !row.label.ends_with("..."), "{} should have no ellipsis: {:?}", row.command.id, row.label);
    }
}

#[test]
fn none_is_a_catalog_row_seen_by_parity() {
    let entries: Vec<_> = CATALOG.iter().filter(|&&(path, _, _, _)| path == STACK_MODE_PATH).copied().collect();
    assert_eq!(entries.len(), EXPECTED.len(), "CATALOG has all 13 Stack Mode rows");
    for (got, (label, id)) in entries.iter().zip(EXPECTED.iter()) {
        assert_eq!((got.1, got.2, got.3), (*label, None, *id));
    }
    let report = crate::menus::parity::compute();
    // The adjustment kinds of #17622 have their commands now; AI Fill waits for its command (#41), three Dynamic
    // Text layouts for the text engine (#6653), and eight Language Options entries for their settings (#12039, #31473, #6685).
    // Rasterize › Generative, Dynamic and 3D wait until their behaviour is specified (#30599).
    assert!(crate::menus::is_live("layer.newAdjustmentLayer.grain"));
    assert!(crate::menus::is_live("layer.newAdjustmentLayer.clarityDehaze"));
    let missing: Vec<&str> = report.menus.iter().flat_map(|m| m.missing.iter().map(String::as_str)).collect();
    assert_eq!(
        missing,
        [
            "AI Fill… (`edit.generativeFill`)",
            "Rasterize › Generative (`layer.rasterize.generative`)",
            "Rasterize › Dynamic (`layer.rasterize.dynamic`)",
            "Rasterize › 3D (`layer.rasterize.threeD`)",
            "Convert to Dynamic Text › Circle (`type.dynamicText.circle`)",
            "Convert to Dynamic Text › Arch (`type.dynamicText.arch`)",
            "Convert to Dynamic Text › Bow (`type.dynamicText.bow`)",
            "Language Options › Tate-chu-yoko (`type.languageOptions.tateChuYoko`)",
            "Language Options › Top-to-Top Leading (`type.languageOptions.topToTopLeading`)",
            "Language Options › Bottom-to-Bottom Leading (`type.languageOptions.bottomToBottomLeading`)",
            "Language Options › RTL Arabic Digits - %123 (`type.languageOptions.rtlArabicDigits`)",
            "Language Options › Kashidas (`type.languageOptions.kashidas`)",
            "Language Options › Default Direction (`type.languageOptions.defaultDirection`)",
            "Language Options › Left-to-Right Character Direction (`type.languageOptions.leftToRightCharacterDirection`)",
            "Language Options › Right-to-Left Character Direction (`type.languageOptions.rightToLeftCharacterDirection`)",
        ],
        "no other missing catalog rows: {:?}",
        report.menus
    );
    assert!(crate::menus::is_live("layer.smartObjects.stackMode.none"));
}
