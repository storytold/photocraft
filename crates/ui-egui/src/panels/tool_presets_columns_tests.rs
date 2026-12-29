//! #19844: a wide Tool Presets list lays its rows out in columns of fixed-width cells instead of one very wide column.
//! Narrower than two cells and the gap, the rows fill the width as before. From there the cells keep their width, sit
//! left-aligned and fill a column as tall as the list shows before the next one: 21 presets in 12 visible rows give
//! 2 columns (12 + 9), in 5 visible rows 3 columns of 7, and a list tall enough for every row one column of the cell
//! width. The keyboard and the reading order follow that flow.

use egui::accesskit::Role;
use egui::{Key, Rect, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};
use serde_json::json;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

const PRESETS: usize = 21;

fn name(at: usize) -> String {
    format!("Column fixture {:02}", at + 1)
}

/// The Tool Presets panel alone in a `size` window, over 21 Brush tool presets, every tool's presets listed.
fn panel(size: Vec2, style: ToolPresetsListStyle) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.session.presets_mut().tool_presets = (0..PRESETS).map(|at| ToolPreset { name: name(at), tool: "brush".into(), options: json!({}) }).collect();
    remember_current_tool_only(&mut app, false);
    remember_tool_presets_list_style(&mut app, style);
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(size).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            crate::i18n::with_language(crate::i18n::Lang::EN, || tool_presets_panel(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(6);
    h
}

/// The rects of the rows the list shows, by preset (`None`: scrolled out of view).
fn rows(h: &H) -> Vec<Option<Rect>> {
    (0..PRESETS).map(|at| h.query_by_label_contains(&name(at)).map(|node| node.rect())).collect()
}

/// The list's view: the rect of the list node that holds the rows.
fn view(h: &H) -> Rect {
    let first = name(0);
    let row = h.query_by_label_contains(&first).expect("the first row is shown");
    let mut node = row.parent();
    while let Some(at) = node {
        if matches!(at.accesskit_node().role(), Role::ListBox | Role::List | Role::Tree) {
            return at.rect();
        }
        node = at.parent();
    }
    panic!("the rows sit in a list");
}

/// The presets that head a column, in order: the ones whose rows sit as high as the first one.
fn heads(rows: &[Option<Rect>]) -> Vec<usize> {
    let top = rows[0].expect("the first row is shown").top();
    (0..PRESETS).filter(|&at| rows[at].is_some_and(|rect| (rect.top() - top).abs() < 0.5)).collect()
}

/// How tall the window is for the list to show `visible` whole rows under `style`, from a probe of its row pitch and
/// of the room the panel takes around the list.
fn height_for(style: ToolPresetsListStyle, visible: usize) -> f32 {
    let size = vec2(300.0, 400.0);
    let h = panel(size, style);
    let rows = rows(&h);
    let (first, second) = (rows[0].expect("row 1"), rows[1].expect("row 2"));
    let pitch = second.top() - first.top();
    assert!(pitch > 0.0, "the narrow list stacks its rows: {first:?} {second:?}");
    let around = size.y - view(&h).height();
    around + pitch * (visible as f32 + 0.5)
}

#[test]
fn a_list_narrower_than_two_cells_fills_its_width_with_one_column() {
    let height = height_for(ToolPresetsListStyle::SmallList, 12);
    for width in [220.0, 300.0] {
        let h = panel(vec2(width, height), ToolPresetsListStyle::SmallList);
        let (rows, view) = (rows(&h), view(&h));
        let first = rows[0].expect("row 1");
        assert_eq!(heads(&rows), [0], "width {width}: one column");
        assert!(first.width() >= view.width() - 20.0, "width {width}: the rows fill the list: {first:?} in {view:?}");
    }
}

#[test]
fn a_wide_list_fills_fixed_cells_column_by_column() {
    let style = ToolPresetsListStyle::SmallList;
    // 12 visible rows: two columns, 12 then 9, whether the list is a little or much wider than two cells.
    let twelve = height_for(style, 12);
    let mut cells = Vec::new();
    for width in [420.0, 780.0] {
        let h = panel(vec2(width, twelve), style);
        let (rows, view) = (rows(&h), view(&h));
        assert_eq!(heads(&rows), [0, 12], "width {width}: two columns of 12, then 9");
        let rects: Vec<Rect> = rows.iter().map(|rect| rect.expect("every row is shown")).collect();
        let first = rects[0];
        assert!(first.width() < view.width() / 2.0, "width {width}: the cells keep their width: {first:?} in {view:?}");
        assert!((first.left() - view.left()).abs() < (rects[12].left() - view.left()), "width {width}: left-aligned");
        assert!(rects.iter().all(|rect| (rect.width() - first.width()).abs() < 0.5), "width {width}: one cell width");
        assert!((1..12).all(|at| rects[at].left() == first.left() && rects[at].top() > rects[at - 1].top()), "width {width}: down the first column");
        assert!(rects[12].left() > first.right() && (13..PRESETS).all(|at| rects[at].left() == rects[12].left()), "width {width}");
        if width > 700.0 {
            assert!(view.right() - rects[12].right() > first.width(), "width {width}: room for a third column stays empty");
        }
        cells.push(first.width());
    }
    // The cut of a long name depends on the cell alone: the same cell at every width cuts it at the same place.
    assert!((cells[0] - cells[1]).abs() < 0.5, "the cells are as wide at any list width: {cells:?}");

    // 5 visible rows: three columns of seven.
    let h = panel(vec2(780.0, height_for(style, 5)), style);
    assert_eq!(heads(&rows(&h)), [0, 7, 14], "three columns of 7");

    // Tall enough for every row: one column at the cell width, not stretched.
    let h = panel(vec2(780.0, height_for(style, PRESETS + 3)), style);
    let (rows, view) = (rows(&h), view(&h));
    assert_eq!(heads(&rows), [0], "one column");
    let first = rows[0].expect("row 1");
    assert!((first.width() - cells[0]).abs() < 0.5 && first.width() < view.width() / 2.0, "the column keeps the cell width: {first:?}");
}

#[test]
fn the_views_flow_into_their_own_cell_widths() {
    let width = |style: ToolPresetsListStyle| {
        let h = panel(vec2(780.0, height_for(style, 8)), style);
        let rows = rows(&h);
        assert!(heads(&rows).len() > 1, "{style:?} flows into columns");
        rows[0].expect("row 1").width()
    };
    let (text, small, large) = (width(ToolPresetsListStyle::TextOnly), width(ToolPresetsListStyle::SmallList), width(ToolPresetsListStyle::LargeList));
    assert!(text < small && small < large, "Text Only cells are the narrowest, Large List the widest: {text} {small} {large}");
}

#[test]
fn the_keyboard_and_the_reading_order_follow_the_columns() {
    let mut h = panel(vec2(420.0, height_for(ToolPresetsListStyle::SmallList, 12)), ToolPresetsListStyle::SmallList);
    let mut order: Vec<String> = h
        .query_all_by_label_contains("Column fixture ")
        .filter_map(|node| node.accesskit_node().label())
        .filter_map(|label| (0..PRESETS).find(|&at| label.starts_with(&name(at))).map(name))
        .collect();
    order.dedup();
    assert_eq!(order, (0..PRESETS).map(name).collect::<Vec<_>>(), "screen readers meet the rows column by column");

    let focused = |h: &H| (0..PRESETS).find(|&at| h.query_all_by_label_contains(&name(at)).any(|node| node.is_focused()));
    // A click leaves the keys with the canvas (#31171); Shift+Tab from the footer's check box reaches the list on the
    // selected row.
    let reach = |h: &mut H, at: usize| {
        h.query_all_by_label_contains(&name(at)).next().expect("the row is shown").click();
        h.run_steps(4);
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Current Tool Only").focus();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::SHIFT, Key::Tab);
        h.run_steps(4);
        assert_eq!(focused(h), Some(at), "Tab reaches the selected row");
    };
    reach(&mut h, 1);
    h.key_press(Key::ArrowRight);
    h.run_steps(4);
    assert_eq!(focused(&h), Some(13), "Right goes to the same row of the next column");
    h.key_press(Key::ArrowLeft);
    h.run_steps(4);
    assert_eq!(focused(&h), Some(1), "Left comes back");

    reach(&mut h, 11);
    h.key_press(Key::ArrowDown);
    h.run_steps(4);
    assert_eq!(focused(&h), Some(12), "Down at the foot of a column goes on to the top of the next");
}
