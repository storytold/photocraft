//! #31385: on the mask page, a layer whose only mask is a vector mask is edited right after it is selected, without
//! its target. Once the mask lost its target the page says that no mask is selected, as it does for a newly selected
//! layer with both masks. Layers panel clicks are `LayersEvent`s sent through `apply_layers_events`.

use craft::layers::ui::tree::LayerPart;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use super::page_buttons_tests::{
    H, LAYER, MASKS, assert_layer_page, assert_live_mask, assert_no_mask_selected, buttons, frames, harness_of, history, layers_click, press,
    send_layers_click, shows, targets,
};

const TRIANGLE: &str = r#"{"subpaths": [{"knots": [[10, 10], [50, 10], [50, 50]]}]}"#;

/// Three pixel layers, bottom to top: "Masked" (a layer mask), "Vector" (only a vector mask) and "Both" (both masks).
/// "Masked" is active, with its pixels targeted.
fn panel() -> (H, [u64; 3]) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let path: serde_json::Value = serde_json::from_str(TRIANGLE).unwrap();
    let layer = |s: &mut photocraft_engine::Session, name: &str, pixel: bool, vector: bool| {
        let id = s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
        if pixel {
            s.execute("layer.layerMask.revealAll", json!({"layer": id})).unwrap();
        }
        if vector {
            s.execute("layer.vectorMask.add", json!({"layer": id, "path": path})).unwrap();
        }
        id
    };
    let ids = [layer(&mut s, "Masked", true, false), layer(&mut s, "Vector", false, true), layer(&mut s, "Both", true, true)];
    s.execute("layer.select", json!({"layer": ids[0]})).unwrap();
    (harness_of(s), ids)
}

fn vector_density(h: &H, layer: u64) -> f32 {
    h.state().session.active().unwrap().doc.layer(LayerId(layer)).unwrap().vector_mask.as_ref().unwrap().density
}

/// Types `text` over the `label` field's text and commits it with Enter.
fn enter(h: &mut H, label: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
        .click();
    frames(h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    frames(h, 1);
    for c in text.chars() {
        h.event(egui::Event::Text(c.into()));
        frames(h, 1);
    }
    h.key_press(Key::Enter);
    frames(h, 4);
}

#[test]
fn a_newly_selected_vector_masked_layer_shows_live_controls_without_its_target() {
    let (mut h, [masked, vector, _]) = panel();
    press(&mut h, MASKS);
    assert_no_mask_selected(&h, "Masked, its pixels targeted");
    // The layer's name: the layer becomes active and no mask is targeted.
    layers_click(&mut h, vector, None);
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(LayerId(vector)));
    assert_eq!(targets(&h), (false, false));
    assert_eq!(buttons(&h), [(LAYER.to_owned(), false), (MASKS.to_owned(), true)], "the mask page stays open");
    assert!(shows(&h, "Vector Mask"), "the vector mask's section");
    assert_live_mask(&h, "a newly selected layer with only a vector mask");
    let steps = history(&h);
    enter(&mut h, "Density", "50");
    assert!((vector_density(&h, vector) - 0.5).abs() < 1e-4, "the typed density applies: {}", vector_density(&h, vector));
    assert_eq!(history(&h), steps + 1, "as one edit");
    assert_eq!(targets(&h), (false, false), "the path stays untargeted");
    assert_eq!(h.state().ui.selected_path, None);
    assert_live_mask(&h, "after the edit");
    let _ = masked;
}

#[test]
fn untargeting_the_vector_mask_shows_no_mask_selected() {
    let (mut h, [_, vector, _]) = panel();
    press(&mut h, MASKS);
    layers_click(&mut h, vector, None);
    layers_click(&mut h, vector, Some(LayerPart::VectorMask));
    assert_eq!(targets(&h), (false, true), "the first thumbnail click targets the vector mask");
    assert_live_mask(&h, "the vector mask targeted");
    layers_click(&mut h, vector, Some(LayerPart::VectorMask));
    assert_eq!(targets(&h), (false, false), "the second click un-targets it (#16783)");
    assert_eq!(buttons(&h), [(LAYER.to_owned(), false), (MASKS.to_owned(), true)], "the mask page stays");
    assert_no_mask_selected(&h, "after the un-targeting click");
    // The announcement of the change leaves the tree after a moment.
    frames(&mut h, 30);
    press(&mut h, LAYER);
    assert_layer_page(&h, "the layer page");
    press(&mut h, MASKS);
    assert_no_mask_selected(&h, "back on the mask page");
    // Targeting it again brings the live controls back.
    layers_click(&mut h, vector, Some(LayerPart::VectorMask));
    assert_live_mask(&h, "targeted again");
}

#[test]
fn a_newly_selected_layer_with_both_masks_starts_with_no_mask_selected() {
    let (mut h, [_, _, both]) = panel();
    press(&mut h, MASKS);
    layers_click(&mut h, both, None);
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(LayerId(both)));
    assert_eq!(targets(&h), (false, false));
    assert_eq!(buttons(&h), [(LAYER.to_owned(), false), (MASKS.to_owned(), true)], "the mask page stays open");
    assert_no_mask_selected(&h, "a newly selected layer with both masks");
}

#[test]
fn none_of_these_clicks_adds_a_history_step() {
    let (mut h, [masked, vector, both]) = panel();
    let steps = history(&h);
    press(&mut h, MASKS);
    layers_click(&mut h, vector, None);
    layers_click(&mut h, vector, Some(LayerPart::VectorMask));
    layers_click(&mut h, vector, Some(LayerPart::VectorMask));
    press(&mut h, LAYER);
    press(&mut h, MASKS);
    layers_click(&mut h, both, None);
    press(&mut h, LAYER);
    press(&mut h, MASKS);
    layers_click(&mut h, masked, None);
    assert_eq!(history(&h), steps);
}

#[test]
fn type_layers_and_several_selected_layers_keep_todays_page() {
    // A type layer with only a vector mask, selected while the mask page is open: the layer page, as today.
    let (mut h, [masked, vector, _]) = panel();
    let path: serde_json::Value = serde_json::from_str(TRIANGLE).unwrap();
    h.state_mut().run("type.create", json!({"text": "Type", "x": 4, "y": 30, "size": 12})).unwrap();
    let text = h.state().session.active().unwrap().active_layer.unwrap().0;
    h.state_mut().run("layer.vectorMask.add", json!({"layer": text, "path": path})).unwrap();
    layers_click(&mut h, masked, None);
    press(&mut h, MASKS);
    layers_click(&mut h, text, None);
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(LayerId(text)));
    assert!(super::page_buttons_tests::fields(&h).is_empty() && !shows(&h, super::page_buttons_tests::NO_MASK), "a type layer shows its own page");

    // A pixel layer with only a layer mask: the layer page, as today.
    layers_click(&mut h, masked, None);
    press(&mut h, MASKS);
    layers_click(&mut h, vector, None);
    assert_live_mask(&h, "the vector-masked layer");
    layers_click(&mut h, masked, None);
    assert_layer_page(&h, "a newly selected layer with only a layer mask");

    // Several selected layers: no buttons, the active layer's page as today.
    press(&mut h, MASKS);
    h.state_mut().run("layer.select", json!({"layer": vector, "mode": "add"})).unwrap();
    frames(&mut h, 4);
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), 2);
    assert!(buttons(&h).is_empty(), "no page buttons");
    assert!(super::page_buttons_tests::fields(&h).is_empty() && !shows(&h, super::page_buttons_tests::NO_MASK), "no mask page without a target");
}

/// The mask page was chosen, then Properties was out of sight (another tab in front) while the vector mask was targeted
/// and un-targeted: the page says that no mask is selected when it shows again.
#[test]
fn a_vector_mask_targeted_and_untargeted_while_properties_is_hidden_says_no_mask_selected() {
    let (mut h, [_, vector, _]) = panel();
    press(&mut h, MASKS);
    layers_click(&mut h, vector, None);
    assert_live_mask(&h, "a newly selected layer with only a vector mask");
    let ctx = h.ctx.clone();
    for target in [true, false] {
        send_layers_click(&mut h, vector, Some(LayerPart::VectorMask));
        assert_eq!(targets(&h), (false, target));
        // The frame ends without the panel having been asked for.
        crate::panels::properties_frame_end(h.state(), &ctx);
    }
    frames(&mut h, 4);
    assert_no_mask_selected(&h, "after the un-targeting click behind another tab");
}

/// Type layers were not measured: they get no page buttons and keep the page of their target.
#[test]
fn a_type_layer_gets_no_page_buttons() {
    let (mut h, [masked, ..]) = panel();
    let path: serde_json::Value = serde_json::from_str(TRIANGLE).unwrap();
    h.state_mut().run("type.create", json!({"text": "Type", "x": 4, "y": 30, "size": 12})).unwrap();
    let text = h.state().session.active().unwrap().active_layer.unwrap().0;
    h.state_mut().run("layer.vectorMask.add", json!({"layer": text, "path": path})).unwrap();
    layers_click(&mut h, masked, None);
    layers_click(&mut h, text, None);
    frames(&mut h, 4);
    assert!(h.query_all_by_role(Role::Tab).all(|n| n.accesskit_node().label().as_deref() != Some(MASKS)), "no mask button on a type layer");
    assert!(!super::page_buttons_tests::shows(&h, super::page_buttons_tests::NO_MASK));
}

/// Deleting the targeted vector mask of a layer that keeps its layer mask leaves the layer page, as a deleted layer mask does.
#[test]
fn deleting_the_targeted_vector_mask_shows_the_layer_page() {
    let (mut h, [_, _, both]) = panel();
    layers_click(&mut h, both, None);
    press(&mut h, MASKS);
    layers_click(&mut h, both, Some(LayerPart::VectorMask));
    assert_eq!(targets(&h), (false, true));
    h.state_mut().run("layer.vectorMask.delete", json!({})).unwrap();
    frames(&mut h, 30);
    assert_layer_page(&h, "after the vector mask was deleted");
}

/// The same when no mask was the target: the page of a layer whose mask is gone is the layer page.
#[test]
fn deleting_a_vector_mask_that_was_no_target_shows_the_layer_page() {
    let (mut h, [_, _, both]) = panel();
    layers_click(&mut h, both, None);
    press(&mut h, MASKS);
    assert_no_mask_selected(&h, "nothing targeted");
    h.state_mut().run("layer.vectorMask.delete", json!({})).unwrap();
    frames(&mut h, 30);
    assert_layer_page(&h, "after the vector mask was deleted");
}

/// Pressing a page button by keyboard keeps the focus on it, so Space can be pressed again.
#[test]
fn a_page_button_pressed_by_keyboard_keeps_the_focus() {
    let (mut h, _) = panel();
    let tab = |h: &H| h.query_all_by_role(Role::Tab).find(|n| n.accesskit_node().label().as_deref() == Some(MASKS)).map(|n| n.accesskit_node().is_focused());
    h.query_all_by_role(Role::Tab).find(|n| n.accesskit_node().label().as_deref() == Some(MASKS)).unwrap().focus();
    frames(&mut h, 3);
    assert_eq!(tab(&h), Some(true), "the button takes the focus");
    h.key_press(Key::Space);
    frames(&mut h, 4);
    assert_eq!(buttons(&h).last().map(|b| b.1), Some(true), "the mask page is chosen");
    assert_eq!(tab(&h), Some(true), "the button still has the focus");
}

/// A pixel layer and a type layer selected together show no Properties at all; that hands no page on, as selecting a
/// group does.
#[test]
fn a_selection_without_properties_forgets_the_chosen_page() {
    let (mut h, [masked, ..]) = panel();
    press(&mut h, MASKS);
    assert_no_mask_selected(&h, "the mask page, chosen");
    h.state_mut().run("type.create", json!({"text": "Type", "x": 4, "y": 30, "size": 12})).unwrap();
    let text = h.state().session.active().unwrap().active_layer.unwrap().0;
    h.state_mut().run("layer.select", json!({"layers": [masked, text]})).unwrap();
    frames(&mut h, 4);
    assert!(buttons(&h).is_empty(), "no page buttons for a pixel and a type layer");
    layers_click(&mut h, masked, None);
    assert_eq!(buttons(&h), [(LAYER.to_owned(), true), (MASKS.to_owned(), false)], "the page follows the target again");
    assert_layer_page(&h, "the layer alone again");
}
