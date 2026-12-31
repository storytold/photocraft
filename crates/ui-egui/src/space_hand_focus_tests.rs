//! Space's temporary Hand where the keyboard is not on the canvas (#21595, #21310) and under an open outline (#27077).

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;

/// Clicks the Background's row in the Layers panel, which gives the panel the keyboard.
fn click_background_row(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let rows: Vec<(Role, egui::Rect)> = h
        .query_all_by_label("Background")
        .map(|n| {
            let b = n.accesskit_node().bounding_box().expect("a laid out node");
            (n.accesskit_node().role(), egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32)))
        })
        .collect();
    let (_, rect) = rows
        .iter()
        .find(|(role, _)| matches!(role, Role::Row | Role::ListItem | Role::TreeItem | Role::ListBoxOption))
        .unwrap_or_else(|| panic!("a Layers row named Background among {rows:?}"));
    let p = rect.center();
    h.event(Event::PointerMoved(p));
    h.run_steps(1);
    button(h, p, true, Modifiers::NONE);
    button(h, p, false, Modifiers::NONE);
    h.run_steps(2);
}

/// #21595, #21310: a click on a Layers row, then the pointer over the document with no click: a Space-drag pans the
/// view, the tool does nothing with it, and the tool stays selected.
#[test]
fn space_drag_pans_after_a_click_in_the_layers_panel() {
    let mut h = harness(Tool::Brush);
    for tool in [Tool::Brush, Tool::PolygonLasso] {
        h.state_mut().ui.tool = tool;
        h.run_steps(1);
        let steps = h.state().session.active().map(|s| s.history.past_len());
        click_background_row(&mut h);
        move_to(&mut h, 200.0, 150.0);
        let before = center(&h);
        let p = screen(&h, 200.0, 150.0);
        // egui-winit sends the typed space with the press.
        h.input_mut()
            .events
            .extend([Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }, Event::Text(" ".into())]);
        h.run_steps(2);
        button(&mut h, p, true, Modifiers::NONE);
        move_to(&mut h, 250.0, 180.0);
        let q = screen(&h, 250.0, 180.0);
        button(&mut h, q, false, Modifiers::NONE);
        key(&mut h, Key::Space, false, Modifiers::NONE);
        h.run_steps(2);
        assert_ne!(center(&h), before, "{tool:?}: Space and a drag pan the view");
        assert_eq!(h.state().session.active().map(|s| s.history.past_len()), steps, "{tool:?}: the tool made no edit");
        assert!(!h.state().canvas_tools.selection.outline_open(), "{tool:?}: no outline was started");
        assert_eq!(h.state().ui.tool, tool, "{tool:?}: the tool stays selected");
    }
}

/// Clicks an outline of three points with the selected tool, lets `between` act on it, then closes it with Enter, the
/// pointer at one place of the image. Returns the selection's mask and its bounds, and leaves no selection.
fn outline_with(
    h: &mut Harness<'static, Box<PhotocraftApp>>,
    tool: Tool,
    between: impl FnOnce(&mut Harness<'static, Box<PhotocraftApp>>),
) -> (Option<photocraft_raster::Surface>, Rect) {
    for (x, y) in [(100.0, 80.0), (220.0, 90.0), (180.0, 200.0)] {
        click(h, x, y, Modifiers::NONE);
    }
    assert!(h.state().canvas_tools.selection.outline_open(), "{tool:?}: the clicks leave the outline open");
    between(h);
    move_to(h, 140.0, 110.0);
    tap(h, Key::Enter, Modifiers::NONE);
    h.run_steps(2);
    assert!(!h.state().canvas_tools.selection.outline_open(), "{tool:?}: Enter closes the outline");
    let selected = (h.state().session.active().unwrap().doc.selection.clone(), selection(h));
    h.state_mut().run("select.deselect", json!({})).unwrap();
    h.run_steps(1);
    selected
}

/// #27077, #26034, #26825: with an outline open, Space and a drag pan the view; the outline stays as it was, on screen
/// too, and a letter pressed during the hold does not switch the tool under it.
#[test]
fn space_drag_pans_under_an_open_lasso_outline() {
    for tool in [Tool::PolygonLasso, Tool::MagneticLasso] {
        // The pointer goes the same way as with the pan: the Magnetic Lasso's trace follows it.
        let mut h = harness(tool);
        let (plain, bounds) = outline_with(&mut h, tool, |h| move_to(h, 175.0, 165.0));
        assert!(bounds.y1 > 180, "{tool:?}: the outline selects as far as its third point");
        let (panned, _) = outline_with(&mut h, tool, |h| {
            let before = center(h);
            key(h, Key::Space, true, Modifiers::NONE);
            assert!(h.query_by_label("Selection outline").is_some(), "{tool:?}: the outline shows while Space is held");
            tap(h, Key::B, Modifiers::NONE);
            // Inside the outline and off its closing line, where a point the drag set would change the selected pixels but
            // not their bounds.
            let p = screen(h, 175.0, 165.0);
            h.event(Event::PointerMoved(p));
            h.run_steps(1);
            button(h, p, true, Modifiers::NONE);
            let q = p + vec2(50.0, 30.0);
            h.event(Event::PointerMoved(q));
            h.run_steps(2);
            button(h, q, false, Modifiers::NONE);
            key(h, Key::Space, false, Modifiers::NONE);
            assert_ne!(center(h), before, "{tool:?}: Space and a drag pan the view");
            assert_eq!(h.state().ui.tool, tool, "{tool:?}: the letter leaves the tool selected");
            assert!(h.state().canvas_tools.selection.outline_open(), "{tool:?}: the outline stays open");
        });
        assert!(panned == plain, "{tool:?}: the outline keeps its points and gets no new one");
    }
}
