//! #19788: a tool preset picker row's tooltip is the preset's full name, and a click below the rows (the list's
//! empty part, which the fixed-height list always has) clears the picker's selected preset without applying
//! anything and keeps the picker open.

use egui::accesskit::Role;
use egui::{Color32, Key, Modifiers, Pos2, Rect, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT, Queryable};
use photocraft_engine::presets::PresetsExt as _;
use photocraft_engine::presets::tools::ToolPreset;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const PICKER: &str = "Tool Preset Picker";

/// The app with a new document and `tool` chosen.
fn harness(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = tool;
    app_harness(app)
}

/// The options bar's tool icon: the highest node named after the tool.
fn tool_icon(h: &H, tool: Tool) -> Rect {
    h.query_all_by_label(tool.label()).map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).expect("the options bar's tool icon")
}

/// The picker's popover, while it is shown.
fn picker(h: &H) -> Option<Rect> {
    h.query_all_by_role(Role::Dialog).find(|n| n.accesskit_node().label().as_deref() == Some(PICKER)).map(|n| n.rect())
}

/// The picker's row of the preset `name`, inside the popover.
fn row(h: &H, name: &str) -> Option<Rect> {
    let popover = picker(h)?;
    h.query_all_by_label_contains(name).map(|n| n.rect()).find(|r| popover.contains(r.center()))
}

fn click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// The fills painted over exactly the picker's row of the preset `name`: its highlight, if it has one.
fn fills(h: &H, name: &str) -> Vec<Color32> {
    fn collect(shape: &Shape, row: Rect, out: &mut Vec<Color32>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, row, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| collect(&clipped.shape, row, out)),
            Shape::Rect(rect) if rect.rect == row && rect.fill.a() > 0 => out.push(rect.fill),
            _ => {}
        }
    }
    let row = row(h, name).expect("the row");
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| collect(&clipped.shape, row, &mut out));
    out
}

/// The Gradient presets whose rows are highlighted.
fn lit(h: &H) -> Vec<&'static str> {
    ["Radial Gradient", "Reflected Gradient"].into_iter().filter(|name| !fills(h, name).is_empty()).collect()
}

/// The app with `tool` chosen and the picker open.
fn opened(tool: Tool) -> H {
    let mut h = harness(tool);
    let icon = tool_icon(&h, tool);
    click(&mut h, icon.center());
    h
}

#[test]
fn a_picker_row_carries_the_presets_full_name_as_its_tooltip() {
    let mut h = opened(Tool::Gradient);
    let popover = picker(&h).expect("the picker is open");
    let at = row(&h, "Radial Gradient").expect("the row").center();
    h.hover_at(at);
    h.run_steps(4);
    let node = h.query_all_by_label_contains("Radial Gradient").find(|n| popover.contains(n.rect().center())).expect("the row's node");
    assert_eq!(
        node.accesskit_node().description().as_deref(),
        Some("Radial Gradient"),
        "the row's tooltip is the preset's full name, not its accessible name ({:?})",
        node.accesskit_node().label()
    );
}

#[test]
fn a_click_below_the_rows_deselects_without_applying_anything() {
    let mut h = opened(Tool::Gradient);
    // Pick a row first, so there is a selection to clear.
    let at = row(&h, "Reflected Gradient").expect("the row").center();
    click(&mut h, at);
    assert_eq!(h.state().ui.presets_ui.selected.get("toolPresets").map(String::as_str), Some("Reflected Gradient"), "the row is selected");
    assert_eq!(lit(&h), ["Reflected Gradient"]);
    let applied_style = h.state().ui.tool_options.gradient_style.clone();
    let journal = h.state().session.journal.len();

    // The empty part of the list: below the last row, above the Current Tool Only check box.
    let popover = picker(&h).expect("the picker stays open after a pick");
    let last_bottom = h
        .query_all_by_label_contains("Gradient Tool")
        .map(|n| n.rect())
        .filter(|r| popover.contains(r.center()))
        .map(|r| r.bottom())
        .max_by(|a, b| a.total_cmp(b))
        .expect("the listed rows");
    let check_top = h
        .query_all_by_role_and_label(Role::CheckBox, "Current Tool Only")
        .map(|n| n.rect())
        .find(|r| popover.contains_rect(*r))
        .expect("the picker's check box")
        .top();
    assert!(check_top > last_bottom, "the fixed-height list leaves empty room below its rows: rows end {last_bottom}, check box at {check_top}");
    let below = Pos2::new(popover.center().x, (last_bottom + check_top) / 2.0);
    click(&mut h, below);

    assert!(!h.state().ui.presets_ui.selected.contains_key("toolPresets"), "the click below the rows cleared the selection");
    assert_eq!(h.state().ui.tool_options.gradient_style, applied_style, "no preset was applied");
    assert_eq!(h.state().session.journal.len(), journal, "no command ran");
    assert!(picker(&h).is_some() && h.state().ui.tool_preset_picker, "the picker stays open");

    // #32015: no row stays highlighted, also after another such click, and the arrow keys light only the row they select.
    assert!(lit(&h).is_empty(), "no row is highlighted: {:?}", lit(&h));
    click(&mut h, below);
    assert!(lit(&h).is_empty(), "nor after a second click: {:?}", lit(&h));
    let focused = h.query_all(By::new()).find(|n| n.accesskit_node().is_focused()).map(|n| n.rect());
    assert!(focused.is_some_and(|rect| popover.contains_rect(rect)), "the key focus stays in the picker: {focused:?}");
    for name in ["Radial Gradient", "Reflected Gradient"] {
        h.key_press(Key::ArrowDown);
        h.run_steps(3);
        assert_eq!(h.state().ui.presets_ui.selected.get("toolPresets").map(String::as_str), Some(name));
        assert_eq!(lit(&h), [name], "only the selected row is highlighted");
    }
}

/// A click on the scroll bar's track below its thumb pages the list and clears nothing: the list stays where the page
/// put it and the selected preset stays selected (it is no click on the empty part).
#[test]
fn a_click_on_the_scroll_bar_neither_deselects_nor_sends_the_list_back_to_the_top() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = Tool::Crop;
    app.session.presets_mut().tool_presets =
        (1..=14).map(|n| ToolPreset { name: format!("Paged {n:02}"), tool: "crop".into(), options: json!({"toolOptions": {"crop_ratio": "1:1"}}) }).collect();
    let mut h = app_harness(app);
    let icon = tool_icon(&h, Tool::Crop);
    click(&mut h, icon.center());
    let at = row(&h, "Paged 01").expect("the first row").center();
    click(&mut h, at);
    let selected = |h: &H| h.state().ui.presets_ui.selected.get("toolPresets").cloned();
    assert_eq!(selected(&h).as_deref(), Some("Paged 01"), "the first row is selected");

    let popover = picker(&h).expect("the picker is open");
    let list = h
        .query_all_by_label("Tool Presets")
        .map(|n| n.rect())
        .filter(|r| popover.contains_rect(*r))
        .max_by(|a, b| a.height().total_cmp(&b.height()))
        .expect("the picker's list");
    // The track runs along the list's end edge; the thumb is at its start, so a click near its end is below the thumb.
    let track = Pos2::new(list.right() - 2.0, list.bottom() - 4.0);
    click(&mut h, track);

    assert_eq!(selected(&h).as_deref(), Some("Paged 01"), "a click on the scroll bar keeps the selection");
    assert!(h.state().ui.tool_preset_picker && picker(&h).is_some(), "the picker stays open");
    assert!(row(&h, "Paged 01").is_none_or(|r| r.height() < 1.0), "the list stays paged down, not back at its first row");
}

/// The app with the Crop tool, `count` presets for it and its picker open.
fn crop_presets(count: usize) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = Tool::Crop;
    app.session.presets_mut().tool_presets = (1..=count)
        .map(|n| ToolPreset { name: format!("Paged {n:02}"), tool: "crop".into(), options: json!({"toolOptions": {"crop_ratio": "1:1"}}) })
        .collect();
    let mut h = app_harness(app);
    let icon = tool_icon(&h, Tool::Crop);
    click(&mut h, icon.center());
    h
}

/// The picker's list and the middle of the empty room between its row `last`, the last the list shows, and the Current
/// Tool Only check box.
fn room_below_the_rows(h: &H, last: &str) -> (Rect, Pos2) {
    let popover = picker(h).expect("the picker is open");
    let list = h
        .query_all_by_label("Tool Presets")
        .map(|n| n.rect())
        .filter(|r| popover.contains_rect(*r))
        .max_by(|a, b| a.height().total_cmp(&b.height()))
        .expect("the picker's list");
    let last_bottom = row(h, last).expect("the last listed row").bottom();
    let check_top = h
        .query_all_by_role_and_label(Role::CheckBox, "Current Tool Only")
        .map(|n| n.rect())
        .find(|r| popover.contains_rect(*r))
        .expect("the picker's check box")
        .top();
    assert!(check_top - last_bottom > 20.0, "there is empty room below the rows: rows end {last_bottom}, check box at {check_top}");
    (list, Pos2::new(popover.center().x, (last_bottom + check_top) / 2.0))
}

/// A picker that opens at a remembered larger size with more than six presets lists six rows and has empty room below
/// them: a click there clears the selection.
#[test]
fn a_click_below_six_rows_in_a_remembered_larger_picker_deselects() {
    let mut h = crop_presets(14);
    let at = row(&h, "Paged 01").expect("the first row").center();
    click(&mut h, at);
    let selected = |h: &H| h.state().ui.presets_ui.selected.get("toolPresets").cloned();
    assert_eq!(selected(&h).as_deref(), Some("Paged 01"), "the first row is selected");

    // The user's resize is saved with the picker's size; after a restart the session has not resized it.
    let before = picker(&h).expect("the picker is open");
    let grip = before.right_bottom() - egui::vec2(2.0, 2.0);
    h.hover_at(grip);
    h.run_steps(2);
    for pressed in [true, false] {
        let to = if pressed { grip } else { grip + egui::vec2(0.0, 150.0) };
        if !pressed {
            h.event(egui::Event::PointerMoved(to));
            h.run_steps(2);
        }
        h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
    let taller = picker(&h).expect("the picker stays open");
    assert!(taller.height() > before.height() + 60.0, "the grip made the picker taller: {before:?} -> {taller:?}");
    crate::panels::options_bar::forget_tool_preset_picker_resized(&h.ctx);
    h.run_steps(4);
    assert_eq!(selected(&h).as_deref(), Some("Paged 01"), "the resize cleared nothing");

    let (_, below) = room_below_the_rows(&h, "Paged 06");
    click(&mut h, below);
    assert_eq!(selected(&h), None, "the click below the rows cleared the selection");
    assert!(h.state().ui.tool_preset_picker && picker(&h).is_some(), "the picker stays open");
}

/// The rows carry thumbnails, so the scroll bar of a list capped at six rows runs down to the sixth thumbnail row's
/// bottom, further than six plain rows: in a picker opened at a remembered larger size a click on the track there
/// pages the list and clears nothing.
#[test]
fn a_click_on_the_scroll_bar_beside_the_sixth_row_of_a_remembered_larger_picker_keeps_the_selection() {
    let mut h = crop_presets(14);
    let at = row(&h, "Paged 01").expect("the first row").center();
    click(&mut h, at);
    let selected = |h: &H| h.state().ui.presets_ui.selected.get("toolPresets").cloned();
    assert_eq!(selected(&h).as_deref(), Some("Paged 01"), "the first row is selected");

    let before = picker(&h).expect("the picker is open");
    let grip = before.right_bottom() - egui::vec2(2.0, 2.0);
    h.hover_at(grip);
    h.run_steps(2);
    for pressed in [true, false] {
        let to = if pressed { grip } else { grip + egui::vec2(0.0, 150.0) };
        if !pressed {
            h.event(egui::Event::PointerMoved(to));
            h.run_steps(2);
        }
        h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
    crate::panels::options_bar::forget_tool_preset_picker_resized(&h.ctx);
    h.run_steps(4);

    let (list, _) = room_below_the_rows(&h, "Paged 06");
    // The track runs along the list's end edge, down to the bottom of the sixth row; its thumb is at the start.
    let sixth = row(&h, "Paged 06").expect("the sixth row").bottom();
    click(&mut h, Pos2::new(list.right() - 2.0, sixth - 3.0));
    assert_eq!(selected(&h).as_deref(), Some("Paged 01"), "a click on the scroll bar keeps the selection");
    assert!(h.state().ui.tool_preset_picker && picker(&h).is_some(), "the picker stays open");
}

/// A list that fits its room draws no scroll bar, so a click in the strip along its end edge below the rows is a click
/// on the empty part.
#[test]
fn a_click_along_the_end_edge_of_a_list_without_a_scroll_bar_deselects() {
    let mut h = crop_presets(3);
    let at = row(&h, "Paged 01").expect("the first row").center();
    click(&mut h, at);
    let selected = |h: &H| h.state().ui.presets_ui.selected.get("toolPresets").cloned();
    assert_eq!(selected(&h).as_deref(), Some("Paged 01"), "the first row is selected");

    let (list, below) = room_below_the_rows(&h, "Paged 03");
    click(&mut h, Pos2::new(list.right() - 2.0, below.y));
    assert_eq!(selected(&h), None, "the click below the rows cleared the selection");
    assert!(h.state().ui.tool_preset_picker && picker(&h).is_some(), "the picker stays open");
}

/// A press that began below the browser and a release inside it, in one input pass, is not a click
/// on the empty part: egui's `interact_pos()` in that pass is the release, so the press point must
/// come from the press event itself (#19788).
#[test]
fn a_press_below_the_browser_released_inside_it_in_one_pass_keeps_the_selection() {
    let mut h = opened(Tool::Gradient);
    let at = row(&h, "Reflected Gradient").expect("the row").center();
    click(&mut h, at);
    assert_eq!(h.state().ui.presets_ui.selected.get("toolPresets").map(String::as_str), Some("Reflected Gradient"), "the row is selected");
    let applied_style = h.state().ui.tool_options.gradient_style.clone();

    let popover = picker(&h).expect("the picker stays open after a pick");
    let check_top = h
        .query_all_by_role_and_label(Role::CheckBox, "Current Tool Only")
        .map(|n| n.rect())
        .find(|r| popover.contains_rect(*r))
        .expect("the picker's check box")
        .top();
    // The browser ends a few points above the check box: press just below its bottom edge,
    // release just above it, both in one pass.
    let release = Pos2::new(popover.center().x, check_top - 6.0);
    let press = Pos2::new(popover.center().x, check_top - 2.0);
    h.hover_at(press);
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: press, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos: release, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);

    assert_eq!(
        h.state().ui.presets_ui.selected.get("toolPresets").map(String::as_str),
        Some("Reflected Gradient"),
        "a press that began outside the browser does not deselect"
    );
    assert_eq!(h.state().ui.tool_options.gradient_style, applied_style, "no preset was applied");
    assert!(picker(&h).is_some() && h.state().ui.tool_preset_picker, "the picker stays open");
}
