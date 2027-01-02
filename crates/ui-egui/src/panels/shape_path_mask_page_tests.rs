//! #31403: a shape's path has its own Masks page in Properties, with a Shape Path thumbnail,
//! Add Layer Mask and Target Shape Path buttons, Density and Feather, greyed Refine buttons, and
//! the four-button mask footer. A live shape switches between Shape Properties and Masks via two
//! header icon tabs; a non-live (path-only) shape shows only the Masks page.

use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;

fn live_rect_session() -> photocraft_engine::Session {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [12, 16, 24, 20], "fill": "#336699"})).unwrap();
    s
}

fn path_shape_session() -> photocraft_engine::Session {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("shape.create", json!({"kind": "path", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [50, 10], [30, 50]]}]}})).unwrap();
    s
}

fn harness(session: photocraft_engine::Session) -> Harness<'static, Box<PhotocraftApp>> {
    let app = PhotocraftApp::new(session, crate::Services::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(420.0, 1200.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    frames(&mut h, 4);
    h
}

fn frames(h: &mut Harness<'_, Box<PhotocraftApp>>, n: usize) {
    for _ in 0..n {
        let ctx = h.ctx.clone();
        h.state_mut().framework_before_input(&ctx);
        h.step();
        h.state_mut().framework_before_input(&ctx);
        crate::shortcuts::handle(h.state_mut(), &ctx);
    }
}

fn history(h: &Harness<'_, Box<PhotocraftApp>>) -> (usize, Option<String>) {
    let st = h.state().session.active().unwrap();
    (st.history.past_len(), st.history.undo_label().map(str::to_owned))
}

#[test]
fn live_shape_header_tabs_switch_between_shape_properties_and_masks_by_click_and_keyboard() {
    let mut h = harness(live_rect_session());
    // Both icon tabs are registered and distinct.
    crate::icons::register();
    let ((shape_label, shape_icon), (masks_label, masks_icon)) = (shape_tab_face(0), shape_tab_face(1));
    assert!(craft::ui::primitives::has_icon(&shape_icon), "{shape_label} icon registered");
    assert!(craft::ui::primitives::has_icon(&masks_icon), "{masks_label} icon registered");
    assert_ne!(shape_icon, masks_icon);

    // Starts on Shape Properties even with no layer mask; masks-page controls must not leak onto page 0.
    let shape_tab = h.get_by_role_and_label(Role::Tab, "Shape Properties");
    let masks_tab = h.get_by_role_and_label(Role::Tab, "Masks");
    assert_eq!(shape_tab.accesskit_node().is_selected(), Some(true));
    assert_eq!(masks_tab.accesskit_node().is_selected(), Some(false));
    assert!(h.query_by_role_and_label(Role::Heading, "Transform").is_some(), "Shape Properties page shows Transform");
    assert!(h.query_by_role_and_label(Role::Image, "Shape Path").is_none(), "Shape Properties page must not show Shape Path thumbnail");
    assert!(h.query_by_role_and_label(Role::Button, "Add Layer Mask").is_none(), "Shape Properties page must not show Add Layer Mask");
    assert!(h.query_by_role_and_label(Role::Button, "Target Shape Path").is_none(), "Shape Properties page must not show Target Shape Path");
    assert!(h.query_by_role_and_label(Role::Button, "Load Selection from Mask").is_none(), "Shape Properties page must not show mask footer");

    // Click switches to Masks page (no Transform/Appearance; Shape Path controls present).
    masks_tab.click();
    frames(&mut h, 3);
    assert_eq!(h.get_by_role_and_label(Role::Tab, "Masks").accesskit_node().is_selected(), Some(true));
    assert!(h.query_by_role_and_label(Role::Heading, "Transform").is_none(), "Masks page hides Transform");
    assert!(h.query_by_role_and_label(Role::Heading, "Appearance").is_none(), "Masks page hides Appearance");
    assert!(h.query_by_role_and_label(Role::Image, "Shape Path").is_some(), "Masks page shows Shape Path thumbnail");
    assert!(h.query_by_role_and_label(Role::Button, "Add Layer Mask").is_some(), "Masks page shows Add Layer Mask");
    assert!(h.query_by_role_and_label(Role::Button, "Target Shape Path").is_some(), "Masks page shows Target Shape Path");
    assert!(h.query_by_role_and_label(Role::Button, "Load Selection from Mask").is_some(), "Masks page shows mask footer");

    // Keyboard navigation moves focus between the tabs and Enter / Space activates the focused tab.
    h.key_press(egui::Key::ArrowLeft);
    frames(&mut h, 2);
    h.key_press(egui::Key::Enter);
    frames(&mut h, 3);
    assert_eq!(h.get_by_role_and_label(Role::Tab, "Shape Properties").accesskit_node().is_selected(), Some(true));
    assert!(h.query_by_role_and_label(Role::Heading, "Transform").is_some(), "ArrowLeft + Enter returns to Shape Properties");

    h.key_press(egui::Key::ArrowRight);
    frames(&mut h, 2);
    h.key_press(egui::Key::Space);
    frames(&mut h, 3);
    assert_eq!(h.get_by_role_and_label(Role::Tab, "Masks").accesskit_node().is_selected(), Some(true));
    assert!(h.query_by_role_and_label(Role::Heading, "Transform").is_none(), "ArrowRight + Space returns to Masks page");
}

#[test]
fn shape_path_masks_page_shows_header_controls_refine_and_footer_states() {
    let mut h = harness(live_rect_session());
    h.get_by_role_and_label(Role::Tab, "Masks").click();
    frames(&mut h, 3);

    // Thumbnail + name
    assert!(h.query_by_role_and_label(Role::Image, "Shape Path").is_some(), "Shape Path thumbnail");
    assert!(h.query_all_by_label("Shape Path").count() >= 2, "thumbnail and visible Shape Path label");

    // Add Layer Mask (enabled) and Target Shape Path (pressed)
    let add = h.get_by_role_and_label(Role::Button, "Add Layer Mask");
    assert!(!add.accesskit_node().is_disabled(), "Add Layer Mask is enabled without a layer mask");
    let target = h.get_by_role_and_label(Role::Button, "Target Shape Path");
    assert_eq!(target.accesskit_node().toggled(), Some(Toggled::True), "Target Shape Path is pressed");

    // Density & Feather sliders
    assert!(h.query_all_by_role(Role::Slider).any(|n| n.accesskit_node().label().as_deref() == Some("Density")));
    assert!(h.query_all_by_role(Role::Slider).any(|n| n.accesskit_node().label().as_deref() == Some("Feather")));

    // Greyed refine buttons
    for label in ["Select and Mask…", "Color Range…", "Invert"] {
        let node = h.get_by_role_and_label(Role::Button, label);
        assert!(node.accesskit_node().is_disabled(), "{label} is greyed on a shape path");
    }

    // 4-button footer: Load Selection enabled; Apply, Disable, Delete greyed
    let load = h.get_by_role_and_label(Role::Button, "Load Selection from Mask");
    assert!(!load.accesskit_node().is_disabled(), "Load Selection from Mask is enabled");
    for label in ["Apply Mask", "Disable Mask", "Delete Mask"] {
        let node = h.get_by_role_and_label(Role::Button, label);
        assert!(node.accesskit_node().is_disabled(), "{label} is greyed on a shape path");
    }
}

#[test]
fn add_layer_mask_creates_white_mask_and_switches_to_layer_mask_page() {
    let mut h = harness(live_rect_session());
    h.get_by_role_and_label(Role::Tab, "Masks").click();
    frames(&mut h, 3);

    let (before, _) = history(&h);
    h.get_by_role_and_label(Role::Button, "Add Layer Mask").click();
    frames(&mut h, 4);

    assert_eq!(history(&h), (before + 1, Some("Add Layer Mask".to_owned())));
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let mask = layer.mask.as_ref().expect("white layer mask added");
    assert_eq!(mask.surface.sample_channel(0, 0, 0), 1.0, "white reveal-all mask");
    assert!(h.state().ui.mask_target, "layer mask is targeted");
    assert!(h.query_by_role_and_label(Role::Heading, "Layer Mask").is_some(), "switched to Layer Mask page");
    assert!(h.query_by_role_and_label(Role::Image, "Shape Path").is_none(), "no longer on Shape Path page");
}

#[test]
fn load_selection_from_shape_path_selects_rectangle_area_in_one_step() {
    let mut h = harness(live_rect_session());
    h.get_by_role_and_label(Role::Tab, "Masks").click();
    frames(&mut h, 3);

    let (before, _) = history(&h);
    h.get_by_role_and_label(Role::Button, "Load Selection from Mask").click();
    frames(&mut h, 4);

    assert_eq!(history(&h), (before + 1, Some("Selection Change".to_owned())));
    let st = h.state().session.active().unwrap();
    let sel = st.doc.selection.as_ref().expect("selection created from shape path");
    // Rectangle is [12, 16, 24, 20] -> x in [12, 36), y in [16, 36).
    assert!(sel.sample_channel(24, 26, 0) > 0.99, "inside rectangle is selected");
    assert!(sel.sample_channel(12, 16, 0) > 0.99, "top-left corner inside rectangle is selected");
    assert!(sel.sample_channel(35, 35, 0) > 0.99, "bottom-right corner inside rectangle is selected");
    assert_eq!(sel.sample_channel(11, 26, 0), 0.0, "left of rectangle is unselected");
    assert_eq!(sel.sample_channel(36, 26, 0), 0.0, "right of rectangle is unselected");
    assert_eq!(sel.sample_channel(24, 15, 0), 0.0, "above rectangle is unselected");
    assert_eq!(sel.sample_channel(24, 36, 0), 0.0, "below rectangle is unselected");
}

#[test]
fn target_shape_path_follows_and_sets_the_target_path() {
    use craft::draw::ui::paths::PathsEvent;
    let mut session = live_rect_session();
    session.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"closed": true, "knots": [[40, 40], [60, 40], [60, 60]]}]}})).unwrap();
    let mut h = harness(session);
    h.get_by_role_and_label(Role::Tab, "Masks").click();
    frames(&mut h, 3);
    let pressed = |h: &Harness<'_, Box<PhotocraftApp>>| h.get_by_role_and_label(Role::Button, "Target Shape Path").accesskit_node().toggled();
    assert_eq!(pressed(&h), Some(Toggled::True), "the shape's path is the target by default");

    // A saved path selected in the Paths panel takes the target.
    crate::vector_ui::apply_paths_event(h.state_mut(), PathsEvent::Select(Some(crate::direct_select::PathRef::Saved(0))));
    frames(&mut h, 3);
    assert_eq!(h.state().ui.selected_path.as_deref(), Some("Path 1"));
    assert_eq!(pressed(&h), Some(Toggled::False), "a saved path is the target, not the shape's");

    // Clicking the button targets the shape's path again: path commands then act on it.
    h.get_by_role_and_label(Role::Button, "Target Shape Path").click();
    frames(&mut h, 3);
    assert_eq!(h.state().ui.selected_path.as_deref(), Some("layer"));
    assert_eq!(crate::vector_ui::active_path_name(h.state()).as_deref(), Some("layer"));
    assert_eq!(pressed(&h), Some(Toggled::True), "the shape's path is the target again");

    // A Path Selection click that put the shape's path away leaves the button released; the click targets it again.
    h.state_mut().ui.tool_options.path_select_all_layers = false;
    h.state_mut().ui.unselected_shape_path = crate::direct_select::Owner::current(h.state());
    frames(&mut h, 3);
    assert_eq!(pressed(&h), Some(Toggled::False), "an unselected shape path is not the target");
    h.get_by_role_and_label(Role::Button, "Target Shape Path").click();
    frames(&mut h, 3);
    assert_eq!(pressed(&h), Some(Toggled::True));
    assert_eq!(crate::vector_ui::active_path_name(h.state()).as_deref(), Some("layer"));
}

#[test]
fn load_selection_from_a_stroke_only_shape_selects_the_path_area_not_the_stroke() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [12, 16, 24, 20], "fill": null, "stroke": {"width": 6, "color": "#0000ff"}})).unwrap();
    let mut h = harness(s);
    h.get_by_role_and_label(Role::Tab, "Masks").click();
    frames(&mut h, 3);

    let (before, _) = history(&h);
    h.get_by_role_and_label(Role::Button, "Load Selection from Mask").click();
    frames(&mut h, 4);

    assert_eq!(history(&h), (before + 1, Some("Selection Change".to_owned())));
    let sel = h.state().session.active().unwrap().doc.selection.clone().expect("selection created from shape path");
    // The inside is selected although nothing paints there; the stroke's outer half is not part of the path.
    assert!(sel.sample_channel(24, 26, 0) > 0.99, "the unpainted inside is selected");
    assert!(sel.sample_channel(12, 16, 0) > 0.99, "the path's top-left corner is selected");
    assert!(sel.sample_channel(35, 35, 0) > 0.99, "the path's bottom-right corner is selected");
    assert_eq!(sel.sample_channel(10, 26, 0), 0.0, "the stroke outside the path is not selected");
    assert_eq!(sel.sample_channel(24, 37, 0), 0.0, "the stroke below the path is not selected");
}

#[test]
fn load_selection_from_a_shown_shape_beside_an_active_layer_selects_the_shapes_path() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let pixel = s.execute("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap();
    let shape = s.execute("shape.create", json!({"kind": "rect", "rect": [12, 16, 24, 20], "fill": "#336699"})).unwrap()["layer"].as_u64().unwrap();
    let mut h = harness(s);
    h.state_mut().run("layer.select", json!({"layer": shape, "mode": "replace"})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": pixel, "mode": "add"})).unwrap();
    frames(&mut h, 4);
    assert_eq!(h.state().session.active().unwrap().active_layer.map(|id| id.0), Some(pixel));
    h.get_by_role_and_label(Role::Tab, "Masks").click();
    frames(&mut h, 3);

    let (before, _) = history(&h);
    h.get_by_role_and_label(Role::Button, "Load Selection from Mask").click();
    frames(&mut h, 4);

    assert_eq!(history(&h), (before + 1, Some("Selection Change".to_owned())));
    let st = h.state().session.active().unwrap();
    assert_eq!(st.active_layer.map(|id| id.0), Some(shape), "the shown shape is active");
    assert_eq!(st.selected_layers().len(), 2, "the layer selection is kept");
    let sel = st.doc.selection.as_ref().expect("selection created from shape path");
    assert!(sel.sample_channel(24, 26, 0) > 0.99, "inside the shape is selected");
    assert_eq!(sel.sample_channel(11, 26, 0), 0.0, "outside the shape is unselected");
    assert_eq!(h.get_by_role_and_label(Role::Tab, "Masks").accesskit_node().is_selected(), Some(true), "the Masks tab stays open");
    assert!(h.query_by_role_and_label(Role::Button, "Load Selection from Mask").is_some(), "the Masks page stays shown");
}

#[test]
fn target_shape_path_beside_an_active_layer_keeps_the_masks_tab_open() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let pixel = s.execute("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap();
    let shape = s.execute("shape.create", json!({"kind": "rect", "rect": [12, 16, 24, 20], "fill": "#336699"})).unwrap()["layer"].as_u64().unwrap();
    let mut h = harness(s);
    h.state_mut().run("layer.select", json!({"layer": shape, "mode": "replace"})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": pixel, "mode": "add"})).unwrap();
    frames(&mut h, 4);
    h.get_by_role_and_label(Role::Tab, "Masks").click();
    frames(&mut h, 3);

    h.get_by_role_and_label(Role::Button, "Target Shape Path").click();
    frames(&mut h, 4);

    let st = h.state().session.active().unwrap();
    assert_eq!(st.active_layer.map(|id| id.0), Some(shape), "the shown shape is active");
    assert_eq!(st.selected_layers().len(), 2, "the layer selection is kept");
    assert_eq!(h.get_by_role_and_label(Role::Tab, "Masks").accesskit_node().is_selected(), Some(true), "the Masks tab stays open");
    assert_eq!(h.get_by_role_and_label(Role::Button, "Target Shape Path").accesskit_node().toggled(), Some(Toggled::True), "the button is pressed");
}

#[test]
fn non_live_path_shape_selected_with_a_pixel_layer_keeps_align_and_distribute() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let pixel = s.execute("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap();
    let path = json!({"subpaths": [{"closed": true, "knots": [[10, 10], [50, 10], [30, 50]]}]});
    let shape = s.execute("shape.create", json!({"kind": "path", "path": path})).unwrap()["layer"].as_u64().unwrap();
    let mut h = harness(s);
    // The pixel layer is selected first, so the shape is the active layer of the two.
    h.state_mut().run("layer.select", json!({"layer": pixel, "mode": "replace"})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": shape, "mode": "add"})).unwrap();
    frames(&mut h, 4);

    let st = h.state().session.active().unwrap();
    assert_eq!(st.selected_layers().len(), 2);
    assert_eq!(st.active_layer.map(|id| id.0), Some(shape));
    assert!(h.query_by_role_and_label(Role::Heading, "Align and Distribute").is_some(), "Align and Distribute stays with several layers selected");
    assert!(h.query_by_role_and_label(Role::Heading, "Transform").is_some(), "the selection keeps its Transform");
    assert!(h.query_by_role_and_label(Role::Button, "Add Layer Mask").is_none(), "no masks-only page with several layers selected");
}

#[test]
fn add_layer_mask_on_a_shown_shape_beside_an_active_masked_layer_opens_the_shapes_mask() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let pixel = s.execute("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerMask.revealAll", json!({"layer": pixel})).unwrap();
    let shape = s.execute("shape.create", json!({"kind": "rect", "rect": [12, 16, 24, 20], "fill": "#336699"})).unwrap()["layer"].as_u64().unwrap();
    let mut h = harness(s);
    h.state_mut().run("layer.select", json!({"layer": shape, "mode": "replace"})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": pixel, "mode": "add"})).unwrap();
    h.state_mut().ui.mask_target = false;
    frames(&mut h, 4);
    assert_eq!(h.state().session.active().unwrap().active_layer.map(|id| id.0), Some(pixel));
    h.get_by_role_and_label(Role::Tab, "Masks").click();
    frames(&mut h, 3);

    h.get_by_role_and_label(Role::Button, "Add Layer Mask").click();
    frames(&mut h, 4);

    let st = h.state().session.active().unwrap();
    assert_eq!(st.active_layer.map(|id| id.0), Some(shape), "the shown shape is active");
    assert_eq!(st.selected_layers().len(), 2, "the selection is kept");
    assert!(st.doc.layer(LayerId(shape)).unwrap().mask.is_some(), "the shape has its mask");
    assert!(h.state().ui.mask_target, "the shape's layer mask is targeted");
    assert!(h.query_by_role_and_label(Role::Heading, "Layer Mask").is_some(), "the shape's Layer Mask page is shown");
}

#[test]
fn non_live_path_shape_shows_only_masks_page() {
    let h = harness(path_shape_session());

    // No Shape Properties / Masks header tabs.
    assert!(h.query_by_role_and_label(Role::Tab, "Shape Properties").is_none(), "non-live shape has no Shape Properties tab");
    assert!(h.query_by_role_and_label(Role::Tab, "Masks").is_none(), "non-live shape has no Masks tab");

    // No Transform, Appearance, or Quick Actions.
    assert!(h.query_by_label("Transform").is_none(), "no Transform on non-live shape");
    assert!(h.query_by_label("Appearance").is_none(), "no Appearance on non-live shape");
    assert!(h.query_by_label("Quick Actions").is_none(), "no Quick Actions on non-live shape");

    // Shows the Shape Path masks page directly.
    assert!(h.query_by_role_and_label(Role::Image, "Shape Path").is_some(), "Shape Path thumbnail shown");
    assert!(h.query_by_role_and_label(Role::Button, "Add Layer Mask").is_some(), "Add Layer Mask button shown");
    assert!(h.query_by_role_and_label(Role::Button, "Load Selection from Mask").is_some(), "footer shown");
}
