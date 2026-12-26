//! #30805: Plugins › Plugins Panel opens and closes the panel beside History and Actions, and a plug-in chosen there runs
//! as from Filter › Plug-ins.

use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panel_docking::is_front;
use crate::plugin_ui::{invert_wasm_path, registry_guard};

const OPEN: &str = "window.panel.plugins";

#[test]
fn the_plugins_panel_entry_toggles_the_panel_and_a_plugin_chosen_there_runs() {
    let _registry = registry_guard();
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    let entry = |app: &PhotocraftApp| {
        let rows = crate::menus::menu_rows(app);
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

    app.run("plugin.install", json!({"path": invert_wasm_path()})).unwrap();
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let pixel = |app: &PhotocraftApp| app.session.active().unwrap().doc.layers[0].surface().unwrap().pixel(1, 1)[0];
    let before = pixel(&app);
    let mut h = app_harness(app);
    h.get_by_label("Invert (WebAssembly)").click();
    h.run_steps(8);
    assert!((pixel(h.state()) - (1.0 - before)).abs() < 1e-6, "the plug-in inverted the layer");
}
