//! #12837, #12753: with the Freeform and the Curvature Pen a right-click on the canvas opens the Pen's
//! path menu, headed on an anchor or a segment by the same point entry the anchor tools get.

use super::delete_anchor_menu_tests::delete_the_corner;
use super::pen_free_transform_label_tests::transform_row;
use super::tests::{app, open_here};
use crate::state::Tool;

#[test]
fn an_anchor_heads_it_with_delete_anchor_point() {
    delete_the_corner(Tool::FreeformPen);
}

#[test]
fn an_anchor_heads_the_curvature_pens_menu_too() {
    delete_the_corner(Tool::CurvaturePen);
}

#[test]
fn shape_mode_keeps_opening_no_menu() {
    let mut app = app();
    app.ui.tool_options.vector_mode = craft::draw::ui::VectorMode::Shape;
    for tool in [Tool::FreeformPen, Tool::CurvaturePen] {
        app.ui.tool = tool;
        assert!(!open_here(&mut app, tool, [16.0, 16.0]), "{tool:?}: Shape mode was not measured: no menu");
    }
}

/// `pen_free_transform_label_tests` has the row while a path is drawn.
#[test]
fn with_no_path_the_transform_row_reads_free_transform() {
    assert_eq!(transform_row(app(), Tool::FreeformPen), ("Free Transform", false));
}
