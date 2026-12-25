//! #28229: the New Brush dialog offers Include Color with the Brush, the Pencil and the Mixer Brush only, indented
//! under Include Tool Settings and there only while that is on.

use egui::Rect;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::new_layer_ui::testing::{set, top};
use crate::state::Tool;
use crate::{PhotocraftApp, dialogs::brush_preset_dialog};

type App = Harness<'static, Box<PhotocraftApp>>;

const TOOL_SETTINGS: &str = "Include Tool Settings";
const COLOR: &str = "Include Color";

fn harness() -> App {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default())
    });
    h.run_steps(6);
    h
}

fn open_with(h: &mut App, tool: Tool) {
    h.state_mut().ui.tool = tool;
    brush_preset_dialog::open(h.state_mut(), None);
    h.run_steps(6);
}

fn cancel(h: &mut App) {
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
}

/// Where the checkbox `name` is, if the dialog has it.
fn row(h: &App, name: &str) -> Option<Rect> {
    h.query_by_role_and_label(Role::CheckBox, name).map(|node| node.rect())
}

fn click(h: &mut App, name: &str) {
    h.get_by_role_and_label(Role::CheckBox, name).click();
    h.run_steps(6);
}

#[test]
fn only_the_tools_that_paint_the_foreground_have_the_row() {
    let mut h = harness();
    for tool in [Tool::Brush, Tool::Pencil, Tool::MixerBrush] {
        open_with(&mut h, tool);
        let parent = row(&h, TOOL_SETTINGS).expect("Include Tool Settings");
        let color = row(&h, COLOR).unwrap_or_else(|| panic!("{tool:?} has Include Color"));
        assert!(color.left() > parent.left() && color.top() >= parent.bottom(), "{tool:?}: indented below {parent:?}: {color:?}");
        cancel(&mut h);
    }
    for tool in [
        Tool::Eraser,
        Tool::CloneStamp,
        Tool::PatternStamp,
        Tool::HistoryBrush,
        Tool::ArtHistoryBrush,
        Tool::Blur,
        Tool::Sharpen,
        Tool::Smudge,
        Tool::Dodge,
        Tool::Burn,
        Tool::Sponge,
    ] {
        open_with(&mut h, tool);
        assert!(row(&h, TOOL_SETTINGS).is_some(), "{tool:?}: the dialog is open");
        assert!(row(&h, COLOR).is_none(), "{tool:?} has no Include Color");
        cancel(&mut h);
    }
}

#[test]
fn include_tool_settings_hides_the_row_and_brings_it_back_as_it_was() {
    let mut h = harness();
    open_with(&mut h, Tool::Brush);
    click(&mut h, COLOR);
    // From the first box to OK: the part of the dialog the row stands in.
    let height = |h: &App| h.get_by_role_and_label(Role::Button, "OK").rect().bottom() - row(h, "Capture Brush Size in Preset").unwrap().top();
    let tall = height(&h);

    click(&mut h, TOOL_SETTINGS);
    assert!(row(&h, COLOR).is_none(), "hidden, not greyed");
    assert!(height(&h) < tall, "the dialog gets shorter: {} from {tall}", height(&h));

    click(&mut h, TOOL_SETTINGS);
    let color = h.get_by_role_and_label(Role::CheckBox, COLOR).accesskit_node().toggled();
    assert_eq!(color, Some(Toggled::True), "back with its state");
}

#[test]
fn a_preset_made_with_a_tool_without_the_row_keeps_the_foreground() {
    let mut h = harness();
    h.state_mut().run("tools.setColors", json!({"foreground": [1.0, 0.0, 0.0, 1.0]})).unwrap();
    open_with(&mut h, Tool::Eraser);
    let id = top(h.state());
    set(h.state_mut(), id, "name", json!("Mine")).unwrap();
    assert!(set(h.state_mut(), id, "color", json!(true)).is_err(), "automation cannot tick a box that is not there");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);

    let blue = [0.0, 0.0, 1.0, 1.0];
    h.state_mut().run("tools.setColors", json!({"foreground": blue})).unwrap();
    h.state_mut().run("tools.setBrush", json!({"preset": "Mine"})).unwrap();
    assert_eq!(h.state().session.tools.foreground, blue);
}
