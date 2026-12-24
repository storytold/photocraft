//! #27573: New in the Character Styles panel applies the new style to the characters selected in a
//! running text edit, as in the reference application.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use serde_json::json;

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

/// New Style from the menu of the panel named `panel`. The Character Styles menu names the entry New Character
/// Style, as the reference application does (#27590).
fn choose_new_style(h: &mut AppHarness, panel: &str) {
    h.get_by_role_and_label(Role::TabPanel, panel).get_by_role_and_label(Role::Button, "Panel Menu").click();
    h.run_steps(12);
    h.query_by_role_and_label(Role::MenuItem, "New Character Style").unwrap_or_else(|| h.get_by_role_and_label(Role::MenuItem, "New Style")).click();
    h.run_steps(12);
}

fn text(h: &AppHarness, layer: u64) -> TextLayer {
    match &h.state().session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        other => panic!("not type: {other:?}"),
    }
}

/// The runs of `layer` as (characters, style).
fn applied(h: &AppHarness, layer: u64) -> Vec<(usize, Option<u32>)> {
    let mut runs: Vec<(usize, Option<u32>)> = Vec::new();
    for run in text(h, layer).char_runs() {
        match runs.last_mut() {
            Some(last) if last.1 == run.style.style_sheet => last.0 += run.len,
            _ => runs.push((run.len, run.style.style_sheet)),
        }
    }
    runs
}

/// The ids of the character styles, in list order.
fn styles(h: &AppHarness) -> Vec<u32> {
    h.state().session.active().unwrap().doc.text_styles.character.iter().map(|d| d.id).collect()
}

#[test]
fn new_applies_the_style_to_exactly_the_selected_characters() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // Dragged forwards and backwards.
    for (anchor, caret) in [(6, 11), (11, 6)] {
        let (mut h, layer) = harness("characterStyles");
        let old =
            h.state_mut().run("type.characterStyle.new", json!({"name": "Old", "attrs": {"tracking": 30}, "fromSelection": false})).unwrap()["id"].clone();
        h.state_mut().run("type.characterStyle.apply", json!({"id": old, "layer": layer})).unwrap();
        let before = text(&h, layer).char_runs()[0].style.clone();
        edit(&mut h, layer, anchor, caret);
        click_new(&mut h);
        let ids = styles(&h);
        assert_eq!(ids.len(), 2);
        assert_eq!(applied(&h, layer), [(6, Some(ids[0])), (5, Some(ids[1]))], "{anchor}..{caret}");
        let runs = text(&h, layer).char_runs();
        assert_eq!(runs[0].style, before, "the rest of the text keeps its style");
        assert_eq!(photocraft_doc::text::CharStyle { style_sheet: before.style_sheet, ..runs[1].style.clone() }, before, "the selection keeps its look");
    }
}

#[test]
fn the_new_styles_row_is_the_one_in_use_without_a_plus() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyles");
    edit(&mut h, layer, 0, 11);
    let current = |h: &mut AppHarness| {
        let list = h.state_mut().run("type.characterStyle.list", json!({"layer": layer, "range": [0, 11]})).unwrap();
        (list["current"]["character"].clone(), list["current"]["characterOverride"].clone())
    };
    assert_eq!(current(&mut h), (json!(0), json!(true)));
    click_new(&mut h);
    assert_eq!(current(&mut h), (json!(styles(&h)[0]), json!(false)));
    assert!(h.query_all_by_label("Character Style 1").next().is_some());
    assert!(h.query_by_label("Character Style 1, overridden").is_none(), "no + after its name");
}

/// The text changed, so the step belongs to the edit, as a style clicked in the list does.
#[test]
fn new_as_the_first_step_of_an_edit_leaves_one_edit_type_layer() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyles");
    let entries = |h: &AppHarness| h.state().session.active().unwrap().history.entries();
    let (states, before) = (entries(&h).len(), text(&h, layer));
    edit(&mut h, layer, 0, 5);
    click_new(&mut h);
    crate::type_tool::commit(h.state_mut());
    assert_eq!(entries(&h)[states..], ["Edit Type Layer"]);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(text(&h, layer), before, "one Undo takes it back");
}

/// The style New applied is also the picked row, so Delete, Duplicate and Style Options act on it and not on the
/// row clicked before.
#[test]
fn the_new_style_becomes_the_picked_row() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyles");
    let old = h.state_mut().run("type.characterStyle.new", json!({"name": "Old", "fromSelection": false})).unwrap()["id"].as_u64().unwrap();
    h.run_steps(4);
    edit(&mut h, layer, 0, 5);
    h.get_by_label("Old").click();
    h.run_steps(4);
    assert_eq!(h.state().ui.type_panels.style_selection[0], craft::behavior::Selection::single(old), "the clicked row is picked");
    click_new(&mut h);
    let new = *styles(&h).last().unwrap();
    assert_ne!(u64::from(new), old);
    assert_eq!(h.state().ui.type_panels.style_selection[0], craft::behavior::Selection::single(u64::from(new)));
}

#[test]
fn new_style_of_the_panel_menu_applies_it_too() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyles");
    edit(&mut h, layer, 0, 5);
    choose_new_style(&mut h, "Character Styles");
    let ids = styles(&h);
    assert_eq!(ids.len(), 1);
    assert_eq!(applied(&h, layer), [(5, Some(ids[0])), (6, None)]);
}

#[test]
fn a_style_made_without_a_text_edit_is_not_applied() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyles");
    click_new(&mut h);
    assert_eq!(styles(&h).len(), 1);
    assert_eq!(applied(&h, layer), [(11, None)]);
}

/// A bare caret and characters of different looks were not measured: the style is made and not
/// applied, as before.
#[test]
fn a_caret_or_mixed_characters_keep_what_new_did() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for (anchor, caret) in [(3, 3), (0, 11)] {
        let (mut h, layer) = harness("characterStyles");
        h.state_mut().run("type.setStyle", json!({"layer": layer, "range": [6, 11], "size": 30})).unwrap();
        let before = text(&h, layer);
        edit(&mut h, layer, anchor, caret);
        click_new(&mut h);
        assert_eq!(styles(&h).len(), 1, "{anchor}..{caret}");
        assert_eq!(text(&h, layer), before, "{anchor}..{caret}");
    }
}

/// The selection ends where the look changes, after a letter of two bytes: the next run doesn't
/// count.
#[test]
fn a_selection_up_to_a_change_of_look_is_not_mixed() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness("characterStyles");
    let look = json!({"text": "Größe World", "x": 20, "y": 200, "size": 50});
    let layer = h.state_mut().run("type.create", look).unwrap()["layer"].as_u64().unwrap();
    for (range, size) in [([0, 1], 20), ([5, 11], 30)] {
        h.state_mut().run("type.setStyle", json!({"layer": layer, "range": range, "size": size})).unwrap();
    }
    edit(&mut h, layer, 1, 5);
    click_new(&mut h);
    let ids = styles(&h);
    // Bytes: ö and ß take two each.
    assert_eq!(applied(&h, layer), [(1, None), (6, Some(ids[0])), (6, None)]);
}

/// Characters of the same look in two character styles are not mixed: the new style replaces both.
#[test]
fn characters_alike_in_different_character_styles_are_not_mixed() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyles");
    for (name, range) in [("One", [0, 5]), ("Two", [5, 11])] {
        let p = json!({"name": name, "attrs": {"tracking": 30}, "fromSelection": false});
        let id = h.state_mut().run("type.characterStyle.new", p).unwrap()["id"].clone();
        h.state_mut().run("type.characterStyle.apply", json!({"id": id, "layer": layer, "range": range})).unwrap();
    }
    assert_eq!(applied(&h, layer).len(), 2, "two character styles");
    edit(&mut h, layer, 0, 11);
    click_new(&mut h);
    let ids = styles(&h);
    assert_eq!(ids.len(), 3);
    assert_eq!(applied(&h, layer), [(11, Some(ids[2]))]);
}

/// Two paragraphs whose styles have a different size for their characters, all 12 pt through one
/// character style. The new style can hold the difference to one of the two only.
#[test]
fn characters_alike_in_paragraphs_of_different_styles_keep_their_look() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness("characterStyles");
    let run = |h: &mut AppHarness, id: &str, p: serde_json::Value| h.state_mut().run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let layer = run(&mut h, "type.create", json!({"text": "One\nTwo", "x": 20, "y": 200, "size": 12}))["layer"].as_u64().unwrap();
    for (range, size) in [([0, 3], 12), ([4, 7], 24)] {
        let id = run(&mut h, "type.paragraphStyle.new", json!({"attrs": {"size": size}, "fromSelection": false}))["id"].clone();
        run(&mut h, "type.paragraphStyle.apply", json!({"id": id, "layer": layer, "range": range, "clearOverrides": true}));
    }
    let small = run(&mut h, "type.characterStyle.new", json!({"attrs": {"size": 12}, "fromSelection": false}))["id"].clone();
    run(&mut h, "type.characterStyle.apply", json!({"id": small, "layer": layer, "clearOverrides": true}));
    let before = text(&h, layer);
    assert_eq!(before.char_runs().iter().map(|r| r.style.size_pt).collect::<Vec<_>>(), [12.0], "all characters are alike");
    assert_eq!(before.paragraph_runs().len(), 2);
    edit(&mut h, layer, 0, 7);
    click_new(&mut h);
    assert_eq!(styles(&h).len(), 2);
    assert_eq!(text(&h, layer), before);
}

#[test]
fn new_in_the_paragraph_styles_panel_is_still_not_applied() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("paragraphStyles");
    let before = text(&h, layer);
    edit(&mut h, layer, 0, 11);
    click_new(&mut h);
    assert_eq!(h.state().session.active().unwrap().doc.text_styles.paragraph.len(), 1);
    assert_eq!(text(&h, layer), before);
}

#[test]
fn the_command_itself_applies_only_when_asked() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyles");
    for (p, taken) in [(json!({}), false), (json!({"apply": false}), false), (json!({"apply": true}), true)] {
        let mut p = p;
        p["layer"] = json!(layer);
        p["range"] = json!([0, 11]);
        let id = h.state_mut().run("type.characterStyle.new", p.clone()).unwrap()["id"].as_u64().unwrap() as u32;
        assert_eq!(applied(&h, layer), [(11, taken.then_some(id))], "{p}");
    }
}
