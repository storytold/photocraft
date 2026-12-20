//! #22380: Color Settings and Convert to Profile show their row labels and menu names in the
//! interface language.

use craft::ui::patterns::form_dialogs::{Param, ParamKind};

use crate::PhotocraftApp;

const CATALOG: &str = "\tWorking RGB\tPracovní RGB\n\tRGB Policy\tZásady RGB\n\tAsk On Mismatch\tDotázat se při neshodě\n\tIntent\tZpůsob převodu\n\tRasterize Placed\tRastrovat umístěné\n\tPreserve\tZachovat\n\tRelative\tRelativní\n\tAuto\tAutomaticky\n\tRGB\tRGB (pracovní)\n\tAsk When Opening\tDotázat se při otevření\n\tPreserve Embedded Profiles\tZachovat vložené profily\n\tRelative Colorimetric\tRelativně kolorimetricky\n\tMonitor Profile\tProfil monitoru\n";

fn rows(command: &str) -> Vec<Param> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", serde_json::json!({"width": 4, "height": 4})).unwrap();
    let spec = photocraft_engine::commands::find(command).unwrap().params;
    crate::i18n::with_language(crate::i18n::fixture_lang("cs", CATALOG), || super::params(&mut app, command, spec))
}

fn label<'a>(rows: &'a [Param], key: &str) -> &'a str {
    rows.iter().find(|p| p.key == key).map_or("", |p| p.label.as_str())
}

fn option<'a>(rows: &'a [Param], key: &str, id: &str) -> &'a str {
    let Some(ParamKind::Choice { options, .. }) = rows.iter().find(|p| p.key == key).map(|p| &p.kind) else { return "" };
    options.iter().find(|(i, _)| i == id).map_or("", |(_, l)| l.as_str())
}

/// Color Settings builds its own rows, which carry the reference's captions and are looked up
/// themselves; the labels here must not replace them with the generated ones.
#[test]
fn color_settings_rows_and_menus_are_translated() {
    let rows = rows("edit.colorSettings");
    assert_eq!(label(&rows, "workingRgb"), "RGB (pracovní)");
    assert_eq!(label(&rows, "policyRgb"), "RGB (pracovní)");
    assert_eq!(label(&rows, "askOnMismatch"), "Dotázat se při otevření");
    assert_eq!(label(&rows, "intent"), "Způsob převodu");
    assert_eq!(label(&rows, "monitorProfile"), "Profil monitoru");
    assert_eq!(option(&rows, "policyRgb", "preserve"), "Zachovat vložené profily");
    assert_eq!(option(&rows, "intent", "relative"), "Relativně kolorimetricky");
    assert_eq!(option(&rows, "monitorProfile", "auto"), "Automaticky");
}

#[test]
fn convert_to_profile_rows_and_menus_are_translated() {
    let rows = rows("edit.convertToProfile");
    assert_eq!(label(&rows, "intent"), "Způsob převodu");
    assert_eq!(label(&rows, "rasterizePlaced"), "Rastrovat umístěné");
    assert_eq!(option(&rows, "intent", "relative"), "Relativní");
    assert_eq!(label(&rows, "profile"), "Profile");
}

/// Without a translation the rows read in English.
#[test]
fn untranslated_rows_read_in_english() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let spec = photocraft_engine::commands::find("edit.convertToProfile").unwrap().params;
    let rows = crate::i18n::with_language(crate::i18n::Lang::EN, || super::params(&mut app, "edit.convertToProfile", spec));
    assert_eq!(label(&rows, "intent"), "Intent");
    assert_eq!(option(&rows, "intent", "relative"), "Relative");
}

/// Without a translation Color Settings reads with the reference's captions, the colour models
/// spelled as such.
#[test]
fn untranslated_color_settings_rows_read_in_english() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let spec = photocraft_engine::commands::find("edit.colorSettings").unwrap().params;
    let rows = crate::i18n::with_language(crate::i18n::Lang::EN, || super::params(&mut app, "edit.colorSettings", spec));
    assert_eq!(label(&rows, "workingCmyk"), "CMYK");
    assert_eq!(label(&rows, "askOnMismatch"), "Ask When Opening");
    assert_eq!(option(&rows, "policyGray", "off"), "Off");
}
