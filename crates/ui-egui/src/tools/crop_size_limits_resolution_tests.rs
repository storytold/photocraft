//! #27137: in W x H x Resolution mode the Crop tool's W and H take 1 to 300000 pixels at the Resolution field, at 72
//! px/in while that is empty, whatever the document has. A longer entry keeps the largest length in the unit it was
//! typed in; one too short brings back the last length with the invalid-entry alert. Perspective Crop keeps its own
//! rule: the closest end.

use craft::draw::ui::crop::{CropLength, CropRatio};
use craft::ui::runtime::env::UnitKind::{self, Inches, Pixels};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const CLAMPED: &str = "Closest value inserted.";
const RESTORED: &str = "Restored last valid value.";
/// The range of a field in pixels, as its alert names it.
const PIXELS: [&str; 2] = ["1", "300000"];

/// The options bar of `tool` over an 800 x 500 document at 300 px/in, after `prepare`.
fn bar(tool: Tool, prepare: impl FnOnce(&mut PhotocraftApp)) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 500, "resolution": 300})).unwrap();
    prepare(&mut app);
    app.sync_views();
    app.ui.tool = tool;
    app.framework.use_number_region("en-US");
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_size(vec2(2400.0, 300.0))
        .with_step_dt(1.0 / 60.0)
        .build_app(|ui, app: &mut PhotocraftApp| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// Selects the text of `field`, types `text` a key at a time and commits it with Enter.
fn enter(h: &mut H, field: &str, text: &str) {
    h.query_all_by_role(egui::accesskit::Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == field))
        .unwrap_or_else(|| panic!("the {field} field"))
        .click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    for key in text.chars() {
        h.event(egui::Event::Text(key.into()));
        h.run_steps(1);
    }
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

/// The messages of the open dialogs.
fn messages(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// The two ends an alert names ("... between 1 px and 300,000 px is required. ..."), without units and group marks.
fn named_range(message: &str) -> Option<[String; 2]> {
    let (_, rest) = message.split_once(" between ")?;
    let (low, high) = rest.split_once(" is required")?.0.split_once(" and ")?;
    let number = |end: &str| end.replace(',', "").chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<String>();
    Some([number(low), number(high)])
}

/// The one alert open ends with `ending`, names `range` and asks for an integer only if that is in pixels; without an
/// alert expected none is open.
fn check_alert(h: &H, what: &str, alert: Option<(&str, [&str; 2])>) {
    let shown = messages(h);
    let Some((ending, range)) = alert else {
        assert!(shown.is_empty(), "{what}: no alert, {shown:?}");
        return;
    };
    assert_eq!(shown.len(), 1, "{what}: one alert, {shown:?}");
    assert!(shown[0].ends_with(ending), "{what}: {ending}, {shown:?}");
    assert_eq!(named_range(&shown[0]), Some(range.map(str::to_owned)), "{what}: {shown:?}");
    assert!(range == PIXELS || !shown[0].contains("An integer"), "{what}: a range in inches takes fractions, {shown:?}");
}

type Case = (&'static str, Option<(f64, UnitKind)>, &'static str, (f64, UnitKind), Option<(&'static str, [&'static str; 2])>);

#[test]
fn w_and_h_limits_follow_the_resolution_field() {
    let hundred = Some((100.0, Pixels));
    // (Resolution, the field before, typed, kept, the alert)
    let cases: [Case; 8] = [
        ("300", hundred, "2000 in", (1000.0, Inches), Some((CLAMPED, ["0.003", "1000"]))),
        ("300", hundred, "0.001 in", (100.0, Pixels), Some((RESTORED, PIXELS))),
        ("300", Some((1.0, Inches)), "0.001 in", (1.0, Inches), Some((RESTORED, ["0.003", "1000"]))),
        ("300", None, "0.001 in", (1.0, Pixels), Some((RESTORED, PIXELS))),
        ("", hundred, "4500 in", (4166.667, Inches), Some((CLAMPED, ["0.014", "4166.667"]))),
        ("", hundred, "4000 in", (4000.0, Inches), None),
        ("150", hundred, "2500 in", (2000.0, Inches), Some((CLAMPED, ["0.007", "2000"]))),
        ("150", hundred, "2000 in", (2000.0, Inches), None),
    ];
    for (resolution, before, typed, (value, unit), alert) in cases {
        for field in ["Width", "Height"] {
            let mut h = bar(Tool::Crop, |app| {
                let crop = &mut app.ui.tool_options.crop;
                crop.ratio = CropRatio::Size;
                crop.size.width = before.map(|(value, unit)| CropLength::new(value, unit));
                crop.size.height = crop.size.width;
                crop.size.resolution = resolution.into();
            });
            enter(&mut h, field, typed);
            let what = format!("{field} {typed} over {before:?} at {resolution:?}");
            let size = &h.state().ui.tool_options.crop.size;
            let kept = if field == "Width" { size.width } else { size.height }.expect("a length");
            assert!(kept.unit == unit && (kept.value - value).abs() < 1e-3, "{what}: kept {kept:?}");
            check_alert(&h, &what, alert);
        }
    }
}

#[test]
fn a_too_short_perspective_crop_length_still_keeps_the_closest_end() {
    let mut h = bar(Tool::PerspectiveCrop, |app| {
        let size = &mut app.ui.tool_options.perspective_crop;
        size.width = Some(CropLength::new(100.0, Pixels));
        size.resolution = "300".into();
    });
    enter(&mut h, "Width", "0");
    let kept = h.state().ui.tool_options.perspective_crop.width.expect("a length");
    assert!(kept.unit == Pixels && (kept.value - 1.0).abs() < 1e-9, "the least length, {kept:?}");
    check_alert(&h, "0 in Perspective Crop", Some((CLAMPED, PIXELS)));
}
