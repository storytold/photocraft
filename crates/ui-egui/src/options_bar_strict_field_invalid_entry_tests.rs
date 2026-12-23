//! #19767: the Crop Ratio fields, Crop W and H, and the Type size read the region's decimal mark only. Text with the
//! region's other mark ("1,5" where the decimal mark is the dot) is no thousands mark: the field keeps the number in
//! front of it and the "Invalid numeric entry ... Restored last valid value." alert opens once, with OK. The region's
//! own mark is a decimal with no alert, and Crop Resolution still reads the other mark as a thousands mark.
//!
//! Each case runs in a dot region and a comma region, whatever the machine's own: the C locale a Linux CI runner
//! may have writes a dot and no thousands mark at all, so it would test neither rule.

use craft::draw::ui::crop::{CropLength, CropRatio};
use craft::ui::runtime::env::UnitKind;
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const INVALID: &str = "Invalid numeric entry. A number between";
const RESTORED: &str = "Restored last valid value.";

/// The regions each case runs in, with their decimal mark and the other of dot and comma (their thousands mark).
const REGIONS: [(&str, char, char); 2] = [("en-US", '.', ','), ("de-DE", ',', '.')];

/// `text` with `d` as the region's decimal mark and `o` as the other mark.
fn written(region: (&str, char, char), text: &str) -> String {
    let (_, decimal, other) = region;
    text.replace('d', &decimal.to_string()).replace('o', &other.to_string())
}

/// The options bar of `tool` over an 800 x 600 document, after `prepare`, writing and reading numbers as `region` does.
fn bar(region: (&str, char, char), tool: Tool, prepare: impl FnOnce(&mut PhotocraftApp)) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    prepare(&mut app);
    app.sync_views();
    app.ui.tool = tool;
    app.framework.use_number_region(region.0);
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_size(vec2(2400.0, 300.0))
        .with_step_dt(1.0 / 60.0)
        .build_app(|ui, app: &mut PhotocraftApp| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// Selects the text of the field named `label` (its caption's colon aside), types `text` and commits it with Enter.
fn enter(h: &mut H, label: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
        .click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

/// The messages of the open dialogs.
fn messages(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// With `invalid`, exactly one alert is open and it is the invalid-entry one, which OK closes; else none is open.
fn check_alert(h: &mut H, what: &str, invalid: bool) {
    let shown = messages(h);
    if !invalid {
        assert!(shown.is_empty(), "{what}: no alert, {shown:?}");
        return;
    }
    assert_eq!(shown.len(), 1, "{what}: one alert, {shown:?}");
    assert!(shown[0].starts_with(INVALID) && shown[0].ends_with(RESTORED), "{what}: the invalid-entry alert, {shown:?}");
    let open = crate::dialogs::alerts::alerts(h.state());
    crate::dialogs::testing::confirm(h.state_mut(), open[0]).unwrap();
    h.run_steps(4);
    assert!(messages(h).is_empty(), "{what}: OK closes the alert");
}

#[test]
fn a_crop_ratio_with_the_other_mark_keeps_its_leading_number_with_the_invalid_entry_alert() {
    // (typed, kept, the invalid-entry alert)
    for (region, (typed, kept, invalid)) in REGIONS
        .into_iter()
        .flat_map(|r| [("1o5", 1.0, true), ("2o5", 2.0, true), ("1o500", 1.0, true), ("1d5", 1.5, false), ("3d25", 3.25, false)].map(|c| (r, c)))
    {
        let typed = written(region, typed);
        let mut h = bar(region, Tool::Crop, |_| {});
        enter(&mut h, "Width", &typed);
        let ratio = |h: &H| h.state().ui.tool_options.crop.ratio_fields[0];
        assert_eq!(ratio(&h), kept, "{typed}: the ratio kept");
        check_alert(&mut h, &typed, invalid);
        assert_eq!(ratio(&h), kept, "{typed}: OK keeps the leading number");
    }
}

#[test]
fn crop_w_with_the_other_mark_keeps_its_leading_number_in_the_field_s_unit_and_resolution_still_groups() {
    let size_mode = |app: &mut PhotocraftApp| {
        app.ui.tool_options.crop.ratio = CropRatio::Size;
        app.ui.tool_options.crop.size.width = Some(CropLength::new(2.0, UnitKind::Inches));
    };
    let width = |h: &H| h.state().ui.tool_options.crop.size.width;
    for region in REGIONS {
        let mut h = bar(region, Tool::Crop, size_mode);
        let typed = written(region, "1o000 px");
        enter(&mut h, "Width", &typed);
        assert_eq!(width(&h), Some(CropLength::new(1.0, UnitKind::Inches)), "{typed}: 1 in the field's inches, the unit kept");
        check_alert(&mut h, &typed, true);

        let mut h = bar(region, Tool::Crop, size_mode);
        let typed = written(region, "12d345 in");
        enter(&mut h, "Width", &typed);
        assert!(width(&h).is_some_and(|w| w.unit == UnitKind::Inches && (w.value - 12.345).abs() < 1e-9), "{typed}: read as a decimal, {:?}", width(&h));
        check_alert(&mut h, &typed, false);

        let mut h = bar(region, Tool::Crop, size_mode);
        let typed = written(region, "1o200");
        enter(&mut h, "Resolution", &typed);
        assert_eq!(h.state().ui.tool_options.crop.size.resolution, "1200", "{typed}: Resolution reads a thousands mark");
        check_alert(&mut h, &typed, false);
    }
}

#[test]
fn a_type_size_with_the_other_mark_keeps_its_leading_number_with_the_invalid_entry_alert() {
    for (region, (typed, kept, invalid)) in
        REGIONS.into_iter().flat_map(|r| [("12o5", 12.0, true), ("1o000", 1.0, true), ("12d5", 12.5, false)].map(|c| (r, c)))
    {
        let typed = written(region, typed);
        let mut h = bar(region, Tool::Type, |app| app.ui.tool_options.type_size = 50.0);
        enter(&mut h, "Set font size", &typed);
        let size = |h: &H| h.state().ui.tool_options.type_size;
        assert_eq!(size(&h), kept, "{typed}: the size kept");
        check_alert(&mut h, &typed, invalid);
        assert_eq!(size(&h), kept, "{typed}: OK keeps the leading number");
    }
}
