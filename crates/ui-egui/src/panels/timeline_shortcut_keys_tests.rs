//! #32258: "Enable Timeline Shortcut Keys" in the Timeline panel menu is off by default, available with or without a
//! document/timeline, remembered across restarts, and routes Right/PageDown (+1), Left/PageUp (-1), Home (0) and End
//! (last frame) to the playhead with no history step while focus sits in the panel (outside text fields).

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use craft::ui::contract::Bind;
use craft::ui::layout_components::Stack;
use craft::ui::text::TextField;
use egui::accesskit::{Role, Toggled};
use egui_kittest::{
    Harness,
    kittest::{NodeT as _, Queryable as _},
};
use photocraft_engine::Session;
use photocraft_geom::Rect;
use serde_json::json;

use super::*;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const MENU_LABEL: &str = "Enable Timeline Shortcut Keys";

fn launch(files: &Arc<MemoryFiles>, setup: impl FnOnce(&mut PhotocraftApp) + 'static) -> AppHarness {
    let files = Arc::clone(files);
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), Session::new(), crate::testing::services_over(&files));
        // Without a document the Home screen would hide the workspace and its Timeline panel.
        app.session.prefs.edit(|prefs| prefs.general.auto_show_home_screen = false);
        crate::panel_docking::show_panel(&mut app, "timeline", Some(true)).unwrap();
        setup(&mut app);
        app
    });
    h.run_steps(6);
    h
}

fn open_timeline_menu(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::TabPanel, "Timeline").get_by_role_and_label(Role::Button, "Panel Menu").click();
    h.run_steps(4);
}

fn click_at(h: &mut AppHarness, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
}

fn layer_bounds(h: &AppHarness) -> Rect {
    let st = h.state().session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds()
}

fn history_len(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn current_frame(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().doc.timeline.as_ref().unwrap().current
}

#[test]
fn option_defaults_off_is_available_without_a_timeline_and_persists_across_restart() {
    let files = Arc::new(MemoryFiles::default());

    // Available and off by default even before any document is open.
    let mut h = launch(&files, |_| {});
    open_timeline_menu(&mut h);
    {
        let item = h.get_by_label(MENU_LABEL);
        assert!(!item.accesskit_node().is_disabled(), "enabled without a document");
        assert_eq!(item.accesskit_node().toggled(), Some(Toggled::False), "off by default");
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(4);

    // Still available with a document that has no timeline; toggling it on persists across a restart.
    h.state_mut().run("file.new", json!({ "width": 120, "height": 80 })).unwrap();
    h.run_steps(4);
    open_timeline_menu(&mut h);
    {
        let item = h.get_by_label(MENU_LABEL);
        assert!(!item.accesskit_node().is_disabled(), "enabled without a timeline");
        assert_eq!(item.accesskit_node().toggled(), Some(Toggled::False));
        item.click();
    }
    h.run_steps(4);
    assert!(shortcut_keys(h.state()));

    // Relaunch over the same settings: the toggle stays on.
    let mut restarted = launch(&files, |_| {});
    assert!(shortcut_keys(restarted.state()), "remembered as on after restart");
    open_timeline_menu(&mut restarted);
    {
        let item = restarted.get_by_label(MENU_LABEL);
        assert_eq!(item.accesskit_node().toggled(), Some(Toggled::True));
        item.click();
    }
    restarted.run_steps(4);
    assert!(!shortcut_keys(restarted.state()));

    // Turning it off is also remembered after a restart.
    let mut after_off = launch(&files, |_| {});
    assert!(!shortcut_keys(after_off.state()), "remembered as off after restart");
    open_timeline_menu(&mut after_off);
    assert_eq!(after_off.get_by_label(MENU_LABEL).accesskit_node().toggled(), Some(Toggled::False));
}

#[test]
fn shortcut_keys_step_playhead_only_when_enabled_and_timeline_focused() {
    let files = Arc::new(MemoryFiles::default());
    let mut h = launch(&files, |app| {
        app.run("file.new", json!({ "width": 200, "height": 200 })).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({ "x": 80, "y": 80, "width": 40, "height": 40 })).unwrap();
        app.run("edit.fill", json!({ "color": "#ff0000" })).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.run("timeline.create", json!({ "duration": 150, "fps": 30.0 })).unwrap();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_auto_select = false;
    });

    // Option OFF: Right Arrow with the Move tool nudges the layer and leaves the playhead alone.
    let start_bounds = layer_bounds(&h);
    let start_history = history_len(&h);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(4);
    assert_eq!(layer_bounds(&h).x0, start_bounds.x0 + 1, "off: Move tool nudges");
    assert_eq!(h.state().session.active().unwrap().history.entries().last().map(String::as_str), Some("Nudge"));
    assert_eq!(current_frame(&h), 0, "off: playhead stays put");
    assert!(history_len(&h) > start_history);

    // Turn the option ON from the Timeline panel menu.
    open_timeline_menu(&mut h);
    h.get_by_label(MENU_LABEL).click();
    h.run_steps(4);
    assert!(shortcut_keys(h.state()));

    // Focus the Playhead slider inside the Timeline panel: all six keys step the playhead with no history step.
    h.get_by_label("Playhead").focus();
    h.run_steps(4);
    let before_bounds = layer_bounds(&h);
    let before_history = history_len(&h);

    for (key, expected) in [
        (egui::Key::ArrowRight, 1),
        (egui::Key::PageDown, 2),
        (egui::Key::End, 149),
        (egui::Key::ArrowLeft, 148),
        (egui::Key::PageUp, 147),
        (egui::Key::Home, 0),
    ] {
        h.key_press(key);
        h.run_steps(4);
        assert_eq!(current_frame(&h), expected, "key {key:?} should land on frame {expected}");
        assert_eq!(history_len(&h), before_history, "key {key:?} must add no history state");
        assert_eq!(layer_bounds(&h), before_bounds, "key {key:?} must not nudge the layer");
    }

    // Focus a transport button: playback stops on step, Up/Down and modified keys keep today's behaviour, and Tab leaves the panel.
    h.get_by_label(TransportWords::default().play_stop.as_str()).click();
    h.run_steps(2);
    assert!(h.state().ui.timeline.playing());
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(4);
    assert!(!h.state().ui.timeline.playing(), "stepping with shortcut key stops playback");
    let frame_after_step = current_frame(&h);
    assert!(frame_after_step >= 1);

    h.get_by_label("Go to first frame").focus();
    h.run_steps(4);
    for key in [egui::Key::ArrowUp, egui::Key::ArrowDown] {
        h.key_press(key);
        h.run_steps(4);
        assert_eq!(current_frame(&h), frame_after_step, "{key:?} keeps today's behaviour and leaves the playhead alone");
    }
    for modifiers in [egui::Modifiers::SHIFT, egui::Modifiers::CTRL, egui::Modifiers::ALT] {
        h.key_press_modifiers(modifiers, egui::Key::ArrowRight);
        h.run_steps(4);
        assert_eq!(current_frame(&h), frame_after_step, "{modifiers:?}+Right is not claimed by timeline shortcuts");
    }

    // Tab still leaves the Timeline panel (no keyboard trap).
    let timeline_rect = h.get_by_role_and_label(Role::TabPanel, "Timeline").rect();
    let mut left_panel = false;
    for _ in 0..20 {
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
        if let Some(focused) = h.ctx.memory(|m| m.focused())
            && let Some(resp) = h.ctx.read_response(focused)
            && !timeline_rect.expand(4.0).contains(resp.rect.center())
        {
            left_panel = true;
            break;
        }
    }
    assert!(left_panel, "Tab must still leave the Timeline panel");

    // Focus elsewhere (click the canvas): Right Arrow nudges the layer again and leaves the playhead alone.
    let canvas_pos = h.state().last_canvas_rect.center();
    click_at(&mut h, canvas_pos);
    h.run_steps(4);
    let bounds_before_canvas_nudge = layer_bounds(&h);
    let frame_before_canvas_nudge = current_frame(&h);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(4);
    assert_eq!(current_frame(&h), frame_before_canvas_nudge, "unfocused timeline leaves playhead alone");
    assert_eq!(layer_bounds(&h).x0, bounds_before_canvas_nudge.x0 + 1, "unfocused timeline lets Move tool nudge");

    // A text field inside the Timeline panel keeps its own Left/Right/Home/End keys and does not move the playhead.
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({ "width": 100, "height": 80 })).unwrap();
    app.run("timeline.create", json!({ "duration": 150, "fps": 30.0 })).unwrap();
    app.run("timeline.setFrame", json!({ "frame": 10 })).unwrap();
    let standalone_ctx = app.ctx().clone();
    set_shortcut_keys(&mut app, &standalone_ctx, true);
    let text = "abc".to_owned();
    let mut standalone = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(800.0, 400.0)).build_ui_state(
        |ui, (app, text): &mut (Box<PhotocraftApp>, String)| {
            Stack::new().fill().command_scope(PANEL_SCOPE).show(ui, |ui, _| {
                TextField::new("Label", Bind::bound(text)).show(ui);
                body(app, ui);
            });
        },
        (app, text),
    );
    standalone.run_steps(4);
    standalone.get_by_label("Label").click();
    standalone.run_steps(4);
    standalone.key_press(egui::Key::Home);
    standalone.run_steps(2);
    standalone.event(egui::Event::Text("Z".into()));
    standalone.run_steps(2);
    standalone.key_press(egui::Key::End);
    standalone.run_steps(2);
    standalone.event(egui::Event::Text("!".into()));
    standalone.run_steps(2);
    standalone.key_press(egui::Key::ArrowLeft);
    standalone.run_steps(2);
    standalone.event(egui::Event::Text("Y".into()));
    standalone.run_steps(2);
    assert_eq!(standalone.state().1, "ZabcY!", "text field inside Timeline kept Home, End and ArrowLeft");
    assert_eq!(
        standalone.state().0.session.active().unwrap().doc.timeline.as_ref().unwrap().current,
        10,
        "text field keys must not move the timeline playhead",
    );
}

#[test]
fn shared_group_tab_strip_keeps_arrow_key_navigation_while_body_keeps_shortcuts() {
    let files = Arc::new(MemoryFiles::default());
    let mut h = launch(&files, |app| {
        app.run("file.new", json!({ "width": 200, "height": 200 })).unwrap();
        app.run("timeline.create", json!({ "duration": 150, "fps": 30.0 })).unwrap();
        app.run("timeline.setFrame", json!({ "frame": 10 })).unwrap();
    });
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.move", json!({ "panel": "history", "anchor": "timeline", "zone": "center" })).unwrap();
    h.run_steps(6);
    crate::panel_docking::show_panel(h.state_mut(), "timeline", Some(true)).unwrap();
    set_shortcut_keys(h.state_mut(), &ctx, true);
    h.run_steps(6);

    assert!(crate::panel_docking::is_front(h.state(), "timeline"));
    assert!(h.query_by_role_and_label(Role::Tab, "History").is_some(), "History must share Timeline's tab strip");
    h.get_by_role_and_label(Role::Tab, "Timeline").focus();
    h.run_steps(4);

    // Arrow keys on the shared group's tab strip move the tab lead (Enter activates) instead of stepping the playhead.
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(4);
    assert_eq!(current_frame(&h), 10, "Right on tab strip must not step the playhead");
    h.key_press(egui::Key::Enter);
    h.run_steps(6);
    assert!(crate::panel_docking::is_front(h.state(), "history"), "Right + Enter on tab strip must switch to History");

    h.key_press(egui::Key::Home);
    h.run_steps(4);
    assert_eq!(current_frame(&h), 10, "Home on tab strip must not jump the playhead");
    h.key_press(egui::Key::Enter);
    h.run_steps(6);
    assert!(crate::panel_docking::is_front(h.state(), "timeline"), "Home + Enter on tab strip must return to Timeline");

    // Once focus enters Timeline's body, shortcut keys step the playhead normally.
    h.get_by_label("Playhead").focus();
    h.run_steps(4);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(4);
    assert_eq!(current_frame(&h), 11, "Right inside Timeline body steps the playhead");
}
