//! #17816: the Tool Presets panel's New button asks for a name in a dialog (the Brush tool is first asked about a brush
//! preset), and `tool.presets.new` over the control channel still adds at once.

use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::json;

use super::*;
use crate::dialogs::alerts;
use crate::new_layer_ui::testing::{fields, set};
use crate::panels::preset_panels::new_tool_preset::{self, BrushPresetFirst};

fn app_with(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    crate::tool_memory::select(&mut app, tool);
    app
}

fn press_new(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    apply(app, &ctx, TOOL_PRESETS, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::New)]);
}

/// The open hosted dialog `owns` claims, if any (never two).
fn hosted(app: &PhotocraftApp, owns: fn(&str) -> bool) -> Option<DialogId> {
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

fn preset_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.presets().tool_presets.iter().map(|p| p.name.clone()).collect()
}

fn answer_prompt(app: &mut PhotocraftApp, choice: &str, skip: bool) {
    let ctx = app.ctx().clone();
    let id = alerts::prompt_tagged::<BrushPresetFirst>(app).expect("the brush preset question is open");
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(skip)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// The app in a harness, so the dialog host builds an open dialog's rows.
fn frames(app: Box<PhotocraftApp>) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    let mut h = crate::shortcut_dispatch::tests::app_harness(app);
    h.run_steps(2);
    h
}

#[test]
fn the_default_name_takes_the_first_free_number() {
    let taken = |names: &[&str]| names.iter().map(|n| (*n).to_string()).collect::<Vec<_>>();
    assert_eq!(new_tool_preset::suggested_name(&[], "Crop Tool", None), "Crop Tool 1");
    let held = taken(&["Crop Tool 1", "crop tool 3"]);
    assert_eq!(new_tool_preset::suggested_name(&held, "Crop Tool", None), "Crop Tool 2", "the first number nothing has, whatever the case");
    let tipped = taken(&["Brush Tool Chalk 18 1", "Brush Tool Chalk 24 1"]);
    assert_eq!(new_tool_preset::suggested_name(&tipped, "Brush Tool", Some(("Chalk", 18.0))), "Brush Tool Chalk 18 2");
    assert_eq!(new_tool_preset::suggested_name(&tipped, "Brush Tool", None), "Brush Tool 1", "no tip, no tip in the name");
}

#[test]
fn a_tool_without_a_brush_gets_the_dialog_with_no_color_box() {
    let mut app = app_with(Tool::RectMarquee);
    let before = preset_names(&app);
    press_new(&mut app);
    assert!(alerts::prompt_tagged::<BrushPresetFirst>(&app).is_none(), "only the Brush tool is asked about a brush preset");
    assert_eq!(preset_names(&app), before, "the button opens the dialog and adds nothing yet");
    let mut h = frames(app);
    let id = hosted(h.state(), new_tool_preset::owns).expect("the dialog opens");
    let suggested = fields(h.state(), id).text("name").unwrap().to_string();
    assert!(suggested.starts_with(Tool::RectMarquee.label()), "named after the tool: {suggested}");
    assert!(!before.contains(&suggested), "never a name in use");
    assert_eq!(fields(h.state(), id).bool("includeColor"), None, "a marquee has no Include Color");

    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    assert!(hosted(h.state(), new_tool_preset::owns).is_none());
    let after = preset_names(h.state());
    assert_eq!(after.len(), before.len() + 1);
    assert_eq!(after.last(), Some(&suggested), "OK appends the preset under the suggested name");
    assert_eq!(h.state().ui.presets_ui.selected.get(TOOL_PRESETS.id), Some(&suggested), "and selects it");

    // Cancel adds nothing.
    press_new(h.state_mut());
    h.run_steps(2);
    let id = hosted(h.state(), new_tool_preset::owns).expect("the dialog opens again");
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    assert_eq!(preset_names(h.state()), after);
}

#[test]
fn the_brush_tool_asks_about_a_brush_preset_first_and_names_the_preset_after_the_tip() {
    let mut app = app_with(Tool::Brush);
    app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    app.run("tools.setBrush", json!({"size": 36.5})).unwrap();
    let before = preset_names(&app);
    press_new(&mut app);
    assert!(alerts::prompt_tagged::<BrushPresetFirst>(&app).is_some(), "the question comes first");
    assert!(hosted(&app, new_tool_preset::owns).is_none(), "and holds the dialog back");
    answer_prompt(&mut app, "alternate", false);
    let mut h = frames(app);
    let id = hosted(h.state(), new_tool_preset::owns).expect("No goes on to the dialog");
    let suggested = fields(h.state(), id).text("name").unwrap().to_string();
    assert_eq!(suggested, format!("{} Chalk 36.5 1", Tool::Brush.label()), "the name uses the changed diameter");
    assert_eq!(fields(h.state(), id).bool("includeColor"), Some(true), "Include Color starts ticked");
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    let added = h.state().session.presets().tool_presets.iter().find(|p| p.name == suggested).cloned().expect("OK adds the preset");
    assert!(added.options.get("foreground").is_some(), "ticked, the preset keeps the colour");
    assert_eq!(preset_names(h.state()).len(), before.len() + 1);

    // Unticked: no colour. The second preset's number is the next free one.
    press_new(h.state_mut());
    answer_prompt(h.state_mut(), "alternate", false);
    h.run_steps(2);
    let id = hosted(h.state(), new_tool_preset::owns).expect("the dialog opens again");
    assert_ne!(fields(h.state(), id).text("name"), Some(suggested.as_str()), "the first free number moved on");
    set(h.state_mut(), id, "includeColor", json!(false)).unwrap();
    set(h.state_mut(), id, "name", json!("No colour")).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    let plain = h.state().session.presets().tool_presets.iter().find(|p| p.name == "No colour").cloned().expect("added");
    assert!(plain.options.get("foreground").is_none(), "unticked, the preset has no colour");
}

#[test]
fn a_fresh_brush_suggestion_contains_the_unnamed_round_tip_and_its_diameter() {
    let mut app = app_with(Tool::Brush);
    assert!(app.session.tools.current_preset.is_none());
    let diameter = app.session.tools.brush.size;
    press_new(&mut app);
    answer_prompt(&mut app, "alternate", false);
    let h = frames(app);
    let id = hosted(h.state(), new_tool_preset::owns).expect("No goes on to the name dialog");
    let name = format!("{} Hard Round {diameter} 1", Tool::Brush.label());
    assert_eq!(fields(h.state(), id).text("name"), Some(name.as_str()));
}

#[test]
fn a_tool_whose_preset_keeps_no_brush_is_not_named_after_the_tip() {
    for (tool, keeps) in [(Tool::PatternStamp, false), (Tool::Remove, false), (Tool::AdjustmentBrush, false), (Tool::Pencil, true)] {
        let mut app = app_with(tool);
        app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        let name = new_tool_preset::default_name(&app, tool);
        assert_eq!(name.contains("Chalk"), keeps, "{tool:?}: {name}");
    }
}

#[test]
fn yes_opens_the_new_brush_dialog_and_cancel_does_nothing() {
    let mut app = app_with(Tool::Brush);
    let before = preset_names(&app);
    press_new(&mut app);
    answer_prompt(&mut app, "proceed", false);
    assert!(hosted(&app, crate::brush_preset_dialog::owns).is_some(), "Yes starts a brush preset");
    assert!(hosted(&app, new_tool_preset::owns).is_none());
    assert!(!alerts::dismissed(&app, new_tool_preset::PREF), "only No keeps a ticked Don't show again");
    let ctx = app.ctx().clone();
    let brush = hosted(&app, crate::brush_preset_dialog::owns).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, brush).unwrap();

    press_new(&mut app);
    let question = alerts::prompt_tagged::<BrushPresetFirst>(&app).expect("asked again");
    crate::dialogs::cancel(&mut app, &ctx, question).unwrap();
    assert!(hosted(&app, new_tool_preset::owns).is_none() && hosted(&app, crate::brush_preset_dialog::owns).is_none(), "Cancel stops");
    assert_eq!(preset_names(&app), before);
}

#[test]
fn a_ticked_dont_show_again_on_no_skips_the_question_from_then_on() {
    let mut app = app_with(Tool::Brush);
    press_new(&mut app);
    answer_prompt(&mut app, "alternate", true);
    assert!(alerts::dismissed(&app, new_tool_preset::PREF));
    let ctx = app.ctx().clone();
    let dialog = hosted(&app, new_tool_preset::owns).expect("No opened the dialog");
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();

    press_new(&mut app);
    assert!(alerts::prompt_tagged::<BrushPresetFirst>(&app).is_none(), "the question is skipped");
    assert!(hosted(&app, new_tool_preset::owns).is_some(), "straight to the dialog");
}

#[test]
fn a_blank_name_is_refused_and_the_control_channel_adds_without_a_dialog() {
    let mut app = app_with(Tool::RectMarquee);
    press_new(&mut app);
    let mut h = frames(app);
    let id = hosted(h.state(), new_tool_preset::owns).unwrap();
    let before = preset_names(h.state());
    set(h.state_mut(), id, "name", json!("   ")).unwrap();
    let ctx = h.ctx.clone();
    assert!(crate::dialogs::confirm(h.state_mut(), &ctx, id).is_err(), "OK waits for a name");
    assert_eq!(preset_names(h.state()), before);
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();

    let app = h.state_mut();
    app.run("tool.presets.new", json!({"name": "Scripted", "tool": "rectMarquee"})).unwrap();
    assert!(preset_names(app).contains(&"Scripted".to_string()));
    assert!(hosted(app, new_tool_preset::owns).is_none() && alerts::prompt_tagged::<BrushPresetFirst>(app).is_none());
}

#[test]
fn opening_the_dialog_twice_keeps_the_first_and_its_captured_tool() {
    let mut app = app_with(Tool::RectMarquee);
    let first = new_tool_preset::open(&mut app, Tool::RectMarquee).unwrap();
    let second = new_tool_preset::open(&mut app, Tool::RectMarquee).unwrap();
    assert_eq!(first, second, "the open dialog is returned");
    assert!(new_tool_preset::open(&mut app, Tool::Crop).is_err(), "not for another tool, whose preset it would not add");
    let mut h = frames(app);
    assert_eq!(hosted(h.state(), new_tool_preset::owns), Some(first), "never two");
    let before = preset_names(h.state());
    set(h.state_mut(), first, "name", json!("Opened twice")).unwrap();
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, first).unwrap();
    h.run_steps(2);
    assert_eq!(preset_names(h.state()).len(), before.len() + 1, "OK still knows its tool and adds the preset");
    assert!(preset_names(h.state()).contains(&"Opened twice".to_string()));
}

#[test]
fn a_taken_name_holds_ok() {
    let mut app = app_with(Tool::RectMarquee);
    let taken = preset_names(&app).first().cloned().expect("a built-in preset");
    press_new(&mut app);
    let mut h = frames(app);
    let id = hosted(h.state(), new_tool_preset::owns).unwrap();
    let before = preset_names(h.state());
    set(h.state_mut(), id, "name", json!(taken.to_uppercase())).unwrap();
    h.run_steps(2);
    let ctx = h.ctx.clone();
    assert!(crate::dialogs::confirm(h.state_mut(), &ctx, id).is_err(), "OK waits for a name nothing has");
    assert_eq!(preset_names(h.state()), before);
    set(h.state_mut(), id, "name", json!("A fresh name")).unwrap();
    h.run_steps(2);
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    assert!(preset_names(h.state()).contains(&"A fresh name".to_string()));
}

#[test]
fn the_brush_question_opens_the_dialog_for_the_brush_tool_whatever_tool_is_active_later() {
    let mut app = app_with(Tool::Brush);
    press_new(&mut app);
    crate::tool_memory::select(&mut app, Tool::RectMarquee);
    answer_prompt(&mut app, "alternate", false);
    let h = frames(app);
    let id = hosted(h.state(), new_tool_preset::owns).expect("No opens the dialog");
    assert_eq!(fields(h.state(), id).bool("includeColor"), Some(true), "for the Brush tool, which has Include Color");
}

#[test]
fn a_suggested_name_stays_within_the_presets_name_limit() {
    let limit = photocraft_engine::brush_preset_cmds::MAX_NAME;
    let tip = "t".repeat(limit);
    let first = new_tool_preset::suggested_name(&[], "Brush Tool", Some((&tip, 120.5)));
    assert!(first.chars().count() <= limit, "{} characters", first.chars().count());
    // A taken name moves on to the next number, still within the limit.
    let second = new_tool_preset::suggested_name(std::slice::from_ref(&first), "Brush Tool", Some((&tip, 120.5)));
    assert!(second.chars().count() <= limit && !second.eq_ignore_ascii_case(&first));
    assert!(first.ends_with(" 120.5 1") && second.ends_with(" 120.5 2"));
    let mut app = app_with(Tool::Brush);
    app.run("tool.presets.new", json!({"name": first, "tool": "brush"})).unwrap();
}

#[test]
fn the_brush_preset_question_comes_back_after_reset_all_warning_dialogs() {
    let mut app = app_with(Tool::Brush);
    alerts::remember_skip(&mut app, new_tool_preset::PREF);
    assert!(alerts::dismissed(&app, new_tool_preset::PREF));
    app.run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    assert!(!alerts::dismissed(&app, new_tool_preset::PREF), "the question is asked again");
}
