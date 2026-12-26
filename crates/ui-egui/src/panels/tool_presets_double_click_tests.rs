//! #31437: a double click on a Tool Presets row applies the preset, as its first click does, then opens the rename in
//! the row with the whole name selected. Enter on a row still applies the preset.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::tools::ToolPreset;
use serde_json::json;

use super::*;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const ROW: &str = "Double click fixture";
const OTHER: &str = "Other fixture";

/// The real window with the Tool Presets panel open in `style`, over a Brush and a Crop preset; the Move tool is active.
fn window(style: ToolPresetsListStyle) -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.session.presets_mut().tool_presets = [(ROW, "brush", json!({"brush": {"size": 37.0}})), (OTHER, "crop", json!({}))]
            .into_iter()
            .map(|(name, tool, options)| ToolPreset { name: name.into(), tool: tool.into(), options })
            .collect();
        remember_current_tool_only(&mut app, false);
        remember_tool_presets_list_style(&mut app, style);
        app.ui.tool = Tool::Move;
        crate::menus::invoke(&mut app, &cc.egui_ctx, "window.panel.toolPresets", json!({"show": true})).unwrap();
        crate::menus::invoke(&mut app, &cc.egui_ctx, "window.panel.window", json!({"panel": "toolPresets", "native": false})).unwrap();
        app
    });
    h.run_steps(8);
    h
}

/// Clicks the row `times` times: one event per frame, or all of them `at_once` in one frame, as a fast click arrives.
fn click(h: &mut H, times: usize, at_once: bool) {
    let at = h.get_by_label_contains(ROW).rect().center();
    let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let events = std::iter::once(Event::PointerMoved(at)).chain((0..times).flat_map(|_| [button(true), button(false)]));
    if at_once {
        h.input_mut().events.extend(events);
        h.step();
    } else {
        for event in events {
            h.event(event);
            h.step();
        }
    }
    h.run_steps(6);
}

fn press(h: &mut H, key: Key) {
    for pressed in [true, false] {
        h.event(Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(4);
}

/// The text of the focused text field: the rename, once one is open.
fn rename_field(h: &H) -> Option<String> {
    h.query_all_by_role(Role::TextInput).find(|node| node.accesskit_node().is_focused()).and_then(|node| node.accesskit_node().value())
}

fn names(h: &H) -> Vec<String> {
    h.state().session.presets().tool_presets.iter().map(|preset| preset.name.clone()).collect()
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn a_double_click_applies_the_preset_and_opens_its_name_selected_in_every_view() {
    let cases = [(ToolPresetsListStyle::TextOnly, true, false), (ToolPresetsListStyle::SmallList, false, true), (ToolPresetsListStyle::LargeList, true, true)];
    for (style, commit, at_once) in cases {
        let mut h = window(style);
        let before = history(&h);
        click(&mut h, 2, at_once);
        assert_eq!(h.state().ui.tool, Tool::Brush, "{style:?}: the first click applied the preset");
        assert_eq!(rename_field(&h).as_deref(), Some(ROW), "{style:?}: the rename is open");

        // The whole name is selected: what is typed replaces it.
        h.event(Event::Text("Night".into()));
        h.run_steps(2);
        assert_eq!(rename_field(&h).as_deref(), Some("Night"), "{style:?}");
        press(&mut h, if commit { Key::Enter } else { Key::Escape });
        assert_eq!(rename_field(&h), None, "{style:?}: the rename is closed");
        let name = if commit { "Night" } else { ROW };
        let names = names(&h);
        assert!(names.iter().any(|n| n == name) && names.iter().any(|n| n == OTHER) && names.len() == 2, "{style:?}, commit {commit}: {names:?}");
        assert_eq!(history(&h), before, "{style:?}: no history state");
    }
}

#[test]
fn a_single_click_and_enter_apply_the_preset_without_a_rename() {
    let mut h = window(ToolPresetsListStyle::SmallList);
    click(&mut h, 1, false);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert_eq!(h.state().session.tools.brush.size, 37.0);
    assert_eq!(rename_field(&h), None);

    for held in [false, true] {
        if held {
            // A mouse button that is down for something else does not make Enter a double click. The press comes before
            // the focus because it makes the row under it the list's current one.
            let pos = h.get_by_label_contains(OTHER).rect().center();
            h.event(Event::PointerMoved(pos));
            h.event(Event::PointerButton { pos, button: PointerButton::Middle, pressed: true, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        h.state_mut().session.tools.brush.size = 5.0;
        // Assistive technology puts the keys on the row; a click may leave them with the canvas (#31171).
        h.get_by_label_contains(ROW).focus();
        h.run_steps(3);
        press(&mut h, Key::Enter);
        assert_eq!(h.state().session.tools.brush.size, 37.0, "Enter on the focused row applies its preset, button held: {held}");
        assert_eq!(rename_field(&h), None, "Enter opens no rename, button held: {held}");
    }
}
