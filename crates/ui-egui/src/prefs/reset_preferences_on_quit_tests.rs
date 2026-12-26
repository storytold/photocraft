//! Exercise the confirmation and the real exit hook with an isolated settings store.
use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::{Tool, ToolOptions};

const LABEL: &str = "Reset Preferences On Quit";
const ASK: &str = "Reset preferences when you next quit PhotoCraft?";

#[test]
fn confirmed_reset_on_quit_overrides_the_final_tool_save_but_cancel_keeps_it() {
    for confirmed in [false, true] {
        let files = Arc::new(MemoryFiles::new());
        let harness_files = Arc::clone(&files);
        let mut h = Harness::builder().with_size(vec2(1280.0, 1000.0)).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::testing::services_over(&harness_files));
            super::open_preferences(&mut app, "general");
            app
        });
        h.run_steps(4);
        h.state_mut().run("prefs.set", json!({"path": "general.beepWhenDone", "value": true})).unwrap();
        h.state_mut().push_recent("example.psd");
        let button = h.get_by_role_and_label(Role::Button, LABEL);
        let warnings = h.get_by_role_and_label(Role::Button, "Reset All Warning Dialogs");
        assert!(!button.accesskit_node().is_disabled());
        assert_eq!(button.rect().center().y, warnings.rect().center().y);
        assert!(warnings.rect().right() <= button.rect().left(), "Reset All Warning Dialogs comes first (#32152)");
        button.click();
        h.run_steps(4);
        assert!(h.query_all_by_label(ASK).next().is_some());
        h.key_press(if confirmed { Key::Enter } else { Key::Escape });
        h.run_steps(4);
        assert!(super::window_open(h.state()));
        assert!(h.state().session.prefs().general.beep_when_done);
        h.key_press(Key::Escape);
        h.run_steps(4);
        assert!(!super::window_open(h.state()));

        // No frame runs after these changes: the real shutdown path must save them first.
        h.state_mut().ui.tool = Tool::Eraser;
        h.state_mut().ui.tool_options.magic_wand_tolerance = 72.0;
        eframe::App::on_exit(h.state_mut().as_mut());
        drop(h);
        let reopened = PhotocraftApp::new(photocraft_engine::Session::new(), crate::testing::services_over(&files));
        assert_eq!(reopened.session.prefs().general.beep_when_done, !confirmed);
        assert_eq!(reopened.session.prefs().file_handling.recent_files, ["example.psd"]);
        if confirmed {
            assert_ne!(reopened.ui.tool, Tool::Eraser);
            assert_eq!(reopened.ui.tool_options.magic_wand_tolerance, ToolOptions::default().magic_wand_tolerance);
        } else {
            assert_eq!(reopened.ui.tool, Tool::Eraser);
            assert_eq!(reopened.ui.tool_options.magic_wand_tolerance, 72.0);
        }
    }
}
