use craft::layers::ui::panel::MenuTarget;
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use craft::ui::menu::MenuRow;
use egui::accesskit::Role;
use egui::{Modifiers, Pos2};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{H, click, harness, layer_id, name_point, right_click};
use crate::panels::layers_tree::{PhotoLayers, row_menu, row_menu_rows};

const TARGET: &str = "Masked levels";
const PIXEL: &str = "Underlying pixels";

fn session() -> photocraft_engine::Session {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 140, "height": 100})).unwrap();
    session.execute("layer.new.layer", json!({"name": PIXEL})).unwrap();
    session.execute("select.rect", json!({"x": 8, "y": 10, "width": 70, "height": 42})).unwrap();
    session
        .execute("layer.newAdjustmentLayer.levels", json!({"name": TARGET, "clipToPrevious": true, "mode": "multiply", "opacity": 0.45, "gamma": 1.2}))
        .unwrap();
    assert!(session.active().unwrap().doc.selection.is_none(), "creating the adjustment moves the selection into its layer mask");
    session
}

fn menu_point(h: &H, label: &str) -> Pos2 {
    let entry = h
        .query_all_by_label(label)
        .find(|node| matches!(node.accesskit_node().role(), Role::MenuItem | Role::MenuItemCheckBox))
        .unwrap_or_else(|| panic!("no menu item named {label:?}"));
    assert!(!entry.accesskit_node().is_disabled(), "{label} is enabled");
    entry.rect().center()
}

#[test]
fn replacement_from_the_row_menu_preserves_everything_except_the_adjustment() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(session());
    let target = layer_id(h.state(), TARGET);
    let pixel = layer_id(h.state(), PIXEL);
    let original = h.state().session.active().unwrap().doc.layer(target).unwrap().clone();
    assert!(original.clipped && original.mask.is_some(), "the fixture has an actual clipping relationship and mask");

    h.state_mut().run("layer.select", json!({"layer": pixel.0, "mode": "replace"})).unwrap();
    h.run_steps(3);
    let at = name_point(&h, TARGET);
    right_click(&mut h, at);
    let blending = menu_point(&h, "Blending Options…");
    let edit = menu_point(&h, "Edit Adjustment…");
    let replace = menu_point(&h, "Replace Adjustment");
    assert!(blending.y < edit.y && edit.y < replace.y, "the adjustment entries follow Blending Options");
    click(&mut h, replace, Modifiers::NONE);
    let curves = menu_point(&h, "Curves");
    let steps = h.state().session.active().unwrap().history.past_len();
    click(&mut h, curves, Modifiers::NONE);

    let state = h.state().session.active().unwrap();
    let after = state.doc.layer(target).unwrap();
    assert!(matches!(after.content, LayerContent::Adjustment(Adjustment::Curves { .. })));
    let mut expected = original.clone();
    expected.content = after.content.clone();
    assert_eq!(after, &expected);
    assert_eq!(state.history.past_len(), steps + 1);

    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(h.state().session.active().unwrap().doc.layer(target), Some(&original));
    let app = h.state();
    let tree = PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None);
    let rows = row_menu_rows(app, &tree, &MenuTarget::new(Some(LayerRowKey::Layer(pixel))));
    let listed = |name: &str| {
        rows.iter().any(|row| match row {
            MenuRow::Entry(entry) | MenuRow::Shortcut(entry, _) => entry.label().as_str() == name,
            MenuRow::Submenu(label, _) => label.as_str() == name,
            _ => false,
        })
    };
    assert!(listed("Blending Options…") && !listed("Edit Adjustment…") && !listed("Replace Adjustment"), "a pixel layer's menu has neither entry");
}

/// An open transform box greys the Layer menu (#27896), and with it Edit Adjustment… in the menu of the layer's thumbnail:
/// the long one of a clipped layer and the short one. The menu of its name leaves out what can't run.
#[test]
fn an_open_transform_box_greys_edit_adjustment_in_the_row_menus() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // Whether the menus of the layer's name and of its thumbnail offer the entry; `None` where it isn't listed.
    let live = |app: &PhotocraftApp, layer| {
        [None, Some(LayerPart::Pixels)].map(|part| {
            let mut over = MenuTarget::new(Some(LayerRowKey::Layer(layer)));
            over.part = part;
            let tree = PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None);
            row_menu(app, &tree, &over).iter().find(|entry| entry.label().as_str() == "Edit Adjustment…").map(|entry| entry.is_enabled())
        })
    };
    for clipped in [true, false] {
        let mut app = PhotocraftApp::new(session(), crate::Services::default());
        let target = app.session.active().unwrap().active_layer.unwrap();
        if !clipped {
            app.run("layer.releaseClippingMask", json!({})).unwrap();
        }
        assert_eq!(app.session.active().unwrap().doc.layer(target).unwrap().clipped, clipped);
        assert_eq!(live(&app, target), [Some(true); 2], "clipped: {clipped}");
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
        assert!(app.ui.transform.is_some(), "the box opens over the layer's mask");
        assert_eq!(live(&app, target), [None, Some(false)], "clipped: {clipped}");
    }
}

#[test]
fn headless_replacement_rejects_bad_kinds_and_pixel_targets_without_history() {
    let mut s = session();
    let adjustment = s.active().unwrap().active_layer.unwrap();
    let pixel = s.active().unwrap().doc.layers.iter().find(|layer| layer.name == PIXEL).unwrap().id;
    s.execute("layer.select", json!({"layer": pixel.0, "mode": "replace"})).unwrap();
    let before = s.active().unwrap().history.past_len();
    assert!(s.execute("layer.replaceAdjustment", json!({"layer": adjustment.0, "kind": "unknown"})).is_err());
    assert!(s.execute("layer.replaceAdjustment", json!({"layer": pixel.0, "kind": "curves"})).is_err());
    s.execute("layer.replaceAdjustment", json!({"layer": adjustment.0, "kind": "levels"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), before, "same-kind and rejected requests create no history step");
    s.execute("layer.replaceAdjustment", json!({"layer": adjustment.0, "kind": "curves"})).unwrap();
    let state = s.active().unwrap();
    assert_eq!(state.active_layer, Some(pixel), "the explicit target needs no selection change");
    assert!(matches!(&state.doc.layer(adjustment).unwrap().content, LayerContent::Adjustment(Adjustment::Curves { .. })));
    assert_eq!(state.history.past_len(), before + 1);
}
