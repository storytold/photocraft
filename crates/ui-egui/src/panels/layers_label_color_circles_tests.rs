//! #17201: the Layers panel's label colour menus show each colour as a small filled circle before its name, and No
//! Color as a circle too, never a square: the group menu's Color submenu and the eye's menu alike (option 3 on the
//! issue, drawn by craft-layers since storytold/craft-libs#8071).

use egui::accesskit::Role;
use egui::epaint::Shape;
use egui::{Color32, Modifiers, Rect, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, click, layer_id, name_point, right_click};

/// The label colours' entries, in the menus' order.
const COLOURS: [&str; 11] = ["Red", "Orange", "Yellow", "Green", "Seafoam", "Blue", "Indigo", "Magenta", "Fuchsia", "Violet", "Gray"];

/// 120 × 80 with a pixel layer "Pix" over a closed group "G" that holds "Inner"; the Layers panel showing.
fn harness() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 120, "height": 80, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Inner"})).unwrap();
    s.execute("layer.groupLayers", json!({"name": "G"})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setExpanded", json!({"layer": group.0, "expanded": false})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Pix"})).unwrap();
    // No update check: its prompt is modal and would take the clicks.
    s.execute("prefs.set", json!({"path": "general.automaticallyCheckUpdates", "value": false})).unwrap();
    crate::layers_panel_nodes::panel_harness(s)
}

/// The rect of the open menus' entry labelled `label` (plain, check box or radio).
fn entry(h: &H, label: &str) -> Option<Rect> {
    [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        .find(|node| node.accesskit_node().label().as_deref() == Some(label))
        .map(|node| node.rect())
}

/// What the last pass filled: every filled rectangle and every filled circle (as its bounding box), with its fill.
#[derive(Default)]
struct Fills {
    rects: Vec<(Rect, Color32)>,
    circles: Vec<(Rect, Color32)>,
}

fn fills(h: &H) -> Fills {
    fn walk(shape: &Shape, out: &mut Fills) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| walk(&clipped.shape, out)),
            Shape::Rect(rect) if rect.fill != Color32::TRANSPARENT => out.rects.push((rect.rect, rect.fill)),
            Shape::Circle(circle) if circle.fill != Color32::TRANSPARENT => {
                out.circles.push((Rect::from_center_size(circle.center, Vec2::splat(2.0 * circle.radius)), circle.fill));
            }
            _ => {}
        }
    }
    let mut out = Fills::default();
    h.output().shapes.iter().for_each(|clipped| walk(&clipped.shape, &mut out));
    out
}

/// The small mark the entry `label` paints before its name: a filled circle, the only small filled circle in its row
/// (so a radio dot or a shape under the menu cannot stand in for it), and no small square of its fill. Returns the
/// circle's fill.
fn round_mark(h: &H, fills: &Fills, label: &str) -> Color32 {
    let row = entry(h, label).unwrap_or_else(|| panic!("the menu has no entry {label:?}"));
    let small = |rect: &Rect| row.expand(1.0).contains_rect(*rect) && rect.width() < row.height();
    let discs: Vec<(Rect, Color32)> = fills.circles.iter().filter(|(rect, _)| small(rect)).copied().collect();
    let &[(disc, fill)] = discs.as_slice() else {
        panic!("{label} shows exactly one small circle before its name, found {discs:?}");
    };
    assert!(disc.center().x < row.center().x, "{label}'s circle stands before the name: {disc:?} in {row:?}");
    assert!(!fills.rects.iter().any(|(rect, square)| *square == fill && small(rect)), "{label}'s mark is round, not a square of the same fill");
    fill
}

/// Every colour entry shows a circle of its own colour, all different, and No Color a circle unlike any of them.
fn assert_round_marks(h: &H, menu: &str) {
    let fills = fills(h);
    let colours: Vec<Color32> = COLOURS.iter().map(|name| round_mark(h, &fills, name)).collect();
    for (i, a) in colours.iter().enumerate() {
        for (b, name) in colours.iter().zip(COLOURS).skip(i + 1) {
            assert_ne!(a, b, "{menu}: {} and {name} show different colours", COLOURS[i]);
        }
    }
    let none = round_mark(h, &fills, "No Color");
    assert!(!colours.contains(&none), "{menu}: No Color's circle is none of the colours");
}

/// The group menu's Color submenu (#17201's screenshot): round marks.
#[test]
fn the_group_menus_color_submenu_shows_circles() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    let at = name_point(&h, "G");
    right_click(&mut h, at);
    let color = entry(&h, "Color").expect("the group menu ends with its Color submenu");
    click(&mut h, color.center(), Modifiers::NONE);
    h.run_steps(3);
    assert!(entry(&h, "Red").is_some(), "the Color submenu opened");
    assert_round_marks(&h, "group Color submenu");

    let red = entry(&h, "Red").expect("the Color submenu lists Red");
    click(&mut h, red.center(), Modifiers::NONE);
    h.run_steps(3);
    let group = layer_id(h.state(), "G");
    let label = h.state().session.active().unwrap().doc.layer(group).unwrap().label;
    assert_eq!(label, photocraft_doc::LabelColor::Red, "a circle's entry still colours the group");
}

/// The eye's menu of a pixel layer shows the same round marks.
#[test]
fn the_eye_menu_shows_circles_too() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    let eye = h.get_by_label("Visibility Pix").rect().center();
    right_click(&mut h, eye);
    assert!(entry(&h, "Hide this layer").is_some(), "the eye menu opened");
    assert_round_marks(&h, "eye menu");
}
