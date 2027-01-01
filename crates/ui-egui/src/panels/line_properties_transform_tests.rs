//! #13265: the Properties panel's Transform section for a live line shows its length (W), its
//! thickness (H), the top-left corner of the box around it (X / Y), its angle and the Flip
//! Horizontal / Flip Vertical buttons, as the reference does (W 223.61, H 1, X 399.78, Y 299.56,
//! 26.57° for a 1 px line from 400,300 to 600,400). W and H scale the line in its own rotated
//! frame, like the Line tool's options-bar W / H (#13250): one "Scale Paths" step that keeps it a
//! live line. The angle field only shows the angle and is read-only (typed angles were not
//! measured, #24702). Other shape layers and pixel layers keep their Transform section.

use egui::accesskit::Role;
use egui::vec2;
use egui::{Rect, Shape, TextureId};
use craft::behavior::IconId;
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Props as _, Show as _};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LayerId, LiveShape};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Properties panel body for the active layer, as the Properties panel shows it.
fn panel(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(420.0, 2400.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let app: &mut PhotocraftApp = app;
            let layer = app.session.active().and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id).cloned()));
            if let Some(layer) = layer {
                crate::layer_props_ui::properties(app, ui, &layer, false, None);
            }
        },
        app,
    );
    h.run_steps(4);
    h
}

/// An 800 x 600 document.
fn doc() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app
}

/// A line dragged with the Line tool from 400,300 to 600,400 (1 px, the tool's default weight).
fn line() -> (H, LayerId) {
    let mut app = doc();
    app.ui.tool = Tool::Line;
    let none = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 400.0, y: 300.0, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Move { x: 500.0, y: 350.0, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Move { x: 600.0, y: 400.0, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Up { x: 600.0, y: 400.0 }, none);
    let id = app.session.active().unwrap().active_layer.unwrap();
    (panel(app), id)
}

/// The drawn line with the End arrowhead on, 15 px wide and 10 px long.
fn arrow() -> (H, LayerId) {
    let (mut h, id) = line();
    h.state_mut().run("shape.edit", json!({"layer": id.0, "arrowEnd": true, "arrowWidth": 15, "arrowLength": 10})).unwrap();
    h.run_steps(3);
    (h, id)
}

/// The SpinButton labelled `label`, if shown.
fn try_field<'h>(h: &'h H, label: &'h str) -> Option<egui_kittest::Node<'h>> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(label))
}

/// The number the field labelled `label` shows.
fn shown(h: &H, label: &str) -> f64 {
    let node = try_field(h, label).unwrap_or_else(|| panic!("the {label} field"));
    let text = node.value().unwrap_or_else(|| panic!("the {label} field shows a value"));
    // The decimal mark follows the locale the test runs in.
    let number = text.trim_end_matches("px").trim_end_matches('°').trim().replace(',', ".");
    number.parse().unwrap_or_else(|e| panic!("the {label} field shows a number, not {text:?} ({e})"))
}

/// Types `text` into the field labelled `label`, then Tabs out of it.
fn type_into(h: &mut H, label: &str, text: &str) {
    try_field(h, label).unwrap_or_else(|| panic!("the {label} field")).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

/// Whether the button labelled `label` is shown.
fn has_button(h: &H, label: &str) -> bool {
    h.query_all_by_role(Role::Button).any(|n| n.accesskit_node().label().as_deref() == Some(label))
}


/// An icon's painted atlas cell: its texture and the UV region the mesh samples. Icons share packed
/// atlas pages, so the texture alone does not tell two icons apart.
type Glyph = (TextureId, [u32; 4]);

fn glyph_of(mesh: &egui::Mesh) -> Glyph {
    let uv = mesh.vertices.iter().fold(Rect::NOTHING, |r, v| r.union(Rect::from_min_max(v.uv, v.uv)));
    (mesh.texture_id, [uv.min.x, uv.min.y, uv.max.x, uv.max.y].map(f32::to_bits))
}

fn icon_texture(shape: &Shape, button: Rect, found: &mut Vec<(f32, Glyph)>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| icon_texture(shape, button, found)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|shape| icon_texture(&shape.shape, button, found)),
        Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() && button.contains_rect(mesh.calc_bounds()) => {
            found.push((mesh.calc_bounds().center().distance(button.center()), glyph_of(mesh)));
        }
        _ => {}
    }
}

/// The glyph actually painted inside the button labelled `label`.
fn painted_glyph(h: &Harness<'_, ()>, label: &str) -> Glyph {
    let button = h.query_all_by_role(Role::Button).find(|n| n.accesskit_node().label().as_deref() == Some(label)).unwrap_or_else(|| panic!("the {label} button"));
    let rect = button.rect();
    let mut found = Vec::new();
    for shape in &h.output().shapes {
        icon_texture(&shape.shape, rect, &mut found);
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().next().map(|(_, glyph)| glyph).unwrap_or_else(|| panic!("the {label} button paints a glyph"))
}

#[test]
fn the_flip_buttons_paint_flip_glyphs_not_swap_arrows() {
    // Render the real control beside reference buttons for the two flip glyphs and the two
    // swap-arrow glyphs it used before, in one pass so the atlas cells are comparable.
    let mut h = Harness::builder().with_size(vec2(480.0, 200.0)).build_ui(|ui| {
        let _ = super::flip_buttons(ui);
        ui.horizontal(|ui| {
            for (icon, label) in [
                ("flip_horizontal", "reference flip_horizontal"),
                ("flip_vertical", "reference flip_vertical"),
                ("swap_horizontal", "reference swap_horizontal"),
                ("swap_vertical", "reference swap_vertical"),
            ] {
                let _ = IconButton::new(IconId::new(icon)).label(label.to_string()).tooltip(label.to_string()).show(ui);
            }
        });
    });
    h.run_steps(4);
    assert_eq!(painted_glyph(&h, "Flip Horizontal"), painted_glyph(&h, "reference flip_horizontal"), "Flip Horizontal paints the flip glyph");
    assert_eq!(painted_glyph(&h, "Flip Vertical"), painted_glyph(&h, "reference flip_vertical"), "Flip Vertical paints the flip glyph");
    assert_ne!(painted_glyph(&h, "Flip Horizontal"), painted_glyph(&h, "reference swap_horizontal"), "Flip Horizontal is not the swap arrow");
    assert_ne!(painted_glyph(&h, "Flip Vertical"), painted_glyph(&h, "reference swap_vertical"), "Flip Vertical is not the swap arrow");
    assert_ne!(painted_glyph(&h, "Flip Horizontal"), painted_glyph(&h, "Flip Vertical"), "the two flips paint different glyphs");
}

fn click_button(h: &mut H, label: &str) {
    h.query_all_by_role(Role::Button).find(|n| n.accesskit_node().label().as_deref() == Some(label)).unwrap_or_else(|| panic!("the {label} button")).click();
    h.run_steps(3);
}

/// The live line of layer `id`: from, to, weight, arrowhead width, arrowhead length.
fn live(h: &H, id: LayerId) -> ([f64; 2], [f64; 2], f64, f64, f64) {
    match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(sh) => match &sh.live {
            Some(LiveShape::ArrowLine { from, to, weight, width, length, .. }) => (*from, *to, *weight, *width, *length),
            Some(LiveShape::Line { from, to, weight }) => (*from, *to, *weight, 0.0, 0.0),
            other => panic!("a live line, got {other:?}"),
        },
        _ => panic!("a shape layer"),
    }
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn undo_label(h: &H) -> Option<String> {
    h.state().session.active().unwrap().history.undo_label().map(str::to_owned)
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn assert_pt(got: [f64; 2], want: [f64; 2], what: &str) {
    assert!(near(got[0], want[0], 0.01) && near(got[1], want[1], 0.01), "{what}: {got:?}, want {want:?}");
}

#[test]
fn a_line_shows_its_length_thickness_angle_and_the_flip_buttons() {
    let (h, _) = line();
    // A line's pixel fields show two decimals: W 223.61, X / Y the box's top-left (399.776 /
    // 299.553). The exact values are checked on the row in
    // `the_line_row_holds_the_exact_length_thickness_and_angle`.
    assert_eq!(shown(&h, "Width"), 223.61, "W is the length");
    assert_eq!(shown(&h, "Height"), 1.0, "H is the thickness");
    assert_eq!((shown(&h, "X position"), shown(&h, "Y position")), (399.78, 299.55));
    assert!(near(shown(&h, "Angle"), 26.57, 0.006), "angle {}", shown(&h, "Angle"));
    assert!(has_button(&h, "Flip Horizontal") && has_button(&h, "Flip Vertical"), "both flip buttons");
}

#[test]
fn h_includes_a_wider_arrowhead() {
    let (h, _) = arrow();
    assert_eq!(shown(&h, "Width"), 223.61);
    assert_eq!(shown(&h, "Height"), 15.0, "H includes the 15 px arrowhead");
    assert!(near(shown(&h, "Angle"), 26.57, 0.006));
}

#[test]
fn w_scales_along_the_line_and_h_across_it_as_scale_paths_steps() {
    let (mut h, id) = arrow();
    let before_w = (live(&h, id), steps(&h));

    type_into(&mut h, "Width", "300");
    let (from, to, weight, width, length) = live(&h, id);
    assert_pt(from, [400.0, 300.0], "W keeps the start");
    assert_pt(to, [668.33, 434.16], "W moves the end along the line");
    assert!(near(length, 13.416, 0.001), "arrowhead length {length}");
    assert!(near(weight, 1.0, 1e-9) && near(width, 15.0, 1e-9), "weight {weight}, width {width}");
    assert_eq!(steps(&h), before_w.1 + 1, "one step");
    assert_eq!(undo_label(&h).as_deref(), Some("Scale Paths"));
    assert!(near(shown(&h, "Width"), 300.0, 0.006), "W {}", shown(&h, "Width"));
    assert!(near(shown(&h, "Height"), 15.0, 0.006), "H is unchanged: {}", shown(&h, "Height"));
    assert!(near(shown(&h, "Angle"), 26.57, 0.006), "the angle is kept");

    let before_h = (live(&h, id), steps(&h));
    type_into(&mut h, "Height", "20");
    let (from, to, weight, width, length) = live(&h, id);
    assert!(near(weight, 1.333, 0.001), "weight {weight}");
    assert!(near(width, 20.0, 1e-9), "arrowhead width {width}");
    assert!(near(length, 13.416, 0.001), "arrowhead length {length}");
    assert_pt(from, [398.88, 302.24], "H moves the start across the line");
    assert!(near((to[0] - from[0]).hypot(to[1] - from[1]), 300.0, 1e-6), "H keeps the length");
    assert_eq!(steps(&h), before_h.1 + 1, "one step");
    assert_eq!(undo_label(&h).as_deref(), Some("Scale Paths"));
    assert!(near(shown(&h, "Height"), 20.0, 0.006), "H {}", shown(&h, "Height"));

    // Each edit undoes in one step.
    h.state_mut().session.undo();
    h.run_steps(2);
    assert_eq!((live(&h, id), steps(&h)), before_h);
    h.state_mut().session.undo();
    h.run_steps(2);
    assert_eq!((live(&h, id), steps(&h)), before_w);
}

/// The fields show two decimals for a line, so a change of a hundredth of a pixel is an edit,
/// while focusing and leaving a field (which re-reads 223.61 for 223.607) is not.
#[test]
fn a_hundredth_of_a_pixel_is_an_edit() {
    let (mut h, id) = line();
    let n = steps(&h);
    // Type the decimal mark the fields show (it follows the locale the test runs in): W reads 223.61 or 223,61.
    let w_text = try_field(&h, "Width").and_then(|node| node.value()).unwrap_or_default();
    let typed = if w_text.contains(',') { "1,01" } else { "1.01" };
    type_into(&mut h, "Height", typed);
    let (_, _, weight, _, _) = live(&h, id);
    assert!(near(weight, 1.01, 1e-9), "weight {weight}");
    assert_eq!(steps(&h), n + 1, "one step");
}

#[test]
fn w_of_a_plain_line_keeps_its_weight() {
    let (mut h, id) = line();
    type_into(&mut h, "Width", "300");
    let (from, to, weight, _, _) = live(&h, id);
    assert_pt(from, [400.0, 300.0], "the start");
    assert_pt(to, [668.33, 434.16], "the end");
    assert!(near(weight, 1.0, 1e-9), "weight {weight}");
    assert_eq!(undo_label(&h).as_deref(), Some("Scale Paths"));
}

#[test]
fn w_and_h_keep_a_diagonal_shape_create_line_live() {
    // `shape.create` without arrow keys (or an imported line) makes a plain `LiveShape::Line`.
    let mut app = doc();
    app.run("shape.create", json!({"kind": "line", "from": [0, 0], "to": [200, 100], "weight": 4})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    let mut h = panel(app);
    assert!(matches!(
        &h.state().session.active().unwrap().doc.layer(id).unwrap().content,
        LayerContent::Shape(sh) if matches!(sh.live, Some(LiveShape::Line { .. }))
    ));
    type_into(&mut h, "Width", "300");
    let (from, to, weight, _, _) = live(&h, id);
    assert_pt(from, [0.0, 0.0], "the start");
    assert_pt(to, [268.33, 134.16], "the end");
    assert!(near(weight, 4.0, 1e-9), "weight {weight}");
    assert_eq!(undo_label(&h).as_deref(), Some("Scale Paths"));
    type_into(&mut h, "Height", "8");
    let (from, to, weight, _, _) = live(&h, id);
    assert!(near(weight, 8.0, 1e-9), "weight {weight}");
    assert!(near((to[0] - from[0]).hypot(to[1] - from[1]), 300.0, 1e-6), "H keeps the length");
    assert_eq!((shown(&h, "Width"), shown(&h, "Height")), (300.0, 8.0));
}

#[test]
fn the_flip_buttons_mirror_the_line_and_keep_it_live() {
    let (mut h, id) = arrow();
    let (from, to, weight, width, length) = live(&h, id);
    let n = steps(&h);

    click_button(&mut h, "Flip Horizontal");
    let (f, t, w, wd, l) = live(&h, id);
    assert_eq!(steps(&h), n + 1, "one step");
    assert!(near(t[0] - f[0], -(to[0] - from[0]), 1e-6) && near(t[1] - f[1], to[1] - from[1], 1e-6), "mirrored left to right: {f:?} {t:?}");
    assert!(near(w, weight, 1e-9) && near(wd, width, 1e-9) && near(l, length, 1e-9), "the weight and arrowhead are kept");
    assert!(near(shown(&h, "Angle"), 153.43, 0.006), "angle {}", shown(&h, "Angle"));
    assert_eq!(shown(&h, "Width"), 223.61);

    click_button(&mut h, "Flip Vertical");
    let (f2, t2, ..) = live(&h, id);
    assert_eq!(steps(&h), n + 2, "one step");
    assert!(near(t2[0] - f2[0], t[0] - f[0], 1e-6) && near(t2[1] - f2[1], -(t[1] - f[1]), 1e-6), "mirrored top to bottom: {f2:?} {t2:?}");
    assert!(near(shown(&h, "Angle"), -153.43, 0.006), "angle {}", shown(&h, "Angle"));
}

/// With the Quick Mask on (it takes the Channels panel's target), the flip buttons still mirror
/// the line the panel shows.
#[test]
fn the_flip_buttons_mirror_the_line_while_the_quick_mask_is_on() {
    let (mut h, id) = arrow();
    h.state_mut().run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    h.run_steps(3);
    let (from, to, ..) = live(&h, id);
    click_button(&mut h, "Flip Horizontal");
    let (f, t, ..) = live(&h, id);
    assert!(near(t[0] - f[0], -(to[0] - from[0]), 1e-6), "mirrored left to right: {f:?} {t:?}");
}

/// The content of layer `id`, to compare before and after.
fn content(app: &crate::PhotocraftApp, id: LayerId) -> String {
    format!("{:?}", app.session.active().unwrap().doc.layer(id).unwrap().content)
}

/// A rectangle (x 100..300, y 100..250), then a line drawn after it (so the line is on top), as
/// two shape layers.
fn rect_and_line(app: &mut crate::PhotocraftApp) -> (LayerId, LayerId) {
    app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 200, 150], "fill": "#3366cc"})).unwrap();
    let rect = app.session.active().unwrap().active_layer.unwrap();
    app.run("shape.create", json!({"kind": "line", "from": [400, 300], "to": [600, 400], "weight": 4})).unwrap();
    let line = app.session.active().unwrap().active_layer.unwrap();
    (rect, line)
}

/// #24703: with another layer selected as well, Properties still shows the active line's Transform
/// row, and its Flip buttons mirror that line alone, not every selected layer.
#[test]
fn the_flip_buttons_flip_only_the_line_with_other_layers_selected() {
    let mut app = doc();
    let (rect, line) = rect_and_line(&mut app);
    app.run("layer.select", json!({"layer": rect.0})).unwrap();
    app.run("layer.select", json!({"layer": line.0, "mode": "add"})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!((st.selected_layers().len(), st.active_layer), (2, Some(line)), "both selected, the line active");
    let rect_before = content(&app, rect);
    // The Properties panel itself, not just the layer section: with two layers selected it shows
    // the active line's Transform row.
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(420.0, 2400.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    h.run_steps(4);
    assert!(has_button(&h, "Flip Horizontal"), "the line's row shows with two layers selected");
    let (from, to, ..) = live(&h, line);
    let n = steps(&h);

    click_button(&mut h, "Flip Horizontal");
    assert_eq!(steps(&h), n + 1, "one step");
    let (f, t, ..) = live(&h, line);
    assert!(near(f[0] + t[0], from[0] + to[0], 1e-6), "the line is mirrored about its own centre: {f:?} {t:?}");
    assert!(near(t[0] - f[0], -(to[0] - from[0]), 1e-6) && near(t[1] - f[1], to[1] - from[1], 1e-6), "mirrored left to right: {f:?} {t:?}");
    assert_eq!(content(h.state(), rect), rect_before, "the other selected layer is not flipped");
    let st = h.state().session.active().unwrap();
    assert_eq!((st.selected_layers().len(), st.active_layer), (2, Some(line)), "the selection is kept");
}

/// A layer linked to the line flips with it, about the line's box, as `edit.transform` takes a named
/// layer's linked layers along (#11217).
#[test]
fn the_flip_buttons_take_a_linked_layer_along() {
    let linked = || {
        let mut app = doc();
        let (rect, line) = rect_and_line(&mut app);
        app.run("layer.select", json!({"layer": rect.0})).unwrap();
        app.run("layer.select", json!({"layer": line.0, "mode": "add"})).unwrap();
        app.run("layer.linkLayers", json!({})).unwrap();
        app.run("layer.select", json!({"layer": line.0})).unwrap();
        (app, rect)
    };
    let (mut reference, reference_rect) = linked();
    let (app, rect) = linked();
    let reference_line = reference.session.active().unwrap().active_layer.unwrap();
    reference.run("edit.transform.flipHorizontal", json!({"layer": reference_line.0, "target": "pixels"})).unwrap();
    let expected = content(&reference, reference_rect);
    let rect_before = content(&app, rect);
    let mut h = panel(app);
    click_button(&mut h, "Flip Horizontal");
    let rect_after = content(h.state(), rect);
    assert_ne!(rect_after, rect_before, "the linked rectangle flips too");
    assert_eq!(rect_after, expected, "as the flip command with the line named");
    // The mirror axis is the line's centre, x = 500, not the box around both layers: the
    // rectangle at x 100..300 goes to 700..900.
    let LayerContent::Shape(sh) = &h.state().session.active().unwrap().doc.layer(rect).unwrap().content else { panic!("a shape") };
    let (x0, _, x1, _) = sh.path.control_bounds().unwrap();
    assert!(near(x0, 700.0, 1.0) && near(x1, 900.0, 1.0), "mirrored about the line's box: x {x0}..{x1}");
}

/// #24702: typed angles were not measured, so the Angle field only shows the line's angle. It is
/// read-only: typing into it shows nothing, adds no step and leaves the line, while W, H, X and Y
/// stay editable.
#[test]
fn the_angle_field_is_read_only() {
    let (mut h, id) = line();
    let before = (live(&h, id), steps(&h));
    let angle = try_field(&h, "Angle").expect("the Angle field");
    assert!(angle.accesskit_node().is_read_only(), "the Angle field is read-only");
    for label in ["Width", "Height", "X position", "Y position"] {
        assert!(!try_field(&h, label).unwrap_or_else(|| panic!("the {label} field")).accesskit_node().is_read_only(), "{label} stays editable");
    }
    try_field(&h, "Angle").unwrap().click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("45".into()));
    h.run_steps(1);
    assert!(near(shown(&h, "Angle"), 26.57, 0.006), "the typed text is not taken: {}", shown(&h, "Angle"));
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!((live(&h, id), steps(&h)), before);
    assert!(near(shown(&h, "Angle"), 26.57, 0.006), "the field shows the line's angle");
}

/// Focusing W or H and leaving it, which re-reads the field's rounded text (223.61 for 223.607), is
/// no edit.
#[test]
fn focusing_and_leaving_a_field_changes_nothing() {
    let (mut h, id) = line();
    let before = (live(&h, id), steps(&h));
    for label in ["Width", "Height"] {
        try_field(&h, label).unwrap_or_else(|| panic!("the {label} field")).click();
        h.run_steps(1);
        h.key_press(egui::Key::Tab);
        h.run_steps(3);
        assert_eq!((live(&h, id), steps(&h)), before, "{label}");
    }
}

#[test]
fn zero_negative_or_no_number_changes_nothing() {
    let (mut h, id) = arrow();
    let before = (live(&h, id), steps(&h));
    for typed in ["0", "-5", "abc", "NaN", "inf"] {
        for label in ["Width", "Height"] {
            type_into(&mut h, label, typed);
            assert_eq!((live(&h, id), steps(&h)), before, "{label} {typed}");
        }
    }
}

/// #23414: a W under the arrowhead's minimum would drop the line's live controls: no edit, and the
/// status line says how small the line can go (the 223.61 px line's 10 px long, 15 px wide head allows
/// W 2.24; its H minimum of 0.1 is below the field's 1 px floor).
#[test]
fn a_size_under_the_arrowhead_minimum_changes_nothing_and_says_why() {
    let (mut h, id) = arrow();
    let before = (live(&h, id), steps(&h));
    {
        let (label, typed) = ("Width", "2");
        h.state_mut().ui.status.clear();
        h.state_mut().ui.status_error = false;
        type_into(&mut h, label, typed);
        assert_eq!((live(&h, id), steps(&h)), before, "{label} {typed}");
        let app = h.state();
        assert!(app.ui.status_error && app.ui.status.contains("2.24 px"), "{label}: {:?}", app.ui.status);
    }
    // A W the line can be drawn at still resizes it, and it stays live.
    type_into(&mut h, "Width", "30");
    assert!(near(shown(&h, "Width"), 30.0, 0.01));
    assert_eq!(steps(&h), before.1 + 1);
}

#[test]
fn a_rectangle_keeps_its_transform_section() {
    let mut app = doc();
    app.run("shape.create", json!({"kind": "rect", "rect": [200, 150, 400, 300], "fill": "#3366cc"})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    let mut h = panel(app);
    assert_eq!((shown(&h, "Width"), shown(&h, "Height"), shown(&h, "X position"), shown(&h, "Y position")), (400.0, 300.0, 200.0, 150.0));
    assert!(try_field(&h, "Angle").is_none(), "no angle field");
    assert!(!has_button(&h, "Flip Horizontal") && !has_button(&h, "Flip Vertical"), "no flip buttons");
    // W still scales the box from its top-left, linked.
    type_into(&mut h, "Width", "200");
    let LayerContent::Shape(sh) = &h.state().session.active().unwrap().doc.layer(id).unwrap().content else { panic!("a shape") };
    let c = sh.path.control_bounds().unwrap();
    assert_eq!((c.0, c.1, c.2 - c.0, c.3 - c.1), (200.0, 150.0, 200.0, 150.0));
}

/// Only a live line's fields show decimals: a rectangle at fractional coordinates keeps whole
/// pixels.
#[test]
fn a_rectangle_keeps_whole_pixels() {
    let mut app = doc();
    app.run("shape.create", json!({"kind": "rect", "rect": [200.4, 150.3, 400.7, 300.2], "fill": "#3366cc"})).unwrap();
    let h = panel(app);
    // W 400.7, X 200.4 and Y 150.3 read as whole pixels.
    assert_eq!((shown(&h, "Width"), shown(&h, "X position"), shown(&h, "Y position")), (401.0, 200.0, 150.0));
}

#[test]
fn a_pixel_layer_keeps_its_transform_section() {
    let mut app = doc();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 20, "width": 100, "height": 60})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let h = panel(app);
    assert_eq!((shown(&h, "Width"), shown(&h, "Height"), shown(&h, "X position"), shown(&h, "Y position")), (100.0, 60.0, 10.0, 20.0));
    assert!(try_field(&h, "Angle").is_none(), "no angle field");
    assert!(!has_button(&h, "Flip Horizontal") && !has_button(&h, "Flip Vertical"), "no flip buttons");
}

/// The exact numbers behind the rounded pixel fields: the row reads W 223.61, H 1 and 26.57°,
/// and X / Y are the top-left of the box around the line, 399.78 / 299.55.
#[test]
fn the_line_row_holds_the_exact_length_thickness_and_angle() {
    let (h, id) = line();
    let app = h.state();
    let layer = app.session.active().unwrap().doc.layer(id).unwrap().clone();
    let LayerContent::Shape(sh) = &layer.content else { panic!("a shape") };
    let c = sh.path.control_bounds().unwrap();
    assert!(near(c.0, 399.78, 0.005) && near(c.1, 299.55, 0.005), "the box's top-left {c:?}");
    let (rect, row, _) = super::line_row(&layer, [c.0, c.1]).expect("a line row");
    let parts = row.state.parts(rect, 0.0);
    assert!(near(parts.w * rect.width(), 223.607, 0.001), "W {}", parts.w * rect.width());
    assert!(near(parts.h * rect.height(), 1.0, 1e-9), "H {}", parts.h * rect.height());
    assert!(near(parts.angle, 26.565, 0.001), "angle {}", parts.angle);
    assert_eq!((row.state.pivot.x, row.state.pivot.y), (c.0, c.1), "X / Y are the box's top-left");
}

/// Other shapes and pixel layers get no line row; a non-finite corner gives none either.
#[test]
fn only_a_live_line_has_a_line_row() {
    let (h, id) = line();
    let layer = h.state().session.active().unwrap().doc.layer(id).unwrap().clone();
    assert!(super::line_row(&layer, [f64::NAN, 0.0]).is_none());
    let mut app = doc();
    app.run("shape.create", json!({"kind": "rect", "rect": [200, 150, 400, 300], "fill": "#3366cc"})).unwrap();
    let rect = app.session.active().unwrap().active_layer.unwrap();
    let pixel = LayerId(app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    let st = app.session.active().unwrap();
    assert!(super::line_row(st.doc.layer(rect).unwrap(), [200.0, 150.0]).is_none());
    assert!(super::line_row(st.doc.layer(pixel).unwrap(), [0.0, 0.0]).is_none());
}

/// X and Y still move a line, keeping it live.
#[test]
fn x_moves_the_line() {
    let (mut h, id) = line();
    type_into(&mut h, "X position", "410");
    let (from, to, ..) = live(&h, id);
    assert_pt(from, [410.0, 300.0], "the start");
    assert_pt(to, [610.0, 400.0], "the end");
}
