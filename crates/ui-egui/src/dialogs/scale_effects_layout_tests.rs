//! #14996: Scale Layer Effects is titled as in Photoshop and its one row is a whole-percent field whose arrow opens a
//! linear slider, instead of the schema dialog's always-shown logarithmic slider for 1..1000.

use craft::settings::Remembered;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use egui::accesskit::{Role, Toggled};
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::app::framework::BuildApp as _;
use crate::{PhotocraftApp, Services};

#[path = "scale_effects_field_tests.rs"]
mod field;

const SCALE_EFFECTS: &str = "layer.layerStyle.scaleEffects";
const GAUSSIAN_BLUR: &str = "filter.blur.gaussianBlur";

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    // The Background cannot carry a layer style, so the dialogs open on a normal layer.
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    app
}

fn dialog(command: &str) -> AppHarness {
    open_dialog(app(), command).0
}

/// Shows the open dialog through the app's dialog runner.
fn open_dialog(mut app: Box<PhotocraftApp>, command: &str) -> (AppHarness, DialogId) {
    let id = super::filter_dialog::open(&mut app, command).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run();
    (h, id)
}

fn sliders(h: &Harness<'_, Box<PhotocraftApp>>) -> usize {
    h.query_all_by_role(Role::Slider).count()
}

fn scale(h: &Harness<'_, Box<PhotocraftApp>>) -> f64 {
    h.get_by_role_and_label(Role::SpinButton, "Scale").accesskit_node().numeric_value().expect("the Scale field has a number")
}

fn preview(h: &AppHarness) -> Option<Toggled> {
    h.get_by_role_and_label(Role::CheckBox, "Preview").accesskit_node().toggled()
}

#[test]
fn the_dialog_is_titled_scale_layer_effects() {
    let h = dialog(SCALE_EFFECTS);
    assert!(h.query_by_role_and_label(Role::Dialog, "Scale Layer Effects").is_some());
    assert!(h.query_by_role_and_label(Role::Dialog, "Scale Effects").is_none());
}

#[test]
fn the_scale_row_is_a_field_with_a_popup_slider_and_no_drawn_slider() {
    let h = dialog(SCALE_EFFECTS);
    assert_eq!(scale(&h), 100.0);
    assert_eq!(sliders(&h), 0, "no slider is drawn under the field");
    assert!(h.query_by_role_and_label(Role::Button, "Slider").is_some(), "the field has the popup-slider arrow");
}

#[test]
fn the_popup_slider_runs_linearly_over_1_to_1000_and_sets_the_field() {
    let mut h = dialog(SCALE_EFFECTS);
    h.get_by_role_and_label(Role::Button, "Slider").click();
    h.run();
    let track = h.get_by_role(Role::Slider).rect();
    let middle = track.center();
    h.hover_at(middle);
    h.drag_at(middle);
    h.run();
    h.drop_at(middle);
    h.run();
    let value = scale(&h);
    assert!((450.0..=550.0).contains(&value), "the middle of a linear 1..1000 slider is about 500, got {value}");
    assert_eq!(value.fract(), 0.0, "whole percents");
}

#[test]
fn typed_out_of_range_scale_clamps_and_opens_a_titled_integer_alert() {
    for (typed, closest) in [("0", 1.0), ("-5", 1.0), ("1001", 1000.0)] {
        let mut h = dialog(SCALE_EFFECTS);
        h.get_by_role_and_label(Role::SpinButton, "Scale").click();
        h.run_steps(1);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(typed.into()));
        h.run_steps(1);
        h.key_press(egui::Key::Tab);
        h.run_steps(3);
        let alert = h.get_by_role_and_label(Role::AlertDialog, "Scale Layer Effects");
        let dialogs = h.state().framework.dialogs.open_dialogs();
        assert!(dialogs.iter().any(|dialog| {
            dialog
                .fields
                .as_ref()
                .and_then(|fields| fields["message"].as_str())
                .is_some_and(|message| message.starts_with("An integer between 1 and ") && message.contains("Closest value inserted"))
        }));
        alert.get_by_label("OK").click();
        h.run();
        assert_eq!(scale(&h), closest, "{typed} clamps to its nearest limit");
    }
}

#[test]
fn scale_reopens_at_100_and_keeps_the_last_preview_choice() {
    let mut h = dialog(SCALE_EFFECTS);
    h.state_mut().run("layer.layerStyle.dropShadow", json!({"distance": 6, "size": 8})).unwrap();
    assert_eq!(preview(&h), Some(Toggled::True));
    h.get_by_role_and_label(Role::CheckBox, "Preview").click();
    h.run();
    assert_eq!(preview(&h), Some(Toggled::False));

    h.get_by_role_and_label(Role::Button, "Slider").click();
    h.run();
    let middle = h.get_by_role(Role::Slider).rect().center();
    h.hover_at(middle);
    h.drag_at(middle);
    h.run();
    h.drop_at(middle);
    h.run();
    assert_ne!(scale(&h), 100.0);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Dialog, "Scale Layer Effects").is_none());

    let id = super::filter_dialog::open(h.state_mut(), SCALE_EFFECTS).unwrap();
    h.run_steps(3);
    assert_eq!(scale(&h), 100.0);
    assert_eq!(preview(&h), Some(Toggled::False), "OK keeps Preview off");

    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "preview", json!(true)).unwrap();
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Dialog, "Scale Layer Effects").is_none());
    let id = super::filter_dialog::open(h.state_mut(), SCALE_EFFECTS).unwrap();
    h.run_steps(3);
    assert_eq!(scale(&h), 100.0);
    assert_eq!(preview(&h), Some(Toggled::True), "Escape keeps the programmatic Preview change");

    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "preview", json!(false)).unwrap();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    super::filter_dialog::open(h.state_mut(), SCALE_EFFECTS).unwrap();
    h.run_steps(3);
    assert_eq!(scale(&h), 100.0);
    assert_eq!(preview(&h), Some(Toggled::False), "cancelling without a frame keeps the final Preview");
}

#[test]
fn the_legacy_scale_is_ignored_and_gaussian_blur_still_remembers() {
    let mut app = app();
    app.run("edit.fill", json!({"color": "#3366cc"})).unwrap();
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(SCALE_EFFECTS.into(), json!({"scale": 240.0}));
        prefs.dialogs.insert(GAUSSIAN_BLUR.into(), json!({"radius": 7.0}));
    });
    app.framework.move_memories(&mut app.session);
    let migrated = Remembered::<DialogFields>::new(format!("photocraft.{SCALE_EFFECTS}")).recall(app.framework.host()).unwrap();
    assert_eq!(migrated.number("scale"), Some(240.0));

    // Frame hooks bind the app's settings host before a dialog reads its saved fields.
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).build_app(|ui, app| crate::dialogs::run(app, ui), app);
    h.run_steps(2);
    let id = super::filter_dialog::open(h.state_mut(), SCALE_EFFECTS).unwrap();
    h.run_steps(3);
    assert_eq!(scale(&h), 100.0, "a migrated Scale value does not change the opening value");
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);

    let radius = |h: &AppHarness, id| h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Gaussian Blur is open").fields().number("radius");
    let id = super::filter_dialog::open(h.state_mut(), GAUSSIAN_BLUR).unwrap();
    h.run_steps(3);
    assert_eq!(radius(&h, id), Some(7.0), "Gaussian Blur uses its own remembered value");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "radius", json!(11.0)).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let id = super::filter_dialog::open(h.state_mut(), GAUSSIAN_BLUR).unwrap();
    h.run_steps(3);
    assert_eq!(radius(&h, id), Some(11.0), "Gaussian Blur still remembers after OK");
}

#[test]
fn scale_effects_alt_reset_preserves_preview_and_a_fresh_app_starts_with_it_on() {
    let (mut h, id) = open_dialog(app(), SCALE_EFFECTS);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "scale", json!(150.0)).unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "preview", json!(false)).unwrap();
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(3);
    assert_eq!(scale(&h), 150.0);
    assert_eq!(preview(&h), Some(Toggled::False));

    let reset = h.get_by_role_and_label(Role::Button, "Reset").rect().center();
    h.event(Event::PointerMoved(reset));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: reset, button: PointerButton::Primary, pressed, modifiers: Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
    assert_eq!(scale(&h), 100.0);
    assert_eq!(preview(&h), Some(Toggled::False));

    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    drop(h);
    assert_eq!(preview(&dialog(SCALE_EFFECTS)), Some(Toggled::True));
}

#[test]
fn other_wide_range_rows_keep_their_drawn_slider() {
    let h = dialog("filter.blur.gaussianBlur");
    assert_eq!(sliders(&h), 1, "Gaussian Blur's 0.1..1000 radius keeps today's slider");
}
