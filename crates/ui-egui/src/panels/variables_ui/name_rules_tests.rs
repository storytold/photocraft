//! #26699: the Data Sets page refuses a name another set has, and an empty one, when the focus leaves the Name field
//! and at OK: an alert says why, the set keeps its old name and the dialog stays open. The field holds 255 characters.

use craft::ui::dialog::{DialogId, HostedAlert, StackDialog};
use egui::accesskit::{Role, SortDirection};
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::VariablesDialog;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Data Sets page over a document with one variable and the sets "Data Set 1" and "Data Set 2", the second showing.
fn page() -> (H, DialogId) {
    page_of(&["Data Set 1", "Data Set 2"])
}

/// [`page`] with the sets named `names`, stored as given: the document may be one from before names were checked.
fn page_of(names: &[&str]) -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let layer = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    app.run("image.variables.define", json!({"defs": [{"name": "show", "layer": layer, "type": "visibility"}]})).unwrap();
    let numbered: Vec<_> = (0..names.len()).map(|at| json!({"name": format!("Data Set {}", at + 1)})).collect();
    app.run("image.variables.dataSets", json!({"dataSets": numbered})).unwrap();
    let stored: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
    app.session
        .edit("names", move |doc, _| {
            for (set, name) in doc.variables.data_sets.iter_mut().zip(stored) {
                set.name = name;
            }
            Ok(())
        })
        .unwrap();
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
                // Automation gets the reason as the error, not only the alert on screen.
                let error = crate::dialogs::testing::confirm(h.state_mut(), dialog).expect_err("a refused OK");
                assert!(error.contains(says), "{names:?}: {error}");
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

/// Types `text` over the Name field's text and leaves the focus in the field.
fn type_name(h: &mut H, text: &str) {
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
}

/// OK ends a rename as the focus leaving the field does: the refused name goes back to the old one.
#[test]
fn ok_while_the_field_holds_a_refused_rename_puts_the_old_name_back() {
    let (mut h, dialog) = page();
    let before = edited(&h);
    for click in [true, false] {
        type_name(&mut h, "Data Set 1");
        assert_ne!(edited(&h), before, "click {click}: the typed name is in the field");
        if click {
            ok(&h).click();
        } else {
            crate::dialogs::testing::confirm(h.state_mut(), dialog).expect_err("a refused OK");
        }
        h.run_steps(4);
        assert!(alert(&h).is_some(), "click {click}: an alert");
        assert_eq!(edited(&h), before, "click {click}: the old name is back");
        dismiss(&mut h);
        assert!(h.state().framework.dialogs.get_by_id::<VariablesDialog>(dialog).is_some(), "click {click}: the dialog is open");
    }
    assert_eq!(saved(&h), before.0, "nothing was saved");
}

/// OK compares the names as they are stored: two that differ only after their 255th character are one name.
#[test]
fn ok_refuses_names_alike_in_their_first_255_characters() {
    let (mut h, dialog) = page();
    let before = saved(&h);
    let sets = json!([{"name": format!("{}1", "b".repeat(255))}, {"name": format!("{}2", "b".repeat(255))}]);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().set_json_field(&ctx, "dataSets", sets).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), dialog).expect_err("a refused OK");
    h.run_steps(4);
    assert!(alert(&h).is_some(), "an alert");
    assert_eq!(saved(&h), before, "nothing was saved");
}

/// Without a variable the Data Sets page has no Name field, so OK does not ask for a rename nobody can make.
#[test]
fn ok_without_variables_is_not_held_back_by_a_name() {
    let (mut h, dialog) = page();
    let ctx = h.ctx.clone();
    let open = h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap();
    open.set_json_field(&ctx, "dataSets", json!([{"name": "Same"}, {"name": "Same"}])).unwrap();
    open.set_json_field(&ctx, "defs", json!([])).unwrap();
    h.run_steps(2);
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    h.run_steps(4);
    assert!(alert(&h).is_none(), "{:?}", alert(&h));
    assert!(h.state().framework.dialogs.get_by_id::<VariablesDialog>(dialog).is_none(), "the dialog closed");
}

/// Presses and releases the pointer on the dialog's Delete button within one pass, as a tap does: the focus leaves
/// the Name field and Delete is activated in the same pass.
fn tap_delete(h: &mut H) {
    let at = h.get_by_role_and_label(Role::Dialog, "Variables").get_by_role_and_label(Role::Button, "Delete").rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
}

/// Delete in the pass that ends a refused rename does not take the set with it: the set stays under its old name, still
/// shown, and the alert says why. A name that is fine lets Delete go through.
#[test]
fn delete_while_the_field_holds_a_refused_rename_alerts_and_keeps_the_set() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // A set with a successor, renamed to the name of the first; the only set, renamed to nothing.
    for (names, typed) in [(vec!["Data Set 1", "Data Set 2", "Data Set 3"], "Data Set 1"), (vec!["Data Set 1"], "")] {
        let (mut h, dialog) = page_of(&names);
        let before = edited(&h);
        type_name(&mut h, typed);
        assert_ne!(edited(&h).0, before.0, "{names:?}: the typed name is in the field");
        tap_delete(&mut h);
        assert!(alert(&h).is_some(), "{names:?}: an alert");
        assert_eq!(edited(&h), before, "{names:?}: the set is back under its old name and shows");
        dismiss(&mut h);
        assert!(name_field(&h).is_focused(), "{names:?}: the Name field has the focus after the alert");
        // Leaving the field with the old name asks nothing, and OK saves the sets as they were.
        crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
        assert_eq!(saved(&h), before.0, "{names:?}: nothing was deleted");
    }
    let (mut h, _) = page_of(&["Data Set 1", "Data Set 2", "Data Set 3"]);
    type_name(&mut h, "Renamed");
    tap_delete(&mut h);
    assert!(alert(&h).is_none(), "{:?}", alert(&h));
    assert_eq!(edited(&h).0, ["Data Set 1", "Data Set 3"], "a name that is fine does not hold Delete back");
}

/// The variables of the document.
fn variables(h: &H) -> usize {
    h.state().session.active().unwrap().doc.variables.defs.len()
}

/// Two names alike in their first 255 characters.
fn alike() -> [String; 2] {
    [format!("{}1", "b".repeat(255)), format!("{}2", "b".repeat(255))]
}

/// A document from before names were cut holds two names the command would refuse. Sets the dialog did not change
/// stay as they are, so removing the last variable is saved.
#[test]
fn ok_without_variables_saves_over_stored_names_the_command_would_refuse() {
    let [first, second] = alike();
    for click in [true, false] {
        let (mut h, dialog) = page_of(&[first.as_str(), second.as_str()]);
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().set_json_field(&ctx, "defs", json!([])).unwrap();
        h.run_steps(2);
        if click {
            ok(&h).click();
        } else {
            crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
        }
        h.run_steps(4);
        assert!(h.state().framework.dialogs.get_by_id::<VariablesDialog>(dialog).is_none(), "click {click}: the dialog closed");
        assert_eq!(variables(&h), 0, "click {click}: the variable is gone: {}", h.state().ui.status);
        assert_eq!(saved(&h), [first.clone(), second.clone()], "click {click}: the sets are as they were");
    }
}

/// Without a variable, sets the dialog was given are refused at OK for what the command would refuse: OK does not
/// close the dialog and report success over an edit that is then dropped.
#[test]
fn ok_without_variables_refuses_new_names_the_command_would_refuse() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, dialog) = page();
    let before = saved(&h);
    let [first, second] = alike();
    let ctx = h.ctx.clone();
    let open = h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap();
    open.set_json_field(&ctx, "dataSets", json!([{"name": first}, {"name": second}])).unwrap();
    open.set_json_field(&ctx, "defs", json!([])).unwrap();
    h.run_steps(2);
    for click in [true, false] {
        if click {
            ok(&h).click();
        } else {
            let error = crate::dialogs::testing::confirm(h.state_mut(), dialog).expect_err("a refused OK");
            assert!(error.contains("in use"), "the refusal is the automation's error: {error}");
        }
        h.run_steps(4);
        assert!(alert(&h).is_some(), "click {click}: an alert");
        assert!(h.state().framework.dialogs.get_by_id::<VariablesDialog>(dialog).is_some(), "click {click}: the dialog is open");
        assert_eq!((saved(&h), variables(&h)), (before.clone(), 1), "click {click}: nothing was saved");
        dismiss(&mut h);
    }
}

/// Reset puts the opening sets back, also while the Name field holds a rename and the opening names repeat.
#[test]
fn reset_while_the_field_holds_a_rename_puts_the_opening_names_back() {
    let (mut h, _) = page_of(&["Same", "Same"]);
    let opening = edited(&h);
    rename(&mut h, "Other");
    assert!(alert(&h).is_none(), "{:?}", alert(&h));
    assert_ne!(edited(&h).0, opening.0, "the set is renamed");
    name_field(&h).click();
    h.run_steps(2);
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(3);
    let reset = h.get_by_role_and_label(Role::Dialog, "Variables").get_by_role_and_label(Role::Button, "Reset").rect().center();
    h.event(Event::PointerMoved(reset));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: reset, button: PointerButton::Primary, pressed, modifiers: Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
    assert!(alert(&h).is_none(), "{:?}", alert(&h));
    assert_eq!(edited(&h).0, opening.0, "the opening names are back");
}

/// A refused OK on the Define page shows the Data Sets page as a click on its tab does: in name order.
#[test]
fn a_refused_ok_from_define_shows_the_data_sets_page_in_name_order() {
    let (mut h, dialog) = page();
    let direction = |h: &H, header: &str| h.get_by_role_and_label(Role::ColumnHeader, header).accesskit_node().sort_direction();
    for click in [true, false] {
        // Names the dialog was given, not the document's own: a repeat the document holds is no refusal (below).
        let ctx = h.ctx.clone();
        let sets = json!([{"name": "Same"}, {"name": "Same"}]);
        h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().set_json_field(&ctx, "dataSets", sets).unwrap();
        h.run_steps(2);
        h.get_by_role_and_label(Role::ColumnHeader, "Value").click();
        h.run_steps(3);
        assert_ne!(direction(&h, "Name"), Some(SortDirection::Ascending), "click {click}: sorted by Value");
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().set_json_field(&ctx, "page", json!("define")).unwrap();
        h.run_steps(3);
        if click {
            ok(&h).click();
        } else {
            crate::dialogs::testing::confirm(h.state_mut(), dialog).expect_err("a refused OK");
        }
        h.run_steps(4);
        dismiss(&mut h);
        assert_eq!(direction(&h, "Name"), Some(SortDirection::Ascending), "click {click}");
    }
}

/// Without a variable, a value edited under names the command would refuse is not silently left out of the save: OK is
/// refused with the alert, nothing is saved and the dialog stays open.
#[test]
fn ok_without_variables_refuses_an_edited_value_under_stored_names_the_command_would_refuse() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let [first, second] = alike();
    let (mut h, dialog) = page_of(&[first.as_str(), second.as_str()]);
    let before = h.state().session.active().unwrap().doc.variables.data_sets.clone();
    let ctx = h.ctx.clone();
    let open = h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap();
    open.state.data_sets[0].values = vec![super::SetValue { variable: "show".into(), kind: "visibility".into(), value: super::Cell::Flag(false) }];
    open.set_json_field(&ctx, "defs", json!([])).unwrap();
    h.run_steps(2);
    for click in [true, false] {
        if click {
            ok(&h).click();
        } else {
            let error = crate::dialogs::testing::confirm(h.state_mut(), dialog).expect_err("a refused OK");
            assert!(error.contains("in use"), "the refusal is the automation's error: {error}");
        }
        h.run_steps(4);
        assert!(alert(&h).is_some(), "click {click}: an alert");
        assert!(h.state().framework.dialogs.get_by_id::<VariablesDialog>(dialog).is_some(), "click {click}: the dialog is open");
        assert_eq!(h.state().session.active().unwrap().doc.variables.data_sets, before, "click {click}: nothing was saved");
        assert_eq!(variables(&h), 1, "click {click}: the variable stays");
        dismiss(&mut h);
    }
}

/// An Apply that fails after its definition edit committed leaves the document's sets as the baseline of the next
/// check: names put back to the opening ones are then refused, not passed over for the command to drop.
#[test]
fn a_failed_apply_moves_the_baseline_of_the_unchanged_sets_check() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let [first, second] = alike();
    let (mut h, dialog) = page_of(&[first.as_str(), second.as_str()]);
    let open = h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap();
    open.state.data_sets[0].name = "First".into();
    open.state.data_sets[1].name = "Second".into();
    // No set has this place, so the Apply fails once the edit is saved.
    open.apply = Some(99);
    let ctx = h.ctx.clone();
    super::take(h.state_mut(), &ctx);
    assert_eq!(saved(&h), ["First", "Second"], "the edit was saved before the Apply failed: {}", h.state().ui.status);
    let open = h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap();
    open.state.data_sets[0].name = first;
    open.state.data_sets[1].name = second;
    open.set_json_field(&ctx, "defs", json!([])).unwrap();
    h.run_steps(2);
    let error = crate::dialogs::testing::confirm(h.state_mut(), dialog).expect_err("a refused OK");
    assert!(error.contains("in use"), "{error}");
    h.run_steps(4);
    assert!(alert(&h).is_some(), "an alert");
    assert!(h.state().framework.dialogs.get_by_id::<VariablesDialog>(dialog).is_some(), "the dialog is open");
    assert_eq!(saved(&h), ["First", "Second"], "nothing more was saved");
}

/// A document whose import repeated a name saves an edit that leaves its names alone: OK is not refused for a set nobody
/// touched, and the repeat stays as the document holds it.
#[test]
fn ok_is_not_held_back_by_a_name_an_import_repeated_when_the_names_were_not_edited() {
    let (mut h, dialog) = page_of(&["Same", "Same", "Other"]);
    let open = h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap();
    // Only the variables are edited: one more, bound to the same layer.
    let mut more = open.state.defs[0].clone();
    more.name = "more".into();
    open.state.defs.push(more);
    h.run_steps(2);
    ok(&h).click();
    h.run_steps(4);
    assert!(alert(&h).is_none(), "{:?}", alert(&h));
    assert!(h.state().framework.dialogs.get_by_id::<VariablesDialog>(dialog).is_none(), "the dialog closed");
    assert_eq!(variables(&h), 2, "the edit of the variables is saved");
    assert_eq!(saved(&h), ["Same", "Same", "Other"], "the names are as the document held them");
}

/// Renaming another set saves too; only a name the dialog added is refused: a third "Same", or a name given to no set.
#[test]
fn ok_refuses_only_the_names_the_dialog_added_beside_a_repeat_the_document_holds() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, dialog) = page_of(&["Same", "Same", "Other"]);
    let ctx = h.ctx.clone();
    for (names, says) in [(["Same", "Same", "Same"], "\u{201c}Same\u{201d} is already in use"), (["Same", "Same", ""], "cannot be empty")] {
        let sets = json!([{"name": names[0]}, {"name": names[1]}, {"name": names[2]}]);
        h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().set_json_field(&ctx, "dataSets", sets).unwrap();
        let error = crate::dialogs::testing::confirm(h.state_mut(), dialog).expect_err("a refused OK");
        assert!(error.contains(says), "{names:?}: {error}");
        h.run_steps(4);
        dismiss(&mut h);
        assert_eq!(saved(&h), ["Same", "Same", "Other"], "{names:?}: nothing was saved");
    }
    // The set that is not a repeat is renamed through the field; the repeat stays.
    h.state_mut()
        .framework
        .dialogs
        .get_mut::<VariablesDialog>()
        .unwrap()
        .set_json_field(&ctx, "dataSets", json!([{"name": "Same"}, {"name": "Same"}, {"name": "Other"}]))
        .unwrap();
    h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().unwrap().state.cur = 2;
    h.run_steps(4);
    rename(&mut h, "Renamed");
    assert!(alert(&h).is_none(), "{:?}", alert(&h));
    ok(&h).click();
    h.run_steps(4);
    assert!(alert(&h).is_none(), "{:?}", alert(&h));
    assert!(h.state().framework.dialogs.get_by_id::<VariablesDialog>(dialog).is_none(), "the dialog closed");
    assert_eq!(saved(&h), ["Same", "Same", "Renamed"]);
}
