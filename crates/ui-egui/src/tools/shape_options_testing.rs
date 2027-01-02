//! The options bar of the shape tools in a harness, and typing into its number fields, for the tests beside it.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::vector::Knot;
use photocraft_doc::{LayerContent, LayerId, LiveShape, ShapeLayer};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

pub(super) type Bar = Harness<'static, Box<PhotocraftApp>>;

/// An 800 x 600 document with `tool` current. No contextual task bar sits over a canvas drag.
pub(super) fn new_app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.ui.panels.context_task_bar = false;
    app.sync_views();
    app.ui.tool = tool;
    app
}

/// The options bar over `app`, its numbers written as the region `tag` writes them, whatever the machine's own is.
pub(super) fn bar_in(mut app: Box<PhotocraftApp>, tag: &str) -> Bar {
    app.framework.use_number_region(tag);
    // The app's frame hooks run around each pass, as in the window, so keys reach the fields through them.
    let mut h = Harness::builder().with_size(vec2(2400.0, 300.0)).with_step_dt(1.0 / 60.0).build_app(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(3);
    h
}

pub(super) fn bar(app: Box<PhotocraftApp>) -> Bar {
    bar_in(app, "en-US")
}

/// Shows the bar of `tool`.
pub(super) fn pick(h: &mut Bar, tool: Tool) {
    h.state_mut().ui.tool = tool;
    h.run_steps(2);
}

/// The number field labelled `label` (`W` for `W:`), if the bar has one.
pub(super) fn find<'h>(h: &'h Bar, label: &str) -> Option<egui_kittest::Node<'h>> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
}

pub(super) fn field<'h>(h: &'h Bar, label: &str) -> egui_kittest::Node<'h> {
    find(h, label).unwrap_or_else(|| panic!("the {label} field"))
}

/// The text the field shows, without a pixel unit.
pub(super) fn shown(h: &Bar, label: &str) -> String {
    field(h, label).value().unwrap_or_default().trim_end_matches("px").trim_end().to_owned()
}

/// Clicks into the field, presses `key` with `modifiers` there and commits with Enter. Returns what [`answer`] does.
pub(super) fn step(h: &mut Bar, label: &str, modifiers: Modifiers, key: Key) -> Option<String> {
    field(h, label).click();
    h.run_steps(1);
    h.key_press_modifiers(modifiers, key);
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(2);
    answer(h)
}

/// Types `text` over the field's text and commits it with `commit`. Returns what [`answer`] does.
pub(super) fn enter(h: &mut Bar, label: &str, text: &str, commit: Key) -> Option<String> {
    enter_parts(h, label, &[text], commit)
}

/// [`enter`] with a frame after each of `parts`.
pub(super) fn enter_parts(h: &mut Bar, label: &str, parts: &[&str], commit: Key) -> Option<String> {
    field(h, label).click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    for part in parts {
        h.event(egui::Event::Text((*part).into()));
        h.run_steps(1);
        assert!(messages(h).is_empty(), "{label}: no alert before the commit");
    }
    h.key_press(commit);
    h.run_steps(3);
    answer(h)
}

/// The messages of the open alerts.
pub(super) fn messages(h: &Bar) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// The message of the open alert, at most one, which OK then closes for good without changing a value.
pub(super) fn answer(h: &mut Bar) -> Option<String> {
    let open = messages(h);
    assert!(open.len() <= 1, "one alert, {open:?}");
    let values = |h: &Bar| (h.state().ui.tool_options.clone(), shape(h.state()).and_then(|s| s.live.clone()), steps(h.state()));
    if let Some(id) = crate::dialogs::alerts::alerts(h.state()).first().copied() {
        let before = values(h);
        crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
        h.run_steps(2);
        assert!(messages(h).is_empty(), "OK closes the alert for good: {:?}", messages(h));
        assert!(values(h) == before, "the value was there before OK: {open:?}");
    }
    open.into_iter().next()
}

/// Whether `alert` opened, which says that the closest value of `range` was taken.
pub(super) fn closest(alert: Option<String>, range: [&str; 2]) -> bool {
    let Some(alert) = alert else { return false };
    assert!(alert.ends_with("Closest value inserted."), "{alert}");
    assert_eq!(numbers(&alert), range, "{alert}");
    true
}

/// The numbers an alert names.
pub(super) fn numbers(message: &str) -> Vec<String> {
    let digits: String = message.chars().filter(|c| c.is_ascii_digit() || c.is_whitespace()).collect();
    digits.split_whitespace().map(str::to_owned).collect()
}

/// A drag of the current tool on the canvas.
pub(super) fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    let none = Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: (from[0] + to[0]) / 2.0, y: (from[1] + to[1]) / 2.0, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, none);
}

pub(super) fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

/// The active layer's shape, if it is a shape layer.
fn shape(app: &PhotocraftApp) -> Option<&ShapeLayer> {
    match &app.session.active()?.doc.layer(active(app))?.content {
        LayerContent::Shape(shape) => Some(shape),
        _ => None,
    }
}

/// The active shape layer's live shape.
pub(super) fn live(app: &PhotocraftApp) -> LiveShape {
    shape(app).and_then(|s| s.live.clone()).expect("a live shape")
}

/// The anchors and handles of the active shape layer's outline.
pub(super) fn outline(app: &PhotocraftApp) -> Vec<Knot> {
    shape(app).expect("a shape layer").path.subpaths[0].knots.clone()
}

/// The active live line's length and thickness.
pub(super) fn line_size(app: &PhotocraftApp) -> (f64, f64) {
    photocraft_engine::vector_cmds::line_frame_size(&live(app)).expect("a live line")
}

pub(super) fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}
