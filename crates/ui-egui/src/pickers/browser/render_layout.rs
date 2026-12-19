//! Shared browser layout calculations and hierarchy-segment visibility rules.

use std::collections::BTreeSet;

use egui::{Rect, Sense, pos2, vec2};

use crate::pickers::browser::items::{item_grid_position, list_layout_geometry};
use crate::pickers::browser::projection::GroupRenderSegment;
use crate::pickers::browser::projection::GroupView;
const GRID_GAP: f32 = 0.0;

/// Geometry shared by every item in one rendered grid/list segment.
#[derive(Clone, Copy, Debug)]
pub(super) struct ItemGridLayout {
    pub(super) content_indent: f32,
    pub(super) display_mode: crate::pickers::state::PickerDisplayMode,
    pub(super) wrap_list: bool,
    pub(super) center_grid: bool,
    pub(super) max_grid_items: usize,
    pub(super) custom_item_size: Option<egui::Vec2>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ItemGrid {
    pub(super) area: Rect,
    cell: egui::Vec2,
    pub(super) columns: usize,
    rows: usize,
    pad: f32,
    center_offset: f32,
    gap: f32,
    origin_x: f32,
    column_major: bool,
    pub(super) item_count: usize,
    pub(super) list: bool,
}

impl ItemGrid {
    pub(super) fn cell_rect(self, index: usize) -> Rect {
        let (x, y) = item_grid_position(index, self.rows, self.columns, self.column_major);
        Rect::from_min_size(
            pos2(self.origin_x + self.pad + self.center_offset + x * (self.cell.x + self.gap), self.area.min.y + y * (self.cell.y + self.gap)),
            self.cell,
        )
    }
}

/// Visibility bookkeeping for one ordered pass over the projected render segments.
/// It owns the sets mutated while ancestors and collapsed folders are traversed.
pub(super) struct SegmentVisibilityState<'a> {
    pub(super) hidden_groups: &'a mut BTreeSet<String>,
    pub(super) hidden_folders: &'a mut BTreeSet<(String, Vec<String>)>,
    pub(super) expanded_groups: &'a mut BTreeSet<String>,
    pub(super) query_visible_groups: &'a BTreeSet<String>,
}

/// Apply the existing query, ancestor-collapse and folder-collapse rules to one render segment.
/// `None` means the segment is skipped; `Some(open)` preserves its existing expanded state.
pub(super) fn browser_segment_open(
    segment: &GroupRenderSegment,
    group: &GroupView,
    groups: &[GroupView],
    query: &str,
    parent_hidden: bool,
    group_is_open: bool,
    visibility: &mut SegmentVisibilityState<'_>,
) -> Option<bool> {
    let GroupRenderSegment { root_items, folder_path, item_indices, show_header, .. } = segment;
    let root_run_visible = *root_items
        && item_indices.iter().any(|(group_index, item_index)| {
            groups.get(*group_index).is_some_and(|source_group| {
                source_group.items.get(*item_index).is_some_and(|item| {
                    crate::pickers::search::item_visible_for_query(item, query, crate::pickers::search::group_matches_query(source_group, query))
                })
            })
        });
    if (*root_items && !root_run_visible) || (!*root_items && !visibility.query_visible_groups.contains(&group.name)) {
        return None;
    }
    if !*root_items && *show_header && parent_hidden {
        visibility.hidden_groups.insert(group.name.clone());
        return None;
    }
    if !*root_items && visibility.hidden_groups.contains(&group.name) && !*show_header {
        return None;
    }
    if !folder_path.is_empty()
        && (1..=folder_path.len()).any(|length| visibility.hidden_folders.contains(&(group.name.clone(), folder_path[..length].to_vec())))
    {
        return None;
    }
    // A non-empty query should reveal matching items even when their group was collapsed before the search began.
    let open = *root_items || !*show_header || !query.is_empty() || group_is_open;
    if !open {
        visibility.hidden_groups.insert(group.name.clone());
    } else {
        visibility.expanded_groups.insert(group.name.clone());
    }
    Some(open)
}

/// Allocate the item grid/list area and return the geometry shared by every item in this segment.
pub(super) fn allocate_browser_item_grid(ui: &mut egui::Ui, item_count: usize, layout: ItemGridLayout) -> ItemGrid {
    let ItemGridLayout { content_indent, display_mode, wrap_list, center_grid, max_grid_items, custom_item_size } = layout;
    let list = custom_item_size.is_none() && display_mode.uses_list_layout();
    let width = ui.available_width();
    let pad = content_indent;
    let gap = if list { 0.0 } else { GRID_GAP };
    let (cell, cols, rows) = if let Some(size) = custom_item_size {
        let cell = vec2(size.x.min((width - pad).max(0.0)), size.y.max(1.0));
        let capacity = ((width - pad + gap) / (cell.x + gap)).floor().max(1.0) as usize;
        // Custom-sized cards still form a normal left-aligned grid. `center_grid` controls only
        // horizontal centering; it must not collapse the grid to a single column.
        let cols = capacity.min(max_grid_items.max(1));
        (cell, cols, item_count.div_ceil(cols))
    } else if list {
        let row_height = display_mode.item_height();
        list_layout_geometry(width, content_indent, row_height, wrap_list, display_mode.list_width(), item_count)
    } else {
        let size = display_mode.item_height();
        let cell = vec2(size, size);
        let capacity = ((width - pad + gap) / (cell.x + gap)).floor().max(1.0) as usize;
        let cols = capacity;
        (cell, cols, item_count.div_ceil(cols))
    };
    let grid_width = cols as f32 * cell.x + cols.saturating_sub(1) as f32 * gap;
    let center_offset = if !list && center_grid { ((width - pad - grid_width).max(0.0)) * 0.5 } else { 0.0 };
    // Reserve the exact grid height: the extra two pixels here used to accumulate with row
    // spacing and leave uneven vertical gaps.
    let grid_height = if rows == 0 { 0.0 } else { rows as f32 * cell.y + rows.saturating_sub(1) as f32 * gap };
    let (area, _) = ui.allocate_exact_size(vec2(width, grid_height), Sense::hover());
    // The clip may be the full app viewport when the variable-size brush cards sit inside an egui
    // Area. Anchor those cards to their allocated content origin, not that broader clip, or they
    // are painted and hit-tested outside the popup. Other browsers retain their header-aligned origin.
    let origin_x = if custom_item_size.is_some() { area.left() + 1.0 } else { ui.clip_rect().left() + 1.0 };
    // Wrapped list mode flows down columns, but custom-sized cards (such as brush presets) are
    // always thumbnail grids and must flow left-to-right before starting the next row.
    ItemGrid { area, cell, columns: cols, rows, pad, center_offset, gap, origin_x, column_major: list && wrap_list, item_count, list }
}
