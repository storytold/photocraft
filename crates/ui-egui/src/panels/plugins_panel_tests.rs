//! #30805: Plugins › Plugins Panel opens and closes the panel beside History and Actions, and a plug-in chosen there runs
//! as from Filter › Plug-ins.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::manage_plugins::ManagePlugins;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panel_docking::is_front;
use crate::plugin_ui::{empty_registry_guard, invert_wasm_path};

const OPEN: &str = "window.panel.plugins";

#[test]
fn the_plugins_panel_entry_toggles_the_panel_and_a_plugin_chosen_there_runs() {
    let _registry = empty_registry_guard();
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    let entry = |app: &PhotocraftApp| {
        let rows = crate::menus::menu_rows(app);
        assert_eq!(rows.iter().filter(|row| row.command.id == OPEN).count(), 1, "only the Plugins menu has it");
        let row = crate::menus::row(&rows, OPEN).expect("the entry is in the menu");
        assert_eq!((row.path.as_slice(), row.enabled, row.kind.checked()), (["Plugins".to_owned()].as_slice(), true, None));
    };
    assert!(!is_front(&app, "plugins"));
    entry(&app);
    for open in [true, false, true] {
        crate::menus::invoke(&mut app, &ctx, OPEN, json!({})).unwrap();
        assert_eq!(is_front(&app, "plugins"), open);
        entry(&app);
    }
    let layout = app.ui.docking.layout();
    let group = layout.place(&"plugins".to_owned()).and_then(|place| layout.group(&place).map(|group| group.panels.clone())).expect("a docked group");
    assert_eq!(group[..3], ["history", "actions", "plugins"]);

    // Without a document the Home screen covers the panels.
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let mut h = app_harness(app);
    h.get_by_role_and_label(Role::TabPanel, "Plugins").get_by_label("Plug-ins you install are listed here, ready to run.");
    h.get_by_role_and_label(Role::TabPanel, "Plugins").get_by_role_and_label(Role::Button, "Panel Menu").click();
    h.run_steps(12);
    h.get_by_role_and_label(Role::MenuItem, "Manage Plugins…").click();
    h.run_steps(12);
    let window = h.state_mut().framework.dialogs.is_open::<ManagePlugins>();
    assert!(window, "the panel menu opens the window");
    h.key_press(egui::Key::Escape);
    h.run_steps(8);

    let app = h.state_mut();
    app.run("plugin.install", json!({"path": invert_wasm_path()})).unwrap();
    h.run_steps(8);
    let pixel = |app: &PhotocraftApp| app.session.active().unwrap().doc.layers[0].surface().unwrap().pixel(1, 1)[0];
    let before = pixel(h.state());
    h.get_by_label("Invert (WebAssembly)").click();
    h.run_steps(8);
    assert!((pixel(h.state()) - (1.0 - before)).abs() < 1e-6, "the plug-in inverted the layer");
}
