use craft::ui::dialog::DialogId;
use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::vec2;
use egui_kittest::Harness;
use serde_json::json;

use super::*;
use crate::new_layer_ui::testing::{fields, set};

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default())
    });
    h.state_mut().run("file.new", json!({"width": 400, "height": 300})).unwrap();
    h.state_mut().ui.tool = crate::state::Tool::Brush;
    h.run_steps(4);
    h
}

/// The open New Brush Preset dialog, if there is one (and never two).
fn dialog(app: &PhotocraftApp) -> Option<DialogId> {
    let open: Vec<DialogId> = app
        .framework
        .dialogs
        .stack()
        .ids()
        .filter(|id| app.framework.dialogs.get_by_id::<HostedParamDialog>(*id).is_some_and(|d| d.key().is_some_and(owns)))
        .collect();
    assert!(open.len() <= 1, "one dialog at a time: {open:?}");
    open.first().copied()
}

/// The dialog suggests the current brush's tip and the next free number (#19843), never
/// a name in use; OK saves under the typed name with the boxes as set, and the next one is named
/// after the brush just saved.
#[test]
fn ok_saves_under_the_name_with_the_boxes_as_set() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    h.state_mut().run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    let id = open(h.state_mut(), None);
    h.run_steps(3);
    assert_eq!(fields(h.state(), id).text("name"), Some("Chalk 1"));
    let f = fields(h.state(), id);
    assert_eq!((f.bool("captureSize"), f.bool("toolSettings"), f.bool("color")), (Some(false), Some(true), Some(false)));
    // Include Color waits for Include Tool Settings.
    set(h.state_mut(), id, "toolSettings", json!(false)).unwrap();
    assert!(set(h.state_mut(), id, "color", json!(true)).is_err(), "Include Color is hidden");
    set(h.state_mut(), id, "toolSettings", json!(true)).unwrap();
    set(h.state_mut(), id, "color", json!(true)).unwrap();
    set(h.state_mut(), id, "captureSize", json!(true)).unwrap();
    h.run_steps(2);
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    assert!(dialog(h.state()).is_none());
    let p = h.state().session.tools.presets.iter().find(|p| p.name == "Chalk 1").expect("saved");
    assert_eq!(p.captures, photocraft_paint::PresetCaptures { size: true, tool_settings: true, color: true, pattern: None, eraser_mode: None });
    assert!(h.state().session.tools.presets.iter().any(|p| p.name == "Chalk"), "the preset it came from is still there");
    assert_eq!(h.state().session.tools.current_preset.as_deref(), Some("Chalk 1"));

    // Again: still the Chalk tip, with the next free number (#20457); and a name in use adds a second preset (#28233).
    let id = open(h.state_mut(), None);
    h.run_steps(3);
    assert_eq!(fields(h.state(), id).text("name"), Some("Chalk 2"), "the tip of the current brush, Chalk 1, and the next number");
    set(h.state_mut(), id, "name", json!("chalk")).unwrap();
    h.run_steps(2);
    let before = h.state().session.tools.presets.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    let tools = &h.state().session.tools;
    let mut presets = tools.presets.to_vec();
    let at = tools.current_preset_index().expect("the added one is selected");
    assert_eq!(presets.remove(at).name, "chalk");
    assert_eq!(presets[at - 1].name, "Chalk 1", "it follows the preset it was made from");
    assert_eq!(presets.as_slice(), before.as_slice(), "the Chalk that was there is unchanged");
}

#[test]
fn a_long_tip_name_leaves_room_for_the_unique_number() {
    let mut h = harness();
    h.ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
    let ctx = h.ctx.clone();
    // 240 units, cut differently for the two suffixes below: " 1" keeps 118 emoji, " 10" keeps 117.
    let long = format!("AB{}", "😀".repeat(119));
    h.state_mut().run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    h.state_mut().run("tools.setBrush", json!({"brush": {"tipName": long, "size": 40}})).unwrap();
    let id = open(h.state_mut(), None);
    h.run_steps(3);
    let suggested = fields(h.state(), id).text("name").unwrap().to_owned();
    assert!(suggested.encode_utf16().count() <= 240, "the suggestion fits: {} units", suggested.encode_utf16().count());
    assert!(suggested.ends_with(" 1"));
    assert!(set(h.state_mut(), id, "name", json!("A".repeat(241))).is_err(), "dialog automation must honor the name field's cap");
    assert_eq!(fields(h.state(), id).text("name"), Some(suggested.as_str()));
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.tools.current_preset.as_deref(), Some(suggested.as_str()));

    // Reserve the one-digit suggestions so the counter has to grow a digit.
    let prefix = suggested.strip_suffix(" 1").unwrap();
    for n in 2..=9 {
        h.state_mut().run("brush.presets.save", json!({"name": format!("{prefix} {n}")})).unwrap();
    }
    let id = open(h.state_mut(), None);
    h.run_steps(3);
    let suggested = fields(h.state(), id).text("name").unwrap().to_owned();
    assert!(suggested.ends_with(" 10"), "the next free suffix is retained");
    assert!(suggested.encode_utf16().count() <= 240);
    let next_prefix = suggested.strip_suffix(" 10").unwrap();
    assert!(prefix.starts_with(next_prefix) && next_prefix.len() < prefix.len(), "reserve the extra suffix unit without cutting a character");
    assert!(!h.state().session.tools.presets.iter().any(|preset| preset.name.eq_ignore_ascii_case(&suggested)));
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.tools.current_preset.as_deref(), Some(suggested.as_str()));
}

/// Include Color unticked-by-Tool-Settings with it ticked earlier: the preset doesn't take the colour.
#[test]
fn include_color_needs_include_tool_settings() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let id = open(&mut app, None);
    set(&mut app, id, "name", json!("Mine")).unwrap();
    set(&mut app, id, "toolSettings", json!(true)).unwrap();
    set(&mut app, id, "color", json!(true)).unwrap();
    set(&mut app, id, "toolSettings", json!(false)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let p = app.session.tools.presets.iter().find(|p| p.name == "Mine").unwrap();
    // Capture Brush Size starts off (#19843) and stays as it is.
    assert_eq!(p.captures, photocraft_paint::PresetCaptures { size: false, tool_settings: false, color: false, pattern: None, eraser_mode: None });
}

/// A refused confirm (a supplied brush `brush.presets.save` would reject) keeps the form with the name and the boxes,
/// saves nothing and still holds the supplied brush; the dialog is not discarded before validation returns.
#[test]
fn rejected_confirm_keeps_the_draft() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let mut brush = (*h.state().session.tools.brush).clone();
    brush.size = photocraft_paint::MAX_BRUSH_SIZE + 1.0;
    let id = open(h.state_mut(), Some(&brush));
    h.run_steps(3);
    set(h.state_mut(), id, "name", json!("Oversized")).unwrap();
    set(h.state_mut(), id, "captureSize", json!(true)).unwrap();
    h.run_steps(2);
    let before = h.state().session.tools.presets.len();
    assert!(crate::dialogs::confirm(h.state_mut(), &ctx, id).is_err(), "an out-of-range size is refused");
    h.run_steps(3);
    assert_eq!(dialog(h.state()), Some(id), "the form stays open");
    let f = fields(h.state(), id);
    assert_eq!((f.text("name"), f.bool("captureSize")), (Some("Oversized"), Some(true)));
    assert_eq!(h.state().session.tools.presets.len(), before, "nothing was saved");
    assert!(params::captured(h.state(), KEY)["brush"].is_object(), "the supplied brush is kept");
}

/// A confirm refused for a missing name keeps the form; after the name is corrected the next OK saves
/// exactly one preset and closes the dialog.
#[test]
fn corrected_retry_saves_one_preset_and_closes() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let id = open(h.state_mut(), None);
    h.run_steps(3);
    set(h.state_mut(), id, "name", json!(" ")).unwrap();
    set(h.state_mut(), id, "captureSize", json!(true)).unwrap();
    h.run_steps(2);
    let before = h.state().session.tools.presets.len();
    assert!(crate::dialogs::confirm(h.state_mut(), &ctx, id).is_err(), "a name is needed");
    h.run_steps(3);
    assert_eq!(dialog(h.state()), Some(id), "the form stays open");
    assert_eq!(h.state().session.tools.presets.len(), before, "nothing was saved");

    set(h.state_mut(), id, "name", json!("Mine Again")).unwrap();
    h.run_steps(2);
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    assert!(dialog(h.state()).is_none(), "the dialog closes once the save succeeds");
    assert_eq!(h.state().session.tools.presets.len(), before + 1, "exactly one preset was saved");
    let p = h.state().session.tools.presets.iter().find(|p| p.name == "Mine Again").expect("saved");
    assert!(p.captures.size, "the capture box survived the refused confirm");
}

/// A group place is the last preset the group row shows, even when the row's first preset stores the group under
/// another spelling, and no place at all once the group has no preset left.
#[test]
fn a_group_place_goes_after_the_last_preset_shown_and_not_into_a_group_that_is_gone() {
    let row = |name: &str, group: &str| photocraft_paint::BrushPreset {
        name: name.into(),
        brush: BrushSettings::default(),
        builtin: false,
        group: group.into(),
        folder: Vec::new(),
        captures: Default::default(),
    };
    let mut h = harness();
    let ctx = h.ctx.clone();
    let key = BrushKey::Folder { group: String::new(), folder: Vec::new() };
    *h.state_mut().session.tools.presets = std::sync::Arc::new(vec![row("A", ""), row("B", "My Brushes"), row("C", "Other")]);
    let id = open_at(h.state_mut(), None, Some(key));
    h.run_steps(3);
    set(h.state_mut(), id, "name", json!("N")).unwrap();
    h.run_steps(2);
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    let names: Vec<_> = h.state().session.tools.presets.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["A", "B", "N", "C"]);

    let id = open_at(h.state_mut(), None, Some(BrushKey::Folder { group: "Other".into(), folder: Vec::new() }));
    h.run_steps(3);
    h.state_mut().run("brush.presets.delete", json!({"name": "C"})).unwrap();
    set(h.state_mut(), id, "name", json!("M")).unwrap();
    h.run_steps(2);
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    let presets = &h.state().session.tools.presets;
    assert_eq!(presets.last().map(|p| p.name.as_str()), Some("M"));
    assert!(presets.iter().all(|p| p.group != "Other"), "the group that was deleted is not back");
}

/// The group row is found by its displayed group: when the preset that stored it under its first spelling is gone, the
/// preset of the other spelling still gives the place.
#[test]
fn a_group_place_survives_the_loss_of_the_preset_that_gave_the_group_its_stored_name() {
    let row = |name: &str, group: &str| photocraft_paint::BrushPreset {
        name: name.into(),
        brush: BrushSettings::default(),
        builtin: false,
        group: group.into(),
        folder: Vec::new(),
        captures: Default::default(),
    };
    let mut h = harness();
    let ctx = h.ctx.clone();
    *h.state_mut().session.tools.presets = std::sync::Arc::new(vec![row("A", ""), row("B", "My Brushes"), row("C", "Other")]);
    let id = open_at(h.state_mut(), None, Some(BrushKey::Folder { group: String::new(), folder: Vec::new() }));
    h.run_steps(3);
    h.state_mut().run("brush.presets.delete", json!({"name": "A"})).unwrap();
    set(h.state_mut(), id, "name", json!("N")).unwrap();
    h.run_steps(2);
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    let names: Vec<_> = h.state().session.tools.presets.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["B", "N", "C"]);
}

/// The command trims a group's name, so a group stored with spaces round its name would resolve to another group: the
/// new preset goes to the end instead. A preset is addressed by its exact name, spaces included.
#[test]
fn spaces_round_a_stored_name_never_place_the_new_preset_beside_its_namesake() {
    let row = |name: &str, group: &str| photocraft_paint::BrushPreset {
        name: name.into(),
        brush: BrushSettings::default(),
        builtin: false,
        group: group.into(),
        folder: Vec::new(),
        captures: Default::default(),
    };
    for (place, order) in
        [(BrushKey::preset("A ", 0), ["A ", "N", "A", "C"]), (BrushKey::Folder { group: "G ".into(), folder: Vec::new() }, ["A ", "A", "C", "N"])]
    {
        let mut h = harness();
        let ctx = h.ctx.clone();
        *h.state_mut().session.tools.presets = std::sync::Arc::new(vec![row("A ", "G"), row("A", "G "), row("C", "Other")]);
        let id = open_at(h.state_mut(), None, Some(place.clone()));
        h.run_steps(3);
        set(h.state_mut(), id, "name", json!("N")).unwrap();
        h.run_steps(2);
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(3);
        let names: Vec<_> = h.state().session.tools.presets.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, order, "{place:?}");
    }
}

/// The command refuses a group or folder name over its limit; the store loads such names. A place with one sends the
/// new preset to the end, and the save still makes a preset.
#[test]
fn a_group_or_folder_name_the_command_refuses_sends_the_new_preset_to_the_end() {
    use photocraft_engine::brush_preset_cmds::MAX_NAME;
    let row = |name: &str, group: &str, folder: &[&str]| photocraft_paint::BrushPreset {
        name: name.into(),
        brush: BrushSettings::default(),
        builtin: false,
        group: group.into(),
        folder: folder.iter().map(|f| f.to_string()).collect(),
        captures: Default::default(),
    };
    let long = "g".repeat(MAX_NAME + 1);
    for (group, folder) in [(long.as_str(), Vec::new()), ("G", vec![long.clone()])] {
        let mut h = harness();
        let ctx = h.ctx.clone();
        let folders: Vec<&str> = folder.iter().map(String::as_str).collect();
        *h.state_mut().session.tools.presets = std::sync::Arc::new(vec![row("A", group, &folders), row("C", "Other", &[])]);
        let place = BrushKey::Folder { group: group.into(), folder: folder.clone() };
        let id = open_at(h.state_mut(), None, Some(place.clone()));
        h.run_steps(3);
        set(h.state_mut(), id, "name", json!("N")).unwrap();
        h.run_steps(2);
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(3);
        let names: Vec<_> = h.state().session.tools.presets.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["A", "C", "N"], "{place:?}");
        assert!(h.state().session.tools.presets.last().is_some_and(|p| p.group.is_empty()), "{place:?}: not into a group");
    }
}

/// The store leaves a group file it could not read alone, so nothing added to that group is saved: the new preset goes
/// out of the group, is there after a restart, and the user is told.
#[test]
fn a_new_preset_in_a_group_that_cannot_be_saved_is_saved_outside_it() {
    use photocraft_engine::preset_store::{MemBackend, PresetStoreExt as _, open as open_store};
    let row = |name: &str| photocraft_paint::BrushPreset {
        name: name.into(),
        brush: BrushSettings::default(),
        builtin: false,
        group: "Kit".into(),
        folder: Vec::new(),
        captures: Default::default(),
    };
    let backend = MemBackend::default();
    let mut first = photocraft_engine::Session::new();
    first.attach_preset_store(open_store(Box::new(backend.clone())));
    std::sync::Arc::make_mut(&mut *first.tools.presets).push(row("Old"));
    first.brush_presets_changed();
    first.sync_preset_store();
    for (_, bytes) in backend.files.lock().unwrap().iter_mut().filter(|(name, _)| name.ends_with(".pcbrushes")) {
        *bytes = b"damaged".to_vec();
    }
    for place in [BrushKey::Folder { group: "Kit".into(), folder: Vec::new() }, BrushKey::preset("Anchor", 0)] {
        let backend = MemBackend { files: std::sync::Arc::new(std::sync::Mutex::new(backend.files.lock().unwrap().clone())) };
        let mut h = harness();
        let ctx = h.ctx.clone();
        h.state_mut().session.attach_preset_store(open_store(Box::new(backend.clone())));
        std::sync::Arc::make_mut(&mut *h.state_mut().session.tools.presets).push(row("Anchor"));
        let id = open_at(h.state_mut(), None, Some(place.clone()));
        h.run_steps(3);
        set(h.state_mut(), id, "name", json!("N")).unwrap();
        h.run_steps(2);
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(3);
        let tools = &h.state().session.tools;
        let made = tools.current_preset_index().and_then(|i| tools.presets.get(i)).expect("the new preset is current");
        assert_eq!((made.name.as_str(), made.group.as_str()), ("N", ""), "{place:?}");
        assert!(!crate::dialogs::alerts::alerts(h.state()).is_empty(), "{place:?}: the user is told");
        assert!(open_store(Box::new(backend)).presets.iter().any(|p| p.name == "N"), "{place:?}: there after a restart");
    }
}

/// With no file that can take the new preset (the one without a group was not read either), New Brush does not claim
/// it was saved: it says that it will be gone, with a group as the place and with none.
#[test]
fn a_new_preset_that_no_file_can_take_is_reported_as_lost() {
    use craft::ui::dialog::HostedAlert;
    use photocraft_engine::preset_store::{MemBackend, PresetStoreExt as _, open as open_store};
    let row = |name: &str, group: &str| photocraft_paint::BrushPreset {
        name: name.into(),
        brush: BrushSettings::default(),
        builtin: false,
        group: group.into(),
        folder: Vec::new(),
        captures: Default::default(),
    };
    let damaged = MemBackend::default();
    let mut first = photocraft_engine::Session::new();
    first.attach_preset_store(open_store(Box::new(damaged.clone())));
    std::sync::Arc::make_mut(&mut *first.tools.presets).extend([row("Old", "Kit"), row("Loose", "")]);
    first.brush_presets_changed();
    first.sync_preset_store();
    for (_, bytes) in damaged.files.lock().unwrap().iter_mut().filter(|(name, _)| name.ends_with(".pcbrushes")) {
        *bytes = b"damaged".to_vec();
    }
    for place in [Some(BrushKey::Folder { group: "Kit".into(), folder: Vec::new() }), None] {
        let backend = MemBackend { files: std::sync::Arc::new(std::sync::Mutex::new(damaged.files.lock().unwrap().clone())) };
        let mut h = harness();
        let ctx = h.ctx.clone();
        h.state_mut().session.attach_preset_store(open_store(Box::new(backend.clone())));
        std::sync::Arc::make_mut(&mut *h.state_mut().session.tools.presets).push(row("Anchor", "Kit"));
        let id = open_at(h.state_mut(), None, place.clone());
        h.run_steps(3);
        set(h.state_mut(), id, "name", json!("N")).unwrap();
        h.run_steps(2);
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(3);
        let alert = h.state().framework.dialogs.get::<HostedAlert>().and_then(|alert| alert.json_fields()).expect("the user is told");
        let message = alert["message"].as_str().unwrap_or_default();
        assert!(message.contains("gone after a restart"), "{place:?}: {message}");
        assert!(!open_store(Box::new(backend)).presets.iter().any(|p| p.name == "N"), "{place:?}: not there after a restart");
    }
}
