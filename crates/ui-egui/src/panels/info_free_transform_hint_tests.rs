//! The hint line while a transform box is open: how it is applied and cancelled, and the drag that runs (#25382).

use craft::ui::runtime::frame::take_output;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::jobs::JobId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::{Tool, TransformHint};

const SPACEBAR: &str = "The spacebar switches to the navigation tools.";
const MOVE: &str = "Drag to move the layer or selection.";
const HINTS: [TransformHint; 4] = [TransformHint::Idle, TransformHint::Skew, TransformHint::ScaleCorner, TransformHint::Rotate];
const CORNER: [f64; 2] = [120.0, 100.0];
const RIGHT_EDGE: [f64; 2] = [120.0, 70.0];
const OUTSIDE: [f64; 2] = [140.0, 120.0];

type H = Harness<'static, Box<PhotocraftApp>>;

/// The red block at x 40..120, y 40..100 on its own layer, the Move tool, and the Info panel open.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 80, "height": 60})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.panels.context_task_bar = false;
    app.ui.extras.snap = false;
    crate::tool_memory::select(&mut app, Tool::Move);
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    app_harness(app)
}

fn open(h: &mut H, command: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(6);
    assert!(h.state().ui.transform.is_some(), "{command} opens a box");
}

fn line(hint: TransformHint) -> &'static str {
    super::transform_hint(hint)[0].unwrap()
}

fn shows(h: &H, text: &str) -> bool {
    h.query_by_role_and_label(Role::Label, text).is_some()
}

/// The panel shows the line of `hint` and of no other state (`None`: of none).
fn assert_hint(h: &H, hint: Option<TransformHint>, case: &str) {
    for other in HINTS {
        assert_eq!(shows(h, line(other)), Some(other) == hint, "{case}: {other:?}");
    }
}

fn pointer(h: &mut H, at: [f64; 2], pressed: Option<bool>) {
    let pos = testing::to_screen(h.state(), at);
    h.event(Event::PointerMoved(pos));
    if let Some(pressed) = pressed {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
}

/// Presses at `from` and drags a few pixels further, with the button still down.
fn drag(h: &mut H, from: [f64; 2]) {
    pointer(h, from, None);
    h.run_steps(2);
    pointer(h, from, Some(true));
    h.run_steps(2);
    pointer(h, [from[0] + 6.0, from[1] + 9.0], None);
    h.run_steps(4);
}

fn release(h: &mut H, from: [f64; 2]) {
    pointer(h, [from[0] + 6.0, from[1] + 9.0], Some(false));
    h.run_steps(4);
}

#[test]
fn a_drag_is_named_while_it_runs() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    for (command, from, hint) in [
        ("edit.freeTransform", CORNER, TransformHint::ScaleCorner),
        ("edit.freeTransform", OUTSIDE, TransformHint::Rotate),
        ("edit.transform.skew", RIGHT_EDGE, TransformHint::Skew),
        ("edit.transform.distort", CORNER, TransformHint::Skew),
        ("edit.transform.perspective", CORNER, TransformHint::Skew),
    ] {
        let case = format!("{command} from {from:?}");
        open(&mut h, command);
        drag(&mut h, from);
        assert_hint(&h, Some(hint), &case);
        assert_eq!(shows(&h, SPACEBAR), hint != TransformHint::ScaleCorner, "{case}: the spacebar line");
        release(&mut h, from);
        assert_hint(&h, Some(TransformHint::Idle), &format!("{case}, released"));
        crate::transform_tool::cancel(h.state_mut());
        h.run_steps(4);
        assert_hint(&h, None, &format!("{case}, cancelled"));
    }
}

/// Escape during a drag ends the drag alone, with the pointer still where it was; the next one closes the box.
#[test]
fn an_open_box_says_how_it_ends_and_escape_leaves_the_drag_then_the_box() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    assert!(shows(&h, MOVE));
    open(&mut h, "edit.freeTransform");
    assert_hint(&h, Some(TransformHint::Idle), "open");
    assert!(shows(&h, SPACEBAR));
    assert!(!shows(&h, MOVE));
    drag(&mut h, CORNER);
    assert_hint(&h, Some(TransformHint::ScaleCorner), "dragging");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "the box stays open");
    assert_hint(&h, Some(TransformHint::Idle), "drag cancelled");
    h.key_press(Key::Escape);
    h.run_steps(6);
    assert!(h.state().ui.transform.is_none(), "the box closes");
    assert_hint(&h, None, "closed");
    assert!(shows(&h, MOVE), "the tool's hint is back");
}

/// The Move tool's controls hand their drag to a new box: the hint goes from the tool's straight to the drag's.
#[test]
fn a_drag_on_the_move_tools_controls_is_announced_once_as_that_drag() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    h.state_mut().ui.tool_options.move_show_transform = true;
    h.run_steps(4);
    let pos = testing::to_screen(h.state(), CORNER);
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    pointer(&mut h, CORNER, Some(true));
    h.run_steps(2);
    take_output(&h.ctx);
    pointer(&mut h, [CORNER[0] + 6.0, CORNER[1] + 9.0], None);
    let mut heard = Vec::new();
    for _ in 0..6 {
        h.run_steps(1);
        heard.extend(take_output(&h.ctx).announcements.iter().map(ToString::to_string));
    }
    assert!(h.state().ui.transform.is_some(), "the drag opened the box");
    assert_hint(&h, Some(TransformHint::ScaleCorner), "handed over");
    assert_eq!(heard.iter().filter(|text| text.as_str() == line(TransformHint::ScaleCorner)).count(), 1, "{heard:?}");
    assert!(!heard.iter().any(|text| text.starts_with(line(TransformHint::Idle))), "{heard:?}");
}

/// An edge scale and Content-Aware Scale drags were not measured: the line stays the active tool's. So does Warp's
/// (`an_applied_box_that_still_commits_shows_the_tools_hint`).
#[test]
fn cases_that_were_not_measured_keep_the_tools_hint() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    crate::tool_memory::select(h.state_mut(), Tool::SelectionBrush);
    h.run_steps(4);
    let tool = "Click and drag to mark an area with the Selection Brush.";
    assert!(shows(&h, tool));
    open(&mut h, "edit.contentAwareScale");
    drag(&mut h, CORNER);
    assert_hint(&h, None, "content-aware scale");
    assert!(shows(&h, tool), "content-aware scale");
    release(&mut h, CORNER);
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);
    open(&mut h, "edit.freeTransform");
    assert!(!shows(&h, tool));
    drag(&mut h, RIGHT_EDGE);
    assert_hint(&h, None, "edge scale");
    assert!(shows(&h, tool), "edge scale");
}

/// A large layer's transform commits in a background job, which keeps the session until it ends.
#[test]
fn an_applied_box_that_still_commits_shows_the_tools_hint() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    for (tool, line, command, open_hint) in [
        (Tool::SelectionBrush, "Click and drag to mark an area with the Selection Brush.", "edit.freeTransform", Some(TransformHint::Idle)),
        (Tool::Move, MOVE, "edit.transform.warp", None),
    ] {
        crate::tool_memory::select(h.state_mut(), tool);
        open(&mut h, command);
        assert_hint(&h, open_hint, command);
        assert!(!shows(&h, line), "{command}: an open box hides the tool's hint");
        h.state_mut().transform_preview.as_mut().unwrap().committing = Some(JobId(u64::MAX));
        h.run_steps(4);
        assert!(h.state().ui.transform.is_some(), "{command}: the session stays");
        assert_hint(&h, None, command);
        assert!(shows(&h, line), "{command}: the tool's hint while the commit runs");
        h.state_mut().transform_preview.as_mut().unwrap().committing = None;
        crate::transform_tool::cancel(h.state_mut());
        h.run_steps(4);
    }
}
