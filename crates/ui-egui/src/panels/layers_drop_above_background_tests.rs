//! #27083: a layer dragged in the Layers panel lands at any place above the Background, however many rows open groups,
//! effects and Smart Filters add to the list, and never below it. The drop line shows only where the drop is taken.

use craft::ui::runtime::drag::mark;
use egui::{Event, Modifiers, PointerButton, Pos2};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, drag, layer_id, name_point, panel_harness, row, row_drawn};

/// The id of the active document's layer named `name`.
fn id(s: &Session, name: &str) -> u64 {
    let st = s.active().expect("a document");
    st.doc.walk().into_iter().find(|(_, _, l)| l.name == name).map(|(_, _, l)| l.id.0).unwrap_or_else(|| panic!("no layer named {name:?}"))
}

/// What stands in the list besides "X", "Y" and the Background.
#[derive(Clone, Copy, Debug)]
enum Rows {
    ClosedGroup,
    OpenGroup,
    TwoOpenGroups,
    /// An open group, and "Y" shows its effects.
    Effects,
    /// An open group, and "Y" shows its Smart Filters.
    SmartFilters,
}

const CASES: [Rows; 5] = [Rows::ClosedGroup, Rows::OpenGroup, Rows::TwoOpenGroups, Rows::Effects, Rows::SmartFilters];

/// From the top: the groups of `rows` with three layers each, "X", "Y" and the Background.
fn panel(rows: Rows) -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Y"})).unwrap();
    match rows {
        Rows::Effects => {
            s.execute("layer.layerStyle.dropShadow", json!({"distance": 4, "size": 4})).unwrap();
        }
        Rows::SmartFilters => {
            s.execute("edit.fill", json!({"color": "#806040"})).unwrap();
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            s.execute("filter.blur.gaussianBlur", json!({"radius": 2.0})).unwrap();
        }
        _ => {}
    }
    s.execute("layer.new.layer", json!({"name": "X"})).unwrap();
    let groups: &[&str] = if matches!(rows, Rows::TwoOpenGroups) { &["Lower", "Upper"] } else { &["Upper"] };
    for group in groups {
        // Moving a layer into a group makes it active, and a new group goes beside the active layer; select "X" so
        // that each group is created at the top level, above it.
        let x = id(&s, "X");
        s.execute("layer.select", json!({"layer": x})).unwrap();
        s.execute("layer.new.group", json!({"name": group})).unwrap();
        for n in 1..=3 {
            let name = format!("{group} {n}");
            s.execute("layer.new.layer", json!({"name": name})).unwrap();
            let (layer, target) = (id(&s, &name), id(&s, group));
            s.execute("layer.moveTo", json!({"layer": layer, "target": target, "position": "into"})).unwrap();
        }
        let expanded = !matches!(rows, Rows::ClosedGroup);
        let layer = id(&s, group);
        s.execute("layer.setExpanded", json!({"layer": layer, "expanded": expanded})).unwrap();
    }
    let h = panel_harness(s);
    assert_eq!(row_drawn(&h, "Upper 1"), !matches!(rows, Rows::ClosedGroup), "{rows:?}: an open group shows its layers");
    h
}

/// The names of the top-level layers, top first.
fn top_level(h: &H) -> Vec<String> {
    h.state().session.active().expect("a document").doc.layers.iter().rev().map(|l| l.name.clone()).collect()
}

/// The point `share` of the way down the row named `name`, across the middle of its width.
fn down_row(h: &H, name: &str, share: f32) -> Pos2 {
    let r = row(h, name);
    Pos2::new(r.center().x, r.top() + r.height() * share)
}

/// Whether the panel marks a drop while the row named `name` is held over `to`; the drag is then cancelled.
fn marked(h: &mut H, name: &str, to: Pos2) -> bool {
    let from = name_point(h, name);
    h.event(Event::PointerMoved(from));
    h.step();
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.step();
    for at in [from + egui::vec2(0.0, 8.0), to, to] {
        h.event(Event::PointerMoved(at));
        h.step();
    }
    let shown = mark(&h.ctx).is_some();
    h.key_press(egui::Key::Escape);
    h.step();
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    shown
}

#[test]
fn a_layer_is_dragged_down_to_right_above_the_background() {
    for rows in CASES {
        let mut h = panel(rows);
        let to = down_row(&h, "Background", 0.1);
        assert!(marked(&mut h, "X", to), "{rows:?}: the drop line shows");
        let from = name_point(&h, "X");
        drag(&mut h, from, to, Modifiers::NONE);
        let top = top_level(&h);
        assert_eq!(top[top.len() - 3..], ["Y", "X", "Background"], "{rows:?}");
    }
}

#[test]
fn a_layer_is_dragged_up_to_right_below_a_group() {
    for rows in CASES {
        let mut h = panel(rows);
        let (from, to) = (name_point(&h, "Y"), down_row(&h, "X", 0.1));
        drag(&mut h, from, to, Modifiers::NONE);
        let top = top_level(&h);
        assert_eq!(top[top.len() - 3..], ["Y", "X", "Background"], "{rows:?}");
    }
}

#[test]
fn nothing_lands_below_the_background_and_it_stays_at_the_bottom() {
    for rows in CASES {
        let mut h = panel(rows);
        let before = top_level(&h);
        let below = down_row(&h, "Background", 0.9);
        assert!(!marked(&mut h, "X", below), "{rows:?}: no drop line below the Background");
        for mods in [Modifiers::NONE, Modifiers::ALT] {
            let from = name_point(&h, "X");
            drag(&mut h, from, below, mods);
            assert_eq!(top_level(&h), before, "{rows:?}: a drop below the Background with {mods:?}");
        }
        let above_x = down_row(&h, "X", 0.1);
        assert!(!marked(&mut h, "Background", above_x), "{rows:?}: no drop line for the Background");
        let from = name_point(&h, "Background");
        drag(&mut h, from, above_x, Modifiers::NONE);
        assert_eq!(top_level(&h), before, "{rows:?}: the Background does not move");
    }
}

#[test]
fn alt_dragging_the_background_copies_it() {
    for rows in CASES {
        let mut h = panel(rows);
        let before = top_level(&h);
        let background = layer_id(h.state(), "Background");
        let (from, to) = (name_point(&h, "Background"), down_row(&h, "X", 0.1));
        drag(&mut h, from, to, Modifiers::ALT);
        let doc = &h.state().session.active().expect("a document").doc;
        assert_eq!(doc.layers.len(), before.len() + 1, "{rows:?}: a copy is added");
        assert!(doc.is_background(background), "{rows:?}: the Background stays at the bottom");
        assert!(top_level(&h).iter().position(|l| l == "X") > Some(before.len() - 3), "{rows:?}: the copy is above X");
    }
}
