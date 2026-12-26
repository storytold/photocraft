//! Edit › Keyboard Shortcuts › Tools lists the tools in the default toolbar's order, each with its toolbar icon, as the
//! reference application does (#25168). The tool rail's other keys (colour and fill keys, a group's next tool, held
//! tools) stay in the category, after the tools, and the search still finds them.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable as _, by};

use super::shortcut_capture_tests::harness;
use super::shortcuts::{TOOL_AREA, category_of, search, set_area};
use crate::PhotocraftApp;
use crate::panels::toolbar::TOOL_SECTIONS;

fn label(n: &egui_kittest::Node<'_>) -> String {
    n.accesskit_node().label().map(|l| l.to_string()).unwrap_or_default()
}

/// Opens the dialog on Tools and lets it settle.
fn open_tools() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness();
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    h.run_steps(5);
    let ctx = h.ctx.clone();
    set_area(h.state_mut(), &ctx, TOOL_AREA).unwrap_or_else(|e| panic!("Tools: {e}"));
    h.run_steps(3);
    h
}

/// The command names the table shows, top to bottom.
fn rows(h: &mut Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    h.run_steps(2);
    h.query_all(by().role(Role::Row)).map(|n| label(&n)).collect()
}

fn find(h: &mut Harness<'_, Box<PhotocraftApp>>, text: &str) -> Vec<String> {
    let ctx = h.ctx.clone();
    search(h.state_mut(), &ctx, text).unwrap_or_else(|e| panic!("the search field: {e}"));
    rows(h)
}

/// The Tools rows the dialog's keymap holds that select no tool: the rail's other keys.
fn other_keys(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    let session = h.state().prefs_rt.shortcuts.as_ref().expect("the dialog is open");
    session
        .keymap
        .catalog()
        .iter()
        .filter(|b| category_of(b) == TOOL_AREA && crate::tool_shortcuts::tool(&b.command.id).is_none())
        .map(|b| b.label.to_string())
        .collect()
}

/// The first screen of Tools is the default toolbar from its top: Move, Artboard, the marquees, the lassos, ...
#[test]
fn tools_are_listed_in_the_default_toolbar_order() {
    let mut h = open_tools();
    let shown = rows(&mut h);
    let toolbar: Vec<&str> = TOOL_SECTIONS.iter().flat_map(|s| s.iter()).flat_map(|slot| slot.iter()).map(|t| t.label()).collect();
    assert!(shown.len() >= 8, "the table shows its first screen: {shown:?}");
    for (row, tool) in shown.iter().zip(&toolbar) {
        assert!(row.starts_with(tool), "row {row:?} is the toolbar's {tool:?}: {shown:?}");
    }
}

/// A key that selects no tool is still in Tools and found by its search. A search keeps the toolbar's order and lists
/// those keys after the tools: "selection" finds Object Selection before Quick Selection (the catalog has them the
/// other way round) and every group's next-tool key last.
#[test]
fn the_rails_other_keys_stay_in_tools_after_the_tools() {
    let mut h = open_tools();
    let others = other_keys(&h);
    assert!(!others.is_empty(), "the rail has keys that select no tool");
    for other in &others {
        let found = find(&mut h, other);
        assert!(found.iter().any(|row| row.starts_with(other.as_str())), "the search finds {other:?} in Tools: {found:?}");
    }
    let found = find(&mut h, "selection");
    let at = |name: &str| found.iter().position(|row| row.starts_with(name)).unwrap_or_else(|| panic!("{name}: {found:?}"));
    assert!(at("Object Selection Tool") < at("Quick Selection Tool"), "toolbar order: {found:?}");
    let last_tool = found.iter().rposition(|row| !row.starts_with("Next ")).expect("tool rows");
    let first_key = found.iter().position(|row| row.starts_with("Next ")).expect("next-tool rows");
    assert!(last_tool < first_key, "the tools come before the group keys: {found:?}");
}

/// Each tool row draws an icon before its label, on the row's left; the key chips are the only images on its right.
#[test]
fn each_tool_row_shows_its_icon() {
    let mut h = open_tools();
    h.run_steps(2);
    let row = h.query_all(by().role(Role::Row)).find(|n| label(n).starts_with("Move Tool")).expect("the Move Tool row");
    let row = row.rect();
    let shapes = &h.output().shapes;
    let icon = shapes.iter().any(|clipped| {
        let rect = match &clipped.shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => mesh.calc_bounds(),
            shape @ egui::Shape::Rect(rect) if shape.texture_id() != egui::TextureId::default() => rect.rect,
            _ => return false,
        };
        row.contains(rect.center()) && rect.center().x < row.center().x
    });
    assert!(icon, "the Move Tool row paints its toolbar icon");
}
