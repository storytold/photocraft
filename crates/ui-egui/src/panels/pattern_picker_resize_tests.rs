//! #31093: the size the user drags the pattern picker of a tool's options bar to is the size it opens with next, in
//! another tool too. The drag, the centring under the swatch, the number of tiles in a row and the place inside the
//! window are the shared picker's own.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of `tool`.
fn bar(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 40})).unwrap();
    choose(&mut app, tool);
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1800.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// Makes `tool` the current tool, with the source that enables the pattern swatch on its bar.
fn choose(app: &mut PhotocraftApp, tool: Tool) {
    app.ui.tool = tool;
    app.ui.tool_options.bucket_fill_pattern = true;
}

/// The bar's pattern swatch: the smallest part named "Patterns" (the open picker and its list have that name too).
fn swatch(h: &H) -> Rect {
    h.query_all_by_label("Patterns")
        .filter(|n| n.accesskit_node().role() != Role::Label)
        .map(|n| n.rect())
        .filter(|r| r.width() > 1.0)
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("the pattern swatch on the bar")
}

/// The picker's popup, while it is open.
fn popup(h: &H) -> Option<Rect> {
    h.query_all_by_role(Role::Dialog).find(|n| n.accesskit_node().label().as_deref() == Some("Patterns")).map(|n| n.rect())
}

fn press(h: &mut H, at: Pos2, down: bool) {
    h.event(Event::PointerMoved(at));
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: down, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// Opens the picker with a click on the swatch. Returns the popup.
fn open(h: &mut H) -> Rect {
    let field = swatch(h);
    press(h, field.center(), true);
    press(h, field.center(), false);
    h.run_steps(4);
    popup(h).expect("a click on the swatch opens the picker")
}

/// Drags the picker's bottom right corner by `by`. Returns the popup's size after the drag.
fn drag_grip(h: &mut H, by: Vec2) -> Vec2 {
    let at = popup(h).expect("the picker is open").max - vec2(2.0, 2.0);
    press(h, at, true);
    h.event(Event::PointerMoved(at + by));
    h.run_steps(3);
    press(h, at + by, false);
    h.run_steps(4);
    popup(h).expect("the picker stays open after the drag").size()
}

#[test]
fn the_size_the_picker_is_left_at_in_one_tool_is_the_size_another_tool_opens_it_with() {
    let mut h = bar(Tool::PatternStamp);
    let before = open(&mut h);
    let left = drag_grip(&mut h, vec2(80.0, 60.0));
    assert!(left.x > before.width() + 10.0 && left.y > before.height() + 10.0, "the drag of the corner resized the picker: {before:?} to {left:?}");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(popup(&h).is_none(), "Escape closes the picker");

    choose(h.state_mut(), Tool::PaintBucket);
    h.run_steps(4);
    let shown = open(&mut h).size();
    assert!((shown - left).length() <= 1.0, "Paint Bucket opens the picker at the size Pattern Stamp left it at: {shown:?}, not {left:?}");
}
