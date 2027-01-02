//! #27234, #29854, #30717, #31157, #31639, #32306, #32364: a value typed out of range in these filter dialogs
//! opens an alert that is titled after the filter and gives plain limits.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

/// A field: the filter and its name, the field's caption and key, its limits, and what the sentence asks for.
type Field = (&'static str, &'static str, &'static str, &'static str, [i32; 2], &'static str);

const UNSHARP: &str = "filter.sharpen.unsharpMask";

const FIELDS: [Field; 12] = [
    ("filter.blur.boxBlur", "Box Blur", "Radius", "radius", [1, 2000], "An integer"),
    ("filter.blur.motionBlur", "Motion Blur", "Angle", "angle", [-180, 180], "An integer"),
    ("filter.blur.motionBlur", "Motion Blur", "Distance", "distance", [1, 2000], "An integer"),
    ("filter.blur.surfaceBlur", "Surface Blur", "Radius", "radius", [1, 100], "An integer"),
    ("filter.blur.surfaceBlur", "Surface Blur", "Threshold", "threshold", [2, 255], "An integer"),
    ("filter.distort.pinch", "Pinch", "Amount", "amount", [-100, 100], "A value"),
    ("filter.distort.twirl", "Twirl", "Angle", "angle", [-999, 999], "A value"),
    ("filter.render.fibers", "Fibers", "Variance", "variance", [1, 64], "A value"),
    ("filter.render.fibers", "Fibers", "Strength", "strength", [1, 64], "A value"),
    ("filter.render.lensFlare", "Lens Flare", "Brightness", "brightness", [10, 300], "A value"),
    (UNSHARP, "Unsharp Mask", "Amount", "amount", [1, 500], "An integer"),
    (UNSHARP, "Unsharp Mask", "Threshold", "threshold", [0, 255], "An integer"),
];

/// The dialog of `command` over a small grey picture, or that of a smart filter with it.
fn open(command: &str, smart: bool) -> (App, DialogId) {
    open_in_region(command, smart, "en-US")
}

fn open_in_region(command: &str, smart: bool, region: &str) -> (App, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    if region == "en-US" {
        app.use_en_us_number_region_in_raw_ui();
    } else {
        app.framework.use_number_region(region);
        let input = craft::ui::runtime::frame::FrameInput::new(Default::default()).host(std::sync::Arc::clone(app.framework.host()));
        craft::ui::runtime::frame::set_input(app.ctx(), input);
    }
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    let app = h.state_mut();
    let id = if smart { crate::filter_dialog::open_smart_edit(app, command, &Map::new(), Value::Null) } else { crate::filter_dialog::open(app, command) };
    h.run_steps(4);
    (h, id.expect("the dialog opens"))
}

/// What the field `key` of the dialog holds.
fn value(h: &App, id: DialogId, key: &str) -> Option<f64> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields().number(key)
}

fn set(h: &mut App, id: DialogId, key: &str, value: i32) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, json!(value)).unwrap();
    h.run_steps(2);
}

/// Types `text` into the field `name` and presses Tab. The field beside an angle's dial is named "Angle in degrees".
fn type_into(h: &mut App, name: &str, text: &str) {
    let named = |label: &str| matches!(label.trim_end_matches(':').strip_prefix(name), Some("" | " in degrees"));
    h.get_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| named(&l))).unwrap().click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

/// The open alerts, each with its title and message.
fn alerts(h: &App) -> Vec<(String, String)> {
    let dialogs = h.state().framework.dialogs.open_dialogs();
    let messages = dialogs.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string));
    h.query_all_by_role(Role::AlertDialog).map(|n| n.accesskit_node().label().unwrap_or_default()).zip(messages).collect()
}

fn sentence(asks: &str, [low, high]: [i32; 2]) -> String {
    format!("{asks} between {low} and {high} is required. Closest value inserted.")
}

#[test]
fn add_noise_alert_gives_plain_hundredths_in_the_number_region() {
    for (region, limits) in [("en-US", "0.10 and 400.00"), ("de-DE", "0,10 and 400,00")] {
        for smart in [false, true] {
            for (typed, kept) in [("0", 0.1), ("5000", 400.0)] {
                let (mut h, id) = open_in_region("filter.noise.addNoise", smart, region);
                let amount = h.get_by_role_and_label(Role::SpinButton, "Amount");
                assert!(amount.accesskit_node().value().unwrap_or_default().contains('%'));
                type_into(&mut h, "Amount", typed);
                let message = format!("A number between {limits} is required. Closest value inserted.");
                assert_eq!(alerts(&h), [("Add Noise".to_string(), message)], "{region} {typed} smart={smart}");
                assert_eq!(value(&h, id, "amount"), Some(kept));
            }
        }
    }
}

/// Unsharp Mask's Radius takes tenths, so its limits have a decimal, without digit groups.
#[test]
fn a_field_with_a_decimal_gives_its_limits_with_one() {
    for (typed, kept) in [("0", 0.1), ("5000", 1000.0)] {
        let (mut h, id) = open(UNSHARP, false);
        type_into(&mut h, "Radius", typed);
        let message = "A number between 0.1 and 1000.0 is required. Closest value inserted.";
        assert_eq!(alerts(&h), [("Unsharp Mask".to_string(), message.to_string())], "{typed}");
        assert_eq!(value(&h, id, "radius"), Some(kept), "{typed}");
    }
}

#[test]
fn the_alert_names_the_filter_and_the_limits_of_the_field() {
    for (command, name, caption, key, limits, asks) in FIELDS {
        for (typed, kept) in [(limits[0] - 1, limits[0]), (limits[1] + 1, limits[1])] {
            // At the limit already, the alert comes without a change of the value.
            for (smart, at_the_limit) in [(false, false), (true, false), (false, true)] {
                let (mut h, id) = open(command, smart);
                if at_the_limit {
                    if command == UNSHARP {
                        // Its Threshold starts at a limit too, and then it is open which of the two is meant.
                        set(&mut h, id, "threshold", 10);
                    }
                    set(&mut h, id, key, kept);
                }
                type_into(&mut h, caption, &typed.to_string());
                let what = format!("{command} {caption} {typed}, smart filter: {smart}, at the limit: {at_the_limit}");
                assert_eq!(alerts(&h), [(name.to_string(), sentence(asks, limits))], "{what}");
                assert_eq!(value(&h, id, key), Some(f64::from(kept)), "{what}");
            }
        }
    }
}

#[test]
fn median_radius_alert_uses_plain_limits_even_when_rounding_keeps_the_current_value() {
    let median = "filter.noise.median";
    for (command, smart) in [(median, false), (median, true), ("layer.newFilterLayer.noise.median", false)] {
        for (typed, kept) in [("0", 1.0), ("9999", 500.0), ("2.7", 3.0)] {
            let (mut h, id) = open(command, smart);
            if typed == "2.7" {
                set(&mut h, id, "radius", 3);
            }
            let radius = h.get_by_role_and_label(Role::SpinButton, "Radius");
            assert!(radius.accesskit_node().value().unwrap_or_default().contains("px"));
            type_into(&mut h, "Radius", typed);
            assert_eq!(alerts(&h), [("Median".to_string(), sentence("An integer", [1, 500]))], "{command} {typed} smart={smart}");
            assert_eq!(value(&h, id, "radius"), Some(kept));
        }
    }
}

#[test]
fn reduce_noise_reports_the_edited_range_even_with_several_fields_at_their_limit() {
    for (caption, key, high) in [
        ("Strength", "strength", 10),
        ("Preserve Details", "preserveDetails", 100),
        ("Reduce Color Noise", "reduceColorNoise", 100),
        ("Sharpen Details", "sharpenDetails", 100),
    ] {
        for smart in [false, true] {
            let (mut h, id) = open("filter.noise.reduceNoise", smart);
            if smart {
                // Neither the value nor the set of fields at a limit tells which field prompted the alert.
                let (other, limit) = if key == "strength" { ("preserveDetails", 100) } else { ("strength", 10) };
                set(&mut h, id, other, limit);
                set(&mut h, id, key, high);
            }
            type_into(&mut h, caption, "999");
            assert_eq!(alerts(&h), [("Reduce Noise".to_string(), sentence("An integer", [0, high]))], "{caption}, smart: {smart}");
            assert_eq!(value(&h, id, key), Some(f64::from(high)));
        }
    }
}

#[test]
fn an_earlier_edit_of_another_field_does_not_change_the_limits() {
    let (mut h, _) = open("filter.blur.motionBlur", false);
    type_into(&mut h, "Angle", "20");
    assert_eq!(alerts(&h), [], "a value in range has no alert");
    type_into(&mut h, "Distance", "5000");
    assert_eq!(alerts(&h), [("Motion Blur".to_string(), sentence("An integer", [1, 2000]))]);
}

#[test]
fn a_position_and_other_dialogs_keep_their_sentence() {
    let (mut h, _) = open("filter.render.lensFlare", false);
    type_into(&mut h, "Center X", "5");
    let [(title, message)] = &alerts(&h)[..] else { panic!("{:?}", alerts(&h)) };
    assert!(title == "Lens Flare" && message.contains(" 0 and 1 "), "{title}: {message}");

    let (mut h, _) = open("filter.stylize.extrude", false);
    type_into(&mut h, "Size", "999");
    let [(title, message)] = &alerts(&h)[..] else { panic!("{:?}", alerts(&h)) };
    assert!(title == "PhotoCraft" && message.contains("2 px and 255 px"), "{title}: {message}");

    let (mut h, _) = open("filter.blur.surfaceBlur", false);
    type_into(&mut h, "Radius", "500");
    let radius = h.get_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Radius")).unwrap();
    assert!(radius.accesskit_node().value().unwrap_or_default().contains("px"));
}

#[test]
fn dust_and_scratches_reports_fractional_and_out_of_bounds_edits_even_at_the_limits() {
    for smart in [false, true] {
        for (name, key, limits, cases) in [
            ("Radius", "radius", [1, 500], [("0", 1.0), ("9999", 500.0), ("2.7", 3.0)]),
            ("Threshold", "threshold", [0, 255], [("-5", 0.0), ("300", 255.0), ("1.5", 2.0)]),
        ] {
            for (typed, kept) in cases {
                let (mut h, id) = open("filter.noise.dustAndScratches", smart);
                type_into(&mut h, name, typed);
                let message = sentence("An integer", limits);
                assert_eq!(alerts(&h), [("Dust & Scratches".to_string(), message)], "{name} {typed} smart={smart}");
                assert_eq!(value(&h, id, key), Some(kept));
            }
        }
    }
}
