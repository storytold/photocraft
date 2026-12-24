//! #27587: the Character Styles panel duplicates "None" as well, and the selected row stays the source.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const DUPLICATE: &str = "Duplicate style";

fn panel(h: &AppHarness) -> Node<'_> {
    h.get_by_role_and_label(Role::TabPanel, "Character Styles")
}

/// Clicks the row `name`, too late to be the second click of a double click.
fn click_row(h: &mut AppHarness, name: &str) {
    h.input_mut().time = Some(h.ctx.input(|i| i.time) + 2.0);
    h.step();
    h.input_mut().time = None;
    panel(h).get_by_role_and_label(Role::ListItem, name).click();
    h.run_steps(6);
}

fn selected_rows(h: &AppHarness) -> Vec<String> {
    let rows = panel(h).get_all_by_role(Role::ListItem);
    rows.filter(|row| row.accesskit_node().is_selected() == Some(true)).filter_map(|row| row.accesskit_node().label()).collect()
}

fn enabled(h: &AppHarness, button: &str) -> bool {
    !panel(h).get_by_role_and_label(Role::Button, button).accesskit_node().is_disabled()
}

#[test]
fn duplicate_copies_none_and_a_named_style_while_a_pixel_layer_is_active() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let files = Arc::new(MemoryFiles::new());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::testing::services_over(&files));
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("type.characterStyle.new", json!({"name": "Heading", "attrs": {"size": 40}, "fromSelection": false})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.panel.characterStyles", json!({"show": true})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": "characterStyles"})).unwrap();
    // It lies under the panel and would take a click meant for a row.
    app.ui.panels.context_task_bar = false;
    let mut h = app_harness(app);
    h.run_steps(8);

    for source in ["None", "Heading"] {
        click_row(&mut h, source);
        assert!(enabled(&h, DUPLICATE), "{source}");
        for button in ["Style Options…", "Delete style"] {
            assert_eq!(enabled(&h, button), source != "None", "{button} for {source}");
        }
        assert!(!enabled(&h, "Redefine style by current selection"), "{source}");
        panel(&h).get_by_role_and_label(Role::Button, DUPLICATE).click();
        h.run_steps(6);
        assert_eq!(selected_rows(&h), [source]);
    }
    let styles = &h.state().session.active().unwrap().doc.text_styles.character;
    let names: Vec<&str> = styles.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["Heading", "None  Copy 1", "Heading  Copy 1"]);
}
