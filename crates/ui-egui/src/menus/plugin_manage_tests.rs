//! #30806: Plugins › Manage Plugins… lists the installed plug-ins and removes the selected one.

use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use super::PhotocraftApp;
use super::plugin_ui::{MANAGE, command_id, empty_registry_guard, invert_wasm_path};
use crate::input::shortcut_dispatch::tests::app_harness;

#[test]
fn remove_uninstalls_the_selected_plugin_and_its_filter_entry_goes_away() {
    let _registry = empty_registry_guard();
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let installed = app.run("plugin.install", json!({"path": invert_wasm_path()})).unwrap();
    let entry = command_id(installed["id"].as_str().unwrap());
    // They sort first, so removing the first plug-in instead of the selected one shows. Their names are the same.
    for id in ["test.ui.manage.a", "test.ui.manage.b"] {
        super::plugin_ui::tests::install_amount_plugin(&mut app, id, "amount");
    }
    let listed = |app: &PhotocraftApp| super::row(&super::menu_rows(app), &entry).is_some();
    assert!(listed(&app));

    let mut h = app_harness(app);
    let ctx = h.ctx.clone();
    // No document is open.
    crate::shortcut_dispatch::dispatch(h.state_mut(), &ctx, MANAGE);
    h.run_steps(8);
    h.get_by_label("Invert (WebAssembly)").click();
    h.run_steps(4);
    h.get_by_label("Remove").click();
    h.run_steps(8);
    assert!(!listed(h.state()), "Filter › Plug-ins no longer has it");
    assert!(h.query_by_label("Invert (WebAssembly)").is_none(), "nor has the window");
    assert!(h.get_by_label("Remove").accesskit_node().is_disabled(), "nothing is selected, so no second press removes the next one");
    assert!(h.ctx.memory(|memory| memory.focused()).is_some(), "the list took the focus from Remove");
    for label in ["Amount (test.ui.manage.a)", "Amount"] {
        h.get_by_label(label).click();
        h.run_steps(4);
        h.get_by_label("Remove").click();
        h.run_steps(8);
    }
    assert!(h.query_by_label("No plug-ins are installed.").is_some());
}
