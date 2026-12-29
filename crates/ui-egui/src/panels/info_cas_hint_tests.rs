//! #30956: Info panel hints during Content-Aware Scale.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const OUTSIDE_HINT: &str =
    if cfg!(target_os = "macos") { "Return applies the transform; Escape cancels it." } else { "Enter applies the transform; Escape cancels it." };
const INSIDE_HINT: &str = if cfg!(target_os = "macos") {
    "Drag to move the box. Return applies the transform; Escape cancels it."
} else {
    "Drag to move the box. Enter applies the transform; Escape cancels it."
};
const SPACEBAR_HINT: &str = "The spacebar switches to the navigation tools.";
const MOVE_TOOL_HINT: &str = "Drag to move the layer or selection.";
const SELECTION_BRUSH_HINT: &str = "Click and drag to mark an area with the Selection Brush.";

const INSIDE: [f64; 2] = [80.0, 70.0];
const OUTSIDE: [f64; 2] = [140.0, 120.0];
const CORNER: [f64; 2] = [120.0, 100.0];
// Inside the box, clear of its handles and its centre.
const BODY: [f64; 2] = [60.0, 55.0];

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

fn pointer(h: &mut H, at: [f64; 2], pressed: Option<bool>) {
    let pos = testing::to_screen(h.state(), at);
    h.event(Event::PointerMoved(pos));
    if let Some(pressed) = pressed {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
}

fn drag(h: &mut H, from: [f64; 2]) {
    pointer(h, from, None);
    pointer(h, from, Some(true));
    h.event(Event::PointerMoved(testing::to_screen(h.state(), [from[0] + 6.0, from[1] + 9.0])));
    h.run_steps(4);
}

fn shows(h: &H, text: &str) -> bool {
    h.query_by_role_and_label(Role::Label, text).is_some()
}

#[test]
fn content_aware_scale_hint_tracks_pointer_inside_and_outside_and_clears_on_enter_and_escape() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    assert!(shows(&h, MOVE_TOOL_HINT));

    // Outside box -> Enter/Escape + spacebar, no Drag to move the box.
    open(&mut h, "edit.contentAwareScale");
    pointer(&mut h, OUTSIDE, None);
    assert!(shows(&h, OUTSIDE_HINT));
    assert!(shows(&h, SPACEBAR_HINT));
    assert!(!shows(&h, INSIDE_HINT));
    assert!(!shows(&h, MOVE_TOOL_HINT));

    // Inside box -> Drag to move the box first, then Enter/Escape + spacebar.
    pointer(&mut h, INSIDE, None);
    assert!(shows(&h, INSIDE_HINT));
    assert!(shows(&h, SPACEBAR_HINT));
    assert!(!shows(&h, OUTSIDE_HINT));

    // Leaving the box returns to the outside hint.
    pointer(&mut h, OUTSIDE, None);
    assert!(shows(&h, OUTSIDE_HINT));
    assert!(shows(&h, SPACEBAR_HINT));
    assert!(!shows(&h, INSIDE_HINT));

    // Enter applies and removes the CAS hint.
    h.key_press(Key::Enter);
    h.run_steps(6);
    assert!(h.state().ui.transform.is_none(), "Enter applies Content-Aware Scale");
    assert!(!shows(&h, OUTSIDE_HINT) && !shows(&h, INSIDE_HINT) && !shows(&h, SPACEBAR_HINT));
    assert!(shows(&h, MOVE_TOOL_HINT));

    // Reopen and cancel with Escape -> clears CAS hint too.
    open(&mut h, "edit.contentAwareScale");
    pointer(&mut h, INSIDE, None);
    assert!(shows(&h, INSIDE_HINT));
    h.key_press(Key::Escape);
    h.run_steps(6);
    assert!(h.state().ui.transform.is_none(), "Escape cancels Content-Aware Scale");
    assert!(!shows(&h, OUTSIDE_HINT) && !shows(&h, INSIDE_HINT) && !shows(&h, SPACEBAR_HINT));
    assert!(shows(&h, MOVE_TOOL_HINT));
}

#[test]
fn free_transform_and_unmeasured_cas_drag_keep_their_existing_hints() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    crate::tool_memory::select(h.state_mut(), Tool::SelectionBrush);
    h.run_steps(4);

    // Free Transform with pointer inside stays Idle (not Content-Aware Scale's Move hint).
    open(&mut h, "edit.freeTransform");
    pointer(&mut h, INSIDE, None);
    assert!(shows(&h, OUTSIDE_HINT));
    assert!(shows(&h, SPACEBAR_HINT));
    assert!(!shows(&h, INSIDE_HINT));
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);

    // Content-Aware Scale drag was not measured: keeps the active tool's hint.
    open(&mut h, "edit.contentAwareScale");
    drag(&mut h, CORNER);
    assert!(!shows(&h, OUTSIDE_HINT) && !shows(&h, INSIDE_HINT));
    assert!(shows(&h, SELECTION_BRUSH_HINT));
}

#[test]
fn content_aware_scale_keeps_the_tools_hint_where_a_drag_does_not_move_the_box() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    h.state_mut().session.prefs.edit(|p| p.tools.show_reference_point = true);
    crate::tool_memory::select(h.state_mut(), Tool::SelectionBrush);
    h.run_steps(4);
    open(&mut h, "edit.contentAwareScale");

    let keeps_tool_hint = |h: &H, case: &str| {
        assert!(shows(h, SELECTION_BRUSH_HINT), "{case}");
        assert!(!shows(h, INSIDE_HINT) && !shows(h, OUTSIDE_HINT), "{case}");
    };
    for (at, case) in [([118.0, 98.0], "just inside a corner handle"), ([118.0, 70.0], "just inside an edge handle"), (INSIDE, "the reference point")] {
        pointer(&mut h, BODY, None);
        assert!(shows(&h, INSIDE_HINT), "before {case}");
        pointer(&mut h, at, None);
        keeps_tool_hint(&h, case);
        pointer(&mut h, at, Some(true));
        keeps_tool_hint(&h, case);
        pointer(&mut h, at, Some(false));
        keeps_tool_hint(&h, case);
    }

    // A press that has not moved keeps the move hint; with Alt the same spot places the reference point.
    pointer(&mut h, BODY, Some(true));
    assert!(shows(&h, INSIDE_HINT));
    pointer(&mut h, BODY, Some(false));
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(4);
    keeps_tool_hint(&h, "Alt inside the box");
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
    assert!(shows(&h, INSIDE_HINT));
}
