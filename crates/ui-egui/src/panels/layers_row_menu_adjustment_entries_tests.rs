use craft::layers::ui::panel::MenuTarget;
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{click, layer_id, name_point};
use crate::panels::layers_tree::{PhotoLayers, row_menu};

const TARGET: &str = "Masked levels";
const PIXEL: &str = "Underlying pixels";
type AppHarness = Harness<'static, Box<PhotocraftApp>>;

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

fn open_row_menu(h: &mut AppHarness, name: &str) {
    let at = name_point(h, name);
    h.event(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(4);
}

fn menu_point(h: &AppHarness, label: &str) -> Pos2 {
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
    let mut h = Harness::builder().with_size(vec2(1440.0, 1200.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session(), crate::Services::default())
    });
    h.run_steps(8);
    let target = layer_id(h.state(), TARGET);
    let pixel = layer_id(h.state(), PIXEL);
    let original = h.state().session.active().unwrap().doc.layer(target).unwrap().clone();
    assert!(original.clipped && original.mask.is_some(), "the fixture has an actual clipping relationship and mask");

    h.state_mut().run("layer.select", json!({"layer": pixel.0, "mode": "replace"})).unwrap();
    h.run_steps(3);
    open_row_menu(&mut h, TARGET);
    let blending = menu_point(&h, "Blending Options…");
    let edit = menu_point(&h, "Edit Adjustment…");
    let replace = menu_point(&h, "Replace Adjustment");
    assert!(blending.y < edit.y && edit.y < replace.y, "the adjustment entries follow Blending Options");
    click(&mut h, replace, Modifiers::NONE);
    // Hue Curves sits where the New Adjustment Layer menu puts it (#6241).
    let hue = ["Hue/Saturation", "Hue Curves", "Color Balance"].map(|label| menu_point(&h, label).y);
    assert!(hue[0] < hue[1] && hue[1] < hue[2], "{hue:?}");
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
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().doc.layer(target), Some(&original));
    open_row_menu(&mut h, PIXEL);
    menu_point(&h, "Blending Options…");
    for label in ["Edit Adjustment…", "Replace Adjustment"] {
        assert!(!h.query_all_by_label(label).any(|node| matches!(node.accesskit_node().role(), Role::MenuItem | Role::MenuItemCheckBox)));
    }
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
