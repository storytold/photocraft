//! View › Compare with Original (#28253): the View dropdown's top/bottom split and single view beside the left/right
//! split, and what the mode keeps for its next use.

use egui::accesskit::{Action, ActionRequest, Role, TreeId};
use egui::{CursorIcon, Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::SavedPrefsExt as _;
use serde_json::{Value, json};

use crate::canvas::compare_split::{COMMAND, on, report};
use crate::canvas::testing;
use crate::{PhotocraftApp, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// A white document whose current image is red, with the Brush as the tool, in an app with the preferences `prefs`.
fn harness(prefs: Option<String>) -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        if let Some(prefs) = &prefs {
            session.load_prefs_json(prefs).unwrap();
        }
        session.prefs.edit(|prefs| {
            prefs.tools.enable_flick_panning = false;
            prefs.general.animated_zoom = false;
        });
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        new_document(&mut app);
        app.ui.tool = Tool::Brush;
        app
    });
    h.run_steps(8);
    h
}

fn new_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
}

/// The same user after a restart: only the saved preferences are left.
fn restarted(h: &H) -> H {
    harness(Some(h.state().session.prefs_to_json()))
}

fn compare(h: &mut H, params: Value) -> Result<Value, String> {
    let ctx = h.ctx.clone();
    let answer = crate::menus::invoke(h.state_mut(), &ctx, COMMAND, params);
    h.run_steps(4);
    answer
}

fn shown(h: &H) -> Value {
    report(h.state())["view"].clone()
}

fn position(h: &H) -> f64 {
    report(h.state())["position"].as_f64().expect("the line has a place")
}

fn canvas(h: &H) -> egui::Rect {
    testing::view(h.state()).expect("the canvas shows a view").rect
}

/// The screen y of the level line.
fn line_y(h: &H) -> f32 {
    canvas(h).top() + canvas(h).height() * position(h) as f32
}

fn centre(h: &H) -> Pos2 {
    testing::to_screen(h.state(), [200.0, 150.0])
}

fn pointer(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
}

fn button(h: &mut H, at: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

fn drag(h: &mut H, from: Pos2, to: Pos2) {
    pointer(h, from);
    button(h, from, true);
    pointer(h, from + (to - from) * 0.5);
    pointer(h, to);
    button(h, to, false);
}

fn press(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

fn has_line(h: &H) -> bool {
    h.query_all_by_role(Role::Splitter).any(|node| node.accesskit_node().label().as_deref() == Some("Comparison Line"))
}

/// Picks the entry `label` of the options bar's View dropdown.
fn pick(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::ComboBox, "View").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ListBoxOption, label).click();
    h.run_steps(6);
}

#[test]
fn the_dropdown_lists_the_views_in_order_and_switches_at_once() {
    let mut h = harness(None);
    compare(&mut h, json!({})).unwrap();
    assert_eq!(shown(&h), "leftRight", "the first use");
    h.get_by_role_and_label(Role::ComboBox, "View").click();
    h.run_steps(4);
    let top = |h: &H, label: &str| h.get_by_role_and_label(Role::ListBoxOption, label).rect().top();
    let tops = ["Split Left/Right", "Split Top/Bottom", "Original Only"].map(|label| top(&h, label));
    assert!(tops[0] < tops[1] && tops[1] < tops[2], "the order: {tops:?}");
    press(&mut h, Key::Escape);
    assert!(on(h.state()), "Escape closes the open list only");

    for (label, view, line) in [("Split Top/Bottom", "topBottom", true), ("Original Only", "single", false), ("Split Left/Right", "leftRight", true)] {
        pick(&mut h, label);
        assert_eq!((shown(&h), has_line(&h)), (json!(view), line), "{label}");
        assert!(on(h.state()));
    }
}

#[test]
fn the_level_line_drags_up_and_down_and_starts_at_the_centre_again() {
    let mut h = harness(None);
    compare(&mut h, json!({"view": "topBottom"})).unwrap();
    assert!((line_y(&h) - centre(&h).y).abs() < 1.0, "starts at the image's centre");
    // Far from the handle and a few pixels beside the line.
    let start = line_y(&h);
    let from = Pos2::new(canvas(&h).left() + 60.0, start + 5.0);
    pointer(&mut h, from);
    assert_eq!(h.output().platform_output.cursor_icon, CursorIcon::ResizeVertical);
    drag(&mut h, from, from - vec2(0.0, 90.0));
    let moved = line_y(&h);
    assert!(moved < start - 50.0, "dragged from {start} to {moved}");

    let image = centre(&h);
    let from = Pos2::new(image.x, moved + 60.0);
    pointer(&mut h, from);
    assert_ne!(h.output().platform_output.cursor_icon, CursorIcon::ResizeVertical);
    drag(&mut h, from, from + vec2(40.0, 30.0));
    assert!((centre(&h) - image).length() > 20.0, "the Hand pans beside the line");
    assert!((line_y(&h) - moved).abs() < 1.0, "the line keeps its place on screen");

    // The keyboard moves it the way the keys point.
    let id = h.query_all_by_role(Role::Splitter).find(|n| n.accesskit_node().label().as_deref() == Some("Comparison Line"));
    let id = id.expect("the line's node").accesskit_node().locate().0;
    h.event(Event::AccessKitActionRequest(ActionRequest { action: Action::Focus, target_tree: TreeId::ROOT, target_node: id, data: None }));
    h.run_steps(3);
    for (key, down) in [(Key::ArrowDown, true), (Key::ArrowUp, false), (Key::PageDown, true), (Key::PageUp, false)] {
        let before = position(&h);
        press(&mut h, key);
        assert!(if down { position(&h) > before } else { position(&h) < before }, "{key:?}");
    }
    // So do the steps assistive technology asks for, in both splits.
    for view in ["topBottom", "leftRight"] {
        compare(&mut h, json!({"view": view, "position": 0.5})).unwrap();
        for (action, more) in [(Action::Increment, true), (Action::Decrement, false)] {
            let before = position(&h);
            h.event(Event::AccessKitActionRequest(ActionRequest { action, target_tree: TreeId::ROOT, target_node: id, data: None }));
            h.run_steps(3);
            assert!(if more { position(&h) > before } else { position(&h) < before }, "{view} {action:?}");
        }
    }
    compare(&mut h, json!({"on": false, "view": "topBottom"})).unwrap();
    compare(&mut h, json!({})).unwrap();
    assert!((line_y(&h) - centre(&h).y).abs() < 1.0, "starting again puts it back at the centre");
}

#[test]
fn view_and_tool_are_kept_for_another_document_and_after_a_restart_but_not_the_line() {
    let mut h = harness(None);
    compare(&mut h, json!({"view": "topBottom", "position": 0.2})).unwrap();
    press(&mut h, Key::Z);
    press(&mut h, Key::Escape);
    assert_eq!((on(h.state()), h.state().ui.tool), (false, Tool::Brush));
    let kept = |h: &mut H, case: &str| {
        compare(h, json!({"on": true})).unwrap();
        assert_eq!((shown(h), h.state().ui.tool), (json!("topBottom"), Tool::Zoom), "{case}");
        assert!((line_y(h) - centre(h).y).abs() < 1.0, "{case}: the line starts at the centre");
        compare(h, json!({"on": false})).unwrap();
        assert_eq!(h.state().ui.tool, Tool::Brush, "{case}");
    };
    kept(&mut h, "the same document");
    new_document(h.state_mut());
    h.run_steps(4);
    kept(&mut h, "another document");
    let mut h = restarted(&h);
    kept(&mut h, "after a restart");
    // Back to the Hand is remembered as well, also when another tool ends the comparison.
    compare(&mut h, json!({"on": true})).unwrap();
    press(&mut h, Key::H);
    press(&mut h, Key::E);
    assert!(!on(h.state()));
    let mut h = restarted(&h);
    compare(&mut h, json!({"on": true})).unwrap();
    assert_eq!(h.state().ui.tool, Tool::Hand);
}

#[test]
fn a_damaged_setting_starts_the_first_uses_view() {
    for stored in [json!({"view": "diagonal", "zoom": "yes"}), json!(7), json!({"zoom": 1, "view": null})] {
        let mut h = harness(Some(json!({"compareView": stored}).to_string()));
        compare(&mut h, json!({})).unwrap();
        assert_eq!((shown(&h), h.state().ui.tool), (json!("leftRight"), Tool::Hand), "{stored}");
    }
}

#[test]
fn automation_sets_and_reads_the_view() {
    let mut h = harness(None);
    assert_eq!(compare(&mut h, json!({"view": "topBottom", "position": 0.25})).unwrap(), json!({"on": true, "position": 0.25, "view": "topBottom"}));
    assert_eq!(compare(&mut h, json!({"view": "topBottom"})).unwrap()["position"], 0.25, "the same view: the line stays");
    for bad in
        [json!({"view": "diagonal"}), json!({"view": 1}), json!({"view": "single", "position": 0.5}), json!({"on": false, "view": "single", "position": 0.5})]
    {
        assert!(compare(&mut h, bad.clone()).is_err(), "{bad}");
        assert_eq!((shown(&h), position(&h)), (json!("topBottom"), 0.25), "{bad} changes nothing");
    }
    assert_eq!(compare(&mut h, json!({"view": "single"})).unwrap(), json!({"on": true, "position": null, "view": "single"}));
    assert!(compare(&mut h, json!({"position": 0.5})).is_err(), "no line to move");
    assert_eq!(compare(&mut h, json!({"on": false, "view": "leftRight"})).unwrap(), json!({"on": false, "position": null, "view": "leftRight"}));
}

#[test]
fn the_first_escape_only_leaves_the_dropdown() {
    let mut h = harness(None);
    compare(&mut h, json!({})).unwrap();
    h.get_by_role_and_label(Role::ComboBox, "View").focus();
    h.run_steps(4);
    let focused = |h: &H| h.get_by_role_and_label(Role::ComboBox, "View").is_focused();
    assert!(focused(&h));
    press(&mut h, Key::Escape);
    assert!(on(h.state()) && !focused(&h), "the first Escape takes the focus away");
    press(&mut h, Key::Escape);
    assert!(!on(h.state()), "the second ends the comparison");
}

#[test]
fn enter_opens_the_focused_dropdown_and_keeps_comparing() {
    let mut h = harness(None);
    compare(&mut h, json!({})).unwrap();
    h.get_by_role_and_label(Role::ComboBox, "View").focus();
    h.run_steps(4);
    press(&mut h, Key::Enter);
    assert!(on(h.state()), "the dropdown takes Enter");
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "Original Only").is_some(), "its list is open");
    press(&mut h, Key::Escape);

    // After a press on the canvas it leaves, also in the view without a line.
    for view in ["topBottom", "single"] {
        compare(&mut h, json!({"view": view})).unwrap();
        let at = Pos2::new(canvas(&h).left() + 60.0, canvas(&h).bottom() - 60.0);
        pointer(&mut h, at);
        button(&mut h, at, true);
        button(&mut h, at, false);
        press(&mut h, Key::Enter);
        assert!(!on(h.state()), "{view}");
    }
}

#[test]
fn a_view_set_through_the_preferences_starts_its_line_at_the_centre() {
    let mut h = harness(None);
    compare(&mut h, json!({"view": "leftRight", "position": 0.2})).unwrap();
    let set = |h: &mut H, view: &str| {
        h.state_mut().run("prefs.set", json!({"path": "compareView", "value": {"view": view, "zoom": false}})).unwrap();
        h.run_steps(4);
        assert_eq!((on(h.state()), shown(h)), (true, json!(view)));
    };
    set(&mut h, "topBottom");
    assert!((line_y(&h) - centre(&h).y).abs() < 1.0, "the level line starts at the image's centre");
    compare(&mut h, json!({"position": 0.2})).unwrap();
    set(&mut h, "single");
    set(&mut h, "topBottom");
    assert!((line_y(&h) - centre(&h).y).abs() < 1.0, "also after the view without a line");
}

#[test]
fn inspection_reports_no_task_bar_while_comparing() {
    // No bar of the edit tools: the comparison's own bar is the only one reported.
    let mut h = harness(None);
    h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [100, 100, 120, 80], "fill": "#0000ff"})).unwrap();
    h.state_mut().ui.panels.context_task_bar = true;
    h.state_mut().ui.tool = Tool::Hand;
    h.run_steps(8);
    let task_bar = |h: &mut H| {
        let ctx = h.ctx.clone();
        let (request, _reply) = crate::control::ControlRequest::new("ui.inspect", json!({}));
        let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect replies at once") };
        reply["result"]["taskBar"].clone()
    };
    assert_eq!(task_bar(&mut h)["visible"], true, "the shape's bar shows before the comparison");
    compare(&mut h, json!({})).unwrap();
    assert!(on(h.state()));
    h.run_steps(4);
    let bar = task_bar(&mut h);
    assert_eq!(bar["visible"], true, "the comparison's own bar is the one reported: {bar}");
    assert!(matches!(h.state().ui.task_bar_track.context, crate::state::TaskBarContext::Compare { .. }), "not the shape's bar");
    compare(&mut h, json!({})).unwrap();
    assert!(!on(h.state()));
    h.run_steps(6);
    assert_eq!(task_bar(&mut h)["visible"], true, "and the bar comes back with the end of it");
}

/// What the canvas draws, on a device of its own.
mod gpu_tests {
    use super::*;

    /// Whether the screen shows the opened image (white) or the current one (red) at `at`.
    fn shows_opened(h: &mut H, at: Pos2) -> bool {
        let image = h.render().expect("the window renders");
        let ppp = h.ctx.pixels_per_point();
        let px = image.get_pixel((at.x * ppp) as u32, (at.y * ppp) as u32).0;
        assert!(px[0] > 200, "a pixel of the image at {at:?}: {px:?}");
        px[1] > 200
    }

    #[test]
    fn the_opened_image_is_above_the_level_line_whose_handle_follows_it_and_alone_in_the_single_view() {
        let _gpu = photocraft_testkit::gpu_lock();
        let mut h = harness(None);
        compare(&mut h, json!({"view": "topBottom"})).unwrap();
        // Beside the handle.
        let at = centre(&h) + vec2(50.0, 0.0);
        assert!(shows_opened(&mut h, at - vec2(0.0, 20.0)), "opened above the line");
        assert!(!shows_opened(&mut h, at + vec2(0.0, 20.0)), "current below the line");
        // The handle covers the red below the line, and moves sideways with the image.
        h.state_mut().ui.views[0].center[0] += 80.0;
        h.run_steps(4);
        let below = Pos2::new(centre(&h).x, line_y(&h) + 6.0);
        assert!((below.x - canvas(&h).center().x).abs() > 40.0, "the image is panned");
        let red = |h: &mut H, at: Pos2| {
            let ppp = h.ctx.pixels_per_point();
            let px = h.render().unwrap().get_pixel((at.x * ppp) as u32, (at.y * ppp) as u32).0;
            px[0] > 200 && px[1] < 60 && px[2] < 60
        };
        let old_place = Pos2::new(canvas(&h).center().x, below.y);
        assert!(!red(&mut h, below) && red(&mut h, old_place), "the handle is at the image's centre");
        h.state_mut().ui.views[0].center[0] -= 80.0;
        h.run_steps(4);
        let corners = [[8.0, 8.0], [392.0, 8.0], [8.0, 292.0], [392.0, 292.0]];
        pick(&mut h, "Original Only");
        for corner in corners {
            let at = testing::to_screen(h.state(), corner);
            assert!(shows_opened(&mut h, at), "the single view shows the opened image at {corner:?}");
        }
        let middle = centre(&h);
        assert!(shows_opened(&mut h, middle), "no line or handle in the middle");
        pick(&mut h, "Split Left/Right");
        let at = centre(&h) + vec2(0.0, 40.0);
        assert!(shows_opened(&mut h, at - vec2(20.0, 0.0)) && !shows_opened(&mut h, at + vec2(20.0, 0.0)));
    }
}
