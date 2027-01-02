//! #28431: no toolbar button draws the small corner triangle while the pointer opens the tool groups' flyouts; with the
//! preference off every tool slot, "…", Screen Mode and "Add or generate images" do, Quick Mask and the swatches never.

use super::*;
use egui::accesskit::{HasPopup, Role};
use egui::{Rect, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole app with a document, and the Tools palette floating in one column.
fn harness() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 1100.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).expect("new document");
        app
    });
    h.run_steps(4);
    h.state_mut().run("window.panel.float", json!({"panel": "toolbar", "column": true, "x": 350.0, "y": 90.0})).expect("the Tools palette floats");
    h.run_steps(4);
    h
}

fn set(h: &mut H, on: bool) {
    h.state_mut().run("prefs.set", json!({"path": "tools.showToolGroupsOnHoverInToolbar", "value": on})).expect("the preference");
    h.run_steps(2);
}

/// The toolbar's buttons and swatches: name, rect, and whether each says it opens a menu.
fn buttons(h: &H) -> Vec<(String, Rect, bool)> {
    let rail = h.get_by_role_and_label(Role::Toolbar, "Tools").rect();
    let all = h.query_all_by_role(Role::Button).chain(h.query_all_by_role(Role::RadioButton));
    all.filter(|node| rail.contains_rect(node.rect()))
        .map(|node| (node.accesskit_node().label().unwrap_or_default(), node.rect(), node.accesskit_node().has_popup() == Some(HasPopup::Menu)))
        .collect()
}

/// The painted shapes, one by one.
fn leaves(shape: &Shape, out: &mut Vec<Shape>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| leaves(shape, out)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| leaves(&clipped.shape, out)),
        shape => out.push(shape.clone()),
    }
}

/// The names of the toolbar's buttons with a small filled shape in their lower right corner.
fn marked(h: &H) -> Vec<String> {
    let mut shapes = Vec::new();
    h.output().shapes.iter().for_each(|clipped| leaves(&clipped.shape, &mut shapes));
    let filled = |shape: &&Shape| match shape {
        Shape::Path(path) => path.closed && path.points.len() == 3 && path.fill != egui::Color32::TRANSPARENT,
        Shape::Mesh(mesh) => mesh.texture_id == egui::TextureId::default(),
        _ => false,
    };
    let bounds: Vec<Rect> = shapes.iter().filter(filled).map(Shape::visual_bounding_rect).collect();
    let corner = |button: Rect| Rect::from_min_max(button.max - button.size() * 0.4, button.max);
    let has = |button: Rect| bounds.iter().any(|shape| shape.is_positive() && corner(button).expand(0.5).contains_rect(*shape));
    buttons(h).into_iter().filter(|(_, rect, _)| has(*rect)).map(|(name, ..)| name).collect()
}

#[test]
fn the_corner_triangles_follow_the_preference_in_one_and_two_columns() {
    let mut h = harness();
    for columns in [1, 2] {
        if columns == 2 {
            h.query_by_label("Show in two columns").expect("the floating palette's column button").click();
            h.run_steps(4);
        }
        // Every tool slot and "…" (the rail's cells), Screen Mode and Add or generate images, by name.
        let all_marked = |h: &H, state: &str| {
            let names = marked(h);
            assert_eq!(names.len(), cells(h.state()) + 2, "{columns} columns, {state}: {names:?}");
            for one in ["Frame Tool", "Zoom Tool", "Gradient Tool", "Edit Toolbar…", "Screen Mode", "Add or generate images"] {
                assert!(names.iter().any(|name| name.ends_with(one)), "{columns} columns, {state}: {one} has the triangle: {names:?}");
            }
            assert!(!names.iter().any(|name| name.contains("Quick Mask") || name.contains("color")), "{columns} columns, {state}: {names:?}");
        };
        set(&mut h, true);
        if columns == 1 {
            let on = marked(&h);
            assert!(on.is_empty(), "{columns} columns, on: no triangle: {on:?}");
        } else {
            // Hover flyouts are off in a multi-column rail, so the tool cells and the footer buttons keep their triangles.
            all_marked(&h, "on");
        }
        set(&mut h, false);
        all_marked(&h, "off");
    }
}

#[test]
fn what_opens_a_menu_says_so_with_and_without_the_triangle() {
    let mut h = harness();
    let mut said = [true, false].map(|on| {
        set(&mut h, on);
        buttons(&h).into_iter().map(|(name, _, menu)| (name, menu)).collect::<Vec<_>>()
    });
    said.iter_mut().for_each(|names| names.sort());
    assert_eq!(said[0], said[1]);
    for name in ["Gradient Tool", "Edit Toolbar…", "Screen Mode", "Add or generate images"] {
        assert!(said[0].iter().any(|(button, menu)| button.ends_with(name) && *menu), "{name} opens a menu: {said:?}");
    }
}
