//! The Rotate View hint is shown regardless of the selected rendering preference (#19011).

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, pos2, vec2};
use egui_kittest::kittest::Queryable;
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
    const GRADIENT: &str = "Drag to fill with a gradient.";

    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for use_gpu in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let rendering = if use_gpu { "gpu" } else { "cpu" };
        app.run("prefs.set", json!({"values": {"performance.renderingMode": rendering, "performance.useGpu": use_gpu}})).unwrap();
        assert_eq!(app.session.prefs().performance.use_gpu, use_gpu);
        app.session.prefs.edit(|prefs| {
            prefs.tools.overscroll = true;
            prefs.tools.enable_flick_panning = false;
        });
        app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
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
        assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_some(), "{rendering}: Rotate View hint");
        assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_none());

        let before = view(h.state()).unwrap();
        space(&mut h, true, Modifiers::NONE);
        assert!(crate::hold_keys::reposition_held(h.state()), "{rendering}: Space activates Hand");
        assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_none(), "{rendering}: Hand hides the Rotate View hint before dragging");

        let end = on_image + vec2(32.0, 16.0);
        h.event(Event::PointerButton { pos: on_image, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
        h.event(Event::PointerMoved(end));
        h.run_steps(8);
        h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(2);
        let after = view(h.state()).unwrap();
        assert!(after.center.x < before.center.x, "{rendering}: Space-drag pans the view");
        assert_eq!(after.rotation, before.rotation, "{rendering}: Space-drag leaves the view angle alone");
        assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_none(), "{rendering}: Hand keeps the Rotate View hint hidden after dragging");

        space(&mut h, false, Modifiers::NONE);
        assert!(!crate::hold_keys::reposition_held(h.state()), "{rendering}: releasing Space puts Hand away");
        assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_some(), "{rendering}: releasing Space restores the Rotate View hint");

        let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: cfg!(not(target_os = "macos")), ..Modifiers::default() };
        for mods in [Modifiers::ALT, command] {
            h.event(Event::ModifiersChanged(mods));
            h.run_steps(4);
            assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_none(), "{rendering}: {mods:?}");
        }
        h.event(Event::ModifiersChanged(Modifiers::NONE));
        h.event(Event::PointerMoved(pos2(5.0, 5.0)));
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_none(), "{rendering}: off-image");

        h.state_mut().ui.tool = Tool::Gradient;
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Label, ROTATE).is_none());
        assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_some());
    }
}
