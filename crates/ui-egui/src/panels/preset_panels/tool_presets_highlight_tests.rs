//! #19017: Tool Presets clears its highlight on external tool changes and keeps a preset's own tool switch.

use craft::keymap::Mods;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;

use super::test_rig::{SIZE, panel_only};
use super::*;
use crate::shortcut_dispatch::tests::{app_harness, tap};

const BRUSH: &str = "Highlight test Brush";

fn app(current_tool_only: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("tool.presets.new", json!({"name": BRUSH, "tool": "brush", "options": {}})).unwrap();
    remember_current_tool_only(&mut app, current_tool_only);
    crate::tool_memory::select(&mut app, Tool::Brush);
    app
}

fn event(app: &mut PhotocraftApp, event: PresetEvent<PresetKey>) {
    let ctx = app.ctx().clone();
    apply(app, &ctx, TOOL_PRESETS, &[], &[], vec![event]);
}

fn pick(app: &mut PhotocraftApp) {
    event(app, PresetEvent::select(PresetKey::Item(BRUSH.into()), Mods::NONE));
    assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some(BRUSH));
}

#[test]
fn tool_commands_and_control_clear_selection_even_with_the_panel_closed() {
    for only in [false, true] {
        let mut app = app(only);
        pick(&mut app);
        app.ui.presets_ui.selected.insert("patterns".into(), "keep this panel".into());
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "tools.select.gradient", json!({})).unwrap();
        assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
        crate::menus::invoke(&mut app, &ctx, "tools.select.brush", json!({})).unwrap();
        assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id), "returning to Brush does not restore the highlight");
        assert_eq!(app.ui.presets_ui.selected.get("patterns").map(String::as_str), Some("keep this panel"));

        pick(&mut app);
        let (request, _) = crate::control::ControlRequest::new("ui.set", json!({"tool": "eraser"}));
        let crate::control::Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &request) else {
            panic!("ui.set must reply synchronously");
        };
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(app.ui.tool, Tool::Eraser);
        assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
    }
}

#[test]
fn picking_a_different_tip_clears_the_shared_highlight_but_option_edits_keep_it() {
    let mut app = app(true);
    pick(&mut app);
    app.run("tools.setBrush", json!({"brush": {"opacity": 0.4}})).unwrap();
    assert!(app.run("tools.setBrush", json!({"preset": "missing tip"})).is_err());
    assert_eq!(visible_tool_preset(&app).as_deref(), Some(BRUSH));

    // The Brush Settings grid names the tip before committing its fields.
    app.run("brush.presets.setCurrent", json!({"name": "Chalk"})).unwrap();
    assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));

    // The options-bar tool picker shares its selection with the panel.
    tool_presets::pick(&mut app, BRUSH);
    assert_eq!(visible_tool_preset(&app).as_deref(), Some(BRUSH));
    app.run("tools.setBrush", json!({"preset": "Soft Round"})).unwrap();
    assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
}

/// #32217
#[test]
fn a_reset_clears_the_highlight_only_when_it_removes_the_preset() {
    let mut app = app(false);
    pick(&mut app);
    app.run("tool.presets.reset", json!({"mode": "append"})).unwrap();
    assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some(BRUSH), "an append keeps the preset");
    app.run("tool.presets.reset", json!({"mode": "replace"})).unwrap();
    assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));

    tool_presets::pick(&mut app, "Radial Gradient");
    app.run("tool.presets.reset", json!({"mode": "replace"})).unwrap();
    assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some("Radial Gradient"), "a default preset is still there");
}

/// #32217: a Preset Manager rename of the selected tool preset leaves the selection to its caller, which moves it to the
/// new name, as the panel's own rename does; a Preset Manager delete of it clears it.
#[test]
fn a_preset_manager_rename_leaves_the_selection_to_its_caller() {
    let mut renamed = app(false);
    pick(&mut renamed);
    renamed.run("edit.presets.presetManager", json!({"action": "rename", "kind": "tools", "name": BRUSH, "newName": "Renamed"})).unwrap();
    assert_eq!(renamed.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some(BRUSH), "the command does not clear it");

    let mut deleted = app(false);
    pick(&mut deleted);
    deleted.run("edit.presets.presetManager", json!({"action": "delete", "kind": "tools", "name": BRUSH})).unwrap();
    assert!(!deleted.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
}

/// How many times `action` announces that the tool preset selection was cleared. The announcements of earlier frames
/// are drained first, and a frame between two actions lets the same text be announced again.
fn clearing_announcements(h: &mut egui_kittest::Harness<'_, Box<PhotocraftApp>>, action: impl FnOnce(&mut PhotocraftApp)) -> usize {
    h.run_steps(2);
    craft::ui::runtime::frame::take_output(&h.ctx);
    action(h.state_mut());
    craft::ui::runtime::frame::take_output(&h.ctx).announcements.iter().filter(|text| text.as_str() == "Tool preset selection cleared.").count()
}

/// Picking a preset of another tool switches the tool inside the command, which drops the old selection by itself; no
/// preset left the library, so nothing is announced as cleared. A reset that takes the selected preset out is.
#[test]
fn a_pick_of_another_tools_preset_does_not_announce_a_cleared_selection() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app(false);
    pick(&mut app);
    let mut h = panel_only(app, SIZE, tool_presets_panel);

    assert_eq!(clearing_announcements(&mut h, |app| tool_presets::pick(app, "Radial Gradient")), 0);
    assert_eq!(h.state().ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some("Radial Gradient"), "the new preset is selected");

    let reset = |app: &mut PhotocraftApp| {
        app.run("tool.presets.reset", json!({"mode": "replace"})).unwrap();
    };
    assert_eq!(clearing_announcements(&mut h, reset), 0, "a default preset is still there");
    h.state_mut().run("tool.presets.new", json!({"name": BRUSH, "tool": "brush", "options": {}})).unwrap();
    tool_presets::pick(h.state_mut(), BRUSH);
    assert_eq!(clearing_announcements(&mut h, reset), 1, "a reset that removes the selected preset announces it");
}

#[test]
fn stepping_importing_or_defining_a_brush_clears_the_highlight() {
    let image = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgba, [0, 0, 0, 255].repeat(64)).unwrap();
    let png = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let stamp = json!({"data": photocraft_paint::tile::b64_encode(&png), "fileName": "Stamp.png"});
    let mut kept = stamp.clone();
    kept["select"] = json!(false);

    let mut app = app(true);
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    pick(&mut app);
    app.run("brush.presets.importImage", kept).unwrap();
    assert_eq!(visible_tool_preset(&app).as_deref(), Some(BRUSH), "an import that picks no brush keeps the highlight");
    let mut still_highlighted = Vec::new();
    for (id, params) in [
        ("tools.nextBrush", json!({})),
        ("tools.previousBrush", json!({})),
        ("tools.lastBrush", json!({})),
        ("tools.firstBrush", json!({})),
        ("brush.presets.importImage", stamp),
        ("edit.defineBrushPreset", json!({"name": "Defined"})),
    ] {
        // Next and Previous step from the current brush, and do nothing without one.
        app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        pick(&mut app);
        app.session.tools.current_preset = Some("Chalk".into());
        app.run(id, params).unwrap();
        if app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id) {
            still_highlighted.push(id);
        }
    }
    assert!(still_highlighted.is_empty(), "{still_highlighted:?}");
}

#[test]
fn an_abr_import_clears_the_highlight_when_it_picks_a_brush_also_in_the_background() {
    use craft_psd::abr::{LegacyBrush, LegacyTip, write_v12};
    let round =
        LegacyBrush { name: String::new(), spacing: 25, anti_alias: true, tip: LegacyTip::Computed { diameter: 9, hardness: 100, angle: 0, roundness: 100 } };
    let data = photocraft_paint::tile::b64_encode(&write_v12(2, &[round], true).unwrap());
    for background in [false, true] {
        for select in [false, true] {
            let mut app = app(true);
            app.background_jobs = background;
            pick(&mut app);
            let reply = app.run("brush.presets.importAbr", json!({"data": data, "group": "Kit", "select": select})).unwrap();
            assert_eq!(crate::jobs_ui::pending_job(&reply).is_some(), background);
            let ctx = app.ctx().clone();
            let start = std::time::Instant::now();
            while !app.session.tools.presets.iter().any(|p| p.group == "Kit") {
                assert!(start.elapsed() < std::time::Duration::from_secs(10), "the import never landed");
                crate::jobs_ui::tick(&mut app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id), !select, "background {background}, select {select}");
        }
    }
}

#[test]
fn toolbar_and_shortcuts_clear_the_highlight() {
    let mut app = app(false);
    crate::panels::panel_docking::probe::only_documents(&mut app);
    pick(&mut app);
    let mut h = app_harness(app);
    h.get_by_label("Gradient Tool").click();
    h.run_steps(6);
    assert_eq!(h.state().ui.tool, Tool::Gradient);
    assert!(!h.state().ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
    tap(&mut h, Key::B, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    pick(h.state_mut());
    tap(&mut h, Key::G, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Gradient);
    assert!(!h.state().ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
}

#[test]
fn a_clicked_preset_keeps_its_highlight_when_it_switches_tools() {
    for only in [false, true] {
        let mut app = app(only);
        crate::tool_memory::select(&mut app, Tool::Eraser);
        pick(&mut app);
        assert_eq!(app.ui.tool, Tool::Brush);
        crate::tool_memory::select(&mut app, Tool::Brush);
        assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some(BRUSH), "choosing the same tool keeps the highlight");
    }
}

#[test]
fn new_rename_and_delete_keep_their_selection_behavior() {
    for only in [false, true] {
        let mut app = app(only);
        event(&mut app, PresetEvent::Footer(PresetFooterEvent::New));
        // New asks for a name (#17816): the Brush tool is first asked about a brush preset, and answers No.
        let ctx = app.ctx().clone();
        let question = crate::dialogs::alerts::prompt_tagged::<crate::panels::preset_panels::new_tool_preset::BrushPresetFirst>(&app).unwrap();
        app.framework.dialogs.set_json_field(&ctx, question, "choice", json!("alternate")).unwrap();
        crate::dialogs::confirm(&mut app, &ctx, question).unwrap();
        let dialog = crate::new_layer_ui::testing::top(&app);
        crate::new_layer_ui::testing::set(&mut app, dialog, "name", json!("Highlight test New")).unwrap();
        crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
        let name = app.ui.presets_ui.selected.get(TOOL_PRESETS.id).unwrap().clone();
        assert_eq!(name, "Highlight test New");
        crate::tool_memory::ended_by_tool(&mut app);
        assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id), Some(&name), "a new preset remains highlighted");
        event(&mut app, PresetEvent::rename(PresetKey::Item(name), "Renamed highlight test"));
        assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some("Renamed highlight test"));
        event(&mut app, PresetEvent::Delete(PresetKey::Item("Renamed highlight test".into())));
        let question = crate::dialogs::alerts::prompt_tagged::<PendingToolPresetDelete>(&app).expect("delete asks first");
        assert!(app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id), "the highlight stays while the question is open");
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, question).unwrap();
        assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
    }
}

/// The Color Picker's Eyedropper is temporary (#27037), while a tool chosen with the picker open owns the tool.
#[test]
fn the_color_picker_keeps_the_highlight_until_another_tool_is_chosen() {
    for target in ["foreground", "background"] {
        for choose in [false, true] {
            let mut app = app(true);
            pick(&mut app);
            let dialog = crate::color_picker_ui::open(&mut app, target);
            crate::dialogs::canvas_input::arm_dropper(&mut app, dialog, "sample".into());
            assert_eq!(app.ui.tool, Tool::Eyedropper);
            assert!(app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id), "{target}: opening keeps it");
            if choose {
                crate::tool_memory::select(&mut app, Tool::Eraser);
                assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id), "{target}: a chosen tool clears it");
            }
            crate::dialogs::canvas_input::disarm_dropper(&mut app);
            assert_eq!(app.ui.tool, if choose { Tool::Eraser } else { Tool::Brush });
            assert_eq!(app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id), !choose, "{target}: closing changes nothing");
        }
    }
}

/// Flipping a pen is temporary, while an explicit choice during the override owns the tool.
#[test]
fn a_temporary_pen_eraser_keeps_the_preset_but_an_explicit_eraser_clears_it() {
    use crate::stylus::{PenSample, Stylus};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    for only in [false, true] {
        for platform in [false, true] {
            let mut app = app(only);
            pick(&mut app);
            let eraser = Arc::new(AtomicBool::new(false));
            if platform {
                let read = Arc::clone(&eraser);
                app.services.pen_end = Some(Box::new(move || Some(read.load(Ordering::Relaxed))));
            }
            let set_end = |app: &mut PhotocraftApp, flipped| {
                eraser.store(flipped, Ordering::Relaxed);
                if !platform {
                    app.stylus.feed.set(Some(PenSample { eraser: flipped, ..Default::default() }));
                }
            };
            set_end(&mut app, false);
            assert!(!Stylus::sync_eraser_tool(&mut app));
            for _ in 0..2 {
                set_end(&mut app, true);
                assert!(Stylus::sync_eraser_tool(&mut app));
                assert_eq!(app.ui.tool, Tool::Eraser);
                assert_eq!(crate::tool_memory::selected(&app), Tool::Brush);
                assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some(BRUSH));
                set_end(&mut app, false);
                assert!(Stylus::sync_eraser_tool(&mut app));
                assert_eq!(app.ui.tool, Tool::Brush);
                assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some(BRUSH));
            }
            set_end(&mut app, true);
            assert!(Stylus::sync_eraser_tool(&mut app));
            crate::tool_memory::select(&mut app, Tool::Eraser);
            assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
            set_end(&mut app, false);
            assert!(!Stylus::sync_eraser_tool(&mut app));
            assert_eq!(app.ui.tool, Tool::Eraser, "an explicit selection is not undone by the pen tip");
            assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
        }
    }
}
