//! Real canvas key and pointer input for the temporary Zoom tool.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::active_view;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn harness(scrubby: bool) -> AppHarness {
    let mut h = Harness::builder().with_size(vec2(1000.0, 700.0)).with_pixels_per_point(1.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 1200, "height": 1000})).unwrap();
        app.run("prefs.set", json!({"path": "general.animatedZoom", "value": false})).unwrap();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.zoom_scrubby = scrubby;
        // No update check: a release found on the network opens a prompt over the canvas, which takes a click.
        app.session.edit_prefs(|p| p.general.automatically_check_updates = false);
        app
    });
    h.run_steps(4);
    actual_pixels(&mut h);
    h
}

fn actual_pixels(h: &mut AppHarness) {
    h.state_mut().run("view.actualPixels", json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(zoom(h), 1.0);
}

fn zoom(h: &AppHarness) -> f64 {
    active_view(h.state()).expect("the document canvas is shown").zoom
}

fn primary() -> Modifiers {
    let macos = cfg!(target_os = "macos");
    Modifiers { command: true, mac_cmd: macos, ctrl: !macos, ..Modifiers::NONE }
}

fn key(h: &mut AppHarness, key: Key, pressed: bool, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    h.event_modifiers(Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers }, modifiers);
    h.step();
}

fn button(h: &mut AppHarness, pos: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event_modifiers(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }, modifiers);
    h.step();
}

fn pointer(h: &mut AppHarness, pos: Pos2, modifiers: Modifiers) {
    h.event_modifiers(Event::PointerMoved(pos), modifiers);
    h.step();
}

fn start_drag(h: &mut AppHarness, held: Key, mods: Modifiers) -> Pos2 {
    let from = active_view(h.state()).unwrap().rect.center() - vec2(100.0, 70.0);
    pointer(h, from, Modifiers::NONE);
    key(h, held, true, mods);
    button(h, from, true, mods);
    from
}

#[test]
fn temporary_zoom_marquee_survives_releasing_space_and_command_during_the_drag() {
    let mut h = harness(false);
    let before = active_view(h.state()).unwrap();
    let revision = h.state().session.active().unwrap().revision;
    let mods = primary();
    let from = start_drag(&mut h, Key::Space, mods);
    pointer(&mut h, from + vec2(70.0, 35.0), mods);
    assert_eq!(zoom(&h), before.zoom, "the marquee leaves the zoom alone until pointer up");

    key(&mut h, Key::Space, false, Modifiers::NONE);
    let to = from + vec2(120.0, 60.0);
    pointer(&mut h, to, Modifiers::NONE);
    assert_eq!(zoom(&h), before.zoom, "releasing the shortcut mid-drag keeps the marquee");

    button(&mut h, to, false, Modifiers::NONE);
    h.run_steps(2);
    let shown = active_view(h.state()).unwrap();
    let expected_zoom = f64::from((before.rect.width() / 120.0).min(before.rect.height() / 60.0));
    let expected_center = before.to_doc(from.lerp(to, 0.5));
    assert!((shown.zoom - expected_zoom).abs() < 0.01, "the final rectangle fits on release: {}", shown.zoom);
    assert!((shown.center - expected_center).hypot() < 1.0, "the rectangle centre becomes the view centre");
    assert_eq!(h.state().ui.tool, Tool::Move);
    assert_eq!(h.state().session.active().unwrap().revision, revision, "zoom does not add an edit");
}

#[test]
fn temporary_zoom_preserves_scrubbing_alt_space_and_clicks() {
    let mut h = harness(true);
    for mods in [primary(), Modifiers::ALT] {
        let from = start_drag(&mut h, Key::Space, mods);
        // The first move 12 points out starts the scrub and zooms nothing; the next one scrubs.
        pointer(&mut h, from + vec2(20.0, 10.0), mods);
        assert_eq!(zoom(&h), 1.0, "the move that starts the scrub leaves the zoom");
        let to = from + vec2(100.0, 50.0);
        pointer(&mut h, to, mods);
        let old_zoom = zoom(&h);
        assert!(old_zoom > 1.0, "the original gesture scrubs before release");
        button(&mut h, to, false, mods);
        key(&mut h, Key::Space, false, Modifiers::NONE);
        actual_pixels(&mut h);

        if mods == Modifiers::ALT {
            h.state_mut().ui.tool_options.zoom_scrubby = false;
            let from = start_drag(&mut h, Key::Space, mods);
            pointer(&mut h, from + vec2(20.0, 10.0), mods);
            let to = from + vec2(100.0, 50.0);
            pointer(&mut h, to, mods);
            assert!((zoom(&h) - old_zoom).abs() < 1e-6, "Alt+Space keeps its existing drag behavior");
            button(&mut h, to, false, mods);
            key(&mut h, Key::Space, false, Modifiers::NONE);
            actual_pixels(&mut h);
        }
    }

    let mods = primary();
    let at = start_drag(&mut h, Key::Space, mods);
    button(&mut h, at, false, mods);
    key(&mut h, Key::Space, false, Modifiers::NONE);
    h.run_steps(2);
    assert!(zoom(&h) > 1.0, "with Scrubby off a click still steps zoom in");
    assert_eq!(h.state().ui.tool, Tool::Move);
}

#[test]
fn a_secondary_click_while_temporary_zoom_is_held_opens_the_zoom_menu() {
    let mut h = harness(false);
    let at = active_view(h.state()).unwrap().rect.center();
    pointer(&mut h, at, Modifiers::NONE);
    let mods = primary();
    key(&mut h, Key::Space, true, mods);
    for pressed in [true, false] {
        h.event_modifiers(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: mods }, mods);
        h.step();
    }
    let menu = h.state().ui.canvas_tool_menu.as_ref().expect("the temporary Zoom menu");
    assert_eq!(menu.kind, crate::canvas_tool_menu::MenuKind::View);
    assert_eq!(menu.tool, Tool::Zoom);
    assert_eq!(h.state().ui.tool, Tool::Move, "the shortcut leaves the selected tool alone");
}

#[test]
fn a_temporary_zoom_pasteboard_menu_stays_open() {
    let mut h = harness(false);
    for _ in 0..3 {
        h.state_mut().run("view.zoomOut", json!({})).unwrap();
    }
    h.run_steps(2);
    let at = active_view(h.state()).unwrap().rect.left_top() + vec2(6.0, 6.0);
    pointer(&mut h, at, Modifiers::NONE);
    let mods = primary();
    key(&mut h, Key::Space, true, mods);
    for pressed in [true, false] {
        h.event_modifiers(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: mods }, mods);
        h.step();
    }
    h.run_steps(2);
    let menu = h.state().ui.canvas_tool_menu.as_ref().expect("the pasteboard menu stays open on the next passes");
    assert_eq!(menu.kind, crate::canvas_tool_menu::MenuKind::Pasteboard);
    assert_eq!(h.state().ui.tool, Tool::Move, "the shortcut leaves the selected tool alone");
}

#[test]
fn held_z_still_uses_the_selected_zoom_tool_options() {
    let mut h = harness(false);
    let from = start_drag(&mut h, Key::Z, Modifiers::NONE);
    let to = from + vec2(120.0, 60.0);
    pointer(&mut h, to, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Zoom);
    assert_eq!(zoom(&h), 1.0, "held Z still draws a marquee with Scrubby off");
    button(&mut h, to, false, Modifiers::NONE);
    key(&mut h, Key::Z, false, Modifiers::NONE);
    h.run_steps(2);
    assert!(zoom(&h) > 2.0);
    assert_eq!(h.state().ui.tool, Tool::Move);
}

/// The selected Hand's own Cmd and Alt zoom with no key held is not a held Zoom: Cmd+right-click
/// still lists the layers under the pointer and Alt+right-click opens nothing (#20622).
#[test]
fn the_selected_hands_modifier_zoom_does_not_take_the_secondary_click() {
    let mut h = harness(false);
    h.state_mut().ui.tool = Tool::Hand;
    let at = active_view(h.state()).unwrap().rect.center();
    for (mods, layers) in [(primary(), true), (Modifiers::ALT, false)] {
        pointer(&mut h, at, mods);
        for pressed in [true, false] {
            h.event_modifiers(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: mods }, mods);
            h.step();
        }
        let kind = h.state_mut().ui.canvas_tool_menu.take().map(|m| m.kind);
        assert_eq!(matches!(kind, Some(crate::canvas_tool_menu::MenuKind::Layers { .. })), layers, "{mods:?}: {kind:?}");
        assert_eq!(kind.is_some(), layers, "{mods:?}: {kind:?}");
    }
}
