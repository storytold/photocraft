//! #31107: on-canvas step hints and mode-synced status bar text for Perspective Warp.

use craft::behavior::kurbo::Point;
use craft::imaging::ui::warp::perspective::{PerspectiveEdit, PlaneMode};
use craft::ui::runtime::frame::take_output;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect as EguiRect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const LAYOUT_START_TITLE: &str = "Step 1 of 2: Define Planes";
const LAYOUT_READY_TITLE: &str = "Ready to Warp";
const WARP_START_TITLE: &str = "Step 2 of 2: Adjust Perspective";

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(10, 10, 390, 290), &[0.2, 0.6, 0.9, 1.0]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app
}

fn harness_with_app(app: Box<PhotocraftApp>) -> H {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_context(ctx).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(4);
    h
}

fn harness() -> H {
    harness_with_app(new_app())
}

fn ui_call(h: &mut H, params: Value) {
    let ctx = h.ctx.clone();
    crate::distort_ui::menu(h.state_mut(), &ctx, "edit.perspectiveWarp", &params).unwrap().unwrap();
    h.run_steps(3);
}

fn open_session(h: &mut H) -> Vec<String> {
    let _ = take_output(&h.ctx);
    let ctx = h.ctx.clone();
    crate::distort_ui::menu(h.state_mut(), &ctx, "edit.perspectiveWarp", &json!({})).unwrap().unwrap();
    collect_announcements(h, 3)
}

fn collect_announcements(h: &mut H, steps: usize) -> Vec<String> {
    let mut said = Vec::new();
    for _ in 0..steps {
        h.step();
        said.extend(take_output(&h.ctx).announcements);
    }
    said
}

fn hint_nodes(h: &H) -> Vec<(String, EguiRect, egui::accesskit::Live)> {
    use egui::accesskit::Role;
    h.query_all_by_role(Role::Status)
        .filter_map(|node| {
            let label = node.accesskit_node().label()?.to_owned();
            if label.starts_with(LAYOUT_START_TITLE) || label.starts_with(LAYOUT_READY_TITLE) || label.starts_with(WARP_START_TITLE) {
                Some((label, node.rect(), node.accesskit_node().live()))
            } else {
                None
            }
        })
        .collect()
}

fn dismiss_button_rect(h: &H) -> Option<EguiRect> {
    use egui::accesskit::Role;
    let hint_rect = hint_nodes(h).into_iter().next()?.1;
    h.query_all_by_role(Role::Button)
        .find(|node| node.accesskit_node().label().as_deref() == Some("Dismiss") && hint_rect.contains(node.rect().center()))
        .map(|node| node.rect())
}

fn drag_screen(h: &mut H, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.step();
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.step();
    h.event(Event::PointerMoved(from.lerp(to, 0.5)));
    h.step();
    h.event(Event::PointerMoved(to));
    h.step();
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

fn one_plane() -> Value {
    let quad = json!([[40.0, 40.0], [220.0, 40.0], [220.0, 200.0], [40.0, 200.0]]);
    json!([{"src": quad, "dst": quad}])
}

fn corner_screen_pos(h: &H, plane: usize, corner: usize) -> Pos2 {
    use egui::accesskit::Role;
    let name = format!("Plane {}, corner {}", plane + 1, corner + 1);
    h.query_all_by_role(Role::GraphicsObject)
        .find(|node| node.accesskit_node().label().as_deref() == Some(name.as_str()))
        .expect("corner graphics object in tree")
        .rect()
        .center()
}

#[test]
fn three_step_hints_appear_one_at_a_time_with_accessible_role_name_and_announcements() {
    let mut h = harness();

    // 1. Opening the session in Layout shows Step 1 as a polite live region on the first frame, without a duplicate
    // explicit frame announcement.
    let _ = take_output(&h.ctx);
    let ctx = h.ctx.clone();
    crate::distort_ui::menu(h.state_mut(), &ctx, "edit.perspectiveWarp", &json!({})).unwrap().unwrap();
    h.step();
    let first_frame_said = take_output(&h.ctx).announcements;
    assert!(first_frame_said.is_empty(), "Notice live region handles announcement without duplicate explicit announce: {first_frame_said:?}");
    let shown = hint_nodes(&h);
    assert_eq!(shown.len(), 1, "exactly one hint on first appearance frame: {shown:?}");
    assert!(shown[0].0.starts_with(LAYOUT_START_TITLE), "step 1 title: {}", shown[0].0);
    assert_eq!(shown[0].2, egui::accesskit::Live::Polite, "hint is a polite live region");
    assert!(collect_announcements(&mut h, 3).is_empty(), "step 1 emits no duplicate explicit announcements");

    // 2. Once a plane exists in Layout, the hint transitions to Ready to Warp as a polite live region.
    let _ = take_output(&h.ctx);
    crate::distort_ui::menu(h.state_mut(), &ctx, "edit.perspectiveWarp", &json!({"ui": {"planes": one_plane()}})).unwrap().unwrap();
    h.step();
    assert!(take_output(&h.ctx).announcements.is_empty(), "ready hint relies on Notice live region only");
    let shown = hint_nodes(&h);
    assert_eq!(shown.len(), 1, "exactly one hint after first plane: {shown:?}");
    assert!(shown[0].0.starts_with(LAYOUT_READY_TITLE), "ready hint title: {}", shown[0].0);
    assert_eq!(shown[0].2, egui::accesskit::Live::Polite, "ready hint is a polite live region");

    // 3. First visit to Warp shows Step 2 as a polite live region.
    let _ = take_output(&h.ctx);
    crate::distort_ui::menu(h.state_mut(), &ctx, "edit.perspectiveWarp", &json!({"ui": {"mode": "warp"}})).unwrap().unwrap();
    h.step();
    assert!(take_output(&h.ctx).announcements.is_empty(), "step 2 hint relies on Notice live region only");
    let shown = hint_nodes(&h);
    assert_eq!(shown.len(), 1, "exactly one hint in Warp: {shown:?}");
    assert!(shown[0].0.starts_with(WARP_START_TITLE), "step 2 title: {}", shown[0].0);
    assert_eq!(shown[0].2, egui::accesskit::Live::Polite, "step 2 hint is a polite live region");
}

#[test]
fn hints_close_by_mouse_and_keyboard_without_ending_session_and_canvas_stays_keyboard_usable() {
    let mut h = harness();
    let history_before = h.state().session.active().unwrap().history.past_len();
    open_session(&mut h);

    // Close the Layout Step 1 hint by mouse click.
    let btn_rect = dismiss_button_rect(&h).expect("dismiss button for step 1");
    let center = btn_rect.center();
    h.event(Event::PointerMoved(center));
    h.step();
    h.event(Event::PointerButton { pos: center, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.step();
    h.event(Event::PointerButton { pos: center, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    assert!(hint_nodes(&h).is_empty(), "step 1 hint closed by mouse");
    assert!(h.state().distort.perspective.is_some(), "closing hint by mouse does not end session");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history_before, "closing hint does not commit");

    // Add a plane and switch to Warp, then close the Warp hint by keyboard (focus Dismiss + Enter).
    ui_call(&mut h, json!({"ui": {"planes": one_plane()}}));
    ui_call(&mut h, json!({"ui": {"mode": "warp"}}));
    assert_eq!(hint_nodes(&h).len(), 1);
    let dismiss = h
        .query_all_by_role(egui::accesskit::Role::Button)
        .find(|node| {
            node.accesskit_node().label().as_deref() == Some("Dismiss")
                && hint_nodes(&h).first().is_some_and(|(_, rect, _)| rect.contains(node.rect().center()))
        })
        .expect("warp hint dismiss button");
    dismiss.focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(hint_nodes(&h).is_empty(), "warp hint closed by keyboard Enter");
    assert!(h.state().distort.perspective.is_some(), "Enter on Dismiss does not commit or cancel the session");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history_before);

    // Afterwards, the canvas is immediately usable by keyboard (nudge a corner pin with ArrowRight).
    let before = h.state().distort.perspective.as_ref().unwrap().warp.planes()[0].target;
    h.key_press(Key::ArrowRight);
    h.run_steps(2);
    let after = h.state().distort.perspective.as_ref().unwrap().warp.planes()[0].target;
    assert_ne!(after, before, "canvas responds to keyboard arrows right after closing the hint by keyboard");
}

#[test]
fn warp_hint_stays_dismissed_in_later_sessions_while_layout_hint_returns() {
    assert!(
        photocraft_engine::prefs::WARNING_DIALOG_KEYS.contains(&"perspectiveWarp.warpHint"),
        "warp hint preference key must be registered in WARNING_DIALOG_KEYS"
    );

    let mut h = harness();
    open_session(&mut h);
    ui_call(&mut h, json!({"ui": {"planes": one_plane()}}));
    ui_call(&mut h, json!({"ui": {"mode": "warp"}}));
    assert_eq!(hint_nodes(&h).len(), 1);

    // Close the Warp hint with its button.
    let btn_rect = dismiss_button_rect(&h).expect("warp hint dismiss button");
    let center = btn_rect.center();
    h.event(Event::PointerMoved(center));
    h.step();
    h.event(Event::PointerButton { pos: center, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.step();
    h.event(Event::PointerButton { pos: center, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    assert!(hint_nodes(&h).is_empty());
    let saved_dialogs = h.state().session.prefs().dialogs.clone();
    assert_eq!(saved_dialogs.get("perspectiveWarp.warpHint"), Some(&json!({"skip": true})));

    // End session and start a new one in the same app run.
    ui_call(&mut h, json!({"ui": {"cancel": true}}));
    open_session(&mut h);

    // Layout opening hint returns in the new session.
    let shown = hint_nodes(&h);
    assert_eq!(shown.len(), 1, "layout opening hint comes back in later sessions");
    assert!(shown[0].0.starts_with(LAYOUT_START_TITLE));

    // Entering Warp in the new session does NOT show the Warp hint again.
    ui_call(&mut h, json!({"ui": {"planes": one_plane()}}));
    ui_call(&mut h, json!({"ui": {"mode": "warp"}}));
    assert!(hint_nodes(&h).is_empty(), "dismissed warp hint stays away in later sessions");

    // Simulate an app restart: copy preferences into a fresh app and run startup `move_memories`.
    let mut restarted = new_app();
    restarted.session.edit_prefs(|p| {
        p.dialogs = saved_dialogs.clone();
    });
    restarted.framework.move_memories(&mut restarted.session);
    assert_eq!(
        restarted.session.prefs().dialogs.get("perspectiveWarp.warpHint"),
        Some(&json!({"skip": true})),
        "startup move_memories keeps perspectiveWarp.warpHint in Preferences.dialogs"
    );
    let mut h_restarted = harness_with_app(restarted);
    open_session(&mut h_restarted);
    ui_call(&mut h_restarted, json!({"ui": {"planes": one_plane()}}));
    ui_call(&mut h_restarted, json!({"ui": {"mode": "warp"}}));
    assert!(hint_nodes(&h_restarted).is_empty(), "dismissed warp hint survives app restart");

    // Preferences > General > Reset All Warning Dialogs restores the Warp hint.
    ui_call(&mut h_restarted, json!({"ui": {"cancel": true}}));
    h_restarted.state_mut().run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    open_session(&mut h_restarted);
    ui_call(&mut h_restarted, json!({"ui": {"planes": one_plane()}}));
    ui_call(&mut h_restarted, json!({"ui": {"mode": "warp"}}));
    let shown = hint_nodes(&h_restarted);
    assert_eq!(shown.len(), 1, "Reset All Warning Dialogs restores the Warp hint: {shown:?}");
    assert!(shown[0].0.starts_with(WARP_START_TITLE));
}

#[test]
fn hint_blocks_pin_drags_underneath_but_not_drags_beside_it() {
    let mut h = harness();
    open_session(&mut h);

    // First verify dragging beside the Layout hint draws a plane.
    let hint_rect = hint_nodes(&h)[0].1;
    let beside_from = Pos2::new(hint_rect.right() + 40.0, hint_rect.bottom() + 40.0);
    let beside_to = Pos2::new(beside_from.x + 80.0, beside_from.y + 60.0);
    drag_screen(&mut h, beside_from, beside_to);
    assert!(!h.state().distort.perspective.as_ref().unwrap().warp.planes().is_empty(), "drag beside layout hint draws a plane");

    // Now place a plane in Warp whose corner 0 is under the Warp hint box and corner 2 is well outside it.
    ui_call(&mut h, json!({"ui": {"planes": one_plane()}}));
    ui_call(&mut h, json!({"ui": {"mode": "warp"}}));
    let warp_hint_rect = hint_nodes(&h)[0].1;
    let c0_screen = corner_screen_pos(&h, 0, 0);
    let c2_screen = corner_screen_pos(&h, 0, 2);

    // Compute doc-to-screen scale from the two known corners (40,40) and (220,200) so we can place corner 0 squarely
    // under the hint box center and corner 2 clearly outside the hint box.
    let sx = (c2_screen.x - c0_screen.x) / (220.0 - 40.0);
    let sy = (c2_screen.y - c0_screen.y) / (200.0 - 40.0);
    let to_doc = |p: Pos2| [40.0 + f64::from((p.x - c0_screen.x) / sx), 40.0 + f64::from((p.y - c0_screen.y) / sy)];
    // Pick a point inside the hint body away from the Dismiss button on the right.
    let covered_screen = Pos2::new(warp_hint_rect.left() + 40.0, warp_hint_rect.center().y);
    let uncovered_screen = Pos2::new(warp_hint_rect.right() + 80.0, warp_hint_rect.bottom() + 80.0);
    let p0 = to_doc(covered_screen);
    let p2 = to_doc(uncovered_screen);
    let quad = json!([p0, [p2[0], p0[1]], p2, [p0[0], p2[1]]]);
    ui_call(&mut h, json!({"ui": {"planes": [{"src": quad, "dst": quad}]}}));
    assert_eq!(hint_nodes(&h).len(), 1, "warp hint is visible over corner 0");

    // Dragging on the hint box over corner 0 must NOT move corner 0.
    let before_covered = h.state().distort.perspective.as_ref().unwrap().warp.planes()[0].target[0];
    drag_screen(&mut h, covered_screen, covered_screen + vec2(30.0, 25.0));
    let after_covered = h.state().distort.perspective.as_ref().unwrap().warp.planes()[0].target[0];
    assert_eq!(after_covered, before_covered, "drag on the hint box does not reach the pin underneath");

    // Dragging corner 2 beside the hint box MUST move corner 2.
    let before_uncovered = h.state().distort.perspective.as_ref().unwrap().warp.planes()[0].target[2];
    drag_screen(&mut h, uncovered_screen, uncovered_screen + vec2(30.0, 25.0));
    let after_uncovered = h.state().distort.perspective.as_ref().unwrap().warp.planes()[0].target[2];
    assert_ne!(after_uncovered, before_uncovered, "drag beside the hint box moves the uncovered pin");
}

#[test]
fn status_bar_matches_mode_after_every_switch() {
    let mut h = harness();
    open_session(&mut h);
    let layout_status = h.state().ui.status.clone();
    assert!(layout_status.contains("draw planes"), "layout status: {layout_status}");

    ui_call(&mut h, json!({"ui": {"planes": one_plane()}}));

    // Switch via control channel: Layout -> Warp -> Layout.
    ui_call(&mut h, json!({"ui": {"mode": "warp"}}));
    let warp_status = h.state().ui.status.clone();
    assert_ne!(warp_status, layout_status, "status changes on switch to Warp");
    assert!(warp_status.contains("pins"), "warp status: {warp_status}");

    ui_call(&mut h, json!({"ui": {"mode": "layout"}}));
    assert_eq!(h.state().ui.status, layout_status, "status returns to Layout on control switch");

    // Switch via options bar buttons: Layout -> Warp -> Layout.
    h.get_by_role_and_label(egui::accesskit::Role::RadioButton, "Warp").click();
    h.run_steps(2);
    assert_eq!(h.state().distort.perspective.as_ref().unwrap().warp.mode(), PlaneMode::Warp);
    assert_eq!(h.state().ui.status, warp_status, "status updates on options bar Warp switch");

    h.get_by_role_and_label(egui::accesskit::Role::RadioButton, "Layout").click();
    h.run_steps(2);
    assert_eq!(h.state().distort.perspective.as_ref().unwrap().warp.mode(), PlaneMode::Layout);
    assert_eq!(h.state().ui.status, layout_status, "status updates on options bar Layout switch");

    // Direct session mode change (e.g. from keyboard shortcuts L/W or Undo/Redo) updates status on the next frame.
    h.state_mut().distort.perspective.as_mut().unwrap().warp.apply(PerspectiveEdit::Mode(PlaneMode::Warp));
    h.run_steps(2);
    assert_eq!(h.state().ui.status, warp_status, "status updates after direct session mode switch");
}

#[test]
fn no_hint_or_stale_status_remains_after_commit_cancel_or_discard() {
    let mut h = harness();
    open_session(&mut h);
    assert_eq!(hint_nodes(&h).len(), 1);
    assert!(!h.state().ui.status.is_empty());

    // Cancel via control channel clears both the hint and the status line.
    ui_call(&mut h, json!({"ui": {"cancel": true}}));
    assert!(h.state().distort.perspective.is_none());
    assert!(hint_nodes(&h).is_empty(), "no hint after cancel");
    assert!(h.state().ui.status.is_empty(), "status cleared after control cancel: {:?}", h.state().ui.status);

    // Commit clears both the hint and the Warp status line (even with a non-identity warp).
    open_session(&mut h);
    ui_call(&mut h, json!({"ui": {"planes": one_plane()}}));
    ui_call(&mut h, json!({"ui": {"mode": "warp"}}));
    assert_eq!(hint_nodes(&h).len(), 1);
    assert!(h.state().ui.status.contains("press Enter to commit"));
    let s = h.state_mut().distort.perspective.as_mut().unwrap();
    let before = s.warp.planes().to_vec();
    let mut after = before.clone();
    after[0].target[0] = Point::new(50.0, 50.0);
    s.warp.apply(PerspectiveEdit::replace(&before, after, "Move Corner"));
    h.run_steps(2);
    ui_call(&mut h, json!({"ui": {"commit": true}}));
    assert!(h.state().distort.perspective.is_none());
    assert!(hint_nodes(&h).is_empty(), "no hint after commit");
    assert!(h.state().ui.status.is_empty(), "status cleared after commit: {:?}", h.state().ui.status);

    // Discard via options bar Cancel button clears both the hint and the status line.
    open_session(&mut h);
    ui_call(&mut h, json!({"ui": {"planes": one_plane()}}));
    ui_call(&mut h, json!({"ui": {"mode": "warp"}}));
    assert!(h.state().ui.status.contains("press Enter to commit"));
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel Perspective Warp").click();
    h.run_steps(3);
    assert!(h.state().distort.perspective.is_none());
    assert!(hint_nodes(&h).is_empty(), "no hint after options bar cancel");
    assert!(h.state().ui.status.is_empty(), "status cleared after options bar cancel: {:?}", h.state().ui.status);
}

#[test]
fn multi_view_shows_hint_only_in_primary_canvas() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.tile", json!({})).unwrap();
    h.run_steps(4);

    open_session(&mut h);
    let shown = hint_nodes(&h);
    assert_eq!(shown.len(), 1, "only the primary canvas shows the hint when two views of the document are open: {shown:?}");
    assert!(dismiss_button_rect(&h).is_some(), "single Dismiss button on primary view");
}

#[test]
fn hint_stays_inside_tight_canvas_and_hides_when_canvas_is_too_small() {
    // 1. Too narrow (100x200) or too short (360x80): hint is suppressed instead of overflowing the canvas.
    for canvas_rect in [EguiRect::from_min_size(Pos2::new(20.0, 20.0), vec2(100.0, 200.0)), EguiRect::from_min_size(Pos2::new(20.0, 20.0), vec2(360.0, 80.0))] {
        let mut app = new_app();
        let ctx = app.ctx().clone();
        crate::distort_ui::menu(&mut app, &ctx, "edit.perspectiveWarp", &json!({})).unwrap().unwrap();
        let mut h = Harness::builder().with_size(vec2(500.0, 400.0)).with_context(ctx).build_ui_state(
            move |ui, app: &mut Box<PhotocraftApp>| {
                crate::perspective_ui::canvas(app, ui, canvas_rect, true);
            },
            app,
        );
        h.run_steps(3);
        assert!(hint_nodes(&h).is_empty(), "hint suppressed on too-small canvas {canvas_rect:?}");
    }

    // 2. Tight-but-valid canvas (260x160): both the hint card and its Dismiss button remain inside the canvas.
    let tight = EguiRect::from_min_size(Pos2::new(20.0, 20.0), vec2(260.0, 160.0));
    let mut app = new_app();
    let ctx = app.ctx().clone();
    crate::distort_ui::menu(&mut app, &ctx, "edit.perspectiveWarp", &json!({})).unwrap().unwrap();
    let mut h = Harness::builder().with_size(vec2(500.0, 400.0)).with_context(ctx).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::perspective_ui::canvas(app, ui, tight, true);
        },
        app,
    );
    h.run_steps(3);
    let shown = hint_nodes(&h);
    assert_eq!(shown.len(), 1, "hint shown on tight-but-valid canvas");
    let card_rect = shown[0].1;
    let dismiss_rect = dismiss_button_rect(&h).expect("dismiss button on tight canvas");
    assert!(tight.contains_rect(card_rect), "hint card {card_rect:?} stays inside canvas {tight:?}");
    assert!(tight.contains_rect(dismiss_rect), "dismiss button {dismiss_rect:?} stays inside canvas {tight:?}");
}
