//! #30795: the Measurement Log writes dates in local time, numbers with six decimals and the system's decimal separator, at
//! the right edge of their column. The log keeps ISO dates and numbers.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::theme::AppTheme;
use crate::tools::analysis::log_panel;
use crate::{PhotocraftApp, Services};

const RECORDED: &str = "2026-11-15T17:06:10Z";
const SELECTION: [&str; 9] = ["label", "dateTime", "scale", "scaleFactor", "count", "area", "perimeter", "circularity", "grayMean"];

type H = Harness<'static, Box<PhotocraftApp>>;

/// The log of a 100 x 50 px selection in `region`, with `scale`.
fn app(region: &str, scale: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.framework.use_number_region(region);
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.setMeasurementScale", scale).unwrap();
    app.run("image.analysis.selectDataPoints", json!({"selection": SELECTION})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 100, "height": 50})).unwrap();
    app.run("image.analysis.recordMeasurements", json!({"source": "selection", "dateTime": RECORDED})).unwrap();
    app
}

fn pixels() -> Value {
    json!({"pixelLength": 1, "logicalLength": 1, "units": "pixels"})
}

fn panel(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2000.0, 400.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                log_panel::body(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, AppTheme::pro());
    h.run_steps(4);
    h
}

fn shows(h: &H, text: &str) -> bool {
    h.query_all_by_label(text).next().is_some()
}

#[test]
fn numbers_have_six_decimals_and_the_systems_separator() {
    for (region, texts) in [
        ("de-DE", ["5000,000000", "300,000000", "0,698132", "1 pixel(s) = 1,0000 pixels", "1"]),
        ("en-US", ["5000.000000", "300.000000", "0.698132", "1 pixel(s) = 1.0000 pixels", "1"]),
    ] {
        let h = panel(app(region, pixels()));
        for text in texts {
            assert!(shows(&h, text), "{region}: {text}");
        }
    }
}

#[test]
fn the_date_is_the_systems_short_date_with_a_local_time() {
    let local = chrono::DateTime::parse_from_rfc3339(RECORDED).unwrap().with_timezone(&chrono::Local);
    for (region, date) in [("de-DE", "%d.%m.%Y"), ("en-US", "%-m/%-d/%Y"), ("ja-JP", "%Y/%m/%d")] {
        let expected = local.format(&format!("{date} %H:%M:%S")).to_string();
        assert!(shows(&panel(app(region, pixels())), &expected), "{region}: {expected}");
    }
}

/// A region with another calendar keeps its year, in four digits.
#[test]
fn a_year_of_another_calendar_is_not_replaced() {
    let local = chrono::DateTime::parse_from_rfc3339(RECORDED).unwrap().with_timezone(&chrono::Local);
    let expected = local.format("%-d/%-m/2569 %H:%M:%S").to_string();
    assert!(shows(&panel(app("th-TH", pixels())), &expected), "{expected}");
}

#[test]
fn the_log_keeps_numbers_and_iso_dates() {
    let mut app = app("de-DE", pixels());
    let list = app.run("measurementLog.list", json!({})).unwrap();
    let values = &list["rows"][0]["values"];
    assert_eq!(values["dateTime"], RECORDED);
    assert_eq!((values["area"].as_f64(), values["circularity"].as_f64()), (Some(5000.0), Some(0.698132)));
}

/// Not measured: a small calibrated area keeps the digits it was recorded with instead of losing them to six decimals.
#[test]
fn a_small_area_keeps_its_digits() {
    for (region, pixels, text) in [("en-US", 1_000_000, "0.000000005"), ("de-DE", 1_000_000, "0,000000005"), ("en-US", 2012, "0.00123513")] {
        let h = panel(app(region, json!({"pixelLength": pixels, "logicalLength": 1, "units": "m"})));
        assert!(shows(&h, text), "{region}: 5000 px at {pixels} px a metre are {text} square metres");
    }
}

/// Not measured: a small value keeps the decimals it was recorded with (a scale factor is not rounded), and a very large one
/// is written out with the region's separator instead of an exponent.
#[test]
fn small_and_huge_numbers_keep_their_digits_in_the_regions_format() {
    let cell = |tag: &str, key: &str, value: Value| {
        let (i18n, _) = craft::i18n::I18n::from_owned(Vec::new(), &["en"]);
        i18n.set_region(&craft::i18n::Region::from_tag(tag), craft::i18n::Digits::Latin);
        log_panel::cell(&i18n, key, &value)
    };
    assert_eq!(cell("en-US", "scaleFactor", json!(0.000123456789)), "0.000123456789");
    assert_eq!(cell("en-US", "area", json!(0.00123457)), "0.00123457");
    assert_eq!(cell("de-DE", "area", json!(5e-9)), "0,000000005");
    assert_eq!(cell("de-DE", "length", json!(1e22)), "10000000000000000000000");
    assert_eq!(cell("de-DE", "scaleFactor", json!(1e23)), "100000000000000000000000");
    assert_eq!(cell("en-US", "length", json!(-1e23)), "-100000000000000000000000");
    assert_eq!(cell("de-DE", "length", json!(1e15 + 0.5)), "1000000000000000,5");
}

/// A region that writes its dates in digits of its own: the year is whole and the time has the same digits.
#[test]
fn a_date_in_other_digits_has_a_whole_year_and_a_time_in_them() {
    let texts = |digits| {
        let (i18n, _) = craft::i18n::I18n::from_owned(Vec::new(), &["en"]);
        i18n.set_region(&craft::i18n::Region::from_tag("bn-BD"), digits);
        log_panel::date_cell(&i18n, RECORDED)
    };
    let (own, latin) = (texts(craft::i18n::Digits::Locale), texts(craft::i18n::Digits::Latin));
    assert!(!own.chars().any(|c| c.is_ascii_digit()) && latin.contains("2026"), "{own} {latin}");
    assert_eq!(craft::i18n::ascii_digits(&own, |_| false).unwrap(), latin);
}

#[test]
fn numbers_sit_at_the_right_edge_of_their_column() {
    let mut app = app("en-US", pixels());
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 10})).unwrap();
    app.run("image.analysis.recordMeasurements", json!({"source": "selection", "dateTime": RECORDED})).unwrap();
    let h = panel(app);
    // Where the text is painted: the labelled rectangle is the whole cell.
    let rect = |text: &str| {
        let mut shapes: Vec<&egui::Shape> = h.output().shapes.iter().map(|clipped| &clipped.shape).collect();
        while let Some(shape) = shapes.pop() {
            match shape {
                egui::Shape::Vec(inner) => shapes.extend(inner),
                egui::Shape::Text(painted) if painted.galley.text() == text => return shape.visual_bounding_rect(),
                _ => {}
            }
        }
        panic!("no {text}")
    };
    let (long, short) = (rect("5000.000000"), rect("200.000000"));
    assert!((long.right() - short.right()).abs() < 1.0 && long.left() < short.left() - 1.0, "{long:?} {short:?}");
}

/// A scale too large to write with all its digits shows as it was recorded, with the system's separator.
#[test]
fn a_huge_scale_keeps_its_digits() {
    let h = panel(app("de-DE", json!({"pixelLength": 1, "logicalLength": 1e23, "units": "m"})));
    assert!(shows(&h, "1 pixel(s) = 99999999999999991611392,0000 m"));
}
