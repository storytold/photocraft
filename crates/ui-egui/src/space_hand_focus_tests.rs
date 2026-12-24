//! Space's temporary Hand where the keyboard is not on the canvas, and its right-click menu while Space is
//! held (#21595, #21391, #21310).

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
    for tool in [Tool::Brush, Tool::PolygonLasso] {
        let mut h = harness(tool);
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

/// #21391: the view menu a Space-held right-click opens stays open while Space is still held, its key repeating,
/// as the operating system sends it.
#[test]
fn space_hand_view_menu_stays_open_while_space_repeats() {
    let mut h = harness(Tool::Brush);
    let p = screen(&h, 200.0, 150.0);
    key(&mut h, Key::Space, true, Modifiers::NONE);
    right_click_at(&mut h, p);
    assert!(h.state().ui.canvas_tool_menu.as_ref().is_some_and(|m| m.kind == MenuKind::View), "Space's Hand opens the view menu");
    for _ in 0..6 {
        // egui-winit sends the typed space with each repeat.
        h.input_mut()
            .events
            .extend([Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: true, modifiers: Modifiers::NONE }, Event::Text(" ".into())]);
        h.run_steps(2);
    }
    assert!(h.state().ui.canvas_tool_menu.is_some(), "the held Space's repeats leave the menu open");
    key(&mut h, Key::Space, false, Modifiers::NONE);
    h.run_steps(3);
    assert!(h.state().ui.canvas_tool_menu.is_some(), "the menu outlives the Space release");
}

/// Clicks an outline of three points with `tool`, lets `between` act on it, then closes it with Enter, the pointer at one
/// place of the image. Returns the selection's mask and its bounds.
fn outline_with(tool: Tool, between: impl FnOnce(&mut Harness<'static, Box<PhotocraftApp>>)) -> (Option<photocraft_raster::Surface>, Rect) {
    let mut h = harness(tool);
    for (x, y) in [(100.0, 80.0), (220.0, 90.0), (180.0, 200.0)] {
        click(&mut h, x, y, Modifiers::NONE);
        // Long enough that the next click is no double-click, which closes the outline.
        h.run_steps(30);
    }
    assert!(h.state().canvas_tools.selection.outline_open(), "{tool:?}: the clicks leave the outline open");
    between(&mut h);
    move_to(&mut h, 140.0, 110.0);
    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(2);
    assert!(!h.state().canvas_tools.selection.outline_open(), "{tool:?}: Enter closes the outline");
    (h.state().session.active().unwrap().doc.selection.clone(), selection(&h))
}

/// #27077, #26034, #26825: with an outline open, Space and a drag pan the view; the outline stays as it was, on screen
/// too, and a letter pressed during the hold does not switch the tool under it.
#[test]
fn space_drag_pans_under_an_open_lasso_outline() {
    for tool in [Tool::PolygonLasso, Tool::MagneticLasso] {
        // The pointer goes the same way as with the pan: the Magnetic Lasso's trace follows it.
        let (plain, bounds) = outline_with(tool, |h| move_to(h, 175.0, 165.0));
        assert!(!bounds.is_empty(), "{tool:?}: the outline selects");
        let (panned, _) = outline_with(tool, |h| {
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
