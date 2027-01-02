//! #32025: Smart Sharpen's Preset menu, laid out as the reference application measures it: Default, a separator, the
//! saved presets and a separator after them (only if there are any), Load Preset…, Save Preset…, Delete Preset… (greyed
//! without saved presets), a separator and Custom. Delete Preset… chooses the preset in a small dialog and asks Yes or
//! No; after Yes the menu shows Default with the default values. The saved list outlives a restart. The cases this menu
//! shares with the render filters' run from `filter_dialog::filter_presets::testing`.

#![cfg(not(target_arch = "wasm32"))]

use std::sync::Arc;

use craft::host::ScriptedFiles;
use craft::ui::dialog::{DialogId, StandardPrompt};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::{Map, Value, json};

use super::testing::{self, Case, H, Open};
use super::{CUSTOM, DEFAULT, EXT, KEY, SMART_SHARPEN, USER, saved};
use crate::PhotocraftApp;

fn case() -> Case {
    Case {
        command: SMART_SHARPEN,
        other: "filter.render.flame",
        edits: [("amount", json!(300)), ("radius", json!(3)), ("reduceNoise", json!(40))],
        again: json!(150),
        too_large: ("amount", json!(600)),
    }
}

/// The dialog's values without the menu's own keys.
fn settings(h: &H, id: DialogId) -> Map<String, Value> {
    testing::fields(h, id).into_iter().filter(|(key, _)| !key.starts_with("__")).collect()
}

/// Every field's default, as the command's parameter text gives it (Amount is 100 today, 200 once #32026 lands).
fn defaults(h: &mut H) -> Map<String, Value> {
    let spec = photocraft_engine::commands::find(SMART_SHARPEN).unwrap();
    crate::dialogs::filter_dialog::params(h.state_mut(), SMART_SHARPEN, spec.params)
        .iter()
        .filter(|row| !row.key.starts_with("__"))
        .filter_map(|row| Some((row.key.clone(), serde_json::to_value(row.kind.default_value()?).unwrap())))
        .collect()
}

/// The value the closed menu shows.
fn shown(h: &H) -> String {
    h.get_by_role_and_label(Role::ComboBox, "Preset").accesskit_node().value().unwrap_or_default()
}

/// The open menu's entries, top to bottom, with the top of each.
fn entry_tops(h: &H) -> Vec<(String, f32)> {
    let mut options: Vec<_> = h.query_all_by_role(Role::ListBoxOption).map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect().top())).collect();
    options.sort_by(|a, b| a.1.total_cmp(&b.1));
    options
}

/// The message and buttons of the open question.
fn question_text(h: &H) -> (String, Vec<String>) {
    let id = testing::question(h).expect("a question is open");
    let host = h.state().framework.host();
    let prompt = h.state().framework.dialogs.get_by_id::<StandardPrompt>(id).expect("the prompt");
    (prompt.shown_message(host), prompt.shown_buttons(host).into_iter().map(|(_, label)| label).collect())
}

fn confirm(h: &mut H, id: DialogId) {
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
}

fn cancel(h: &mut H, id: DialogId) {
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
}

/// Saves the dialog's values with `edit` in the first field as the preset `name`.
fn save_with(o: &mut Open, edit: Value, name: &str) {
    testing::set(&mut o.h, o.id, case().edits[0].0, edit);
    testing::save_as(o, name);
    assert!(testing::question(&o.h).is_none() && testing::take_alert(&mut o.h).is_none(), "{name} saved");
}

/// Done when 1: the entries in the measured order; Delete Preset… is greyed while no preset is saved, and a saved
/// preset is listed between separators and selected.
#[test]
fn the_menu_has_the_measured_entries_and_delete_needs_a_saved_preset() {
    let mut o = testing::open(&case());
    let spec = photocraft_engine::commands::find(SMART_SHARPEN).unwrap();
    let rows = crate::dialogs::filter_dialog::params(o.h.state_mut(), SMART_SHARPEN, spec.params);
    assert_eq!(rows[0].key, KEY, "the menu is the first row, above Amount");
    assert_eq!(shown(&o.h), "Custom", "Custom when the dialog opens");
    testing::open_menu(&mut o.h);
    assert_eq!(testing::entry_labels(&o.h), ["Default", "Load Preset…", "Save Preset…", "Delete Preset…", "Custom"], "no copy of the current entry");
    assert!(o.h.get_by_role_and_label(Role::ListBoxOption, "Delete Preset…").accesskit_node().is_disabled(), "greyed without saved presets");
    testing::close_menu(&mut o.h);
    // A script that picks the greyed entry opens nothing.
    testing::set(&mut o.h, o.id, KEY, json!("delete"));
    assert!(testing::chooser(&o.h).is_none() && testing::question(&o.h).is_none());
    assert_eq!(testing::menu(&o.h, o.id), CUSTOM);
    // Default shows in the closed menu; the open one still has no copy of it.
    testing::set(&mut o.h, o.id, KEY, json!(DEFAULT));
    assert_eq!(shown(&o.h), "Default");
    testing::open_menu(&mut o.h);
    assert_eq!(testing::entry_labels(&o.h), ["Default", "Load Preset…", "Save Preset…", "Delete Preset…", "Custom"]);
    testing::close_menu(&mut o.h);

    save_with(&mut o, case().edits[0].1.clone(), "B");
    save_with(&mut o, case().again.clone(), "A");
    assert_eq!((testing::menu(&o.h, o.id), shown(&o.h)), (format!("{USER}A"), "A".to_owned()), "the saved preset is selected");
    testing::open_menu(&mut o.h);
    let tops = entry_tops(&o.h);
    let labels: Vec<&str> = tops.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(labels, ["Default", "A", "B", "Load Preset…", "Save Preset…", "Delete Preset…", "Custom"]);
    assert!(!o.h.get_by_role_and_label(Role::ListBoxOption, "Delete Preset…").accesskit_node().is_disabled(), "a saved preset can be deleted");
    // A separator stands after Default, after the presets and before Custom: those gaps are wider than between two
    // entries.
    let gap = |at: usize| tops[at + 1].1 - tops[at].1;
    let step = gap(1);
    for (at, between) in [(0, "Default and A"), (2, "B and Load Preset…"), (5, "Delete Preset… and Custom")] {
        assert!(gap(at) > step + 1.0, "a separator between {between}: {} > {step}", gap(at));
    }
    assert!((gap(3) - step).abs() < 0.5 && (gap(4) - step).abs() < 0.5, "no separator among the three actions");
}

/// Done when 4: Delete Preset… chooses one of the saved presets, then asks Yes or No naming it. No keeps it; Yes
/// removes only that preset, and the menu shows Default with the default values. Its file stays.
#[test]
fn delete_chooses_a_preset_asks_yes_no_and_removes_only_that_one() {
    let mut o = testing::open(&case());
    let defaults = defaults(&mut o.h);
    save_with(&mut o, case().edits[0].1.clone(), "A");
    save_with(&mut o, case().again.clone(), "B");
    let b = settings(&o.h, o.id);
    assert_eq!(testing::menu(&o.h, o.id), format!("{USER}B"));

    // Cancel in the chooser changes nothing.
    testing::set(&mut o.h, o.id, KEY, json!("delete"));
    let chooser = testing::chooser(&o.h).expect("Delete Preset… opens the chooser");
    assert!(testing::question(&o.h).is_none(), "nothing is asked before a preset is chosen");
    assert_eq!(testing::fields(&o.h, chooser).get("preset"), Some(&json!("A")), "the first saved preset is chosen");
    let options: Vec<String> = o.h.query_all_by_role(Role::ComboBox).filter_map(|n| n.accesskit_node().value()).collect();
    assert!(options.contains(&"A".to_owned()), "the chooser shows the chosen preset: {options:?}");
    cancel(&mut o.h, chooser);
    assert!(testing::chooser(&o.h).is_none());
    assert_eq!((testing::names(&o.h, &case()), testing::menu(&o.h, o.id)), (vec!["A".to_owned(), "B".to_owned()], format!("{USER}B")));

    // Choosing A, which is not the current preset, and No keeps both.
    testing::set(&mut o.h, o.id, KEY, json!("delete"));
    let chooser = testing::chooser(&o.h).unwrap();
    confirm(&mut o.h, chooser);
    assert!(testing::chooser(&o.h).is_none(), "the chooser closes");
    let (message, buttons) = question_text(&o.h);
    assert!(message.contains("“A”"), "the question names the preset: {message}");
    let mut sorted = buttons.clone();
    sorted.sort();
    assert_eq!(sorted, ["No", "Yes"], "Yes and No");
    testing::answer_question(&mut o.h, false);
    assert_eq!(testing::names(&o.h, &case()), ["A", "B"], "No keeps the preset");
    assert_eq!((testing::menu(&o.h, o.id), settings(&o.h, o.id)), (format!("{USER}B"), b.clone()), "and the fields");

    // Yes removes only A; the menu shows Default and the fields take the defaults.
    testing::set(&mut o.h, o.id, KEY, json!("delete"));
    let chooser = testing::chooser(&o.h).unwrap();
    testing::set(&mut o.h, chooser, "preset", json!("A"));
    confirm(&mut o.h, chooser);
    testing::answer_question(&mut o.h, true);
    assert_eq!(testing::names(&o.h, &case()), ["B"], "only the chosen preset left the list");
    assert_eq!((testing::menu(&o.h, o.id), shown(&o.h)), (DEFAULT.to_owned(), "Default".to_owned()));
    let now = settings(&o.h, o.id);
    for (key, default) in &defaults {
        assert!(testing::near(&now[key], default), "{key} is {}, its default is {default}", now[key]);
    }
    assert!(o.dir.path().join(format!("A.{EXT}")).exists(), "the file stays");
    // B still gives back its values.
    testing::set(&mut o.h, o.id, KEY, json!(format!("{USER}B")));
    testing::assert_same_settings(&settings(&o.h, o.id), &b, "the other preset keeps its values");

    // A preset that left the list while the chooser was open (another window deleted it) is deleted by nothing.
    testing::set(&mut o.h, o.id, KEY, json!("delete"));
    let chooser = testing::chooser(&o.h).unwrap();
    let held = saved(&o.h.ctx, SMART_SHARPEN);
    craft::ui::runtime::memory::set_saved_value(&o.h.ctx, super::list_key(SMART_SHARPEN).unwrap(), Vec::<super::Saved>::new());
    confirm(&mut o.h, chooser);
    assert!(testing::question(&o.h).is_none(), "no question about a preset that is gone");
    let message = testing::take_alert(&mut o.h).expect("a delete of a preset that is gone says so");
    assert!(message.contains("no longer") && message.contains("“B”"), "{message}");
    assert!(testing::names(&o.h, &case()).is_empty());
    craft::ui::runtime::memory::set_saved_value(&o.h.ctx, super::list_key(SMART_SHARPEN).unwrap(), held.clone());
    assert_eq!(testing::names(&o.h, &case()), ["B"]);

    // The same when the preset leaves the list while the question is open: Yes deletes nothing, says so, and the
    // fields keep their values instead of going back to Default.
    testing::set(&mut o.h, o.id, KEY, json!("delete"));
    let chooser = testing::chooser(&o.h).unwrap();
    confirm(&mut o.h, chooser);
    assert!(testing::question(&o.h).is_some(), "the chooser asks");
    let kept = settings(&o.h, o.id);
    craft::ui::runtime::memory::set_saved_value(&o.h.ctx, super::list_key(SMART_SHARPEN).unwrap(), Vec::<super::Saved>::new());
    testing::answer_question(&mut o.h, true);
    let message = testing::take_alert(&mut o.h).expect("a Yes for a preset that is gone says so");
    assert!(message.contains("no longer") && message.contains("“B”"), "{message}");
    assert_eq!(settings(&o.h, o.id), kept, "the fields keep their values");
    craft::ui::runtime::memory::set_saved_value(&o.h.ctx, super::list_key(SMART_SHARPEN).unwrap(), held);

    // A Yes that deletes is announced, as the menu and every field change away from the control: the next steps say so.
    testing::set(&mut o.h, o.id, KEY, json!("delete"));
    let chooser = testing::chooser(&o.h).unwrap();
    confirm(&mut o.h, chooser);
    let question = testing::question(&o.h).expect("the chooser asks");
    let ctx = o.h.ctx.clone();
    crate::dialogs::confirm(o.h.state_mut(), &ctx, question).unwrap();
    let mut said = Vec::new();
    for _ in 0..3 {
        o.h.run_steps(1);
        said.extend(craft::ui::runtime::frame::take_output(&o.h.ctx).announcements);
    }
    assert!(said.iter().any(|text| text.contains("“B”") && text.contains("Default")), "announced: {said:?}");
}

/// A list written elsewhere can hold two names that differ in case alone: Yes removes the chosen one only.
#[test]
fn delete_removes_only_the_chosen_name_when_another_differs_in_case() {
    let mut o = testing::open(&case());
    let both = vec![super::Saved { name: "Soft".into(), values: Map::new() }, super::Saved { name: "soft".into(), values: Map::new() }];
    craft::ui::runtime::memory::set_saved_value(&o.h.ctx, super::list_key(SMART_SHARPEN).unwrap(), both);
    assert_eq!(testing::names(&o.h, &case()).len(), 2, "both are listed");
    testing::set(&mut o.h, o.id, KEY, json!("delete"));
    let chooser = testing::chooser(&o.h).expect("the chooser opens");
    testing::set(&mut o.h, chooser, "preset", json!("Soft"));
    confirm(&mut o.h, chooser);
    testing::answer_question(&mut o.h, true);
    assert_eq!(testing::names(&o.h, &case()), ["soft"], "only the chosen name left");
}

/// A New Filter Layer dialog of Smart Sharpen has its rows but opens under an id of its own, where the menu's picks
/// would never be applied: it has no Preset row.
#[test]
fn the_filter_layer_dialog_has_no_preset_menu() {
    let mut o = testing::open(&case());
    cancel(&mut o.h, o.id);
    let id = crate::dialogs::filter_dialog::open(o.h.state_mut(), "layer.newFilterLayer.sharpen.smartSharpen").expect("the layer's dialog opens");
    o.h.run_steps(3);
    let rows = testing::fields(&o.h, id);
    assert!(rows.contains_key(case().edits[0].0), "it has Smart Sharpen's rows: {rows:?}");
    assert!(!rows.contains_key(KEY), "and no Preset menu: {rows:?}");
}

/// Done when 6: the menu and the chooser work by keyboard, and both have accessible names.
#[test]
fn the_menu_and_the_chooser_work_by_keyboard() {
    let mut o = testing::open(&case());
    save_with(&mut o, case().edits[0].1.clone(), "A");
    let a = settings(&o.h, o.id);
    testing::set(&mut o.h, o.id, case().edits[0].0, case().again.clone());
    assert_eq!(testing::menu(&o.h, o.id), CUSTOM);
    let edited = settings(&o.h, o.id);
    testing::focus_menu(&mut o.h);
    // The closed menu's entries are actions: an arrow over it runs none.
    for key in [Key::ArrowDown, Key::ArrowUp, Key::End, Key::Home] {
        o.h.key_press(key);
        o.h.run_steps(2);
    }
    assert_eq!((testing::menu(&o.h, o.id), settings(&o.h, o.id)), (CUSTOM.to_owned(), edited.clone()));
    // Space opens the list on the current entry, Custom, the last one; four steps up (Delete Preset…, Save Preset…,
    // Load Preset…) is the preset A.
    o.h.key_press(Key::Space);
    o.h.run_steps(4);
    assert!(o.h.query_all_by_role(Role::ListBoxOption).next().is_some(), "Space opens the menu");
    for _ in 0..4 {
        o.h.key_press(Key::ArrowUp);
        o.h.run_steps(2);
    }
    assert_eq!(settings(&o.h, o.id), edited, "stepping is no pick");
    o.h.key_press(Key::Enter);
    o.h.run_steps(4);
    assert_eq!(testing::menu(&o.h, o.id), format!("{USER}A"), "Enter picks the preset");
    testing::assert_same_settings(&settings(&o.h, o.id), &a, "and its values are back");
    assert!(o.h.state().framework.dialogs.get_by_id::<HostedParamDialog>(o.id).is_some(), "Enter in the menu does not confirm the dialog");

    // From A, three steps down are Load, Save and Delete Preset…: Enter opens the chooser.
    testing::focus_menu(&mut o.h);
    o.h.key_press(Key::Space);
    o.h.run_steps(4);
    for _ in 0..3 {
        o.h.key_press(Key::ArrowDown);
        o.h.run_steps(2);
    }
    o.h.key_press(Key::Enter);
    o.h.run_steps(4);
    assert!(testing::chooser(&o.h).is_some(), "Enter on Delete Preset… opens the chooser");
    let title = o.h.query_all_by_role(Role::Dialog).filter_map(|n| n.accesskit_node().label()).find(|label| label == "Delete Preset");
    assert!(title.is_some(), "the chooser is a dialog named Delete Preset");
    assert!(
        o.h.query_all_by_role(Role::ComboBox).filter(|n| n.accesskit_node().label().as_deref() == Some("Preset")).count() >= 2,
        "its choice is named Preset"
    );
    // Enter answers the chooser with Delete, and the question with Yes.
    o.h.key_press(Key::Enter);
    o.h.run_steps(4);
    assert!(testing::chooser(&o.h).is_none() && testing::question(&o.h).is_some(), "Enter in the chooser is Delete");
    assert_eq!(question_text(&o.h).1.first().map(String::as_str), Some("Yes"), "{:?}", question_text(&o.h));
    o.h.key_press(Key::Enter);
    o.h.run_steps(4);
    assert!(testing::question(&o.h).is_none(), "Enter answers the question");
    assert!(testing::names(&o.h, &case()).is_empty());
    assert_eq!(testing::menu(&o.h, o.id), DEFAULT);
}

/// The whole app, as a restart starts it: `prefs` are the preferences the last run left.
fn app(prefs: Option<photocraft_engine::prefs::Preferences>, files: Arc<ScriptedFiles>) -> H {
    let prefs = std::cell::Cell::new(prefs);
    let files = std::cell::Cell::new(Some(files));
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let services = crate::Services {
            files: files.take().map(|files| files as Arc<dyn craft::host::Files>),
            write: Some(Box::new(|path, bytes| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
            ..Default::default()
        };
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services);
        if let Some(prefs) = prefs.take() {
            app.session.edit_prefs(|p| *p = prefs);
            app.framework.move_memories(&mut app.session);
        }
        app.run("file.new", json!({"width": 96, "height": 96})).unwrap();
        app
    });
    h.run_steps(8);
    h
}

/// Done when 3: a saved preset is still listed after a restart, and picking it restores every value.
#[test]
fn a_saved_preset_is_still_listed_after_a_restart() {
    let files = Arc::new(ScriptedFiles::held());
    let mut h = app(None, files.clone());
    let id = crate::dialogs::filter_dialog::open(h.state_mut(), SMART_SHARPEN).unwrap();
    h.run_steps(4);
    let mut o = Open { h, files, id, dir: tempfile::tempdir().unwrap() };
    for (key, value) in case().edits {
        testing::set(&mut o.h, o.id, key, value);
    }
    let kept = settings(&o.h, o.id);
    testing::save_as(&mut o, "Crisp");
    assert_eq!(testing::names(&o.h, &case()), ["Crisp"]);
    cancel(&mut o.h, o.id);
    o.h.run_steps(8);
    let prefs = o.h.state().session.prefs().clone();
    drop(o);

    let mut h = app(Some(prefs), Arc::new(ScriptedFiles::held()));
    assert_eq!(saved(&h.ctx, SMART_SHARPEN).into_iter().map(|preset| preset.name).collect::<Vec<_>>(), ["Crisp"], "listed after the restart");
    let id = crate::dialogs::filter_dialog::open(h.state_mut(), SMART_SHARPEN).unwrap();
    h.run_steps(4);
    testing::open_menu(&mut h);
    assert!(testing::entry_labels(&h).contains(&"Crisp".to_owned()), "{:?}", testing::entry_labels(&h));
    testing::close_menu(&mut h);
    testing::set(&mut h, id, KEY, json!(format!("{USER}Crisp")));
    testing::assert_same_settings(&settings(&h, id), &kept, "the preset restores every value");
}

#[test]
fn default_restores_every_field_and_an_edit_shows_custom() {
    testing::default_restores_every_field_and_an_edit_shows_custom(&case());
}

#[test]
fn a_saved_preset_is_listed_and_gives_back_its_values() {
    testing::a_saved_preset_is_listed_and_gives_back_its_values(&case());
}

#[test]
fn saving_under_a_taken_name_asks_before_replacing() {
    testing::saving_under_a_taken_name_asks_before_replacing(&case());
}

#[test]
fn a_damaged_or_foreign_file_says_why_and_changes_nothing() {
    testing::a_damaged_or_foreign_file_says_why_and_changes_nothing(&case());
}

#[test]
fn a_preset_with_unknown_or_missing_keys_does_not_panic() {
    testing::a_preset_with_unknown_or_missing_keys_does_not_panic(&case());
}

#[test]
fn an_answer_for_a_closed_dialog_changes_nothing() {
    testing::an_answer_for_a_closed_dialog_changes_nothing(&case());
}

#[test]
fn a_file_naming_some_rows_is_listed_whole() {
    testing::a_file_naming_some_rows_is_listed_whole(&case());
}

#[test]
fn a_delete_frees_a_place_in_a_full_list() {
    testing::a_delete_frees_a_place_in_a_full_list(&case());
}
