//! Zoom shortcuts and View menu commands both use the active document when all documents float.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::json;

use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn zooms(h: &AppHarness) -> Vec<f32> {
    h.state().ui.views.iter().map(|view| view.zoom).collect()
}

fn invoke(h: &mut AppHarness, command: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(4);
}

fn assert_shortcuts_match_menu(h: &mut AppHarness, active: usize) {
    assert_eq!(h.state().session.active_index(), Some(active));
    for (key, command) in [(Key::Minus, "view.zoomOut"), (Key::Plus, "view.zoomIn"), (Key::Num1, "view.actualPixels"), (Key::Num0, "view.fitOnScreen")] {
        let before = zooms(h);
        invoke(h, command);
        let expected = zooms(h);
        assert_ne!(expected[active], before[active], "{command} must exercise a change");
        for (index, zoom) in before.iter().copied().enumerate() {
            h.state_mut().ui.views[index].zoom = zoom;
        }
        h.run_steps(3);

        tap(h, key, Modifiers::COMMAND);
        assert_eq!(zooms(h), expected, "{key:?} must give the same views as {command}");
        assert_eq!(h.state().session.active_index(), Some(active));
    }
}

#[test]
fn zoom_shortcuts_follow_the_active_document_when_all_documents_float() {
    let mut session = photocraft_engine::Session::new();
    session.execute("prefs.set", json!({"general.animatedZoom": false})).unwrap();
    for (name, width, height) in [("A", 1800, 1200), ("B", 1490, 1030), ("C", 1300, 850)] {
        session.execute("file.new", json!({"name": name, "width": width, "height": height})).unwrap();
    }
    let mut h = app_harness(PhotocraftApp::new(session, Services::default()));
    invoke(&mut h, "window.arrange.floatAllInWindows");
    assert!(h.state().ui.document_windows.docked.is_empty());
    assert_eq!(h.state().ui.document_windows.floating.len(), 3);
    assert_shortcuts_match_menu(&mut h, 2);

    invoke(&mut h, "window.document.1");
    assert_shortcuts_match_menu(&mut h, 1);

    h.state_mut().run("file.new", json!({"name": "D", "width": 1400, "height": 925})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 3);
    assert_shortcuts_match_menu(&mut h, 3);

    invoke(&mut h, "window.arrange.consolidateAllToTabs");
    assert!(h.state().ui.document_windows.floating.is_empty());
    assert_shortcuts_match_menu(&mut h, 3);
}
