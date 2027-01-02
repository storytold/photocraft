//! #27456: a value typed past a Brush Settings field's range takes the closest value and opens the range alert. Values
//! in the range, slider drags, text that is no number and the two fields whose range is not measured open none.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::paint::Control;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type Panel = Harness<'static, Box<PhotocraftApp>>;

const SHAPE_DYNAMICS: usize = 1;
const SCATTERING: usize = 2;

/// A field per place that reads a typed value: the tip's Size, Hardness and Spacing rows and the plain number row, the
/// steps of a Control row (Shape Dynamics' Size row, which draws its own wrapper, and Scattering's, which does not), and
/// the Dual Brush rows, a page with a tip of its own: its Size goes through the same row as the tip's, its Spacing
/// reports on its own. By section, with the unit each shows.
const FIELDS: [(usize, &str, &str); 8] = [
    (0, "Size", "px"),
    (0, "Angle", "\u{b0}"),
    (0, "Hardness", "%"),
    (0, "Spacing", "%"),
    (SHAPE_DYNAMICS, "Fade steps", ""),
    (SCATTERING, "Fade steps", ""),
    (4, "Size", "px"),
    (4, "Spacing", "%"),
];

/// The Brush Settings panel on page `section`, every page's box ticked and `control` in each Control row used here.
fn panel(section: usize, control: Control) -> Panel {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut brush = (*app.session.tools.brush).clone();
    brush.shape_dynamics.enabled = true;
    brush.scattering.enabled = true;
    brush.texture.enabled = true;
    brush.dual_brush.enabled = true;
    brush.color_dynamics.enabled = true;
    brush.transfer.enabled = true;
    brush.pose.enabled = true;
    brush.pressure_size = false;
    brush.pressure_opacity = false;
    for dynamic in [
        &mut brush.shape_dynamics.size,
        &mut brush.shape_dynamics.roundness,
        &mut brush.scattering.scatter,
        &mut brush.color_dynamics.fg_bg,
        &mut brush.transfer.opacity,
    ] {
        dynamic.control = control;
    }
    app.run("tools.setBrush", json!({"brush": brush})).unwrap();
    app.ui.tool = Tool::Brush;
    app.ui.brush_section = section;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(700.0, 1600.0)).with_step_dt(1.0 / 60.0).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            (crate::panels::registry::entry("brushSettings").expect("the Brush Settings panel").body)(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn control<'h>(h: &'h Panel, role: Role, label: &str) -> egui_kittest::Node<'h> {
    h.query_all_by_role(role)
        .find(|n| n.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} {role:?}"))
}

fn value(h: &Panel, label: &str) -> f64 {
    control(h, Role::SpinButton, label).accesskit_node().numeric_value().expect("the field shows a number")
}

fn limits(h: &Panel, label: &str) -> (f64, f64) {
    let node = control(h, Role::SpinButton, label);
    let node = node.accesskit_node();
    (node.min_numeric_value().expect("a lowest value"), node.max_numeric_value().expect("a highest value"))
}

/// Types `text` over the text of the field `label` and presses Enter.
fn enter(h: &mut Panel, label: &str, text: &str) {
    control(h, Role::SpinButton, label).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

/// The messages of the open alerts.
fn alerts(h: &Panel) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().map(|d| d.fields.as_ref().expect("the alert's text")["message"].to_string()).collect()
}

/// `text` without spaces and the marks that group digits, which differ by region ("9,999", "9 999").
fn squashed(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace() && !matches!(c, '.' | ',' | '\'' | '\u{2019}')).collect::<String>().replace('\u{2212}', "-")
}

/// Shows the page `section`, with `control` in the Size and Roundness rows of Shape Dynamics.
fn turn_to(h: &mut Panel, section: usize, control: Control) {
    h.state_mut().ui.brush_section = section;
    let mut brush = (*h.state().session.tools.brush).clone();
    brush.shape_dynamics.size.control = control;
    brush.shape_dynamics.roundness.control = control;
    h.state_mut().run("tools.setBrush", json!({"brush": brush})).unwrap();
    h.run_steps(3);
}

/// Each field past both ends; an end typed exactly opens none.
#[test]
fn a_value_typed_past_either_end_of_a_field_takes_the_closest_with_one_alert() {
    let mut h = panel(0, Control::Fade);
    for (section, label, unit) in FIELDS {
        turn_to(&mut h, section, Control::Fade);
        let (low, high) = limits(&h, label);
        for (typed, closest) in [(high + 1.0, high), (low - 1.0, low)] {
            enter(&mut h, label, &format!("{typed}"));
            let open = alerts(&h);
            assert_eq!(open.len(), 1, "page {section}, {label} {typed}: {open:?}");
            let range = squashed(&format!("between {low}{unit} and {high}{unit} is"));
            assert!(squashed(&open[0]).contains(&range), "page {section}, {label}: {} names the range {range}", open[0]);
            h.get_by_label("OK").click();
            h.run_steps(4);
            assert_eq!(alerts(&h).len(), 0, "page {section}, {label} {typed}: OK closes the only alert");
            assert_eq!(value(&h, label), closest, "page {section}, {label} {typed}");
        }
        for end in [high, low] {
            enter(&mut h, label, &format!("{end}"));
            assert_eq!((value(&h, label), alerts(&h).len()), (end, 0), "page {section}, {label}: its end typed exactly opens no alert");
        }
    }
}

/// A drag past the end, a range that is not measured (the value is held to it without a word) and text that is no number.
#[test]
fn slider_drags_unmeasured_ranges_and_text_that_is_no_number_open_no_alert() {
    let mut h = panel(0, Control::Fade);
    for (section, label) in [(0, "Size"), (0, "Hardness"), (0, "Spacing"), (2, "Count")] {
        turn_to(&mut h, section, Control::Fade);
        let (_, high) = limits(&h, label);
        let track = control(&h, Role::Slider, label).rect();
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let end = track.right_center() + vec2(track.width(), 0.0);
        h.event(Event::PointerMoved(track.center()));
        h.run_steps(1);
        h.event(press(track.center(), true));
        h.run_steps(1);
        h.event(Event::PointerMoved(end));
        h.run_steps(2);
        h.event(press(end, false));
        h.run_steps(3);
        assert_eq!(value(&h, label), high, "{label}: the drag reached the end");
        assert_eq!(alerts(&h).len(), 0, "{label}");
    }

    for (section, label) in [(0, "Size"), (0, "Angle"), (SHAPE_DYNAMICS, "Fade steps")] {
        turn_to(&mut h, section, Control::Fade);
        let before = value(&h, label);
        enter(&mut h, label, "abc");
        assert_eq!(alerts(&h).len(), 0, "{label}: text that is no number");
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert_eq!(value(&h, label), before, "{label}: the value stays");
    }

    for (control, label) in [(Control::PenTilt, "Tilt Scale"), (Control::Fade, "Minimum Roundness")] {
        turn_to(&mut h, SHAPE_DYNAMICS, control);
        let (_, high) = limits(&h, label);
        enter(&mut h, label, &format!("{}", high + 1.0));
        assert_eq!(value(&h, label), high, "{label}");
        assert_eq!(alerts(&h).len(), 0, "{label}");
    }
}
