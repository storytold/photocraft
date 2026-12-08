//! The Info panel's hint line while the foreground or background Color Picker is open (#19717).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::{PhotocraftApp, Services};

const HINT: &str = "Click image to choose new color";

fn app_with_info_panel() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    app
}

/// Whether the docked Info panel shows the picker hint, as the accessibility tree reads it.
fn shows_hint(h: &Harness<'static, Box<PhotocraftApp>>) -> bool {
    let info = h.get_by_role_and_label(Role::TabPanel, "Info");
    info.query_by_label_contains(HINT).is_some()
}

/// A picker opened over the Eyedropper does not switch tools. Its hint still needs to appear and clear.
#[test]
fn info_panel_refreshes_the_picker_hint_when_the_eyedropper_is_already_selected() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for which in ["foreground", "background"] {
        let mut app = app_with_info_panel();
        crate::tool_memory::select(&mut app, crate::state::Tool::Eyedropper);
        let mut h = app_harness(app);
        assert!(!shows_hint(&h), "{which}: no picker hint before opening");

        crate::color_picker_ui::open(h.state_mut(), which);
        h.run_steps(4);
        assert!(shows_hint(&h), "{which}: the picker hint appears without a tool change");

        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(!shows_hint(&h), "{which}: Escape closes the picker and clears the hint");
    }
}

/// Opening either tool colour's picker shows the hint in the open Info panel; closing it, with no command run, takes
/// the hint away again.
#[test]
fn info_panel_hints_a_click_on_the_image_while_a_tool_color_picker_is_open() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for which in ["foreground", "background"] {
        let mut h = app_harness(app_with_info_panel());
        assert!(!shows_hint(&h), "{which}: no hint before the picker opens");

        // The Color panel's and the toolbar's chips open the picker without running a command.
        let id = crate::color_picker_ui::open(h.state_mut(), which);
        h.run_steps(4);
        assert!(shows_hint(&h), "{which}: the hint shows while the picker is open");

        let ctx = h.state().ctx().clone();
        assert!(h.state_mut().framework.dialogs.cancel_by_id(&ctx, id));
        h.run_steps(4);
        assert!(!shows_hint(&h), "{which}: the hint goes when the picker closes");
    }
}
