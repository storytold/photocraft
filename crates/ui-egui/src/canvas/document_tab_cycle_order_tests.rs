//! Ctrl+Tab and Ctrl+Shift+Tab step through documents in the order they opened, wherever their tabs were dragged.

use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;

/// #27775: with A C D E opened in that order and E dragged to second place, the cycle stays C, D, E, A.
#[test]
fn ctrl_tab_follows_opening_order_after_a_tab_is_dragged() {
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 700.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for name in ["A", "C", "D", "E"] {
            app.run("file.new", json!({"width": 40, "height": 30, "name": name})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h.state_mut().session.move_document(3, 1);
    h.state_mut().session.set_active(0);
    h.run_steps(2);

    // Ctrl is also the command key everywhere but macOS.
    let ctrl = egui::Modifiers { ctrl: true, command: !cfg!(target_os = "macos"), ..egui::Modifiers::NONE };
    for (modifiers, expected) in [(ctrl, ["C", "D", "E", "A"]), (ctrl | egui::Modifiers::SHIFT, ["E", "D", "C", "A"])] {
        for name in expected {
            h.key_press_modifiers(modifiers, egui::Key::Tab);
            h.run_steps(2);
            assert_eq!(h.state().session.active().unwrap().doc.name, name, "shift: {}", modifiers.shift);
        }
    }
}
