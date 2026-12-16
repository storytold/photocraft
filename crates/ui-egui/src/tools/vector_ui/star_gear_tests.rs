//! #16870: Star's independent fixed-size gear prefills only the click dialog.

use craft::draw::ui::shape_drag::CreateShapeDialog;
use craft::ui::dialog::StackDialog as _;
use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::{Tool, ToolOptions};

const GEAR: &str = "Set additional shape and path options";
type H = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

fn app(fixed: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Star;
    app.ui.panels.context_task_bar = false;
    let o = &mut app.ui.tool_options;
    o.star_fixed_size = fixed;
    o.star_outer_radius = Some(100.0);
    o.star_inner_radius = Some(40.0);
    app
}

fn gear() -> H {
    let mut h = super::super::test_input::harness(Tool::Star);
    h.get_by_label(GEAR).click();
    h.run_steps(4);
    h
}

fn type_radius(h: &mut H, label: &str, value: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(value.into()));
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn disabled(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().is_disabled()
}

#[test]
fn gear_follows_arrangement_and_starts_unconstrained_with_empty_disabled_radii() {
    let mut h = super::super::test_input::harness(Tool::Star);
    let (gear, arrange) = (h.get_by_label(GEAR).rect(), h.get_by_label("Path arrangement").rect());
    assert!(arrange.right() <= gear.left() && (arrange.center().y - gear.center().y).abs() < 4.0);
    h.get_by_label(GEAR).click();
    h.run_steps(4);
    assert_eq!(h.get_by_role_and_label(Role::RadioButton, "Unconstrained").accesskit_node().toggled(), Some(Toggled::True));
    assert!(disabled(&h, "Outer Radius") && disabled(&h, "Inner Radius"));
    assert_eq!((h.state().ui.tool_options.star_outer_radius, h.state().ui.tool_options.star_inner_radius), (None, None));
    for label in ["Symmetric", "Square", "Proportional", "Freeform", "Star Ratio", "Smooth Indents", "From Center", "Rubber Band"] {
        assert!(h.query_by_label(label).is_none(), "Star does not inherit {label}");
    }
    assert!(!disabled(&h, "Thickness"), "the Star preview now accepts its independent line setting");
    assert!(h.query_by_label("Path preview options are not available for Star yet.").is_none());
}

#[test]
fn fixed_size_enables_both_fields_and_unconstrained_preserves_them_greyed() {
    let mut h = gear();
    let before = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    h.get_by_role_and_label(Role::RadioButton, "Fixed Size").click();
    h.run_steps(3);
    assert!(!disabled(&h, "Outer Radius") && !disabled(&h, "Inner Radius"));
    type_radius(&mut h, "Outer Radius", "100");
    type_radius(&mut h, "Inner Radius", "40");
    let o = &h.state().ui.tool_options;
    assert_eq!((o.star_fixed_size, o.star_outer_radius, o.star_inner_radius), (true, Some(100.0), Some(40.0)));
    assert_eq!((o.rect_constraint.as_str(), o.rect_fixed_width, o.rect_fixed_height), ("unconstrained", 0.0, 0.0));
    h.get_by_role_and_label(Role::RadioButton, "Unconstrained").click();
    h.run_steps(3);
    assert!(disabled(&h, "Outer Radius") && disabled(&h, "Inner Radius"));
    assert_eq!((h.state().ui.tool_options.star_outer_radius, h.state().ui.tool_options.star_inner_radius), (Some(100.0), Some(40.0)));
    assert_eq!(h.state().session.active().unwrap().doc, before);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
}

#[test]
fn a_fixed_click_prefills_the_semantic_star_dialog_in_pixels_with_the_tools_points() {
    // Requires the separate #16871 dialog's agreed pixel-valued JSON contract.
    for points in [5, 8] {
        let mut app = app(true);
        app.ui.tool_options.star_points = points;
        let doc = app.session.active().unwrap().doc.clone();
        let history = app.session.active().unwrap().history.past_len();
        tool_event(&mut app, ToolEvent::Down { x: 400.0, y: 300.0, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Up { x: 400.0, y: 300.0 }, Modifiers::NONE);
        let dialog = app.framework.dialogs.get::<CreateShapeDialog>().expect("the click opens Create Star");
        let fields = dialog.json_fields().unwrap();
        assert_eq!(
            (fields["outerRadius"].as_f64(), fields["innerRadius"].as_f64(), fields["points"].as_u64()),
            (Some(100.0), Some(40.0), Some(u64::from(points)))
        );
        assert_eq!(app.session.active().unwrap().doc, doc);
        assert_eq!(app.session.active().unwrap().history.past_len(), history);
    }
}

fn dragged(fixed: bool, modifiers: Modifiers) -> (Value, Value) {
    let mut app = app(fixed);
    app.ui.tool_options.star_points = 8;
    // Alt at press samples a pixel; introduce drag constraints only after the Star owns the gesture.
    tool_event(&mut app, ToolEvent::Down { x: 400.0, y: 300.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 520.0, y: 340.0, pressure: 1.0 }, modifiers);
    tool_event(&mut app, ToolEvent::Up { x: 520.0, y: 340.0 }, modifiers);
    assert!(app.framework.dialogs.get::<CreateShapeDialog>().is_none(), "a real drag does not open the click dialog");
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    let info = app.run("shape.info", json!({"layer": layer})).unwrap();
    assert_eq!(info["kind"], "star", "{modifiers:?}: compare a committed Star drag");
    assert!(!info["path"]["subpaths"].as_array().unwrap().is_empty());
    (info["live"].clone(), info["path"].clone())
}

#[test]
fn fixed_size_does_not_change_normal_shift_or_alt_star_drags() {
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT] {
        assert_eq!(dragged(true, modifiers), dragged(false, modifiers), "{modifiers:?}: the gear never supplies a drag constraint");
    }
}

#[test]
fn a_short_moved_drag_keeps_its_dialog_defaults_instead_of_using_fixed_gear_values() {
    let fields = |fixed| {
        let mut app = app(fixed);
        tool_event(&mut app, ToolEvent::Down { x: 400.0, y: 300.0, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x: 401.0, y: 300.0, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Up { x: 401.0, y: 300.0 }, Modifiers::NONE);
        app.framework.dialogs.get::<CreateShapeDialog>().expect("a short drag keeps its existing click-dialog route").json_fields().unwrap()
    };
    assert_eq!(fields(true), fields(false));
}

#[test]
fn defaults_round_trip_old_settings_and_star_only_reset_are_independent() {
    let mut options = ToolOptions::default();
    assert_eq!((options.star_fixed_size, options.star_outer_radius, options.star_inner_radius), (false, None, None));
    options.star_fixed_size = true;
    options.star_outer_radius = Some(100.0);
    options.star_inner_radius = Some(40.0);
    let mut saved = serde_json::to_value(&options).unwrap();
    assert_eq!(serde_json::from_value::<ToolOptions>(saved.clone()).unwrap(), options);
    for key in ["star_fixed_size", "star_outer_radius", "star_inner_radius"] {
        saved.as_object_mut().unwrap().remove(key);
    }
    let old: ToolOptions = serde_json::from_value(saved).unwrap();
    assert_eq!((old.star_fixed_size, old.star_outer_radius, old.star_inner_radius), (false, None, None));
    crate::tool_reset::reset_options(&mut options, Tool::Rectangle);
    assert_eq!((options.star_fixed_size, options.star_outer_radius, options.star_inner_radius), (true, Some(100.0), Some(40.0)));
    options.rect_constraint = "fixedSize".into();
    options.rect_fixed_width = 120.0;
    crate::tool_reset::reset_options(&mut options, Tool::Star);
    assert_eq!((options.star_fixed_size, options.star_outer_radius, options.star_inner_radius), (false, None, None));
    assert_eq!((options.rect_constraint.as_str(), options.rect_fixed_width), ("fixedSize", 120.0));
}

#[test]
fn only_a_complete_finite_fixed_pair_overrides_dialog_defaults() {
    let mut o = ToolOptions::default();
    o.star_outer_radius = Some(100.0);
    o.star_inner_radius = Some(40.0);
    assert!(super::star_click_fields(&o).is_none());
    o.star_fixed_size = true;
    assert_eq!(super::star_click_fields(&o).unwrap(), [("outerRadius", json!(100.0)), ("innerRadius", json!(40.0)), ("points", json!(5))]);
    for inner in [None, Some(f64::NAN), Some(-1.0)] {
        o.star_inner_radius = inner;
        assert!(super::star_click_fields(&o).is_none());
    }
}
