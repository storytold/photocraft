use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, ParamKind};
use craft::ui::value_drag::SliderScale;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

const MAXIMUM: &str = "filter.other.maximum";

fn radius_scale(preserve: &str) -> SliderScale {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let spec = photocraft_engine::command_specs().iter().find(|c| c.id == MAXIMUM).expect("maximum command").params;
    let base = crate::filter_dialog::params(&mut app, MAXIMUM, spec);
    let mut fields = DialogFields::new();
    fields.set("preserve", FieldValue::Text(preserve.into()));
    let rows = crate::filter_dialog::maximum_radius_scale(base, &fields);
    match rows.iter().find(|p| p.key == "radius").expect("radius row").kind {
        ParamKind::Range { scale, .. } => scale,
        ref kind => panic!("radius is no slider: {kind:?}"),
    }
}

#[test]
fn maximum_slider_places_match_measured_tables_for_squareness_and_roundness() {
    let squareness = [
        (0.2, 0.0),
        (1.0, 0.0),
        (2.0, 0.01),
        (5.0, 0.02),
        (10.0, 0.05),
        (25.0, 0.13),
        (50.0, 0.27),
        (100.0, 0.54),
        (175.0, 0.75),
        (250.0, 0.87),
        (375.0, 0.95),
        (500.0, 1.0),
    ];
    let roundness = [
        (0.2, 0.0),
        (0.5, 0.02),
        (1.0, 0.05),
        (2.0, 0.10),
        (5.0, 0.27),
        (10.0, 0.30),
        (25.0, 0.40),
        (50.0, 0.45),
        (100.0, 0.55),
        (175.0, 0.75),
        (250.0, 0.85),
        (375.0, 0.93),
        (500.0, 1.0),
    ];

    for (preserve, places) in [("squareness", squareness.as_slice()), ("roundness", roundness.as_slice())] {
        let range = 0.2..=500.0;
        let scale = radius_scale(preserve);
        for &(value, place) in places {
            let got = scale.position(&range, value);
            assert!((got - place).abs() < 0.02, "{preserve}: {value} is at {got}, want {place}");
            let at = scale.value_at(&range, place);
            let again = scale.position(&range, at);
            assert!((again - place).abs() < 0.02, "{preserve}: place {place} gave {at}, sits at {again}");
        }
    }

    // Sub-pixel radii under Squareness (e.g. 0.4 px) must not clamp up to 1 px on the slider track.
    let sq_scale = radius_scale("squareness");
    let range = 0.2..=500.0;
    let pos_04 = sq_scale.position(&range, 0.4);
    let pos_10 = sq_scale.position(&range, 1.0);
    assert!(pos_04 > 0.0 && pos_04 < pos_10, "0.4 px ({pos_04}) must sit strictly between 0.2 px (0.0) and 1.0 px ({pos_10})");
    let rt_04 = sq_scale.value_at(&range, pos_04);
    assert!((rt_04 - 0.4).abs() < 1e-6 && rt_04 < 1.0, "0.4 px round-tripped to {rt_04}");

    // Other filter sliders (such as Minimum and Median) keep their existing scale.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let min_spec = photocraft_engine::command_specs().iter().find(|c| c.id == "filter.other.minimum").expect("minimum command").params;
    let min_rows = crate::filter_dialog::params(&mut app, "filter.other.minimum", min_spec);
    let min_scale = match min_rows.iter().find(|p| p.key == "radius").expect("radius row").kind {
        ParamKind::Range { scale, .. } => scale,
        ref kind => panic!("minimum radius is no slider: {kind:?}"),
    };
    assert_eq!(min_scale, SliderScale::Log);
    let med_spec = photocraft_engine::command_specs().iter().find(|c| c.id == "filter.noise.median").expect("median command").params;
    let med_rows = crate::filter_dialog::params(&mut app, "filter.noise.median", med_spec);
    let med_scale = match med_rows.iter().find(|p| p.key == "radius").expect("radius row").kind {
        ParamKind::Range { scale, .. } => scale,
        ref kind => panic!("median radius is no slider: {kind:?}"),
    };
    assert_eq!(med_scale.position(&(1.0..=500.0), 1.0), 0.0);
}

#[test]
fn maximum_dialog_switches_slider_scale_when_preserve_changes_and_accepts_typed_radii() {
    for command in [MAXIMUM, "layer.newFilterLayer.other.maximum"] {
        check_maximum_dialog(command);
    }
}

fn check_maximum_dialog(command: &str) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 40, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    let id = crate::filter_dialog::open(h.state_mut(), command).expect("the dialog opens");
    h.run_steps(4);

    let radius = |h: &Harness<'static, Box<PhotocraftApp>>| {
        let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
        crate::filter_dialog::command_params(command, dialog.fields())["radius"].as_f64().unwrap()
    };
    let click_track = |h: &mut Harness<'static, Box<PhotocraftApp>>, place: f32| {
        let track = h.get_by_role(Role::Slider).rect();
        let pos = egui::pos2(track.left() + track.width() * place, track.center().y);
        h.event(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            h.run_steps(1);
        }
        h.run_steps(2);
    };

    // With Squareness (default), 54 % of the track gives ~100 px (not ~13 px from log scale),
    // and the left edge stays under 1 px (0.2 px) rather than clamping sub-pixel values to 1 px.
    click_track(&mut h, 0.54);
    let sq_val = radius(&h);
    assert!((sq_val - 100.0).abs() <= 5.0, "{command}: squareness at 54% gave {sq_val}");
    click_track(&mut h, 0.0);
    let sq_left = radius(&h);
    assert!(sq_left < 1.0, "{command}: squareness left edge gave {sq_left}, want < 1.0 px");

    // Switch Preserve to Roundness: clicking 30 % of the track now gives ~10 px (vs ~56 px on Squareness).
    h.get_by_role(Role::ComboBox).click();
    h.run_steps(2);
    h.get_by_label("Roundness").click();
    h.run_steps(3);
    click_track(&mut h, 0.30);
    let rn_val = radius(&h);
    assert!((rn_val - 10.0).abs() <= 2.0, "{command}: roundness at 30% gave {rn_val}");

    // Typing still accepts allowed values.
    let is_radius = |label: Option<String>| label.is_some_and(|label| label.trim_end_matches(':') == "Radius");
    h.get_all_by_role(Role::SpinButton).find(|n| is_radius(n.accesskit_node().label())).expect("the Radius field").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("25".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(radius(&h), 25.0, "{command}");
}

#[test]
fn maximum_squareness_drag_near_04_px_stays_under_1_px() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 40, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    let saved = DialogFields::from_pairs([("radius", FieldValue::Number(0.4)), ("preserve", FieldValue::Text("squareness".into()))]);
    craft::ui::runtime::memory::set_saved_value::<Option<DialogFields>>(
        &h.ctx,
        &craft::ui::runtime::memory::SaveKey::named(crate::dialogs::params::memory_scope(MAXIMUM)),
        Some(saved),
    );
    let id = crate::filter_dialog::open(h.state_mut(), MAXIMUM).expect("the dialog opens");
    h.run_steps(4);

    let radius = |h: &Harness<'static, Box<PhotocraftApp>>| {
        let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
        crate::filter_dialog::command_params(MAXIMUM, dialog.fields())["radius"].as_f64().unwrap()
    };
    let track = h.get_by_role(Role::Slider).rect();
    let pos_04 = egui::pos2(track.left() + track.width() * 0.000625, track.center().y);
    let drag_left = egui::pos2(pos_04.x - 12.0, pos_04.y);
    let before = radius(&h);
    assert!((before - 0.4).abs() < 1e-6, "dialog opened at {before}, want 0.4 px");
    h.event(egui::Event::PointerMoved(pos_04));
    h.event(egui::Event::PointerButton { pos: pos_04, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(drag_left));
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: drag_left, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    let after = radius(&h);
    assert!((after - before).abs() > 1e-6 && after < 1.0, "squareness drag near 0.4 px gave {after}, want changed from {before} px and < 1.0 px");
}
