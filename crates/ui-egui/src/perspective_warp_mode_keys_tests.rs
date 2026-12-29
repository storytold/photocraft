//! The mode keys belong to Perspective Warp until the session closes (#31080).
use super::*;
use crate::shortcut_dispatch::tests::{app_harness, tap};
use egui::{Key, Modifiers};

fn document() -> Box<PhotocraftApp> {
    use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};

    let ctx = egui::Context::default();
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    PhotocraftApp::setup_window(&ctx, Default::default(), Decision { frame, overridden: None, desktop }, None);
    let mut app = PhotocraftApp::with_context(ctx, photocraft_engine::Session::new(), Default::default());
    craft::ui::testing::windows::set_os(app.ctx(), craft::host::target::Os::Windows);
    app.session.execute("file.new", json!({"width": 200, "height": 120, "depth": 8})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 190, 110), &[0.2, 0.6, 0.9, 1.0]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app
}

fn enter(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::distort_ui::menu(app, &ctx, "edit.perspectiveWarp", &json!({})).unwrap().unwrap();
}

fn add_plane(app: &mut PhotocraftApp) {
    let plane = json!([[20, 20], [100, 20], [100, 100], [20, 100]]);
    control(app, &json!({"planes":[{"src":plane,"dst":plane}]})).unwrap();
}

#[test]
fn mode_letters_keep_the_tool_until_the_session_closes() {
    let mut app = document();
    enter(&mut app);
    let original = app.ui.tool;
    let mut h = app_harness(app);
    tap(&mut h, Key::W, Modifiers::NONE);
    assert_eq!(bar_key(h.state()), Some((PlaneMode::Layout, 0)));
    add_plane(h.state_mut());
    for (key, mode) in [(Key::W, PlaneMode::Warp), (Key::L, PlaneMode::Layout)] {
        tap(&mut h, key, Modifiers::NONE);
        assert_eq!(bar_key(h.state()), Some((mode, 1)));
        assert_eq!(h.state().ui.tool, original);
    }
    h.state_mut().distort.perspective = None;
    tap(&mut h, Key::L, Modifiers::NONE);
    assert_ne!(h.state().ui.tool, original);
}

#[test]
fn a_menu_keeps_mode_keys_out_of_the_session() {
    let mut app = document();
    enter(&mut app);
    add_plane(&mut app);
    let mut h = app_harness(app);
    h.event(egui::Event::ModifiersChanged(Modifiers::ALT));
    for pressed in [true, false] {
        h.event(egui::Event::Key { key: Key::F, physical_key: None, pressed, repeat: false, modifiers: Modifiers::ALT });
        h.step();
    }
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
    assert!(craft::ui::menu::bar::is_open(&h.ctx));
    tap(&mut h, Key::W, Modifiers::NONE);
    assert_eq!(bar_key(h.state()), Some((PlaneMode::Layout, 1)));
}

#[test]
fn entering_warp_during_a_tool_hold_still_releases_the_tool() {
    let mut h = app_harness(document());
    let original = h.state().ui.tool;
    let event = |pressed| egui::Event::Key { key: Key::L, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    h.event(event(true));
    h.run_steps(40);
    assert_ne!(h.state().ui.tool, original);
    assert!(h.state().ui.spring.is_some());
    enter(h.state_mut());
    h.event(event(false));
    h.run_steps(4);
    assert!(h.state().ui.spring.is_none());
    assert_eq!(h.state().ui.tool, original);
    assert_eq!(bar_key(h.state()), Some((PlaneMode::Layout, 0)));
}

#[test]
fn user_tool_bindings_on_w_keep_working_in_layout() {
    use crate::state::Tool;

    for further in [false, true] {
        let mut app = document();
        app.session.edit_prefs(|prefs| {
            for tool in Tool::ALL.into_iter().filter(|tool| tool.key() == 'W') {
                prefs.shortcuts.insert(crate::tool_shortcuts::id(tool), String::new());
            }
            for tool in [Tool::Brush, Tool::Pencil] {
                let id = crate::tool_shortcuts::id(tool);
                if further {
                    prefs.alternate_shortcuts.insert(id, vec!["W".into()]);
                } else {
                    prefs.shortcuts.insert(id, "W".into());
                }
            }
        });
        app.ui.tool = Tool::Move;
        enter(&mut app);
        add_plane(&mut app);
        let mut h = app_harness(app);
        tap(&mut h, Key::W, Modifiers::NONE);
        assert_eq!(bar_key(h.state()), Some((PlaneMode::Layout, 1)));
        assert!(matches!(h.state().ui.tool, Tool::Brush | Tool::Pencil));
    }
}
