//! #26023: Edit › Presets › Preset Manager… opens on Contours with nothing selected, Ctrl+1 / Ctrl+2 show Contours and
//! Tools while it is the top dialog, and each Tools row shows its tool's icon.

use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use craft::ui::runtime::commands::CommandRef;
use egui::{Rect, Shape, TextureId};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_engine::presets::{PresetsExt as _, tools::ToolPreset};
use serde_json::json;

use super::{Manager, open_manager};
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use crate::panels::preset_browser::ToolPresetsCommand;
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

const CROP: &str = "Test crop preset";
const BRUSH: &str = "Test brush preset";

/// The app with two tool presets of different tools and the Preset Manager open.
fn opened() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.session.presets_mut().tool_presets =
        [(CROP, "crop"), (BRUSH, "brush")].map(|(name, tool)| ToolPreset { name: name.into(), tool: tool.into(), options: json!({}) }).into();
    let mut h = app_harness(app);
    open_manager(h.state_mut());
    h.run_steps(4);
    h
}

fn kind(h: &H) -> String {
    h.state().framework.dialogs.get::<Manager>().expect("the manager is open").kind().clone()
}

fn key(h: &mut H, chord: &str) {
    let keys = crate::shortcuts::parse(chord).expect("a chord");
    tap(h, keys.logical_key, keys.modifiers);
}

#[test]
fn the_kind_keys_switch_the_list_while_the_manager_is_on_top() {
    let mut h = opened();
    assert_eq!(kind(&h), "contours");
    key(&mut h, "Cmd+2");
    assert_eq!(kind(&h), "tools");
    assert!(h.query_by_label_contains(CROP).is_some(), "the list follows the kind");
    key(&mut h, "Cmd+1");
    assert_eq!(kind(&h), "contours");
    assert!(h.query_by_label_contains(CROP).is_none() && h.query_by_label("Gaussian").is_some());

    // A dialog over the manager keeps the keys from it.
    h.state_mut().framework.dialogs.open(StandardPrompt::custom("Over the manager"));
    h.run_steps(4);
    key(&mut h, "Cmd+2");
    assert_eq!(kind(&h), "contours");
}

#[test]
fn it_opens_on_contours_with_nothing_selected_also_after_tools() {
    let mut h = opened();
    key(&mut h, "Cmd+2");
    let id = h.state().framework.dialogs.get::<Manager>().unwrap().id();
    h.state_mut().framework.dialogs.close_by_id(id);
    h.run_steps(4);
    open_manager(h.state_mut());
    h.run_steps(4);
    assert_eq!(kind(&h), "contours");
    for name in ["Linear", "Cone", "Sawtooth 1"] {
        let row = h.query_by_label(name);
        assert!(row.is_none_or(|row| row.accesskit_node().is_selected() != Some(true)), "{name} is not selected");
    }
    assert!(h.query_by_label("Linear").is_some(), "the first contour is listed");
}

/// autocraft-bot (#17815): the Tool Presets menu's Preset Manager… opens on Tools, the Edit menu's on Contours.
#[test]
fn the_tool_presets_menu_opens_it_on_tools() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let mut h = app_harness(app);
    let ctx = h.ctx.clone();
    let from_panel = CommandRef::from(ToolPresetsCommand::PresetManager);
    assert!(crate::panels::registry::run_fired(h.state_mut(), &ctx, &from_panel), "the entry belongs to the panel");
    assert_eq!(kind(&h), "tools");
    h.run_steps(4);
    let first = h.state().session.presets().tool_presets[0].name.clone();
    assert!(h.query_by_label_contains(&first).is_some(), "{first} is listed");

    let id = h.state().framework.dialogs.get::<Manager>().unwrap().id();
    h.state_mut().framework.dialogs.close_by_id(id);
    h.run_steps(4);
    crate::menus::invoke(h.state_mut(), &ctx, "edit.presets.presetManager", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(kind(&h), "contours");
}

/// The picture a shape paints inside `row`: its texture and the region of it (icons share atlas pages).
fn glyph(shape: &Shape, row: Rect) -> Option<(TextureId, [u32; 4])> {
    match shape {
        Shape::Vec(shapes) => shapes.iter().find_map(|shape| glyph(shape, row)),
        Shape::PaintChunk(shapes) => shapes.iter().find_map(|shape| glyph(&shape.shape, row)),
        Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() && row.contains(mesh.calc_bounds().center()) => {
            let uv = mesh.vertices.iter().fold(Rect::NOTHING, |r, v| r.union(Rect::from_min_max(v.uv, v.uv)));
            Some((mesh.texture_id, [uv.min.x, uv.min.y, uv.max.x, uv.max.y].map(f32::to_bits)))
        }
        _ => None,
    }
}

#[test]
fn each_tools_row_shows_its_tools_icon() {
    let mut h = opened();
    key(&mut h, "Cmd+2");
    h.run_steps(4);
    let [crop, brush] = [CROP, BRUSH].map(|name| {
        let row = h.query_by_label_contains(name).expect("the preset is listed").rect();
        h.output().shapes.iter().rev().find_map(|shape| glyph(&shape.shape, row)).unwrap_or_else(|| panic!("{name} shows an icon"))
    });
    assert_ne!(crop, brush, "two tools, two icons");
}
