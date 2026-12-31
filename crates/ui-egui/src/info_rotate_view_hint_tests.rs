//! The Rotate View hint is shown regardless of the selected rendering preference (#19011).

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, pos2, vec2};
use egui_kittest::kittest::Queryable;
use photocraft_geom::Rect;
use serde_json::json;

use super::info_zoom_tool_hint_tests::space;
use crate::PhotocraftApp;
use crate::canvas::testing::{to_screen, view};
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::Tool;

#[test]
fn info_shows_the_rotate_view_hint_with_either_rendering_preference() {
    const ROTATE: &str = if cfg!(target_os = "macos") {
        "Drag to turn the view in the direction you move.  Hold Option or Command for more options."
    } else {
        "Drag to turn the view in the direction you move.  Hold Alt or Ctrl for more options."
    };

    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let rendering = |use_gpu: bool| json!({"values": {"performance.renderingMode": if use_gpu { "gpu" } else { "cpu" }, "performance.useGpu": use_gpu}});
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", rendering(false)).unwrap();
    assert!(!app.session.prefs().performance.use_gpu);
    app.session.prefs.edit(|prefs| {
        prefs.tools.overscroll = true;
        prefs.tools.enable_flick_panning = false;
    });
    app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("Paint a movable layer", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(80, 45, 160, 115), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.tool = Tool::RotateView;
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();

    let mut h = app_harness(app);
    let on_image = to_screen(h.state(), [120.0, 80.0]);
    h.event(Event::PointerMoved(on_image));
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_some(), "Rotate View hint");

    let before = view(h.state()).unwrap();
    space(&mut h, true, Modifiers::NONE);
    assert!(crate::hold_keys::reposition_held(h.state()), "Space activates Hand");
    assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_none(), "Hand hides the Rotate View hint before dragging");

    let end = on_image + vec2(32.0, 16.0);
    h.event(Event::PointerButton { pos: on_image, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerMoved(end));
    h.run_steps(8);
    h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let after = view(h.state()).unwrap();
    assert!(after.center.x < before.center.x, "Space-drag pans the view");
    assert_eq!(after.rotation, before.rotation, "Space-drag leaves the view angle alone");
    assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_none(), "Hand keeps the Rotate View hint hidden after dragging");

    space(&mut h, false, Modifiers::NONE);
    assert!(!crate::hold_keys::reposition_held(h.state()), "releasing Space puts Hand away");
    assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_some(), "releasing Space restores the Rotate View hint");

    let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: cfg!(not(target_os = "macos")), ..Modifiers::default() };
    for mods in [Modifiers::ALT, command] {
        h.event(Event::ModifiersChanged(mods));
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_none(), "{mods:?}");
    }

    let start = to_screen(h.state(), [120.0, 80.0]);
    let move_end = start + vec2(24.0, 12.0);
    h.event(Event::PointerMoved(start));
    h.run_steps(2);
    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: command });
    h.run_steps(1);
    h.event(Event::PointerMoved(move_end));
    h.run_steps(4);
    assert!(h.state().canvas_tools.mover.offset().is_some_and(|(dx, _)| dx > 0), "Command-drag moves the layer");

    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
    assert!(h.state().canvas_tools.mover.has_active_press(), "Move keeps the press after Command is released");
    assert!(super::hover_pixel(h.state()).is_some(), "the held pointer is still over the image");
    assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_none(), "Move keeps the Rotate View hint hidden");

    h.event(Event::PointerButton { pos: move_end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert!(!h.state().canvas_tools.mover.has_active_press(), "releasing the mouse ends Move");
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Move"));
    assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_some(), "ending Move restores the Rotate View hint");

    h.event(Event::PointerMoved(pos2(5.0, 5.0)));
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_none(), "off-image");

    h.state_mut().run("prefs.set", rendering(true)).unwrap();
    assert!(h.state().session.prefs().performance.use_gpu);
    h.event(Event::PointerMoved(start));
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_some(), "GPU drawing on");
}
