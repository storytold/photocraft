//! #12802: the Properties panel of a smart object has an Interpolation menu. Picking a sampler there runs
//! `layer.smartObjects.setInterpolation`: the object re-renders with it in one History state. Other layers have none.
use super::*;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_doc::SmartObject;
use photocraft_geom::{Interpolation, TileRepeat};

type H = Harness<'static, Box<PhotocraftApp>>;

const LABEL: &str = "Interpolation";

/// A 32 x 24 document whose active layer is a smart object made from a red and a blue half, scaled to 400 % without naming
/// a sampler (so it renders with the preference, Bicubic Automatic by default). Returns the app and the smart object's id.
fn fixture() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "SO"})).unwrap();
    app.session
        .edit("setup", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::new(12, 8, 16, 16), &[1.0, 0.0, 0.0, 1.0]);
            surface.fill_rect(photocraft_geom::Rect::new(16, 8, 20, 16), &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let id = LayerId(app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().expect("smart object id"));
    app.run("edit.transform", json!({"scaleX": 400, "scaleY": 400})).unwrap();
    (app, id)
}

fn harness(mut app: Box<PhotocraftApp>) -> H {
    // A tool whose options bar has no Interpolation menu of its own.
    app.ui.tool = crate::state::Tool::Brush;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    h.run_steps(8);
    h
}

fn smart(h: &H, id: LayerId) -> SmartObject {
    match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.clone(),
        other => panic!("not a smart object: {}", other.kind_name()),
    }
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// Done when: the Properties panel of a smart object shows its interpolation, and picking Nearest Neighbor there
/// re-renders the object with it as one History state, which one Undo takes back.
#[test]
fn picking_nearest_neighbor_in_properties_rerenders_the_smart_object() {
    let (app, id) = fixture();
    let mut h = harness(app);
    let before = smart(&h, id);
    let states = history(&h);
    assert_eq!(before.interpolation, None, "no sampler chosen yet");

    let menu = h.get_by_role_and_label(Role::ComboBox, LABEL);
    assert_eq!(
        menu.accesskit_node().value().map(|v| v.to_string()).as_deref(),
        Some("Bicubic Automatic"),
        "an unchosen sampler shows the preference it was drawn with"
    );
    assert!(!menu.accesskit_node().is_disabled());
    // The Properties pane is short by default: give the menu visible room through the workspace resize a user makes,
    // rather than clicking a node whose unscrolled bounds fall outside the pane.
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "ui.dock", json!({"action": {"ResizeGroup": {"panel": "properties", "height": 600.0}}})).unwrap();
    h.run_steps(4);
    let pane = h.get_by_role_and_label(Role::TabPanel, "Properties").rect();
    let menu = h.get_by_role_and_label(Role::ComboBox, LABEL);
    assert!(pane.contains_rect(menu.rect()), "the menu {:?} must be inside the visible Properties pane {pane:?}", menu.rect());
    menu.click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Nearest Neighbor").click();
    h.run_steps(4);

    let after = smart(&h, id);
    assert_eq!(after.interpolation, Some(Interpolation::Nearest));
    assert_ne!(after.cache, before.cache, "the object re-rendered with the new sampler");
    assert_eq!(history(&h), states + 1, "one History state");
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Smart Object Interpolation"));
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, LABEL).accesskit_node().value().map(|v| v.to_string()).as_deref(), Some("Nearest Neighbor"));

    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(smart(&h, id), before, "one Undo restores the object");
}

/// Done when: an object with no sampler stored (as an imported one) can be given Bicubic explicitly from the menu.
#[test]
fn picking_bicubic_on_an_object_with_no_sampler_stores_it() {
    let (app, id) = fixture();
    let mut h = harness(app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "ui.dock", json!({"action": {"ResizeGroup": {"panel": "properties", "height": 600.0}}})).unwrap();
    h.run_steps(4);
    assert_eq!(smart(&h, id).interpolation, None);
    h.get_by_role_and_label(Role::ComboBox, LABEL).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Bicubic").click();
    h.run_steps(4);
    assert_eq!(smart(&h, id).interpolation, Some(Interpolation::Bicubic));
}

/// Done when: the menu is greyed while Free Transform is open on the object, whose Done would store the transform's
/// own sampler over a pick made here, and is live again once the box closes.
#[test]
fn the_menu_is_greyed_while_free_transform_is_open() {
    let (app, _) = fixture();
    let mut h = harness(app);
    let disabled = |h: &H| h.get_by_role_and_label(Role::ComboBox, LABEL).accesskit_node().is_disabled();
    assert!(!disabled(&h));
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "Free Transform is open");
    assert!(disabled(&h), "greyed while the transform owns the sampler");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "Escape closes the box");
    assert!(!disabled(&h), "live again once the box closes");
}

/// Done when: only a smart object's Properties have the menu; a pixel layer's don't.
#[test]
fn a_pixel_layer_has_no_interpolation_menu() {
    let (mut app, _) = fixture();
    app.run("layer.new.layer", json!({})).unwrap();
    let h = harness(app);
    assert!(h.query_by_role_and_label(Role::ComboBox, LABEL).is_none());
}

/// Tiling is switched on and off in the same section, each time as one History state, and works from the keyboard.
#[test]
fn tiling_in_properties_covers_the_canvas_and_takes_it_back() {
    let (mut app, id) = fixture();
    // Smaller than the canvas, so there is room for copies.
    app.run("edit.transform", json!({"scaleX": 20, "scaleY": 20})).unwrap();
    let mut h = harness(app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "ui.dock", json!({"action": {"ResizeGroup": {"panel": "properties", "height": 600.0}}})).unwrap();
    h.run_steps(4);
    let area = |h: &H| smart(h, id).cache.unwrap().content_bounds();
    let (alone, states) = (area(&h), history(&h));
    assert!(h.query_by_role_and_label(Role::ComboBox, "Tile Across").is_none(), "no axes to set while it is off");
    let toggle = |h: &mut H| {
        h.get_by_role_and_label(Role::CheckBox, "Tiling").focus();
        h.run_steps(2);
        h.key_press(egui::Key::Space);
        h.run_steps(6);
    };
    toggle(&mut h);
    assert_eq!(area(&h), h.state().session.active().unwrap().doc.bounds());
    assert_eq!(history(&h), states + 1);
    assert!(h.query_by_role_and_label(Role::ComboBox, "Tile Across").is_some() && h.query_by_role_and_label(Role::ComboBox, "Tile Down").is_some());
    let pick = |h: &mut H, axis: &str, to: &str| {
        h.get_by_role_and_label(Role::ComboBox, axis).click();
        h.run_steps(3);
        h.get_by_role_and_label(Role::ListBoxOption, to).click();
        h.run_steps(6);
    };
    let axes = |h: &H| smart(h, id).tiling.map(|t| (t.across, t.down));
    pick(&mut h, "Tile Down", "Mirror");
    let mirrored = Some((TileRepeat::Repeat, TileRepeat::Mirror));
    assert_eq!(axes(&h), mirrored);
    toggle(&mut h);
    assert_eq!((area(&h), axes(&h), history(&h)), (alone, None, states + 3));
    toggle(&mut h);
    assert_eq!(axes(&h), mirrored, "the axes it had");
    // Off along both axes ends the tiling and takes the menus away; the focus is on what brings them back.
    pick(&mut h, "Tile Across", "Off");
    pick(&mut h, "Tile Down", "Off");
    assert_eq!(axes(&h), None);
    assert!(h.get_by_role_and_label(Role::CheckBox, "Tiling").is_focused());
}
