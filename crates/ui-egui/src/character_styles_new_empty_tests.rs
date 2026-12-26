//! #27572: New in the Character Styles panel makes an empty style when a type layer is only
//! selected, not edited, as in the reference application.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// New on the Character Styles panel and on the Paragraph Styles panel.
const NEW: [&str; 2] = ["Create a character style", "Create new style (from the selected type)"];

/// The app with the selected type layer "Hello World" (50 pt, blue, faux bold) and `panel` in a
/// window of its own.
fn harness(panel: &str) -> (AppHarness, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let look = json!({"text": "Hello World", "x": 20, "y": 120, "size": 50, "color": "#0000c8", "fauxBold": true});
    let layer = app.run("type.create", look).unwrap()["layer"].as_u64().unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, &format!("window.panel.{panel}"), json!({"show": true})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": panel})).unwrap();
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
    h.query_by_label(NEW[0]).unwrap_or_else(|| h.get_by_label(NEW[1])).click();
    h.run_steps(4);
}

/// New Style from the menu of the panel named `panel`. The Character Styles menu may name the entry New Character
/// Style, as the reference application does (#27590).
fn choose_new_style(h: &mut AppHarness, panel: &str) {
    h.get_by_role_and_label(Role::TabPanel, panel).get_by_role_and_label(Role::Button, "Panel Menu").click();
    h.run_steps(12);
    h.query_by_role_and_label(Role::MenuItem, "New Character Style").unwrap_or_else(|| h.get_by_role_and_label(Role::MenuItem, "New Style")).click();
    h.run_steps(12);
}

/// The character styles as (id, name, attributes).
fn styles(h: &AppHarness) -> Vec<(u32, String, Value)> {
    h.state().session.active().unwrap().doc.text_styles.character.iter().map(|d| (d.id, d.name.clone(), json!(d.attrs))).collect()
}

/// The style each run of `layer` is in.
fn applied(h: &AppHarness, layer: u64) -> Vec<Option<u32>> {
    match &h.state().session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.char_runs().iter().map(|r| r.style.style_sheet).collect(),
        other => panic!("not type: {other:?}"),
    }
}

#[test]
fn the_new_button_makes_an_empty_style_when_no_text_is_edited() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyles");
    h.state_mut().run("type.characterStyle.new", json!({"name": "First", "attrs": {"size": 20}, "fromSelection": false})).unwrap();
    h.run_steps(2);
    click_new(&mut h);
    let list = styles(&h);
    assert_eq!(list.len(), 2);
    assert_eq!((list[1].1.as_str(), &list[1].2), ("Character Style 1", &json!({})), "an empty style at the end of the list");
    assert_eq!(applied(&h, layer), [None], "the layer doesn't take it");
}

#[test]
fn new_style_of_the_panel_menu_makes_an_empty_style_too() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyles");
    choose_new_style(&mut h, "Character Styles");
    assert_eq!(styles(&h).into_iter().map(|s| s.2).collect::<Vec<_>>(), [json!({})]);
    assert_eq!(applied(&h, layer), [None]);
}

#[test]
fn new_in_a_text_edit_still_takes_the_local_attributes() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // All characters, and a caret only, which was not measured and keeps what it did. The panel menu takes the
    // keyboard from the text, which doesn't end the edit.
    for (anchor, caret, menu) in [(0, 11, false), (0, 11, true), (3, 3, false)] {
        let (mut h, layer) = harness("characterStyles");
        edit(&mut h, layer, anchor, caret);
        if menu {
            choose_new_style(&mut h, "Character Styles");
        } else {
            click_new(&mut h);
        }
        assert!(h.state().ui.text_edit.is_some(), "{anchor}..{caret}");
        let list = styles(&h);
        assert_eq!(list.len(), 1, "{anchor}..{caret}");
        let attrs = list[0].2.as_object().unwrap();
        assert_eq!((&attrs["size_pt"], &attrs["faux_bold"]), (&json!(50.0), &json!(true)), "{anchor}..{caret}");
        assert!(attrs.contains_key("color"), "{anchor}..{caret}: {attrs:?}");
        assert!(["leading_pt", "tracking"].iter().all(|key| !attrs.contains_key(*key)), "{anchor}..{caret}: only what is local: {attrs:?}");
    }
}

#[test]
fn new_in_the_paragraph_styles_panel_still_starts_from_the_layer() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness("paragraphStyles");
    click_new(&mut h);
    let list = h.state().session.active().unwrap().doc.text_styles.paragraph.clone();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].char_attrs["size_pt"], json!(50.0));
}

#[test]
fn the_command_itself_still_takes_the_formatting_unless_told_not_to() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness("characterStyles");
    for p in [json!({}), json!({"fromSelection": true}), json!({"fromSelection": false})] {
        h.state_mut().run("type.characterStyle.new", p).unwrap();
    }
    let sizes: Vec<Option<Value>> = styles(&h).into_iter().map(|s| s.2.get("size_pt").cloned()).collect();
    assert_eq!(sizes, [Some(json!(50.0)), Some(json!(50.0)), None]);
}
