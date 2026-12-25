//! #19770: in W x H x Resolution mode, at 300 px/in, the Crop tool's W and H fields take 0.003 to 1000 inches, in the
//! field's own unit. A typed length over the end keeps it and, once the field is left, the range alert says so; one
//! under the start (photocraft#27137) brings back the length from before the edit, with an invalid-entry alert.

use craft::draw::ui::crop::{CropLength, CropRatio};
use craft::ui::runtime::env::UnitKind;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};

use crate::PhotocraftApp;
use crate::state::Tool;

/// The measured range, in inches.
const INCHES: std::ops::RangeInclusive<f64> = 0.003..=1000.0;

/// A 200 x 100 document with the Crop tool in W x H x Resolution mode, W and H set to 2 x 1 of `unit`; the harness
/// draws the options bar.
fn harness(unit: UnitKind) -> Harness<'static, Box<PhotocraftApp>> {
    let doc = Document::with_background("crop", Size::new(200, 100), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut session = photocraft_engine::Session::new();
    session.add_document(doc, None);
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.sync_views();
    app.use_en_us_number_region_in_raw_ui();
    app.ui.tool = Tool::Crop;
    let crop = &mut app.ui.tool_options.crop;
    crop.ratio = CropRatio::Size;
    crop.size.width = Some(CropLength::new(2.0, unit));
    crop.size.height = Some(CropLength::new(1.0, unit));
    crop.size.resolution = "300".into();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1600.0, 120.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            crate::panels::options_bar(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    h
}

/// Types `text` into the field whose label starts with `field`, then Tabs out of it.
fn type_into(h: &mut Harness<'static, Box<PhotocraftApp>>, field: &str, text: &str) {
    h.query_all_by_role(egui::accesskit::Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(field)))
        .unwrap_or_else(|| panic!("the {field} field"))
        .click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

/// The kept length of `field` ("Width" or "Height").
fn kept(h: &Harness<'static, Box<PhotocraftApp>>, field: &str) -> CropLength {
    let size = &h.state().ui.tool_options.crop.size;
    let length = if field == "Width" { size.width } else { size.height };
    length.expect("the field keeps a length")
}

#[test]
fn an_out_of_range_length_alerts_once_and_keeps_a_value_in_range() {
    // Below 0.003 in and above 1000 in, each typed in the field's own unit.
    let cases = [
        (UnitKind::Inches, "Width", "0.001"),
        (UnitKind::Inches, "Width", "2000"),
        (UnitKind::Inches, "Height", "0.001"),
        (UnitKind::Inches, "Height", "2000"),
        (UnitKind::Centimetres, "Width", "0.001"),
        (UnitKind::Centimetres, "Width", "3000"),
        (UnitKind::Centimetres, "Height", "0.001"),
        (UnitKind::Centimetres, "Height", "3000"),
    ];
    for (unit, field, typed) in cases {
        let mut h = harness(unit);
        type_into(&mut h, field, typed);
        h.run_steps(5);
        let length = kept(&h, field);
        assert_eq!(length.unit, unit, "{field} {typed} {unit:?}: the field keeps its unit");
        let per_inch = unit.per_inch(72.0).expect("a physical unit");
        let typed_inches = typed.parse::<f64>().unwrap() / per_inch;
        if typed_inches < *INCHES.start() {
            // Too short (photocraft#27137): the length from before the edit comes back, with an invalid-entry alert.
            let before = if field == "Width" { 2.0 } else { 1.0 };
            assert_eq!(length.value, before, "{field} {typed} {unit:?}: the length from before the edit comes back");
        } else {
            // The closest end, in the field's unit; the kept value may be rounded to the field's decimals, so it may sit
            // up to half a step from the end.
            let closest = *INCHES.end() * per_inch;
            let step = 10f64.powi(-((*unit.decimals().end()).max(2) as i32));
            assert!((length.value - closest).abs() <= step / 2.0, "{field} {typed} {unit:?}: kept {} {unit:?}, the closest end is {closest}", length.value);
        }
        let open = crate::dialogs::alerts::alerts(h.state());
        assert_eq!(open.len(), 1, "{field} {typed} {unit:?}: one alert for one typed commit");
        crate::dialogs::testing::confirm(h.state_mut(), open[0]).unwrap();
        h.run_steps(5);
        assert!(crate::dialogs::alerts::alerts(h.state()).is_empty(), "{field} {typed} {unit:?}: OK closes the alert and later passes don't reopen it");
        assert_eq!(kept(&h, field), length, "{field} {typed} {unit:?}: the closest value stays after OK");
    }
}

#[test]
fn an_in_range_length_is_kept_without_an_alert() {
    for (unit, typed, value) in [(UnitKind::Inches, "12.345", 12.345), (UnitKind::Centimetres, "25.4", 25.4)] {
        let mut h = harness(unit);
        type_into(&mut h, "Width", typed);
        h.run_steps(5);
        let length = kept(&h, "Width");
        assert_eq!(length.unit, unit, "{typed} {unit:?}: the field keeps its unit");
        assert!((length.value - value).abs() < 1e-6, "{typed} {unit:?}: kept {} as typed", length.value);
        assert!(crate::dialogs::alerts::alerts(h.state()).is_empty(), "{typed} {unit:?}: no alert");
    }
}
