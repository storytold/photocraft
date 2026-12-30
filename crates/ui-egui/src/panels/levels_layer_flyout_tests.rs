//! #25709: the Properties panel menu of a Levels adjustment layer lists Auto-Select Parameter, Save / Load Levels
//! Preset, Delete Current Preset, Auto Options, Show Clipping for Black/White Points and Reset Levels, in that order
//! and those groups. Reset Levels is one undoable state, Auto Options opens the dialog and OK applies the chosen
//! algorithm, Save and Load write and read a preset file, and a damaged file is refused with a message.

use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_doc::adjust::LevelsChannel;
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::{Value, json};

use super::{LEVELS_AUTO_OPTIONS, LEVELS_AUTO_SELECT, LEVELS_DELETE_PRESET, LEVELS_LOAD_PRESET, LEVELS_RESET, LEVELS_SAVE_PRESET, LEVELS_SHOW_CLIPPING};
use crate::PhotocraftApp;
use crate::panels::registry;

/// A 64 x 16 RGB document whose left half is (0, 64, 0) and right half (255, 191, 255), under a Levels layer: red and
/// blue span the whole range, green only the middle of it. With `files`, a scripted file service and a real writer.
fn app_with(files: Option<Arc<ScriptedFiles>>) -> (Box<PhotocraftApp>, LayerId) {
    let services = crate::Services {
        files: files.map(|files| files as _),
        write: Some(Box::new(|path: &str, bytes: &[u8]| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 64, "height": 16})).unwrap();
    let background = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("paint", |doc, _| {
            let surface = doc.layer_mut(background).unwrap().surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::new(0, 0, 32, 16), &[0.0, 64.0 / 255.0, 0.0, 1.0]);
            surface.fill_rect(photocraft_geom::Rect::new(32, 0, 64, 16), &[1.0, 191.0 / 255.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    let levels = app.session.active().unwrap().active_layer.unwrap();
    // The layer's settings are what Properties shows, not its mask.
    app.ui.mask_target = false;
    (app, levels)
}

fn app() -> (Box<PhotocraftApp>, LayerId) {
    app_with(None)
}

/// The Levels layer's composite channel and its red, green and blue channels.
fn channels(app: &PhotocraftApp, layer: LayerId) -> (LevelsChannel, [LevelsChannel; 3]) {
    match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
        LayerContent::Adjustment(Adjustment::Levels { master, per_channel, .. }) => (master.clone(), per_channel.clone()),
        _ => panic!("a Levels layer"),
    }
}

fn fire(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    assert!(registry::run_fired(app, &ctx, &CommandRef::new(id)), "{id} belongs to the Properties panel");
}

fn state(app: &PhotocraftApp, id: &str) -> CommandState {
    let panel = registry::entry("properties").unwrap();
    let states = (panel.states)(app, panel.id);
    states.iter().find(|(command, _)| command.id == id).map(|(_, state)| state.clone()).expect("the row has a state")
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

/// Makes `id` the active document.
fn activate(app: &mut PhotocraftApp, id: photocraft_doc::DocId) {
    app.refocus(id).unwrap();
}

#[test]
fn a_levels_layer_lists_its_entries_in_order_with_the_greying_rules() {
    let (mut app, levels) = app();
    let panel = registry::entry("properties").unwrap();
    let rows: Vec<Option<String>> = (panel.rows)(&app)
        .iter()
        .map(|row| match row {
            PanelRow::Command(command) => Some(command.id.to_string()),
            PanelRow::Separator => None,
            _ => panic!("unexpected Properties row"),
        })
        .collect();
    let expected = [
        Some(LEVELS_AUTO_SELECT),
        None,
        Some(LEVELS_SAVE_PRESET),
        Some(LEVELS_LOAD_PRESET),
        Some(LEVELS_DELETE_PRESET),
        None,
        Some(LEVELS_AUTO_OPTIONS),
        Some(LEVELS_SHOW_CLIPPING),
        None,
        Some(LEVELS_RESET),
    ];
    assert_eq!(rows, expected.map(|row| row.map(str::to_owned)));

    // Each row's state carries its translated title (the name the menu renderer exposes); the two check items say
    // they are unchecked.
    let label = |id: &str, enabled: bool| CommandState::new().enabled(enabled).title(crate::i18n::t(id).to_string());
    assert_eq!(state(&app, LEVELS_SAVE_PRESET), label("Save Levels Preset…", true));
    assert_eq!(state(&app, LEVELS_LOAD_PRESET), label("Load Levels Preset…", true));
    assert_eq!(state(&app, LEVELS_AUTO_OPTIONS), label("Auto Options…", true));
    assert_eq!(state(&app, LEVELS_DELETE_PRESET), label("Delete Current Preset", false), "no user preset is current: greyed");
    assert_eq!(state(&app, LEVELS_AUTO_SELECT), label("Auto-Select Parameter", false).checked(false), "not available yet: greyed, unchecked");
    assert_eq!(state(&app, LEVELS_SHOW_CLIPPING), label("Show Clipping for Black/White Points", false).checked(false));

    // Reset Levels is greyed at the defaults and lights up with any change.
    assert_eq!(state(&app, LEVELS_RESET), label("Reset Levels", false));
    app.run("layer.setAdjustment", json!({"layer": levels.0, "green": {"outWhite": 200}})).unwrap();
    assert_eq!(state(&app, LEVELS_RESET), label("Reset Levels", true), "a changed channel output is not the default");

    // A greyed row that is fired anyway changes nothing and reports nothing.
    let before = history(&app);
    for id in [LEVELS_AUTO_SELECT, LEVELS_DELETE_PRESET, LEVELS_SHOW_CLIPPING] {
        fire(&mut app, id);
    }
    assert_eq!(history(&app), before);
    assert!(app.ui.status.is_empty(), "{}", app.ui.status);

    // Another layer keeps the ordinary dock menu.
    let background = app.session.active().unwrap().doc.layers.first().unwrap().id;
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    assert!((panel.rows)(&app).is_empty());
    let states = (panel.states)(&app, panel.id);
    assert!(states.iter().all(|(command, _)| !command.id.starts_with("propertiesPanel:levels:")), "the Levels rows have no state without a Levels layer");
}

/// The Levels rows belong to the layer's settings: with its mask targeted the panel keeps its mask menu. Auto Options
/// needs an RGB image to measure, so it is greyed in a Lab document while the other rows stay.
#[test]
fn the_levels_rows_follow_the_settings_view_and_auto_options_the_rgb_mode() {
    let (mut app, levels) = app();
    let panel = registry::entry("properties").unwrap();
    let label = |id: &str, enabled: bool| CommandState::new().enabled(enabled).title(crate::i18n::t(id).to_string());
    let lists_levels = |app: &PhotocraftApp| (panel.rows)(app).iter().any(|row| matches!(row, PanelRow::Command(command) if command.id == LEVELS_RESET));
    assert!(lists_levels(&app));
    assert!(app.session.active().unwrap().doc.layer(levels).unwrap().mask.is_some(), "a new adjustment layer has a mask");
    // The mask thumbnail chosen: the mask is the target and Properties no longer shows the layer's settings.
    app.ui.mask_target = true;
    app.ui.properties_layer = None;
    assert!(!lists_levels(&app), "with the mask targeted the Levels rows are not listed");
    app.ui.mask_target = false;
    assert_eq!(state(&app, LEVELS_AUTO_OPTIONS), label("Auto Options…", true), "RGB: Auto Options is available");

    // A Levels layer of an RGB document can hold ink (CMYK) channels: Auto measures red, green and blue, so it is
    // greyed and refused for such a layer, which keeps its settings.
    app.run("layer.setAdjustment", json!({"layer": levels.0, "cyan": {"gamma": 1.5}})).unwrap();
    assert_eq!(state(&app, LEVELS_AUTO_OPTIONS), label("Auto Options…", false), "CMYK channels in an RGB document: Auto Options is greyed");
    let (before, steps) = (channels(&app, levels), history(&app));
    assert!(app.run("levels.auto", json!({"layer": levels.0})).is_err(), "Auto is refused for a layer with ink channels");
    assert_eq!((channels(&app, levels), history(&app)), (before, steps), "the refused Auto changes nothing");
    app.run("layer.setAdjustment", json!({"layer": levels.0, "red": {"gamma": 1.5}})).unwrap();
    assert_eq!(state(&app, LEVELS_AUTO_OPTIONS), label("Auto Options…", true), "RGB channels again: Auto Options is available");

    let mut lab = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    lab.run("file.new", json!({"width": 16, "height": 16, "mode": "lab"})).unwrap();
    lab.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    lab.ui.mask_target = false;
    assert!(lists_levels(&lab), "a Lab Levels layer lists the rows too");
    assert_eq!(state(&lab, LEVELS_AUTO_OPTIONS), label("Auto Options…", false), "Lab: Auto Options is greyed");
    assert_eq!(state(&lab, LEVELS_SAVE_PRESET), label("Save Levels Preset…", true), "Lab: presets still save");
    assert_eq!(state(&lab, LEVELS_LOAD_PRESET), label("Load Levels Preset…", true), "Lab: presets still load");
}

#[test]
fn reset_levels_returns_every_channel_to_the_defaults_as_one_undoable_state() {
    let (mut app, levels) = app();
    app.run("layer.setAdjustment", json!({"layer": levels.0, "inBlack": 20, "gamma": 1.5, "red": {"inWhite": 200, "outBlack": 30}})).unwrap();
    let edited = channels(&app, levels);
    let before = history(&app);

    fire(&mut app, LEVELS_RESET);
    let (master, per_channel) = channels(&app, levels);
    for channel in std::iter::once(&master).chain(&per_channel) {
        assert_eq!(*channel, LevelsChannel::default(), "input 0 / 1.00 / 255 and output 0 / 255");
    }
    let after = history(&app);
    assert_eq!(after.len(), before.len() + 1, "one history state: {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Reset Levels"));

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(channels(&app, levels), edited, "one Undo brings the edited values back");
}

#[test]
fn reset_levels_restores_lab_defaults_after_editing_rgb_channels() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "mode": "lab"})).unwrap();
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    let levels = app.session.active().unwrap().active_layer.unwrap();
    let adjustment = |app: &PhotocraftApp| app.session.active().unwrap().doc.layer(levels).unwrap().content.clone();
    let defaults = adjustment(&app);
    app.run("layer.setAdjustment", json!({"layer": levels.0, "gamma": 2, "red": {"gamma": 1.5}})).unwrap();
    let edited = adjustment(&app);
    assert!(
        matches!(&edited, LayerContent::Adjustment(Adjustment::Levels { master, space: photocraft_doc::adjust::ToneSpace::Rgb, .. }) if master.gamma == 2.0)
    );
    assert!(state(&app, LEVELS_RESET).is_enabled());

    let before = history(&app);
    fire(&mut app, LEVELS_RESET);
    assert_eq!(adjustment(&app), defaults);
    assert!(!state(&app, LEVELS_RESET).is_enabled());
    let after = history(&app);
    assert_eq!(after.len(), before.len() + 1);
    assert_eq!(after.last().map(String::as_str), Some("Reset Levels"));
    fire(&mut app, LEVELS_RESET);
    assert_eq!(history(&app), after, "resetting again adds no history state");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(adjustment(&app), edited);
    assert!(state(&app, LEVELS_RESET).is_enabled());
}

#[test]
fn auto_options_opens_the_dialog_and_ok_applies_the_chosen_algorithm() {
    let (mut app, levels) = app();
    fire(&mut app, LEVELS_AUTO_OPTIONS);
    let dialog = crate::new_layer_ui::testing::top(&app);
    crate::dialogs::testing::show(&mut app);
    assert_eq!(crate::new_layer_ui::testing::fields(&app, dialog).text("algorithm"), Some("monochromatic"), "opens on the algorithm the Auto button uses");
    crate::new_layer_ui::testing::set(&mut app, dialog, "algorithm", json!("perChannel")).unwrap();
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();

    // Red and blue already span the whole range; green lies between 64 and 191 and is stretched from there.
    let (master, [red, green, blue]) = channels(&app, levels);
    for whole in [&master, &red, &blue] {
        assert_eq!(*whole, LevelsChannel::default(), "input 0 / 1.00 / 255");
    }
    assert!(green.in_black > 0.2 && green.in_black < 0.3, "green's black input sits at its darkest level: {}", green.in_black);
    assert!(green.in_white > 0.7 && green.in_white < 0.8, "green's white input sits at its lightest level: {}", green.in_white);
    assert_eq!(history(&app).last().map(String::as_str), Some("Modify Levels Layer"));

    // The other algorithm reads the three channels together: they span the whole range, so nothing is clipped.
    app.run("levels.auto", json!({"layer": levels.0, "algorithm": "monochromatic"})).unwrap();
    let (master, per_channel) = channels(&app, levels);
    for channel in std::iter::once(&master).chain(&per_channel) {
        assert_eq!(*channel, LevelsChannel::default());
    }
    assert!(app.run("levels.auto", json!({"layer": levels.0, "algorithm": "brightnessContrast"})).is_err(), "an algorithm we lack is refused");
}

#[test]
fn save_and_load_levels_preset_write_and_read_a_file_and_refuse_a_damaged_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Punchy.plvl");
    let files = Arc::new(ScriptedFiles::held());
    let (mut app, levels) = app_with(Some(files.clone()));
    app.run("layer.setAdjustment", json!({"layer": levels.0, "inBlack": 20, "gamma": 1.5, "red": {"inWhite": 200, "outBlack": 30}})).unwrap();
    let saved = channels(&app, levels);

    fire(&mut app, LEVELS_SAVE_PRESET);
    files.answer(Picked::Paths(vec![path.clone()])).unwrap();
    app.poll_file_dialog();
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let bytes = std::fs::read(&path).expect("Save wrote the preset file");
    assert!(!bytes.is_empty());
    assert_eq!(channels(&app, levels), saved, "saving leaves the layer alone");

    // Loading into a reset layer brings every saved channel back, as one state.
    fire(&mut app, LEVELS_RESET);
    let before = history(&app);
    fire(&mut app, LEVELS_LOAD_PRESET);
    files.answer(Picked::Contents(vec![(path.to_string_lossy().to_string(), bytes.clone())])).unwrap();
    app.poll_file_dialog();
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(channels(&app, levels), saved);
    assert_eq!(history(&app).len(), before.len() + 1);

    // Damaged files: cut short, not a preset at all, empty, one whose settings the Levels command refuses, ones
    // whose channels belong to another colour mode than the `space` they declare, and ones that name no setting.
    let mut nonsense: Value = serde_json::from_slice(&bytes).unwrap();
    nonsense["levels"]["gamma"] = json!("wide");
    let with_levels = |levels: Value| serde_json::to_vec(&json!({"photoCraftLevelsPreset": 1, "space": "rgb", "levels": levels})).unwrap();
    let damaged: [(&str, Vec<u8>); 10] = [
        ("Cut.plvl", bytes[..bytes.len() / 2].to_vec()),
        ("Noise.plvl", vec![0xff, 0x00, 0x7b, 0x9c]),
        ("Empty.plvl", Vec::new()),
        ("Nonsense.plvl", serde_json::to_vec(&nonsense).unwrap()),
        ("Inks.plvl", with_levels(json!({"cyan": {"gamma": 2}}))),
        ("Lightness.plvl", with_levels(json!({"lightness": {"gamma": 2}}))),
        ("Misspelled.plvl", with_levels(json!({"inBlakc": 12}))),
        ("Nothing.plvl", with_levels(json!({}))),
        ("EmptyChannel.plvl", with_levels(json!({"inBlack": 12, "red": {}}))),
        ("EmptyGray.plvl", with_levels(json!({"gamma": 1.2, "gray": {"inBlakc": 12}}))),
    ];
    for (name, bytes) in damaged {
        app.run("layer.setAdjustment", json!({"layer": levels.0, "gamma": 1.5})).unwrap();
        let before = (channels(&app, levels), history(&app));
        fire(&mut app, LEVELS_LOAD_PRESET);
        files.answer(Picked::Contents(vec![(name.into(), bytes)])).unwrap();
        app.poll_file_dialog();
        assert!(app.ui.status_error && !app.ui.status.is_empty(), "{name}: the refusal is shown");
        assert_eq!((channels(&app, levels), history(&app)), before, "{name}: the layer keeps its settings");
        app.ui.status_error = false;
    }
}

/// A preset that names only some settings is still a preset: the rest are the defaults.
#[test]
fn a_preset_that_names_one_setting_loads_with_the_rest_at_their_defaults() {
    let (mut app, levels) = app();
    app.run("layer.setAdjustment", json!({"layer": levels.0, "inBlack": 20, "red": {"outBlack": 30}})).unwrap();
    let file = serde_json::to_vec(&json!({"photoCraftLevelsPreset": 1, "space": "rgb", "levels": {"green": {"gamma": 2}}})).unwrap();
    app.run("levels.presets.load", json!({"layer": levels.0, "data": photocraft_engine::paint::tile::b64_encode(&file)})).unwrap();
    let (master, [red, green, blue]) = channels(&app, levels);
    for untouched in [&master, &red, &blue] {
        assert_eq!(*untouched, LevelsChannel::default(), "nothing of the layer's earlier settings is left");
    }
    assert_eq!(green.gamma, 2.0, "the named setting is read");
}

/// A hand-written preset without a name, handed over as bytes (the browser's way), is reported under the file's name
/// instead of a blank.
#[test]
fn a_nameless_preset_is_reported_under_its_file_name() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut app, levels) = app_with(Some(files.clone()));
    let file = serde_json::to_vec(&json!({"photoCraftLevelsPreset": 1, "space": "rgb", "levels": {"gamma": 1.25}})).unwrap();
    fire(&mut app, LEVELS_LOAD_PRESET);
    files.answer(Picked::Contents(vec![("Plain.plvl".into(), file)])).unwrap();
    app.poll_file_dialog();
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(app.ui.status.contains("Plain"), "the status names the preset: {}", app.ui.status);
    assert!(!app.ui.status.contains("preset  from"), "no blank name: {}", app.ui.status);
    assert!(channels(&app, levels).0.gamma > 1.2, "the preset is loaded");
}

/// The dialog belongs to the Levels layer whose menu opened it: OK corrects that layer even when another Levels layer
/// became active meanwhile (the control channel can select one under the dialog).
#[test]
fn auto_options_corrects_the_layer_its_menu_was_opened_on() {
    let (mut app, first) = app();
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    let second = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.select", json!({"layer": first.0})).unwrap();
    app.ui.mask_target = false;

    fire(&mut app, LEVELS_AUTO_OPTIONS);
    let dialog = crate::new_layer_ui::testing::top(&app);
    crate::dialogs::testing::show(&mut app);
    app.run("layer.select", json!({"layer": second.0})).unwrap();
    crate::new_layer_ui::testing::set(&mut app, dialog, "algorithm", json!("perChannel")).unwrap();
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();

    let (_, [_, green, _]) = channels(&app, first);
    assert!(green.in_black > 0.0 && green.in_white < 1.0, "the layer the menu was opened on is corrected: {green:?}");
    let (master, per_channel) = channels(&app, second);
    for channel in std::iter::once(&master).chain(&per_channel) {
        assert_eq!(*channel, LevelsChannel::default(), "the layer that became active is left alone");
    }
}

/// OK under another active document is refused and corrects nothing; back on the document the menu was opened on,
/// the same dialog corrects its layer.
#[test]
fn auto_options_refuses_ok_while_another_document_is_active() {
    let (mut app, levels) = app();
    let asked = app.session.active().unwrap().doc.id;
    fire(&mut app, LEVELS_AUTO_OPTIONS);
    let dialog = crate::new_layer_ui::testing::top(&app);
    crate::dialogs::testing::show(&mut app);
    crate::new_layer_ui::testing::set(&mut app, dialog, "algorithm", json!("perChannel")).unwrap();
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let other = app.session.active().unwrap().doc.id;
    let other_history = history(&app);

    assert!(crate::dialogs::testing::confirm(&mut app, dialog).is_err(), "OK under another document is refused");
    assert_eq!(history(&app), other_history, "the other document is not changed");
    activate(&mut app, asked);
    let (master, per_channel) = channels(&app, levels);
    for channel in std::iter::once(&master).chain(&per_channel) {
        assert_eq!(*channel, LevelsChannel::default(), "the Levels layer is not corrected by the refused OK");
    }

    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    let (_, [_, green, _]) = channels(&app, levels);
    assert!(green.in_black > 0.0 && green.in_white < 1.0, "back on its document, OK corrects the layer: {green:?}");
    assert_ne!(other, asked);
}

/// A picker answered after another document became active still saves from and loads into the layer it was opened for.
#[test]
fn a_preset_picker_answered_under_another_document_serves_the_document_that_asked() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Late.plvl");
    let files = Arc::new(ScriptedFiles::held());
    let (mut app, levels) = app_with(Some(files.clone()));
    let asked = app.session.active().unwrap().doc.id;
    app.run("layer.setAdjustment", json!({"layer": levels.0, "inBlack": 20, "gamma": 1.5})).unwrap();
    let saved = channels(&app, levels);

    fire(&mut app, LEVELS_SAVE_PRESET);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let other = app.session.active().unwrap().doc.id;
    assert_ne!(other, asked);
    files.answer(Picked::Paths(vec![path.clone()])).unwrap();
    app.poll_file_dialog();
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let bytes = std::fs::read(&path).expect("Save wrote the preset of the document that asked");

    activate(&mut app, asked);
    fire(&mut app, LEVELS_RESET);
    fire(&mut app, LEVELS_LOAD_PRESET);
    activate(&mut app, other);
    files.answer(Picked::Contents(vec![("Late.plvl".into(), bytes)])).unwrap();
    app.poll_file_dialog();
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(app.session.active().unwrap().doc.id, other, "the active document stays the active one");
    activate(&mut app, asked);
    assert_eq!(channels(&app, levels), saved, "the preset is loaded into the layer the menu was opened on");
}
