//! #16746: while the foreground or background Color Picker is open the Eyedropper is the active tool, with its options
//! bar, and a click on the image samples with its Sample Size and Sample. OK, Cancel, Enter, Escape and the close box
//! put the previous tool back, with its settings as they were. The switch is no history step, and a picker opened with
//! the Eyedropper already active leaves it active. A tool the user chooses while the picker is open stands, and the
//! pickers other than the foreground and background ones keep sampling every layer.

use craft::color_ui::ui::{ColorPickerDialog, SampleSize, SampleSource};
use serde_json::json;

use super::*;
use crate::dialogs::canvas_input::arm_dropper;
use crate::dialogs::testing::cancel;
use crate::state::Tool;

/// A 40 x 20 document with `tool` selected.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    crate::tool_memory::select(&mut app, tool);
    app
}

/// Opens the foreground picker and arms its canvas eyedropper, as the picker's first pass does.
fn open_armed(app: &mut PhotocraftApp) -> DialogId {
    let id = open(app, "foreground");
    arm_dropper(app, id, "foreground".into());
    id
}

/// The picker's part of one app pass.
fn pass(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    take(app, &ctx);
}

/// The key of the held tool letter comes up.
fn release_v(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::spring_tools::released(app, 'v', 1.0);
    crate::spring_tools::tick(app, &ctx);
}

#[test]
fn the_picker_keeps_a_brush_preset_highlight_until_a_tool_is_chosen() {
    let mut app = app(Tool::Brush);
    let name = "Picker highlight Brush";
    app.run("tool.presets.new", json!({"name": name, "tool": "brush", "options": {}})).unwrap();
    app.ui.presets_ui.selected.insert("toolPresets".into(), name.into());
    let highlighted = |app: &PhotocraftApp| app.ui.presets_ui.selected.get("toolPresets").map(String::as_str) == Some(name);
    let id = open_armed(&mut app);
    assert_eq!(app.ui.tool, Tool::Eyedropper);
    assert!(highlighted(&app));
    // A pen's temporary eraser can itself stand in for the picker's Eyedropper.
    app.stylus.tool_before_eraser = Some(Tool::Eyedropper);
    app.ui.tool = Tool::Eraser;
    crate::tool_memory::ended_by_tool(&mut app);
    assert!(highlighted(&app));
    app.ui.tool = Tool::Eyedropper;
    app.stylus.tool_before_eraser = None;
    cancel(&mut app, id).unwrap();
    assert_eq!(app.ui.tool, Tool::Brush);
    assert!(highlighted(&app));

    let id = open_armed(&mut app);
    crate::tool_memory::select(&mut app, Tool::Eyedropper);
    assert!(!app.ui.presets_ui.selected.contains_key("toolPresets"));
    cancel(&mut app, id).unwrap();
    assert_eq!(app.ui.tool, Tool::Eyedropper);
}

/// A picker opened with the Eyedropper already active leaves it active after it closes, and does not take a tool chosen
/// afterwards back to the Eyedropper.
#[test]
fn an_eyedropper_already_active_stays_until_another_tool_is_chosen() {
    let mut app = app(Tool::Eyedropper);
    let id = open_armed(&mut app);
    pass(&mut app);
    cancel(&mut app, id).unwrap();
    assert_eq!(app.ui.tool, Tool::Eyedropper);

    let id = open_armed(&mut app);
    crate::tool_memory::select(&mut app, Tool::Move);
    pass(&mut app);
    assert_eq!(app.ui.tool, Tool::Move, "the chosen Move tool stays while the picker is open");
    cancel(&mut app, id).unwrap();
    assert_eq!(app.ui.tool, Tool::Move, "and after it closes");
}

/// The Eyedropper chosen while the picker is open (after another tool) stays when it closes: the tool the picker
/// replaced does not come back over the user's choice. A letter tap sets the tool itself instead of going through
/// `tool_memory::select`, and the picker sees it on its next pass.
#[test]
fn an_eyedropper_chosen_or_tapped_while_open_stays_after_close() {
    let mut app = app(Tool::Brush);
    let id = open_armed(&mut app);
    assert_eq!(app.ui.tool, Tool::Eyedropper);
    crate::tool_memory::select(&mut app, Tool::Move);
    crate::tool_memory::select(&mut app, Tool::Eyedropper);
    cancel(&mut app, id).unwrap();
    assert_eq!(app.ui.tool, Tool::Eyedropper, "the explicit choice stands");

    crate::tool_memory::select(&mut app, Tool::Brush);
    let id = open_armed(&mut app);
    app.ui.tool = Tool::Move;
    pass(&mut app);
    app.ui.tool = Tool::Eyedropper;
    pass(&mut app);
    cancel(&mut app, id).unwrap();
    assert_eq!(app.ui.tool, Tool::Eyedropper, "the tapped Eyedropper stands");
}

/// A click on the image samples into the foreground picker with the Eyedropper's Sample: Current Layer picks the
/// selected layer's colour where a layer above covers it. The foreground stays until OK. A picker other than the
/// foreground or background one (the Note tool's colour) samples every layer whatever Sample says, and keeps the tool.
#[test]
fn only_the_tool_colour_pickers_sample_with_the_eyedroppers_sample_setting() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 20, "background": "transparent"})).unwrap();
    let below = app.run("shape.create", json!({"kind": "rect", "rect": [0, 0, 40, 20], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [0, 0, 40, 20], "fill": "#00ff00"})).unwrap();
    app.run("layer.select", json!({"layer": below})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Brush);
    app.ui.tool_options.eyedropper.size = SampleSize::Point;
    app.ui.tool_options.eyedropper.source = SampleSource::Current;
    let foreground = app.session.tools.foreground;
    let id = open(&mut app, "foreground");
    crate::canvas::testing::clear_of_dialogs(&mut app, [10.0, 10.0]);
    crate::canvas::testing::click(&mut app, [10.0, 10.0], egui::Modifiers::NONE);
    assert_eq!(app.ui.tool, Tool::Eyedropper);
    assert_eq!(rgb_hex(testing::current(&app, id).expect("the picker is open").color), "#ff0000", "the selected layer's colour");
    assert_eq!(app.session.tools.foreground, foreground, "only OK sets the foreground");
    cancel(&mut app, id).unwrap();

    let id = open_for(&mut app, "Note Color", Srgba::from_rgb_array([0.0, 0.0, 0.0]), None, PickTarget::NoteColor);
    crate::canvas::testing::clear_of_dialogs(&mut app, [12.0, 10.0]);
    crate::canvas::testing::click(&mut app, [12.0, 10.0], egui::Modifiers::NONE);
    assert_eq!(app.ui.tool, Tool::Brush, "the Note colour picker keeps the tool");
    assert_eq!(rgb_hex(testing::current(&app, id).expect("the picker is open").color), "#00ff00", "the composite colour");
}

/// A Move drag that runs when the picker opens keeps the Move tool to its release (switching would cancel the drag);
/// the Eyedropper is current from the pass after, and the Move tool comes back when the picker closes.
#[test]
fn a_running_drag_keeps_its_tool_until_the_release() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Move);
    crate::canvas::testing::clear_of_dialogs(&mut app, [10.0, 10.0]);
    crate::canvas::testing::press(&mut app, [10.0, 10.0], egui::Modifiers::NONE);
    crate::canvas::testing::move_to(&mut app, [12.0, 11.0], egui::Modifiers::NONE);
    assert!(crate::canvas::testing::in_gesture(&app));
    let id = open(&mut app, "foreground");
    crate::canvas::testing::frame(&mut app);
    assert_eq!(app.ui.tool, Tool::Move, "the drag keeps its tool");
    crate::canvas::testing::release(&mut app, [14.0, 12.0], egui::Modifiers::NONE);
    crate::canvas::testing::frame(&mut app);
    assert_eq!(app.ui.tool, Tool::Eyedropper, "the Eyedropper after the release");
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, id);
    crate::canvas::testing::frame(&mut app);
    assert!(app.framework.dialogs.get_by_id::<ColorPickerDialog>(id).is_none());
    assert_eq!(app.ui.tool, Tool::Move);
}

/// While type is being edited the picker leaves the Type tool: another tool would commit the edit.
#[test]
fn a_type_edit_keeps_the_type_tool() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Type);
    let layer = app.run("type.create", json!({"text": "Hello", "color": "#000000", "size": 24, "x": 20, "y": 50})).unwrap()["layer"].as_u64().unwrap();
    app.ui.text_edit =
        Some(crate::state::TextEdit { layer, document: None, caret: 0, anchor: 0, session: "s".into(), created: false, mask: false, mask_start_mode: None });
    let id = open_armed(&mut app);
    pass(&mut app);
    assert_eq!(app.ui.tool, Tool::Type);
    assert!(app.ui.text_edit.is_some(), "the edit goes on");
    cancel(&mut app, id).unwrap();
    assert_eq!(app.ui.tool, Tool::Type);
}

/// A tool letter held down while the picker is open (a temporary tool) and still down when the picker closes: on the
/// key's release the tool from before the picker comes back, not the Eyedropper the letter was pressed over.
#[test]
fn a_letter_held_through_the_close_gives_back_the_tool_from_before_the_picker() {
    let mut app = app(Tool::Brush);
    let id = open_armed(&mut app);
    assert_eq!(app.ui.tool, Tool::Eyedropper);
    // V held: the Move tool springs in over the Eyedropper.
    app.ui.tool = Tool::Move;
    app.ui.spring = Some(crate::spring_tools::Spring {
        previous: Tool::Eyedropper,
        tool: Tool::Move,
        keys: vec!['v'],
        commands: vec![],
        since: 0.0,
        up: None,
        used: true,
        released: false,
        commits_pencil_normal: false,
    });
    pass(&mut app);
    assert_eq!(app.ui.tool, Tool::Move, "the held letter's tool while the picker is open");
    cancel(&mut app, id).unwrap();
    assert_eq!(app.ui.tool, Tool::Move, "still held: the temporary tool stays");
    release_v(&mut app);
    assert_eq!(app.ui.tool, Tool::Brush, "the release gives back the tool from before the picker");
}

/// The same with the pen's eraser end over the picker's Eyedropper: the tip gives back the tool from before the picker.
#[test]
fn the_pen_eraser_through_the_close_gives_back_the_tool_from_before_the_picker() {
    let mut app = app(Tool::Brush);
    let id = open_armed(&mut app);
    assert_eq!(app.ui.tool, Tool::Eyedropper);
    app.stylus.tool_before_eraser = Some(Tool::Eyedropper);
    app.ui.tool = Tool::Eraser;
    pass(&mut app);
    cancel(&mut app, id).unwrap();
    assert_eq!(app.ui.tool, Tool::Eraser, "the eraser end is still down");
    assert_eq!(app.stylus.tool_before_eraser, Some(Tool::Brush), "the tip gives back the Brush");
}

/// A tool letter held when the picker opens (Brush selected, V held: Move for now): the picker replaces the selected
/// Brush, not the temporary Move, so Brush comes back when it closes, whether the letter came up before or not.
#[test]
fn a_letter_held_when_the_picker_opens_gives_back_the_selected_tool() {
    for release_first in [true, false] {
        let mut app = app(Tool::Brush);
        app.ui.tool = Tool::Move;
        app.ui.spring = Some(crate::spring_tools::Spring {
            previous: Tool::Brush,
            tool: Tool::Move,
            keys: vec!['v'],
            commands: vec![],
            since: 0.0,
            up: None,
            used: true,
            released: false,
            commits_pencil_normal: false,
        });
        let id = open_armed(&mut app);
        assert_eq!(app.ui.tool, Tool::Eyedropper, "release first {release_first}: the Eyedropper while open");
        if release_first {
            release_v(&mut app);
            assert_eq!(app.ui.tool, Tool::Eyedropper, "the release leaves the picker's Eyedropper");
        }
        cancel(&mut app, id).unwrap();
        if !release_first {
            release_v(&mut app);
        }
        assert_eq!(app.ui.tool, Tool::Brush, "release first {release_first}: the selected Brush comes back, not the held Move");
    }
}
