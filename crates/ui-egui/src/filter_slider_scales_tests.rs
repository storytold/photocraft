//! #27228, #29760, #30272, #30325, #30813, #31153, #31995, #32268, #32358: these filter sliders place their values as measured
//! in the reference application, and the others keep their scale.

use std::ops::RangeInclusive;

use craft::ui::patterns::form_dialogs::{HostedParamDialog, ParamKind};
use craft::ui::value_drag::SliderScale;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

const GAUSSIAN: &str = "filter.blur.gaussianBlur";

/// The range and the scale of the slider `key` in the dialog of `command`.
fn slider(command: &str, key: &str) -> (RangeInclusive<f64>, SliderScale) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let spec = photocraft_engine::command_specs().iter().find(|c| c.id == command).expect("the command").params;
    let rows = crate::filter_dialog::params(&mut app, command, spec);
    match rows.iter().find(|p| p.key == key).unwrap_or_else(|| panic!("{command} has {key}")).kind {
        ParamKind::Range { min, max, scale, .. } => (min..=max, scale),
        ref kind => panic!("{key} is no slider: {kind:?}"),
    }
}

/// Values, each with its place as a share of the track.
type Places = &'static [(f64, f64)];

#[test]
fn values_sit_at_the_measured_places() {
    const SMART_BLUR_COMMAND: &str = "filter.blur.smartBlur";
    const SMART_BLUR: Places = &[(0.1, 0.0), (25.0, 0.25), (50.0, 0.5), (75.0, 0.75), (100.0, 1.0)];
    let cases: [(&str, &str, Places); 12] = [
        ("filter.blur.boxBlur", "radius", &[(1.0, 0.0), (10.0, 0.05), (36.0, 0.19), (46.0, 0.25), (189.0, 0.5), (651.0, 0.75), (2000.0, 1.0)]),
        ("filter.blur.motionBlur", "distance", &[(1.0, 0.0), (46.0, 0.25), (190.0, 0.5), (657.0, 0.75), (2000.0, 1.0)]),
        (SMART_BLUR_COMMAND, "radius", SMART_BLUR),
        (SMART_BLUR_COMMAND, "threshold", SMART_BLUR),
        (GAUSSIAN, "radius", &[(0.1, 0.0), (2.4, 0.125), (4.6, 0.25), (7.5, 0.33), (36.0, 0.5), (159.0, 0.75), (1000.0, 1.0)]),
        (
            "filter.noise.median",
            "radius",
            &[(1.0, 0.0), (2.0, 0.005), (10.0, 0.05), (25.0, 0.13), (50.0, 0.27), (100.0, 0.54), (175.0, 0.75), (250.0, 0.87), (375.0, 0.95), (500.0, 1.0)],
        ),
        ("filter.other.highPass", "radius", &[(0.1, 0.0), (1.0, 0.05), (10.0, 0.4), (100.0, 0.64), (250.0, 0.82), (500.0, 0.88), (1000.0, 1.0)]),
        ("filter.stylize.emboss", "amount", &[(1.0, 0.0), (48.0, 0.25), (94.0, 0.5), (178.0, 0.75), (261.0, 0.88), (500.0, 1.0)]),
        ("filter.sharpen.unsharpMask", "amount", &[(1.0, 0.0), (23.0, 0.125), (46.0, 0.25), (92.0, 0.5), (175.0, 0.75), (252.0, 0.875), (500.0, 1.0)]),
        ("filter.sharpen.unsharpMask", "radius", &[(0.1, 0.0), (2.3, 0.125), (4.6, 0.25), (35.7, 0.5), (158.0, 0.75), (425.0, 0.875), (1000.0, 1.0)]),
        ("filter.sharpen.unsharpMask", "threshold", &[(0.0, 0.0), (22.0, 0.125), (45.0, 0.25), (91.0, 0.5), (136.0, 0.75), (192.0, 0.94), (255.0, 1.0)]),
        (
            "filter.stylize.traceContour",
            "level",
            &[(0.0, 0.0), (47.0, 0.26), (92.0, 0.5), (128.0, 0.7), (136.0, 0.75), (152.0, 0.83), (223.0, 0.98), (255.0, 1.0)],
        ),
    ];
    for (command, key, places) in cases {
        let (range, scale) = slider(command, key);
        for &(value, place) in places {
            let got = scale.position(&range, value);
            assert!((got - place).abs() < 0.02, "{command}: {value} is at {got}, not {place}");
            let back = scale.value_at(&range, place);
            if command == SMART_BLUR_COMMAND {
                // The expected quarter-track values are rounded.
                assert!((back - value).abs() < 0.1, "{command} {key}: place {place} gives {back}, expected about {value}");
            }
            let again = scale.position(&range, back);
            assert!((again - place).abs() < 0.02, "{command}: place {place} gives {back}, which sits at {again}");
        }
        let steps: Vec<f64> = (0..=200).map(|i| scale.value_at(&range, f64::from(i) / 200.0)).collect();
        assert!(steps.is_sorted() && steps.first() == Some(range.start()) && steps.last() == Some(range.end()), "{command}: {steps:?}");
    }
}

#[test]
fn other_sliders_stay_as_they_were() {
    for (command, key) in [("filter.stylize.emboss", "height"), ("filter.distort.twirl", "angle"), ("filter.pixelate.mosaic", "cellSize")] {
        assert_eq!(slider(command, key).1, SliderScale::Linear, "{command} {key}");
    }
}

#[test]
fn smart_sharpen_radius_matches_the_measured_positions() {
    let (range, scale) = slider("filter.sharpen.smartSharpen", "radius");
    for (radius, place) in [(1.0, 0.17), (2.5, 0.28)] {
        let position = scale.position(&range, radius);
        assert!((position - place).abs() < 0.03, "{radius} px sits at {position}");
    }
    let radii: Vec<_> = (0..=100).map(|i| scale.value_at(&range, f64::from(i) / 100.0)).collect();
    assert!(radii.is_sorted() && radii.first() == Some(range.start()) && radii.last() == Some(range.end()));
}

/// Gaussian Blur's slider sets whole pixels above 10 and tenths below; a typed radius keeps its tenths.
#[test]
fn gaussian_blur_drags_in_whole_pixels_above_ten() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    let id = crate::filter_dialog::open(h.state_mut(), GAUSSIAN).expect("the dialog opens");
    h.run_steps(4);
    let radius = |h: &Harness<'static, Box<PhotocraftApp>>| {
        let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
        crate::filter_dialog::command_params(GAUSSIAN, dialog.fields())["radius"].as_f64().unwrap()
    };
    let track = h.get_by_role(Role::Slider).rect();
    let (mut fine, mut coarse) = (false, false);
    for i in 1..20 {
        let pos = egui::pos2(track.left() + track.width() * i as f32 / 20.0, track.center().y);
        h.event(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            h.run_steps(1);
        }
        h.run_steps(2);
        let got = radius(&h);
        assert!(got <= 10.0 || got.fract() == 0.0, "{got} above 10 px");
        assert!((got * 10.0 - (got * 10.0).round()).abs() < 1e-9, "{got} is in tenths");
        fine |= got.fract() != 0.0;
        coarse |= got > 10.0;
    }
    assert!(fine && coarse, "below 10 px it takes tenths, and the track goes on above");
    let is_radius = |label: Option<String>| label.is_some_and(|label| label.trim_end_matches(':') == "Radius");
    h.get_all_by_role(Role::SpinButton).find(|n| is_radius(n.accesskit_node().label())).expect("the Radius field").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("25.3".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(radius(&h), 25.3);
    let field = h.get_all_by_role(Role::SpinButton).find(|n| is_radius(n.accesskit_node().label())).expect("the Radius field");
    assert!(field.accesskit_node().value().is_some_and(|text| text.starts_with("25.3")));
}
