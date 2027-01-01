//! #31683: the four-button action row at the bottom of the layer mask section in Properties:
//! load selection, apply mask, disable/enable mask, and delete mask.

use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

const LOAD: &str = "Load selection from mask";
const APPLY: &str = "Apply mask";
const TOGGLE: &str = "Disable or enable mask";
const DELETE: &str = "Delete mask";
const ROW: [&str; 4] = [LOAD, APPLY, TOGGLE, DELETE];

/// An 800×600 document with a filled pixel layer whose layer mask is white on `0..200 × 0..600`
/// and black elsewhere.
fn masked_pixel_session() -> photocraft_engine::Session {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute("edit.fill", json!({"color": "#336699"})).unwrap();
    session.execute("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 600})).unwrap();
    session.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    session
}

/// The Properties panel targeting the active layer's pixel mask.
fn harness(session: photocraft_engine::Session) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.ui.mask_target = true;
    app.ui.vector_mask_target = false;
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(360.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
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

fn disabled(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> bool {
    h.get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled()
}

fn toggled(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> Option<Toggled> {
    h.get_by_role_and_label(Role::Button, label).accesskit_node().toggled()
}

fn undo_label(h: &Harness<'_, Box<PhotocraftApp>>) -> Option<String> {
    h.state().session.active().unwrap().history.undo_label().map(str::to_owned)
}

fn history_len(h: &Harness<'_, Box<PhotocraftApp>>) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// Done-when 1: four icon buttons appear in order left-to-right in one row below the Refine row,
/// each with an accessible name.
#[test]
fn four_buttons_appear_in_order_below_refine_row() {
    let h = harness(masked_pixel_session());
    let refine_y = h.get_by_role_and_label(Role::Button, "Invert").rect().center().y;
    let rects: Vec<_> = ROW.iter().map(|label| h.get_by_role_and_label(Role::Button, label).rect()).collect();
    for (label, rect) in ROW.iter().zip(&rects) {
        assert!(rect.is_positive(), "{label} has non-positive rect: {rect:?}");
        assert!(rect.center().y > refine_y, "{label} (y={}) should sit below Refine (y={refine_y})", rect.center().y);
    }
    for pair in rects.windows(2) {
        assert!(pair[0].right() <= pair[1].left() + 0.5, "buttons out of left-to-right order: {rects:?}");
        assert!((pair[0].center().y - pair[1].center().y).abs() < 1.0, "buttons not aligned on one row: {rects:?}");
    }
}

/// Done-when 2: Load selection loads the mask's white area (`0,0` to `200,600`) as the document
/// selection with history step `Load Selection`.
#[test]
fn load_button_loads_mask_as_selection() {
    let mut h = harness(masked_pixel_session());
    assert!(h.state().session.active().unwrap().doc.selection.is_none());
    let before = history_len(&h);

    h.get_by_role_and_label(Role::Button, LOAD).click();
    frames(&mut h, 3);

    let st = h.state().session.active().unwrap();
    let sel = st.doc.selection.as_ref().expect("selection should be loaded from mask");
    assert!(sel.sample_channel(100, 300, 0) > 0.99, "inside white mask region should be selected");
    assert!(sel.sample_channel(199, 599, 0) > 0.99, "right edge of white mask region should be selected");
    assert!(sel.sample_channel(200, 300, 0) < 0.01, "outside white mask region should be unselected");
    assert!(sel.sample_channel(600, 300, 0) < 0.01, "far right should be unselected");
    assert_eq!(history_len(&h), before + 1);
    assert_eq!(undo_label(&h).as_deref(), Some("Load Selection"));
}

/// Done-when 3 (Apply): Apply acts without a confirmation dialog, records `Apply Layer Mask`,
/// bakes the mask into the layer's pixels, and switches Properties back to the layer page.
#[test]
fn apply_button_applies_mask_without_dialog_and_returns_to_layer_page() {
    let mut h = harness(masked_pixel_session());
    let before = history_len(&h);

    h.get_by_role_and_label(Role::Button, APPLY).click();
    frames(&mut h, 4);

    assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "Apply should not open a confirmation dialog");
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(layer.mask.is_none(), "mask should be removed after Apply");
    let surface = layer.surface().unwrap();
    assert!(surface.rgba(100, 300)[3] > 0.99, "masked-in pixel should stay opaque");
    assert!(surface.rgba(400, 300)[3] < 0.01, "masked-out pixel should become transparent");
    assert_eq!(history_len(&h), before + 1);
    assert_eq!(undo_label(&h).as_deref(), Some("Apply Layer Mask"));
    assert!(h.query_by_role_and_label(Role::Button, APPLY).is_none(), "Properties should switch back to the layer page");
}

/// Done-when 4: the enable/disable button exposes its pressed state and records `Disable Layer Mask`
/// and `Enable Layer Mask`.
#[test]
fn toggle_button_exposes_pressed_state_and_records_directional_history_steps() {
    let mut h = harness(masked_pixel_session());
    assert_eq!(toggled(&h, TOGGLE), Some(Toggled::True), "enabled mask starts pressed");
    let before = history_len(&h);

    h.get_by_role_and_label(Role::Button, TOGGLE).click();
    frames(&mut h, 3);

    let st = h.state().session.active().unwrap();
    assert!(!st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().enabled);
    assert_eq!(toggled(&h, TOGGLE), Some(Toggled::False), "disabled mask reports unpressed");
    assert_eq!(history_len(&h), before + 1);
    assert_eq!(undo_label(&h).as_deref(), Some("Disable Layer Mask"));

    h.get_by_role_and_label(Role::Button, TOGGLE).click();
    frames(&mut h, 3);

    let st = h.state().session.active().unwrap();
    assert!(st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().enabled);
    assert_eq!(toggled(&h, TOGGLE), Some(Toggled::True), "re-enabled mask reports pressed");
    assert_eq!(history_len(&h), before + 2);
    assert_eq!(undo_label(&h).as_deref(), Some("Enable Layer Mask"));
}

/// Done-when 3 (Delete): Delete acts without a confirmation dialog, records `Delete Layer Mask`,
/// preserves the layer's pixels, and switches Properties back to the layer page.
#[test]
fn delete_button_deletes_mask_without_dialog_and_returns_to_layer_page() {
    let mut h = harness(masked_pixel_session());
    let before = history_len(&h);

    h.get_by_role_and_label(Role::Button, DELETE).click();
    frames(&mut h, 4);

    assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "Delete should not open a confirmation dialog");
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(layer.mask.is_none(), "mask should be removed after Delete");
    let surface = layer.surface().unwrap();
    assert!(surface.rgba(400, 300)[3] > 0.99, "Delete should leave the layer's pixels intact");
    assert_eq!(history_len(&h), before + 1);
    assert_eq!(undo_label(&h).as_deref(), Some("Delete Layer Mask"));
    assert!(h.query_by_role_and_label(Role::Button, DELETE).is_none(), "Properties should switch back to the layer page");
}

/// A generative layer can carry a pixel mask, but the engine refuses Apply on it until it is rasterized: Apply is
/// greyed, the other three buttons stay live.
#[test]
fn apply_is_greyed_on_a_generative_layer() {
    let mut session = masked_pixel_session();
    session
        .edit("Generative Fill", |doc, active| {
            let l = doc.layer_mut(active.unwrap()).unwrap();
            let shown = l.surface().unwrap().clone();
            l.generative = Some(std::sync::Arc::new(photocraft_doc::Generative::new("a cloud", vec![shown])));
            Ok(())
        })
        .unwrap();
    let h = harness(session);
    assert!(!disabled(&h, LOAD), "Load stays live on a generative layer");
    assert!(disabled(&h, APPLY), "Apply is greyed on a generative layer");
    assert!(!disabled(&h, TOGGLE), "Toggle stays live on a generative layer");
    assert!(!disabled(&h, DELETE), "Delete stays live on a generative layer");
}

/// Done-when 5: buttons are greyed whenever their underlying engine command is unavailable
/// (Lock All greys Apply and Delete, which the engine refuses, not Toggle; non-raster layers grey
/// Apply). The Layer › Layer Mask menu's whole-menu greying (Lock All, several layers selected)
/// does not hold the buttons.
#[test]
fn buttons_grey_when_underlying_commands_are_unavailable() {
    // Lock All on a pixel layer with a mask: Apply and Delete are greyed; Load and Toggle stay live.
    let mut session = masked_pixel_session();
    session.execute("layer.lockLayers", json!({"all": true})).unwrap();
    let mut h = harness(session);
    assert!(!disabled(&h, LOAD), "Load selection stays available under Lock All");
    assert!(disabled(&h, APPLY), "Apply is greyed under Lock All");
    assert!(!disabled(&h, TOGGLE), "Toggle stays live under Lock All: the engine only needs a mask");
    assert!(disabled(&h, DELETE), "Delete is greyed under Lock All");

    let before = history_len(&h);
    for label in [APPLY, DELETE] {
        h.get_by_role_and_label(Role::Button, label).click();
        frames(&mut h, 2);
    }
    assert_eq!(history_len(&h), before, "greyed buttons must not record history steps");
    let st = h.state().session.active().unwrap();
    assert!(st.doc.layer(st.active_layer.unwrap()).unwrap().mask.is_some(), "mask must remain");

    h.get_by_role_and_label(Role::Button, TOGGLE).click();
    frames(&mut h, 3);
    let st = h.state().session.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().expect("mask must remain");
    assert!(!mask.enabled, "Toggle runs under Lock All");
    assert_eq!(history_len(&h), before + 1);
    assert_eq!(undo_label(&h).as_deref(), Some("Disable Layer Mask"));

    // A group's Lock All reaches the layer inside it: the engine refuses Apply and Delete there too.
    let mut grouped = masked_pixel_session();
    grouped.execute("layer.groupLayers", json!({})).unwrap();
    let (layer, group) = {
        let d = grouped.active().unwrap();
        let group = d.active_layer.unwrap();
        (d.doc.layer(group).unwrap().children().unwrap()[0].id, group)
    };
    grouped.execute("layer.select", json!({"layer": group.0})).unwrap();
    grouped.execute("layer.lockLayers", json!({"all": true})).unwrap();
    grouped.execute("layer.select", json!({"layer": layer.0})).unwrap();
    let h = harness(grouped);
    assert!(disabled(&h, APPLY), "Apply is greyed under a group's Lock All");
    assert!(!disabled(&h, TOGGLE), "Toggle stays live under a group's Lock All");
    assert!(disabled(&h, DELETE), "Delete is greyed under a group's Lock All");

    // Two layers selected, the active one's mask targeted: the menu greys, the buttons do not.
    let mut session = masked_pixel_session();
    let masked = session.active().unwrap().active_layer.unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute("layer.select", json!({"layer": masked.0, "mode": "add"})).unwrap();
    let d = session.active().unwrap();
    assert_eq!(d.selected_layers().len(), 2, "two layers are selected");
    assert_eq!(d.active_layer, Some(masked), "the masked layer is active");
    let mut h = harness(session);
    assert!(crate::enable_rules::layer_mask_menu_blocks(h.state(), "layer.layerMask.delete"), "the Layer Mask menu is greyed as a whole");
    for label in ROW {
        assert!(!disabled(&h, label), "{label} stays live with several layers selected");
    }
    let before = history_len(&h);
    h.get_by_role_and_label(Role::Button, TOGGLE).click();
    frames(&mut h, 3);
    assert_eq!(history_len(&h), before + 1);
    assert_eq!(undo_label(&h).as_deref(), Some("Disable Layer Mask"));

    // Apply sets aside the layer's own pixel lock only when it is the layer's sole lock, and always honours a group's.
    let locked_layer = |own: serde_json::Value, group_lock: Option<serde_json::Value>| {
        let mut s = masked_pixel_session();
        if let Some(group_lock) = group_lock {
            s.execute("layer.groupLayers", json!({})).unwrap();
            let (layer, group) = {
                let d = s.active().unwrap();
                let group = d.active_layer.unwrap();
                (d.doc.layer(group).unwrap().children().unwrap()[0].id, group)
            };
            s.execute("layer.select", json!({"layer": group.0})).unwrap();
            s.execute("layer.lockLayers", group_lock).unwrap();
            s.execute("layer.select", json!({"layer": layer.0})).unwrap();
        }
        s.execute("layer.lockLayers", own).unwrap();
        harness(s)
    };
    let h = locked_layer(json!({"pixels": true}), None);
    assert!(!disabled(&h, APPLY), "Apply stays live with the layer's pixel lock alone");
    let h = locked_layer(json!({"pixels": true, "position": true}), None);
    assert!(disabled(&h, APPLY), "Apply is greyed when the pixel lock is not the layer's only lock");
    assert!(!disabled(&h, DELETE), "Delete does not need the pixels unlocked");
    let h = locked_layer(json!({"pixels": true}), Some(json!({"pixels": true})));
    assert!(disabled(&h, APPLY), "Apply is greyed under a group's pixel lock");
    let h = locked_layer(json!({"position": true}), Some(json!({"position": true})));
    assert!(!disabled(&h, APPLY), "Apply stays live under position locks");

    // Non-raster layer (group with a layer mask): Apply is greyed; Load, Toggle, and Delete stay live.
    let mut group_session = photocraft_engine::Session::new();
    group_session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    group_session.execute("layer.new.group", json!({})).unwrap();
    group_session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let h = harness(group_session);
    assert!(!disabled(&h, LOAD), "Load stays live on a group mask");
    assert!(disabled(&h, APPLY), "Apply is greyed on a group mask");
    assert!(!disabled(&h, TOGGLE), "Toggle stays live on a group mask");
    assert!(!disabled(&h, DELETE), "Delete stays live on a group mask");
}

/// Properties panel on a tabbed adjustment layer (Posterize or Invert) with its layer icon targeted,
/// so the Adjustment and Mask tabs are shown.
fn tabbed_adjustment_harness(cmd: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 96, "height": 64})).unwrap();
    session.execute(cmd, json!({})).unwrap();
    session.execute("channel.target.composite", json!({})).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.ui.mask_target = false;
    app.ui.vector_mask_target = false;
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(360.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    frames(&mut h, 4);
    h
}

/// Deleting the pixel mask from a Posterize layer's Mask tab returns to its Adjustment page instead
/// of leaving an empty Mask page.
#[test]
fn delete_on_posterize_mask_tab_returns_to_adjustment_page() {
    let mut h = tabbed_adjustment_harness("layer.newAdjustmentLayer.posterize");
    h.get_by_role_and_label(Role::Tab, "Mask").click();
    frames(&mut h, 3);
    assert!(h.query_by_role_and_label(Role::Button, DELETE).is_some(), "Mask tab shows the mask action row");

    h.get_by_role_and_label(Role::Button, DELETE).click();
    frames(&mut h, 4);

    let st = h.state().session.active().unwrap();
    assert!(st.doc.layer(st.active_layer.unwrap()).unwrap().mask.is_none(), "mask should be removed");
    assert_eq!(h.get_by_role_and_label(Role::Tab, "Adjustment").accesskit_node().is_selected(), Some(true), "Adjustment tab should be selected");
    assert!(h.query_by_role_and_label(Role::Button, DELETE).is_none(), "mask action row should be gone");
    assert!(
        h.query_all_by_role(Role::SpinButton).any(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.starts_with("Levels:"))),
        "Posterize Adjustment page should be shown",
    );
}

/// Deleting the pixel mask from an Invert layer's Mask tab returns to its Adjustment page instead
/// of leaving an empty Mask page.
#[test]
fn delete_on_invert_mask_tab_returns_to_adjustment_page() {
    let mut h = tabbed_adjustment_harness("layer.newAdjustmentLayer.invert");
    h.get_by_role_and_label(Role::Tab, "Mask").click();
    frames(&mut h, 3);
    assert!(h.query_by_role_and_label(Role::Button, DELETE).is_some(), "Mask tab shows the mask action row");

    h.get_by_role_and_label(Role::Button, DELETE).click();
    frames(&mut h, 4);

    let st = h.state().session.active().unwrap();
    assert!(st.doc.layer(st.active_layer.unwrap()).unwrap().mask.is_none(), "mask should be removed");
    assert_eq!(h.get_by_role_and_label(Role::Tab, "Adjustment").accesskit_node().is_selected(), Some(true), "Adjustment tab should be selected");
    assert!(h.query_by_role_and_label(Role::Button, DELETE).is_none(), "mask action row should be gone");
    assert!(h.query_all_by_label("No options for Invert").next().is_some(), "Invert Adjustment page should be shown");
}
