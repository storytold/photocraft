use craft::behavior::SelectionChange;
use craft::layers::ui::panel::{LayerSelect, LayersEvent};
use craft::layers::ui::tree::LayerPart;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::layers_events::apply_layers_events;
use crate::panels::registry;

/// 800 x 600 px RGB 8-bit document with a filled layer 100,100..400,400 and a vector mask rect 200,150..350,300,
/// targeted in the Properties panel.
fn vector_mask_doc() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 300, "height": 300})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.vectorMask.add", json!({"path": {"subpaths": [{"closed": true, "knots": [[200, 150], [350, 150], [350, 300], [200, 300]]}]}})).unwrap();
    app.ui.vector_mask_target = true;
    app
}

fn flyout_ids(app: &PhotocraftApp) -> Vec<Option<String>> {
    let panel = registry::entry("properties").unwrap();
    (panel.rows)(app)
        .into_iter()
        .map(|row| match row {
            PanelRow::Command(command) => Some(command.id),
            PanelRow::Separator => None,
            _ => panic!("unexpected Properties row"),
        })
        .collect()
}

fn selection_bounds(app: &PhotocraftApp) -> (i32, i32, i32, i32) {
    let sel = app.session.active().unwrap().doc.selection.as_ref().expect("expected selection");
    let b = sel.content_bounds();
    (b.x0, b.y0, b.x1, b.y1)
}

#[test]
fn vector_mask_flyout_lists_three_selection_entries_without_mask_options() {
    let mut app = vector_mask_doc();
    let panel = registry::entry("properties").unwrap();
    let ids = flyout_ids(&app);
    assert_eq!(ids.len(), 3, "only the 3 vector-mask selection entries, no mask options or separator: {ids:?}");

    let states = (panel.states)(&app, panel.id);
    let expected_titles = ["Add Vector Mask To Selection", "Subtract Vector Mask From Selection", "Intersect Vector Mask With Selection"];
    for (id, title) in ids.iter().zip(expected_titles) {
        let id = id.as_ref().unwrap();
        let (_, state) = states.iter().find(|(c, _)| &c.id == id).expect("state for command");
        assert_eq!(*state, CommandState::new().title(title));
    }

    // Greyed while no mask is targeted.
    app.ui.vector_mask_target = false;
    assert!(flyout_ids(&app).is_empty());
    let untargeted_states = (panel.states)(&app, panel.id);
    for (id, title) in ids.into_iter().flatten().zip(expected_titles) {
        let (_, state) = untargeted_states.iter().find(|(c, _)| c.id == id).expect("disabled state for command");
        assert_eq!(*state, CommandState::new().enabled(false).title(title));
    }
}

#[test]
fn vector_mask_flyout_operations_update_selection_with_or_without_existing_selection() {
    let panel = registry::entry("properties").unwrap();
    let ops = {
        let app = vector_mask_doc();
        let ids: Vec<String> = (panel.rows)(&app)
            .into_iter()
            .filter_map(|row| match row {
                PanelRow::Command(command) => Some(command.id),
                _ => None,
            })
            .collect();
        assert_eq!(ids.len(), 3);
        ids
    };

    // With 250,200 to 450,400 selected first.
    let cases = [(0, (200, 150, 450, 400), true), (1, (250, 200, 450, 400), false), (2, (250, 200, 350, 300), true)];
    for (idx, expected_bounds, expect_overlap_selected) in cases {
        let mut app = vector_mask_doc();
        app.run("select.rect", json!({"x": 250, "y": 200, "width": 200, "height": 200})).unwrap();
        let ctx = app.ctx().clone();
        assert!(registry::run_fired(&mut app, &ctx, &CommandRef::new(&ops[idx])));
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Selection Change"));
        assert_eq!(selection_bounds(&app), expected_bounds, "idx={idx}");
        let sel = app.session.active().unwrap().doc.selection.as_ref().unwrap();
        assert_eq!(sel.pixel(300, 250)[0] > 0.5, expect_overlap_selected, "overlap pixel at 300,250 for idx={idx}");
    }

    // Without a selection, each entry selects 200,150 to 350,300.
    for (idx, id) in ops.iter().enumerate() {
        let mut app = vector_mask_doc();
        let ctx = app.ctx().clone();
        assert!(registry::run_fired(&mut app, &ctx, &CommandRef::new(id)));
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Selection Change"));
        assert_eq!(selection_bounds(&app), (200, 150, 350, 300), "without selection idx={idx}");
    }
}

fn new_adjustment_with_path(kind: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let path = json!({"subpaths": [{"closed": true, "knots": [[200, 150], [350, 150], [350, 300], [200, 300]]}]});
    app.run(&format!("layer.newAdjustmentLayer.{kind}"), json!({ "path": path })).unwrap();
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(layer.vector_mask.is_some() && layer.mask.is_none(), "{kind}: the path became a vector mask");
    assert!(app.ui.vector_mask_target && !app.ui.mask_target, "{kind}: the new vector mask is targeted");
    assert_eq!(app.ui.properties_layer, Some(layer.id.0), "{kind}: Properties is opened for the new layer");
    app
}

fn enabled_vector_ids(app: &PhotocraftApp) -> Vec<String> {
    let panel = registry::entry("properties").unwrap();
    let states = (panel.states)(app, panel.id);
    states.iter().filter(|(c, s)| c.id.starts_with("propertiesPanel:loadVectorMask:") && s.is_enabled()).map(|(c, _)| c.id.clone()).collect()
}

#[test]
fn a_new_vibrance_adjustment_with_a_selected_path_lists_the_vector_mask_entries() {
    let app = new_adjustment_with_path("vibrance");
    assert_eq!(flyout_ids(&app).len(), 3, "Properties shows the vector mask of the new Vibrance layer");
    assert_eq!(enabled_vector_ids(&app).len(), 3);
}

#[test]
fn invert_and_posterize_on_their_adjustment_tab_list_no_vector_mask_entries_until_the_mask_is_shown() {
    for kind in ["invert", "posterize"] {
        let mut app = new_adjustment_with_path(kind);
        assert!(flyout_ids(&app).is_empty(), "{kind}: the Adjustment tab is shown, not the vector mask");
        assert!(enabled_vector_ids(&app).is_empty(), "{kind}: the entries are greyed with it");
        // The cached states follow the override, as the panel body does.
        app.ui.properties_layer = None;
        assert_eq!(flyout_ids(&app).len(), 3, "{kind}: the vector mask is shown");
        assert_eq!(enabled_vector_ids(&app).len(), 3, "{kind}: the entries are live with it");
    }
}

/// The Properties panel menu as it is drawn, top to bottom; the menu is closed again.
fn drawn_menu(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    let button = h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click_at(h, button);
    let label = |node: &egui_kittest::Node<'_>| node.accesskit_node().label().unwrap_or_default().to_string();
    let popup = h
        .query_all_by_role(Role::Menu)
        .find(|menu| menu.children_recursive().any(|node| label(&node) == "Close Tab Group"))
        .expect("the Properties panel menu is open");
    let rows = popup.children_recursive().filter(|node| node.accesskit_node().role() == Role::MenuItem).map(|node| label(&node)).collect();
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    rows
}

fn click_at(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>, at: egui::Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

#[test]
fn the_mask_tab_of_a_new_invert_or_posterize_layer_lists_the_vector_mask_entries() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for kind in ["invert", "posterize"] {
        let mut app = new_adjustment_with_path(kind);
        let layer = app.ui.properties_layer;
        crate::panels::panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
        let mut h = app_harness(app);
        let lists = |rows: &[String]| rows.iter().any(|row| row == "Add Vector Mask To Selection");
        for (tab, shows_mask) in [("Adjustment", false), ("Mask", true), ("Adjustment", false)] {
            let at = h.get_by_role_and_label(Role::Tab, tab).rect().center();
            click_at(&mut h, at);
            let rows = drawn_menu(&mut h);
            assert_eq!(lists(&rows), shows_mask, "{kind}, {tab} tab: {rows:?}");
            assert_eq!(held_enabled(&h, "propertiesPanel:loadVectorMask:add"), Some(shows_mask), "{kind}, {tab} tab");
            assert_eq!(h.state().ui.properties_layer, layer, "{kind}: the tabs stay");
        }
    }
}

/// The vector mask's thumbnail switches a new Invert or Posterize layer's Properties to the mask, so its entries are
/// listed, even when the layer also has a pixel mask and the marker was set by its creation.
#[test]
fn clicking_the_vector_mask_thumbnail_of_a_new_invert_or_posterize_layer_lists_the_vector_mask_entries() {
    for kind in ["invert", "posterize"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
        app.run(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).unwrap();
        let id = app.session.active().unwrap().active_layer.unwrap();
        assert!(app.session.active().unwrap().doc.layer(id).unwrap().mask.is_some(), "{kind}: the layer has its default pixel mask");
        app.run("layer.vectorMask.revealAll", json!({})).unwrap();
        let ctx = app.ctx().clone();
        let click = |app: &mut PhotocraftApp, part: Option<LayerPart>| {
            let select = LayerSelect::new(SelectionChange::Set(vec![id]), part);
            apply_layers_events(app, &ctx, vec![LayersEvent::Select(select)]);
        };
        // A row click targets the pixel mask again, keeping the tabs.
        click(&mut app, None);
        assert!(app.ui.mask_target && !app.ui.vector_mask_target, "{kind}: the pixel mask is targeted");
        assert_eq!(app.ui.properties_layer, Some(id.0), "{kind}: Properties still shows the layer's tabs");
        assert!(enabled_vector_ids(&app).is_empty(), "{kind}: the pixel mask is shown, so the vector mask entries are greyed");

        click(&mut app, Some(LayerPart::VectorMask));
        assert!(app.ui.vector_mask_target, "{kind}: the vector mask is targeted");
        assert_eq!(app.ui.properties_layer, None, "{kind}: the thumbnail shows the mask controls");
        assert_eq!(flyout_ids(&app).len(), 3, "{kind}: the vector mask is shown");
        assert_eq!(enabled_vector_ids(&app).len(), 3, "{kind}: the entries are live with it");
    }
}

/// The Mask tab of a layer with both masks shows the pixel mask, so the targeted vector mask's entries stay out.
#[test]
fn a_mask_tab_that_shows_the_pixel_mask_lists_no_vector_mask_entries() {
    let mut app = new_adjustment_with_path("invert");
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.ui.vector_mask_target = true;
    app.ui.mask_target = false;
    app.ui.properties_layer = app.session.active().unwrap().active_layer.map(|layer| layer.0);
    crate::panels::panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = app_harness(app);
    let at = h.get_by_role_and_label(Role::Tab, "Mask").rect().center();
    click_at(&mut h, at);
    assert!(flyout_ids(h.state()).is_empty());
    assert_eq!(held_enabled(&h, "propertiesPanel:loadVectorMask:add"), Some(false));
}

fn held_enabled(h: &egui_kittest::Harness<'static, Box<PhotocraftApp>>, id: &str) -> Option<bool> {
    h.state().framework.held_states.states.get(&CommandRef::new(id)).map(|state| state.is_enabled())
}

/// The runtime treats a command without a published state as enabled, so each family must be published greyed
/// while the other is targeted, however the target moved.
#[test]
fn the_untargeted_mask_family_is_published_disabled_on_every_target_switch() {
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("layer.vectorMask.revealAll", json!({})).unwrap();
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    let pixel = "layersPanel:loadMask:add";
    let vector = "propertiesPanel:loadVectorMask:add";
    for (mask, vector_mask, expected) in
        [(true, false, (true, false)), (false, true, (false, true)), (true, false, (true, false)), (false, false, (false, false))]
    {
        h.state_mut().ui.mask_target = mask;
        h.state_mut().ui.vector_mask_target = vector_mask;
        h.run_steps(3);
        assert_eq!((held_enabled(&h, pixel), held_enabled(&h, vector)), (Some(expected.0), Some(expected.1)), "pixel {mask}, vector {vector_mask}");
    }
}
