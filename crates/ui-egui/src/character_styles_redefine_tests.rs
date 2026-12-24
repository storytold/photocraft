//! #27586: Redefine in the styles panels: the button and the panel menu with and without overrides, on a type layer and
//! during a text edit.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const REDEFINE: &str = "Redefine style by current selection";

/// A document with one type layer that uses the style "Loud" of `kind`, and the panel of `kind` in a window of its own.
fn harness(kind: &str) -> (AppHarness, u64) {
    let files = Arc::new(MemoryFiles::new());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::testing::services_over(&files));
    let id = |v: Value, key: &str| v[key].as_u64().unwrap();
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let layer = id(app.run("type.create", json!({"text": "Hello World", "x": 20, "y": 120, "size": 12})).unwrap(), "layer");
    let style = json!({"name": "Loud", "attrs": {"size": 40}, "fromSelection": false});
    let style = id(app.run(&format!("type.{kind}.new"), style).unwrap(), "id");
    app.run(&format!("type.{kind}.apply"), json!({"id": style, "layer": layer, "clearOverrides": true})).unwrap();
    let ctx = app.ctx().clone();
    let panel = format!("{kind}s");
    crate::menus::invoke(&mut app, &ctx, &format!("window.panel.{panel}"), json!({"show": true})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": panel})).unwrap();
    // It lies under the panel and would take a click meant for it.
    app.ui.panels.context_task_bar = false;
    let mut h = app_harness(app);
    h.run_steps(8);
    (h, layer)
}

fn run(h: &mut AppHarness, id: &str, params: Value) {
    h.state_mut().run(id, params).unwrap();
    h.run_steps(6);
}

/// Puts the caret into `layer` with "Hello" selected, or ends the edit.
fn edit(h: &mut AppHarness, layer: Option<u64>) {
    h.state_mut().ui.text_edit = layer.map(|layer| crate::state::TextEdit {
        layer,
        document: None,
        caret: 5,
        anchor: 0,
        session: "redefine".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
    h.run_steps(6);
}

/// The styles panel the harness opened.
fn panel(h: &AppHarness) -> Node<'_> {
    h.query_by_role_and_label(Role::TabPanel, "Character Styles").unwrap_or_else(|| h.get_by_role_and_label(Role::TabPanel, "Paragraph Styles"))
}

/// Whether Redefine is enabled on the panel's button and in the panel menu.
fn offered(h: &mut AppHarness) -> (bool, bool) {
    let button = !panel(h).get_by_role_and_label(Role::Button, REDEFINE).accesskit_node().is_disabled();
    panel(h).get_by_role_and_label(Role::Button, "Panel Menu").click();
    h.run_steps(12);
    let menu = !h.get_by_role_and_label(Role::MenuItem, "Redefine Style").accesskit_node().is_disabled();
    h.key_press(egui::Key::Escape);
    h.run_steps(6);
    (button, menu)
}

#[test]
fn a_character_style_without_overrides_is_redefined_from_the_panel_menu_alone() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyle");
    assert_eq!(offered(&mut h), (false, true), "a type layer without overrides");
    edit(&mut h, Some(layer));
    assert_eq!(offered(&mut h), (false, false), "a text edit without overrides");
    run(&mut h, "type.setStyle", json!({"layer": layer, "size": 30}));
    assert_eq!(offered(&mut h), (true, true), "a text edit with overrides");
    edit(&mut h, None);
    assert_eq!(offered(&mut h), (true, true), "a type layer with overrides");

    panel(&h).get_by_role_and_label(Role::Button, REDEFINE).click();
    h.run_steps(6);
    assert_eq!(offered(&mut h), (false, true), "Redefine took the overrides into the style");
    let style = &h.state().session.active().unwrap().doc.text_styles.character[0];
    assert_eq!(style.attrs.get("size_pt"), Some(&json!(30.0)));

    run(&mut h, "type.characterStyle.apply", json!({"id": 0, "layer": layer}));
    assert_eq!(offered(&mut h), (false, false), "None is never redefined");
}

#[test]
fn a_paragraph_style_is_redefined_without_overrides_too() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("paragraphStyle");
    assert_eq!(offered(&mut h), (true, true), "a type layer");
    edit(&mut h, Some(layer));
    assert_eq!(offered(&mut h), (true, true), "a text edit");
}
