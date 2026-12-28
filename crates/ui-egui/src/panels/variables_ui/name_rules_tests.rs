//! #26699: the Data Sets page refuses a name another set has, and an empty one, when the focus leaves the Name field
//! and at OK: an alert says why, the set keeps its old name and the dialog stays open. The field holds 255 characters.

use craft::ui::dialog::{DialogId, HostedAlert, StackDialog};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::VariablesDialog;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Data Sets page over a document with one variable and the sets "Data Set 1" and "Data Set 2", the second showing.
fn page() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let layer = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    app.run("image.variables.define", json!({"defs": [{"name": "show", "layer": layer, "type": "visibility"}]})).unwrap();
    app.run("image.variables.dataSets", json!({"dataSets": [{"name": "Data Set 1"}, {"name": "Data Set 2"}]})).unwrap();
    app.sync_views();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "image.variables.dataSets", json!({})).unwrap();
    let dialog = h.state().top_dialog().expect("the Variables dialog is open");
    h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().state.cur = 1;
    h.run_steps(4);
    (h, dialog)
}

fn name_field<'h>(h: &'h H) -> egui_kittest::Node<'h> {
    h.query_all_by_role(Role::TextInput).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Name")).expect("the Name field")
}

/// The names in the dialog, and the set that shows.
fn edited(h: &H) -> (Vec<String>, usize) {
    let state = &h.state().framework.dialogs.get::<VariablesDialog>().expect("the Variables dialog is open").state;
    (state.data_sets.iter().map(|set| set.name.clone()).collect(), state.cur)
}

/// The names in the document.
fn saved(h: &H) -> Vec<String> {
    h.state().session.active().unwrap().doc.variables.data_sets.iter().map(|set| set.name.clone()).collect()
}

/// The open alert's message.
fn alert(h: &H) -> Option<String> {
    let fields = h.state().framework.dialogs.get::<HostedAlert>()?.json_fields()?;
    Some(fields["message"].as_str().unwrap_or_default().to_owned())
}

/// The dialog's own OK button; an alert over it has one too.
fn ok<'h>(h: &'h H) -> egui_kittest::Node<'h> {
    h.get_by_role_and_label(Role::Dialog, "Variables").get_by_role_and_label(Role::Button, "OK")
}

/// Replaces the Name field's text with `text`, then moves the focus out of the field with Tab.
fn rename(h: &mut H, text: &str) {
    name_field(h).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    if text.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        name_field(h).type_text(text);
    }
    h.run_steps(2);
    assert!(alert(h).is_none(), "{text:?}: no alert while the field has the focus");
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

/// Answers the open alert with OK.
fn dismiss(h: &mut H) {
    let id = h.state().framework.dialogs.get::<HostedAlert>().expect("an alert is open").id();
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(4);
    assert!(alert(h).is_none(), "the alert closed");
    assert!(h.query_by_role(Role::AlertDialog).is_none(), "the alert is gone from the screen");
}

#[test]
fn leaving_the_field_with_a_name_in_use_or_no_name_alerts_and_keeps_the_old_name() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = page();
    let before = edited(&h);
    for (typed, says) in [
        ("Data Set 1", "The data set name \u{201c}Data Set 1\u{201d} is already in use. Please choose a different name."),
        ("", "Data set names cannot be empty."),
    ] {
        rename(&mut h, typed);
        assert_eq!(alert(&h).as_deref(), Some(says), "{typed:?}");
        // The alert is titled as the dialog is.
        h.get_by_role_and_label(Role::AlertDialog, "Variables");
        assert_eq!(edited(&h), before, "{typed:?}: nothing changed");
        dismiss(&mut h);
        // The field has the focus again, with the old name in it.
        assert!(name_field(&h).is_focused(), "{typed:?}: the Name field has the focus after the alert");
        assert_eq!(name_field(&h).accesskit_node().value().as_deref(), Some("Data Set 2"), "{typed:?}");
        // Leaving the field with the old name asks nothing.
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
        assert!(alert(&h).is_none(), "{typed:?}: the old name is fine");
    }
    assert_eq!(saved(&h), before.0, "the document is untouched");
}

#[test]
fn names_that_differ_in_case_or_spaces_and_any_characters_are_accepted_as_typed() {
    let (mut h, dialog) = page();
    for typed in ["data set 1", " Data Set 1 ", "1x $%&/ \u{c4}.,;"] {
        rename(&mut h, typed);
        assert!(alert(&h).is_none(), "{typed:?}: {:?}", alert(&h));
        assert_eq!(edited(&h).0, ["Data Set 1", typed], "{typed:?}");
    }
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    assert_eq!(saved(&h), ["Data Set 1", "1x $%&/ \u{c4}.,;"]);
}

#[test]
fn ok_with_a_refused_name_alerts_and_keeps_the_dialog_open() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, dialog) = page();
    let before = saved(&h);
    // Automation writes the names without the field; OK still checks them, by its button and by `confirm`.
    for (names, says) in [(["Same", "Same"], "\u{201c}Same\u{201d} is already in use"), (["Data Set 1", ""], "cannot be empty")] {
        for click in [true, false] {
            let sets = json!([{"name": names[0]}, {"name": names[1]}]);
            let ctx = h.ctx.clone();
            h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().set_json_field(&ctx, "dataSets", sets).unwrap();
            h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().state.cur = 0;
            h.run_steps(2);
            assert!(alert(&h).is_none(), "{names:?} click {click}: nothing is checked before OK");
            if click {
                ok(&h).click();
            } else {
                let _ = crate::dialogs::testing::confirm(h.state_mut(), dialog);
            }
            h.run_steps(4);
            let message = alert(&h).unwrap_or_else(|| panic!("{names:?} click {click}: an alert"));
            assert!(message.contains(says), "{names:?} click {click}: {message}");
            assert!(h.state().framework.dialogs.get_by_id::<VariablesDialog>(dialog).is_some(), "{names:?} click {click}: the dialog is open");
            assert_eq!(edited(&h).1, 1, "{names:?} click {click}: the set to rename shows");
            assert_eq!(saved(&h), before, "{names:?} click {click}: nothing was saved");
            dismiss(&mut h);
        }
    }
}

#[test]
fn ok_with_good_names_saves_them_and_closes_the_dialog() {
    let (mut h, dialog) = page();
    rename(&mut h, "Renamed");
    ok(&h).click();
    h.run_steps(4);
    assert!(alert(&h).is_none(), "{:?}", alert(&h));
    assert!(h.state().framework.dialogs.get_by_id::<VariablesDialog>(dialog).is_none(), "the dialog closed");
    assert_eq!(saved(&h), ["Data Set 1", "Renamed"]);
}

#[test]
fn the_field_and_the_command_keep_the_first_255_characters_of_a_name() {
    let (mut h, dialog) = page();
    let long = "\u{e4}b".repeat(150);
    rename(&mut h, &long);
    let typed = edited(&h).0[1].clone();
    assert_eq!(typed.chars().count(), 255);
    assert!(long.starts_with(&typed));
    // A longer name written without the field is cut when OK saves it.
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().set_json_field(&ctx, "dataSets", json!([{"name": long}])).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    assert_eq!(saved(&h), [typed]);
}
