//! No Thumbnails: each Layers row keeps a glyph of its kind where its picture was, and its accessible description
//! names the kind in words, so the glyph is not the only signal of it (#20345). A right-click on the glyph opens the
//! thumbnail menu, whose sizes bring the thumbnails back (#23461).

use craft::ui::list::ThumbSize;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn no_thumbnails_rows_name_their_kind_in_the_description() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 160, "height": 120})).unwrap();
    session.execute("layer.new.layer", json!({"name": "Red"})).unwrap();
    let video = session.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap();
    session.execute("layer.setProps", json!({"layer": video, "name": "Clip"})).unwrap();
    let mut harness = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default())
    });
    harness.state_mut().ui.layers_settings.options.thumbnail_size = ThumbSize::None;
    harness.run_steps(8);
    let said = |name: &str| harness.get_by_role_and_label(Role::TreeItem, name).accesskit_node().description().unwrap_or_default();
    let (red, clip) = (said("Red"), said("Clip"));
    assert!(red.contains("pixel layer"), "{red}");
    assert!(clip.contains("video layer") && !clip.contains("pixel layer"), "{clip}");
}

/// With No Thumbnails, a right-click on a row's kind glyph opens the thumbnail menu as on a thumbnail, and its Small
/// Thumbnails brings the thumbnails back; a right-click on the name keeps the layer menu, which offers no sizes.
#[test]
fn the_kind_glyph_opens_the_thumbnail_menu_whose_sizes_bring_the_thumbnails_back() {
    use crate::layers_panel_nodes::{click, harness, name_point, right_click};
    use egui::Modifiers;

    let mut session = Session::new();
    // No update check: its prompt is modal and would take the clicks.
    session.execute("prefs.set", json!({"path": "general.automaticallyCheckUpdates", "value": false})).unwrap();
    session.execute("file.new", json!({"width": 160, "height": 120})).unwrap();
    session.execute("layer.new.layer", json!({"name": "Red"})).unwrap();
    let mut h = harness(session);
    h.state_mut().ui.layers_settings.options.thumbnail_size = ThumbSize::None;
    h.run_steps(8);
    let size_item = |h: &crate::layers_panel_nodes::H| {
        [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio]
            .into_iter()
            .flat_map(|role| h.query_all_by_role(role))
            .find(|node| node.accesskit_node().label().as_deref() == Some("Small Thumbnails"))
            .map(|node| node.rect().center())
    };

    let at = name_point(&h, "Red");
    right_click(&mut h, at);
    assert!(size_item(&h).is_none(), "the name keeps the layer menu");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);

    let node = h.get_by_role_and_label(Role::TreeItem, "Red").accesskit_node().locate().0;
    let glyph = craft::layers::testing::icon_rect(&h.ctx, node).expect("the Red row shows its kind glyph");
    right_click(&mut h, glyph.center());
    let small = size_item(&h).expect("the glyph opens the thumbnail menu with the sizes");
    click(&mut h, small, Modifiers::NONE);
    h.run_steps(3);
    assert_eq!(h.state().ui.layers_settings.options.thumbnail_size, ThumbSize::Small, "the thumbnails are back");
}

/// A hidden group keeps the layer menu on its thumbnail (#16777 did not measure hidden rows), but at No Thumbnails
/// its folder glyph opens the thumbnail menu, or the row would have no way to the sizes (#23461).
#[test]
fn a_hidden_groups_glyph_opens_the_thumbnail_menu_at_no_thumbnails() {
    use crate::panels::layers_tree::{PhotoLayers, THUMB_SIZE, row_menu};
    use craft::layers::ui::panel::MenuTarget;
    use craft::layers::ui::tree::{LayerPart, LayerRowKey};

    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40})).unwrap();
    app.run("layer.new.group", json!({"name": "G"})).unwrap();
    let group = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.setProps", json!({"layer": group.0, "visible": false})).unwrap();
    let offers_sizes = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let tree = PhotoLayers::new(app, st, &Default::default(), false, None);
        let mut target = MenuTarget::new(Some(LayerRowKey::Layer(group)));
        target.part = Some(LayerPart::Pixels);
        row_menu(app, &tree, &target).iter().any(|e| e.value().is_some_and(|v| v.starts_with(THUMB_SIZE)))
    };
    assert!(!offers_sizes(&app), "with thumbnails, a hidden group's thumbnail keeps the layer menu");
    app.ui.layers_settings.options.thumbnail_size = ThumbSize::None;
    assert!(offers_sizes(&app), "at No Thumbnails the glyph offers the sizes");
}
