//! #31171: after a click on a Tool Presets row the keys go to the canvas. The click gives the shared list key focus,
//! and a focused list applies its row on Space and Enter and deletes it on Delete.

use craft::behavior::kurbo::Point;
use craft::ui::canvas::ToolHost;
use craft::ui::patterns::presets::PresetBrowser;
use craft::ui::runtime::focus;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use super::{PresetKey, TOOL_PRESETS, browser_id};
use crate::canvas::document_display::CanvasHost;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// Frames after which a click is a new one, not the second half of a double click.
const PAST_DOUBLE_CLICK: usize = 20;

type H = Harness<'static, Box<PhotocraftApp>>;

const BRUSH_ROW: &str = "Small, Brush Tool";
const CROP_ROW: &str = "Crop Keeping Pixels";

/// The real window without the other panels, on a white Background and a red layer above it, a selection on the document, and a Brush preset of
/// 50 % opacity in the panel, which lists the presets of every tool.
fn window() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 80})).unwrap();
        // The crop preset stays; the other default presets would push the rows out of view.
        app.session.presets_mut().tool_presets.retain(|preset| preset.name == CROP_ROW);
        app.run("tool.presets.new", json!({"name": "Small", "tool": "brush", "options": {"brush": {"size": 40, "opacity": 0.5}}})).unwrap();
        super::remember_current_tool_only(&mut app, false);
        app.ui.tool = Tool::Brush;
        crate::panels::panel_docking::probe::only_documents(&mut app);
        crate::menus::invoke(&mut app, &cc.egui_ctx, "window.panel.toolPresets", json!({"show": true})).unwrap();
        crate::menus::invoke(&mut app, &cc.egui_ctx, "window.panel.window", json!({"panel": "toolPresets", "native": false})).unwrap();
        app
    });
    h.run_steps(8);
    h
}

fn button(h: &mut H, at: Pos2, button: PointerButton, pressed: bool) {
    h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
    h.step();
}

fn click(h: &mut H, at: Pos2, with: PointerButton) {
    h.event(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        button(h, at, with, pressed);
    }
    h.run_steps(3);
}

fn row(h: &H, label: &str) -> Rect {
    h.get_by_label_contains(label).rect()
}

fn click_row(h: &mut H, label: &str) {
    let at = row(h, label).center();
    click(h, at, PointerButton::Primary);
}

fn key(h: &mut H, key: Key, pressed: bool) {
    h.event(Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

fn press(h: &mut H, k: Key) {
    key(h, k, true);
    key(h, k, false);
    h.run_steps(3);
}

fn set_opacity(h: &mut H, opacity: f32) {
    h.state_mut().session.tools.brush.opacity = opacity;
    h.run_steps(2);
}

fn opacity(h: &H) -> f32 {
    h.state().session.tools.brush.opacity
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// No preset is selected, so the next click on a row selects one. What the last one set stays.
fn forget_preset(h: &mut H) {
    h.state_mut().ui.presets_ui.selected.remove(TOOL_PRESETS.id);
    h.run_steps(2);
}

fn list_focused(h: &H) -> bool {
    focus::is_focused(&h.ctx, PresetBrowser::<PresetKey>::list_id(browser_id(TOOL_PRESETS)))
}

/// The alpha of the red layer at `x`, `y`.
fn alpha(h: &H, x: i32, y: i32) -> f32 {
    let st = h.state().session.active().unwrap();
    st.doc.layer(st.selected_layers()[0]).unwrap().surface().expect("a pixel layer").rgba(x, y)[3]
}

/// Drags a crop frame on the document.
fn draw_crop(h: &mut H) {
    h.state_mut().run("select.deselect", json!({})).unwrap();
    h.state_mut().ui.tool = Tool::Crop;
    h.run_steps(3);
    let view = ToolHost::shown_space(&h.ctx, CanvasHost::primary(h.state(), 0).canvas_id()).expect("the document is shown").view;
    let at = |x, y| view.to_screen(Point::new(x, y));
    let (from, to) = (at(250.0, 40.0), at(390.0, 160.0));
    h.event(Event::PointerMoved(from));
    h.step();
    button(h, from, PointerButton::Primary, true);
    for t in [0.3, 0.7, 1.0] {
        h.event(Event::PointerMoved(from + (to - from) * t));
        h.step();
    }
    button(h, to, PointerButton::Primary, false);
    h.run_steps(3);
    assert!(crate::crop_ui::pending(h.state()), "a drag draws a crop");
}

#[test]
fn space_after_a_row_click_is_the_temporary_hand_and_changes_no_option() {
    let mut h = window();
    click_row(&mut h, BRUSH_ROW);
    assert!((opacity(&h) - 0.5).abs() < 1e-3, "the click applies the preset");
    set_opacity(&mut h, 0.8);
    key(&mut h, Key::Space, true);
    assert!(h.state().canvas_tools.momentary.held().is_some(), "Space held gives the hand");
    key(&mut h, Key::Space, false);
    assert!(h.state().canvas_tools.momentary.held().is_none(), "and gives it back");
    assert!((opacity(&h) - 0.8).abs() < 1e-3, "the preset is not applied again: {}", opacity(&h));
}

#[test]
fn delete_and_backspace_after_a_row_click_clear_the_selected_pixels() {
    let mut h = window();
    for k in [Key::Delete, Key::Backspace] {
        forget_preset(&mut h);
        assert_eq!(alpha(&h, 150, 140), 1.0, "the layer is whole before {k:?}");
        click_row(&mut h, BRUSH_ROW);
        let steps = history(&h);
        press(&mut h, k);
        assert!(!h.state().dialog_open(), "{k:?} asks for no preset");
        assert_eq!(history(&h), steps + 1, "{k:?} is one step on the image");
        assert_eq!((alpha(&h, 150, 140), alpha(&h, 20, 20)), (0.0, 1.0), "{k:?} clears inside the selection only");
        row(&h, BRUSH_ROW);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run_steps(PAST_DOUBLE_CLICK);
    }
}

#[test]
fn enter_commits_and_escape_cancels_a_live_crop_after_a_row_click() {
    let mut h = window();
    for (k, crops) in [(Key::Escape, false), (Key::Enter, true)] {
        forget_preset(&mut h);
        draw_crop(&mut h);
        click_row(&mut h, CROP_ROW);
        assert!(crate::crop_ui::pending(h.state()), "the crop is still live after the click");
        press(&mut h, k);
        assert!(!crate::crop_ui::pending(h.state()), "{k:?} ends the crop");
        assert_eq!(h.state().session.active().unwrap().doc.size.width < 400, crops, "{k:?}");
        h.run_steps(PAST_DOUBLE_CLICK);
    }
}

/// The focus a closed row menu hands back to the list does not keep the keys either.
#[test]
fn space_after_a_closed_row_menu_changes_no_option() {
    let mut h = window();
    click_row(&mut h, BRUSH_ROW);
    set_opacity(&mut h, 0.8);
    let at = row(&h, BRUSH_ROW).center();
    click(&mut h, at, PointerButton::Secondary);
    h.get_by_label("Convert to Brush Preset");
    press(&mut h, Key::Escape);
    assert!(h.query_by_label("Convert to Brush Preset").is_none(), "Escape closes the menu");
    press(&mut h, Key::Space);
    assert!((opacity(&h) - 0.8).abs() < 1e-3, "{}", opacity(&h));
}

/// Tab moves the focus from the panel's check box to the list, also after a click in the panel; the list then keeps
/// its keys.
#[test]
fn a_list_reached_with_tab_still_works_by_keyboard() {
    let mut h = window();
    h.get_by_role_and_label(Role::CheckBox, "Current Tool Only").focus();
    h.run_steps(2);
    let check_box = focus::focused_rec(&h.ctx).expect("the check box takes the focus").stop.id;
    click_row(&mut h, BRUSH_ROW);
    assert!(!list_focused(&h), "a click leaves the list without the keys");
    set_opacity(&mut h, 0.8);
    // Not through assistive technology, whose focus request alone would let the list keep the keys.
    focus::request(&h.ctx, focus::FocusTarget::Id(check_box));
    h.run_steps(2);
    assert!(focus::is_focused(&h.ctx, check_box), "the check box has the focus again");
    // The list is the stop before the footer's check box.
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run_steps(3);
    assert!(list_focused(&h), "Tab reaches the list");
    h.run_steps(5);
    assert!(list_focused(&h), "and the list keeps the focus");
    press(&mut h, Key::Space);
    assert!((opacity(&h) - 0.5).abs() < 1e-3, "Space applies the focused preset: {}", opacity(&h));
}

/// The text of the focused text field: the rename, once one is open.
fn rename_field(h: &H) -> Option<String> {
    h.query_all_by_role(Role::TextInput).find(|node| node.accesskit_node().is_focused()).and_then(|node| node.accesskit_node().value())
}

/// The keys of the row's rename stay in its field: V chooses no Move tool, Escape and Enter leave the live crop alone.
#[test]
fn the_keys_of_a_rename_do_not_reach_the_canvas() {
    let mut h = window();
    draw_crop(&mut h);
    let steps = history(&h);
    for (k, renamed) in [(Key::Escape, false), (Key::Enter, true)] {
        let at = row(&h, CROP_ROW).center();
        h.event(Event::PointerMoved(at));
        h.step();
        for pressed in [true, false, true, false] {
            button(&mut h, at, PointerButton::Primary, pressed);
        }
        h.run_steps(6);
        assert_eq!(rename_field(&h).as_deref(), Some(CROP_ROW), "the rename is open before {k:?}");
        h.event(Event::Key { key: Key::V, physical_key: Some(Key::V), pressed: true, repeat: false, modifiers: Modifiers::NONE });
        h.event(Event::Text("V".into()));
        key(&mut h, Key::V, false);
        assert_eq!(rename_field(&h).as_deref(), Some("V"), "the letter is typed");
        press(&mut h, k);
        assert_eq!(rename_field(&h), None, "{k:?} closes the rename");
        assert_eq!(h.state().session.presets().tool_presets.iter().any(|preset| preset.name == "V"), renamed, "{k:?}");
        assert!(crate::crop_ui::pending(h.state()), "{k:?} leaves the crop live");
        assert_eq!((h.state().ui.tool, history(&h)), (Tool::Crop, steps), "{k:?} changes no tool and no document");
        h.run_steps(PAST_DOUBLE_CLICK);
    }
}
