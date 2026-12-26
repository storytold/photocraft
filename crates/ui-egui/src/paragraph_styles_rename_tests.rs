//! #31499: Rename Style in the Paragraph Styles panel menu edits the name of the selected style in its row.

use egui::accesskit::Role;
use egui::{Event, Key};
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::character_styles_rename_tests::{AppHarness, click_row, enter, field, harness, history, offered, panel, rename};

const RENAME: &str = "type.paragraphStyle.rename";

fn names(h: &AppHarness) -> Vec<String> {
    h.state().session.active().unwrap().doc.text_styles.paragraph.iter().map(|style| style.name.clone()).collect()
}

#[test]
fn rename_style_is_offered_for_a_named_paragraph_style_alone() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("paragraphStyles", true);
    click_row(&mut h, "Quiet", 1);
    assert!(offered(&mut h), "a named style");
    click_row(&mut h, "Basic Paragraph", 1);
    assert!(!offered(&mut h), "Basic Paragraph");
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(6);
    click_row(&mut h, "Quiet", 1);
    assert!(offered(&mut h), "a named style, with a layer active that is not type");
    assert!(!offered(&mut harness("paragraphStyles", false)), "no document");
}

#[test]
fn rename_style_is_greyed_for_type_that_uses_several_paragraph_styles() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("paragraphStyles", true);
    let doc = h.state().session.active().unwrap();
    let (layer, loud) = (doc.active_layer.unwrap().0, doc.doc.text_styles.paragraph[0].id);
    h.state_mut().run("type.edit", json!({"layer": layer, "text": "Hello\nWorld"})).unwrap();
    h.run_steps(6);
    click_row(&mut h, "Quiet", 1);
    assert!(offered(&mut h), "one style in use");
    h.state_mut().run("type.paragraphStyle.apply", json!({"id": loud, "layer": layer, "range": [0, 3]})).unwrap();
    h.run_steps(6);
    assert!(!offered(&mut h), "Loud and Quiet in use, Quiet clicked before");
}

#[test]
fn a_double_click_on_a_paragraph_style_opens_style_options_and_no_name_field() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("paragraphStyles", true);
    click_row(&mut h, "Quiet", 2);
    assert!(h.state().ui.type_panels.options.is_some_and(|(paragraph, _)| paragraph));
    assert_eq!(field(&h), None);
}

#[test]
fn enter_renames_an_overridden_paragraph_style_by_its_plain_name() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("paragraphStyles", true);
    h.state_mut().run("type.setStyle", json!({"align": "center"})).unwrap();
    h.run_steps(6);
    panel(&h).get_by_role_and_label(Role::ListItem, "Loud, overridden");
    let before = (names(&h), history(&h));
    for typed in ["", "Loud"] {
        rename(&mut h);
        assert_eq!(field(&h), Some(("Loud".to_owned(), "Loud".to_owned())), "the row reads Loud+");
        h.state_mut().perf.last_command = String::new();
        enter(&mut h, typed);
        assert_eq!(field(&h), None, "Enter closed the field: {typed:?}");
        assert_ne!(h.state().perf.last_command, RENAME, "no rename command ran: {typed:?}");
        assert_eq!((names(&h), history(&h)), before, "{typed:?}");
    }
    rename(&mut h);
    enter(&mut h, "Soft");
    assert_eq!(h.state().perf.last_command, RENAME);
    assert_eq!(names(&h), ["Soft", "Quiet"], "typing replaced the whole name");
    panel(&h).get_by_role_and_label(Role::ListItem, "Soft, overridden");
    let lead = |h: &AppHarness| h.state().ui.type_panels.style_selection[1].lead;
    let before = lead(&h);
    h.key_press(Key::ArrowDown);
    h.run_steps(6);
    assert!(lead(&h).is_some() && lead(&h) != before, "the list has the focus: an arrow key moves its selection");
}

#[test]
fn a_document_switch_closes_the_open_paragraph_style_name() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("paragraphStyles", true);
    click_row(&mut h, "Quiet", 1);
    rename(&mut h);
    h.event(Event::Text("Soft".to_owned()));
    h.run_steps(2);
    assert!(field(&h).is_some_and(|(_, text)| text == "Soft"), "the field is open");
    let app = h.state_mut();
    let id = app.session.active().unwrap().doc.text_styles.paragraph[1].id;
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    for name in ["Wide", "Narrow"] {
        app.run("type.paragraphStyle.new", json!({"name": name, "attrs": {}, "fromSelection": false})).unwrap();
    }
    assert_eq!(app.session.active().unwrap().doc.text_styles.paragraph[1].id, id, "both documents have a style with the id being renamed");
    h.run_steps(6);
    assert_eq!(field(&h), None, "the field closed");
    h.key_press(Key::Enter);
    h.run_steps(6);
    assert_eq!(names(&h), ["Wide", "Narrow"]);
    h.state_mut().run("document.activate", json!({"document": 0})).unwrap();
    assert_eq!(names(&h), ["Loud", "Quiet"]);
}
