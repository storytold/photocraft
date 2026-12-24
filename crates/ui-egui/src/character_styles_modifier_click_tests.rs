//! #27583: with a type layer active, Shift+click on a row of the Character Styles panel applies the style as a click
//! does, and Alt+click does nothing.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The selected type layer "Hello World" in the style "Loud" with a size of its own, the styles "Loud" and "Quiet" of
/// `panel`, and `panel` in a window of its own.
fn harness(panel: &str) -> (AppHarness, u64) {
    let files = Arc::new(MemoryFiles::new());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::testing::services_over(&files));
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let layer = app.run("type.create", json!({"text": "Hello World", "x": 20, "y": 120, "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let kind = panel.trim_end_matches('s');
    let new = |app: &mut PhotocraftApp, name: &str, size: u32| {
        app.run(&format!("type.{kind}.new"), json!({"name": name, "attrs": {"size": size}, "fromSelection": false})).unwrap()["id"].clone()
    };
    let loud = new(&mut app, "Loud", 40);
    new(&mut app, "Quiet", 8);
    app.run(&format!("type.{kind}.apply"), json!({"id": loud})).unwrap();
    app.run("type.setStyle", json!({"layer": layer, "size": 30})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, &format!("window.panel.{panel}"), json!({"show": true})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": panel})).unwrap();
    // It lies under the panel and would take a click meant for a row.
    app.ui.panels.context_task_bar = false;
    let mut h = app_harness(app);
    h.run_steps(8);
    (h, layer)
}

fn text(h: &AppHarness, layer: u64) -> TextLayer {
    match &h.state().session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        other => panic!("not type: {other:?}"),
    }
}

fn history(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

/// The styles panel the harness opened.
fn panel(h: &AppHarness) -> Node<'_> {
    h.query_by_role_and_label(Role::TabPanel, "Character Styles").unwrap_or_else(|| h.get_by_role_and_label(Role::TabPanel, "Paragraph Styles"))
}

/// Clicks the row `name` with `mods` held, too late to be the second click of a double click.
fn click_row(h: &mut AppHarness, name: &str, mods: Modifiers) {
    h.input_mut().time = Some(h.ctx.input(|i| i.time) + 2.0);
    h.step();
    h.input_mut().time = None;
    let row = panel(h).get_by_role_and_label(Role::ListItem, name);
    if mods.is_none() {
        row.click()
    } else {
        row.click_modifiers(mods)
    }
    h.run_steps(6);
}

/// The names of the selected rows, in list order.
fn picked(h: &AppHarness) -> Vec<String> {
    panel(h)
        .get_all_by_role(Role::ListItem)
        .filter(|row| row.accesskit_node().is_selected() == Some(true))
        .filter_map(|row| row.accesskit_node().label())
        .collect()
}

#[test]
fn shift_click_applies_the_style_as_a_click_does() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let after = |mods| {
        let (mut h, layer) = harness("characterStyles");
        let (before, states) = (text(&h, layer), history(&h));
        click_row(&mut h, "Quiet", mods);
        let now = text(&h, layer);
        assert!(now != before && history(&h) > states, "the style is applied: {mods:?}");
        assert_eq!(now.char_runs()[0].style.size_pt, before.char_runs()[0].style.size_pt, "the local size stays: {mods:?}");
        (now, history(&h), picked(&h))
    };
    assert!(after(Modifiers::SHIFT) == after(Modifiers::NONE));
}

#[test]
fn alt_click_changes_neither_text_nor_selected_row_nor_history() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyles");
    let state = |h: &AppHarness| (text(h, layer), history(h), picked(h));
    // With no row picked yet, and with one.
    for pick in [false, true] {
        if pick {
            click_row(&mut h, "Quiet", Modifiers::NONE);
        }
        let before = state(&h);
        // The style in use, whose size the text overrides, reads as overridden.
        let rows = if pick { ["None", "Loud", "Quiet, overridden"] } else { ["None", "Loud, overridden", "Quiet"] };
        for row in rows {
            click_row(&mut h, row, Modifiers::ALT);
            assert!(state(&h) == before, "Alt+click on {row}, picked {pick}");
        }
    }
}

#[test]
fn alt_click_in_a_text_edit_still_clears_the_overrides() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyles");
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.text_edit.is_some(), "all the text is selected in an edit");
    let before = text(&h, layer).char_runs()[0].style.size_pt;
    click_row(&mut h, "Quiet", Modifiers::ALT);
    let after = text(&h, layer).char_runs()[0].style.size_pt;
    assert!(after < before, "the style's own size counts: {before} to {after}");
}

#[test]
fn another_kind_of_active_layer_keeps_the_clicks_as_they_were() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mixed = || {
        let (mut h, layer) = harness("characterStyles");
        let background = h.state().session.active().unwrap().doc.background().expect("a Background").id;
        h.state_mut().run("layer.select", json!({"layer": background.0, "mode": "add"})).unwrap();
        h.run_steps(4);
        let st = h.state().session.active().unwrap();
        assert!(st.selected_layers().contains(&LayerId(layer)), "the type layer stays selected");
        assert_eq!(st.active_layer(), Some(background), "the other kind of layer is active");
        (h, layer)
    };
    let (mut h, layer) = mixed();
    let (before, states) = (text(&h, layer), history(&h));
    click_row(&mut h, "Quiet", Modifiers::SHIFT);
    assert!(text(&h, layer) == before && history(&h) == states, "Shift+click only selects the row");

    let (mut h, layer) = mixed();
    let before = text(&h, layer).char_runs()[0].style.size_pt;
    click_row(&mut h, "Quiet", Modifiers::ALT);
    let after = text(&h, layer).char_runs()[0].style.size_pt;
    assert!(after < before, "Alt+click still applies the style and clears the overrides: {before} to {after}");
}

#[test]
fn only_the_paragraph_rows_describe_alt_click_and_alt_click_still_applies_there() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for (name, says) in [("characterStyles", false), ("paragraphStyles", true)] {
        let (mut h, layer) = harness(name);
        let tip = panel(&h).get_by_role_and_label(Role::ListItem, "Quiet").accesskit_node().description().unwrap_or_default();
        assert!(tip.contains("Style Options"), "{name}: {tip}");
        assert_eq!(tip.contains("overrides"), says, "{name}: {tip}");
        let before = text(&h, layer);
        click_row(&mut h, "Quiet", Modifiers::ALT);
        assert_eq!(text(&h, layer) != before, says, "{name}");
    }
}
