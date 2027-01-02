//! #30242, #30274, #30326, #30776, #30819, #30878, #30895, #31298, #31644, #31749, #31799, #31934, #32054, #32273, #32308:
//! Alt + Reset in these filter dialogs goes back to the values the dialog opened with, not to the ones of the first use.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

/// Each filter with the values its dialog shows at the first use, two others, and the keys they are for.
fn filters() -> [(&'static str, Value, Value, Value); 15] {
    [
        ("filter.blur.gaussianBlur", json!({"radius": 1}), json!({"radius": 5}), json!({"radius": 25.1})),
        (
            "filter.distort.polarCoordinates",
            json!({"mode": "rectangularToPolar"}),
            json!({"mode": "polarToRectangular"}),
            json!({"mode": "rectangularToPolar"}),
        ),
        ("filter.distort.ripple", json!({"amount": 100, "size": "small"}), json!({"amount": 250, "size": "large"}), json!({"amount": -77, "size": "medium"})),
        (
            "filter.distort.shear",
            json!({"amount": 0, "undefinedAreas": "wrap"}),
            json!({"amount": 50, "undefinedAreas": "repeat"}),
            json!({"amount": 100, "undefinedAreas": "wrap"}),
        ),
        (
            "filter.distort.spherize",
            json!({"amount": 100, "mode": "normal"}),
            json!({"amount": -40, "mode": "verticalOnly"}),
            json!({"amount": 60, "mode": "horizontalOnly"}),
        ),
        ("filter.distort.twirl", json!({"angle": 50}), json!({"angle": 21}), json!({"angle": 300})),
        ("filter.noise.median", json!({"radius": 1}), json!({"radius": 27}), json!({"radius": 9})),
        (
            "filter.noise.reduceNoise",
            json!({"strength": 6, "preserveDetails": 60, "reduceColorNoise": 45, "sharpenDetails": 25, "removeJpegArtifact": false}),
            json!({"strength": 8, "preserveDetails": 20, "reduceColorNoise": 30, "sharpenDetails": 15, "removeJpegArtifact": true}),
            json!({"strength": 2, "preserveDetails": 70, "reduceColorNoise": 5, "sharpenDetails": 0, "removeJpegArtifact": false}),
        ),
        ("filter.other.highPass", json!({"radius": 10}), json!({"radius": 6}), json!({"radius": 4})),
        (
            "filter.other.hsbHsl",
            json!({"inputMode": "rgb", "rowOrder": "hsb"}),
            json!({"inputMode": "rgb", "rowOrder": "hsl"}),
            json!({"inputMode": "hsl", "rowOrder": "rgb"}),
        ),
        (
            "filter.other.maximum",
            json!({"radius": 1, "preserve": "squareness"}),
            json!({"radius": 2, "preserve": "roundness"}),
            json!({"radius": 3.5, "preserve": "squareness"}),
        ),
        (
            "filter.other.minimum",
            json!({"radius": 1, "preserve": "squareness"}),
            json!({"radius": 4, "preserve": "roundness"}),
            json!({"radius": 7, "preserve": "squareness"}),
        ),
        (
            "filter.other.offset",
            json!({"horizontal": 0, "vertical": 0, "undefinedAreas": "wrap"}),
            json!({"horizontal": 7, "vertical": 3, "undefinedAreas": "repeat"}),
            json!({"horizontal": -9, "vertical": -8, "undefinedAreas": "transparent"}),
        ),
        ("filter.pixelate.mezzotint", json!({"type": "fineDots"}), json!({"type": "mediumLines"}), json!({"type": "shortLines"})),
        ("filter.stylize.traceContour", json!({"level": 128}), json!({"level": 100, "edge": "upper"}), json!({"level": 40, "edge": "lower"})),
    ]
}

fn app() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open(h: &mut App, command: &str) -> DialogId {
    let id = super::filter_dialog::open(h.state_mut(), command).expect("the dialog opens");
    h.run_steps(4);
    id
}

fn set(h: &mut App, id: DialogId, values: &Value) {
    let ctx = h.ctx.clone();
    for (key, value) in values.as_object().unwrap() {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value.clone()).unwrap();
    }
    h.run_steps(2);
}

/// Clicks a footer button. Alt turns Cancel into Reset.
fn click(h: &mut App, label: &str, modifiers: egui::Modifiers) {
    h.get_by_label(label).click_modifiers(modifiers);
    h.run_steps(5);
}

/// The dialog is open with `values`; a row that was never set has the default of its kind, `first`.
#[track_caller]
fn assert_shows(h: &App, id: DialogId, command: &str, values: &Value, first: &Value, when: &str) {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap_or_else(|| panic!("{command} {when}: the dialog is open"));
    let sent = crate::filter_dialog::command_params(command, dialog.fields());
    for (key, want) in values.as_object().unwrap() {
        let got = sent.get(key).unwrap_or(&first[key]);
        assert!(got == want || got.as_f64().is_some_and(|n| Some(n) == want.as_f64()), "{command} {when}: {key} is {got}, not {want}");
    }
}

#[test]
fn reset_returns_to_the_values_the_dialog_opened_with() {
    let mut h = app();
    for (command, first, used, other) in filters() {
        let id = open(&mut h, command);
        assert_shows(&h, id, command, &first, &first, "at the first use");
        set(&mut h, id, &other);
        assert_shows(&h, id, command, &other, &first, "after a change");
        click(&mut h, "Cancel", egui::Modifiers::ALT);
        assert_shows(&h, id, command, &first, &first, "after Reset at the first use");
        set(&mut h, id, &used);
        click(&mut h, "OK", egui::Modifiers::NONE);

        // Values that were cancelled are not what Reset returns to.
        let id = open(&mut h, command);
        assert_shows(&h, id, command, &used, &first, "at the next opening");
        set(&mut h, id, &other);
        click(&mut h, "Cancel", egui::Modifiers::NONE);
        let id = open(&mut h, command);
        for _ in 0..2 {
            set(&mut h, id, &other);
            click(&mut h, "Cancel", egui::Modifiers::ALT);
            assert_shows(&h, id, command, &used, &first, "after Reset");
        }
        click(&mut h, "Cancel", egui::Modifiers::NONE);

        // A smart filter's dialog goes back to the filter's own values.
        let id = crate::filter_dialog::open_smart_edit(h.state_mut(), command, other.as_object().unwrap(), Value::Null).unwrap();
        h.run_steps(4);
        set(&mut h, id, &used);
        click(&mut h, "Cancel", egui::Modifiers::ALT);
        assert_shows(&h, id, command, &other, &first, "after Reset of a smart filter");
        click(&mut h, "Cancel", egui::Modifiers::NONE);
    }
}

#[test]
fn other_filters_still_go_back_to_their_defaults() {
    let command = "filter.pixelate.mosaic";
    let (first, used) = (json!({"cellSize": 10}), json!({"cellSize": 40}));
    let mut h = app();
    let id = open(&mut h, command);
    set(&mut h, id, &used);
    click(&mut h, "OK", egui::Modifiers::NONE);
    let id = open(&mut h, command);
    assert_shows(&h, id, command, &used, &first, "at the next opening");
    set(&mut h, id, &json!({"cellSize": 25}));
    click(&mut h, "Cancel", egui::Modifiers::ALT);
    assert_shows(&h, id, command, &first, &first, "after Reset");
}
