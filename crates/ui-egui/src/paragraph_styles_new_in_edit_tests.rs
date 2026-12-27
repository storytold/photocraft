//! #31488: New in the Paragraph Styles panel applies the new style to the text that is all selected in a running text
//! edit, as in the reference application.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use serde_json::{Value, json};

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The app with the Paragraph Styles panel in a window of its own and `text` in the paragraph style "H", with a local
/// size of 50 pt.
fn harness(text: &str) -> (AppHarness, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let layer = app.run("type.create", json!({"text": text, "x": 20, "y": 120, "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let h = json!({"name": "H", "attrs": {"size": 30, "align": "center"}, "fromSelection": false});
    let id = app.run("type.paragraphStyle.new", h).unwrap()["id"].clone();
    app.run("type.paragraphStyle.apply", json!({"id": id, "layer": layer, "clearOverrides": true})).unwrap();
    app.run("type.setStyle", json!({"layer": layer, "size": 50})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.panel.paragraphStyles", json!({"show": true})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": "paragraphStyles"})).unwrap();
    let mut h = app_harness(app);
    h.run_steps(8);
    (h, layer)
}

/// Starts editing `layer` with the characters `anchor`..`caret` selected.
fn edit(h: &mut AppHarness, layer: u64, anchor: usize, caret: usize) {
    let app = h.state_mut();
    app.run("layer.select", json!({"layer": layer, "mode": "replace"})).unwrap();
    let ctx = crate::canvas::testing::ctx(app);
    crate::type_tool::edit_active(app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the edit starts");
    (ed.anchor, ed.caret) = (anchor, caret);
    h.run_steps(4);
}

fn click_new(h: &mut AppHarness) {
    h.get_by_label("Create new style (from the selected type)").click();
    h.run_steps(4);
}

fn text(h: &AppHarness, layer: u64) -> TextLayer {
    match &h.state().session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        other => panic!("not type: {other:?}"),
    }
}

/// The paragraph style of each paragraph run.
fn applied(h: &AppHarness, layer: u64) -> Vec<Option<u32>> {
    text(h, layer).paragraph_runs().iter().map(|r| r.style.style_sheet).collect()
}

/// The id of the style New made, the last one in the list.
fn newest(h: &AppHarness) -> Option<u32> {
    h.state().session.active().unwrap().doc.text_styles.paragraph.last().map(|d| d.id)
}

/// The button and the menu entry, on text that ends in an empty paragraph. One history state, one Undo.
#[test]
fn new_applies_the_style_to_the_text_selected_in_an_edit() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for from_menu in [false, true] {
        let (mut h, layer) = harness("Hello World\n");
        let entries = |h: &AppHarness| h.state().session.active().unwrap().history.entries();
        let (states, before, old) = (entries(&h).len(), text(&h, layer), newest(&h));
        edit(&mut h, layer, 0, 12);
        // The row of the old style was clicked before.
        h.state_mut().ui.type_panels.style_selection[1] = craft::behavior::Selection::single(u64::from(old.unwrap()));
        h.run_steps(2);
        if from_menu {
            h.get_by_role_and_label(Role::TabPanel, "Paragraph Styles").get_by_role_and_label(Role::Button, "Panel Menu").click();
            h.run_steps(12);
            h.get_by_role_and_label(Role::MenuItem, "New Paragraph Style").click();
            h.run_steps(12);
        } else {
            click_new(&mut h);
        }
        let new = newest(&h);
        assert_ne!(new, old, "a new style");
        assert!(applied(&h, layer).iter().all(|style| *style == new), "every paragraph takes it");
        let after = text(&h, layer);
        assert_eq!(after.char_runs(), before.char_runs(), "the characters look the same");
        assert_eq!(after.paragraph_runs()[0].style.align, before.paragraph_runs()[0].style.align, "so does the paragraph");
        let current = h.state_mut().run("type.paragraphStyle.list", json!({"layer": layer, "range": [0, 12]})).unwrap()["current"].clone();
        assert_eq!((&current["paragraph"], &current["paragraphOverride"]), (&json!(new), &Value::Bool(false)));
        assert!(!h.state().ui.type_panels.style_selection[1].contains(&u64::from(old.unwrap())), "the panel's buttons act on the new style");
        crate::type_tool::commit(h.state_mut());
        assert_eq!(entries(&h)[states..], ["Edit Type Layer"]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!((text(&h, layer), newest(&h)), (before, old), "one Undo takes it back");
    }
}

/// Without a text edit the style is not applied. Not measured, so as before: a caret, a part of a paragraph, paragraphs
/// that differ and characters that differ.
#[test]
fn no_edit_a_caret_a_part_or_mixed_text_do_not_take_the_style() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let cases = [
        (None, json!({})),
        (Some((3, 3)), json!({})),
        (Some((0, 2)), json!({})),
        (Some((0, 7)), json!({"range": [4, 7], "align": "right"})),
        (Some((0, 7)), json!({"range": [4, 7], "size": 30})),
    ];
    for (selected, mut local) in cases {
        let (mut h, layer) = harness("One\nTwo");
        if local.get("range").is_some() {
            local["layer"] = json!(layer);
            h.state_mut().run("type.setStyle", local.clone()).unwrap();
        }
        let (before, last) = (text(&h, layer), newest(&h));
        if let Some((anchor, caret)) = selected {
            edit(&mut h, layer, anchor, caret);
        }
        click_new(&mut h);
        assert_ne!(newest(&h), last, "the style is made");
        assert_eq!(text(&h, layer), before, "{selected:?} {local}");
    }
}
