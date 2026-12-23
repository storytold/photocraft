//! A group's tile in the Layers panel: its folder glyph stands on the row with no box behind it and no frame round it,
//! so a group reads apart from the layers inside it, while its mask thumbnail and a layer's picture keep their frames
//! (#8451).

use craft::layers::ui::tree::LayerPart;
use craft::ui::list::ThumbSize;
use egui::epaint::Shape;
use egui::{Rect, TextureId};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness, thumb};

/// How far past a cell's edge a box drawn for the cell may reach.
const EDGE: f32 = 1.0;
/// The least share of a cell's inside a fill must cover to be a box behind the whole cell, not a mark on it.
const BOX_SHARE: f32 = 0.9;
/// The width of a slot's frame: a box is filled inside it, so it is that much smaller than the cell on each side.
const FRAME_WIDTH: f32 = 1.0;
/// How far outside a cell the frame of its slot may stand.
const FRAME_REACH: f32 = 4.0;

/// 200 x 150 with the white Background, "Folder B", a group with a layer mask, and "Inside", an empty layer, active,
/// at large thumbnails: the group is neither active nor selected, so no target line runs round its tile.
fn group_with_mask() -> H {
    let mut s = Session::new();
    // No update check: its prompt is modal and would cover the panel.
    s.execute("prefs.set", json!({"path": "general.automaticallyCheckUpdates", "value": false})).unwrap();
    s.execute("file.new", json!({"width": 200, "height": 150})).unwrap();
    let group = s.execute("layer.new.group", json!({"name": "Folder B"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerMask.revealAll", json!({"layer": group})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Inside"})).unwrap();
    let mut h = harness(s);
    h.state_mut().ui.layers_settings.options.thumbnail_size = ThumbSize::Large;
    h.run_steps(12);
    h
}

/// What the last frame painted at a cell.
#[derive(Debug, Default)]
struct Painted {
    /// A fill covers the whole cell (a box behind it).
    boxed: bool,
    /// A glyph (a textured mesh) sits on it.
    glyph: bool,
    /// A stroked rect runs round the cell (a frame).
    framed: bool,
}

/// What the last frame painted at `cell`.
fn painted_at(h: &H, cell: Rect) -> Painted {
    fn walk(shape: &Shape, cell: Rect, found: &mut Painted) {
        let room = cell.expand(EDGE);
        let box_area = cell.shrink(FRAME_WIDTH).area() * BOX_SHARE;
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, cell, found)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| walk(&clipped.shape, cell, found)),
            Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() => {
                found.glyph |= room.contains_rect(mesh.calc_bounds());
            }
            Shape::Mesh(mesh) => {
                let bounds = mesh.calc_bounds();
                found.boxed |= mesh.vertices.iter().any(|v| v.color.a() > 0) && room.contains_rect(bounds) && bounds.area() >= box_area;
            }
            Shape::Rect(rect) => {
                found.boxed |= rect.fill.a() > 0 && room.contains_rect(rect.rect) && rect.rect.area() >= box_area;
                found.framed |= !rect.stroke.is_empty() && rect.rect.expand(EDGE).contains_rect(cell) && cell.expand(FRAME_REACH).contains_rect(rect.rect);
            }
            _ => {}
        }
    }
    let mut found = Painted::default();
    h.output().shapes.iter().for_each(|clipped| walk(&clipped.shape, cell, &mut found));
    found
}

/// The group's tile shows its folder glyph alone: nothing fills the tile behind it and no frame runs round it. The
/// Background's picture keeps its frame, which shows the check sees frames.
#[test]
fn a_groups_folder_glyph_has_no_box_and_no_frame() {
    let h = group_with_mask();
    let folder = thumb(&h, "Folder B", LayerPart::Pixels);
    let painted = painted_at(&h, folder);
    assert!(painted.glyph, "the group's tile {folder:?} shows its folder glyph: {painted:?}");
    assert!(!painted.boxed, "nothing fills the group's tile {folder:?} behind its glyph");
    assert!(!painted.framed, "no frame runs round the group's tile {folder:?}");

    let background = thumb(&h, "Background", LayerPart::Pixels);
    assert!(painted_at(&h, background).framed, "the Background's picture {background:?} keeps its frame");
}

/// The group keeps its tile and its layer mask thumbnail after it, framed as a mask's is, so the mask still has a place
/// to target and click.
#[test]
fn a_group_keeps_its_framed_mask_thumbnail_after_its_tile() {
    let h = group_with_mask();
    let folder = thumb(&h, "Folder B", LayerPart::Pixels);
    let mask = thumb(&h, "Folder B", LayerPart::LayerMask);
    assert!(mask.min.x >= folder.max.x, "the mask thumbnail {mask:?} follows the group's tile {folder:?}");
    assert!(painted_at(&h, mask).framed, "the group's mask thumbnail {mask:?} keeps its frame");
}
