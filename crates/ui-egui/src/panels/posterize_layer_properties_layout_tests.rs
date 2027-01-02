//! #25888: a Posterize layer's Properties are headed "Posterize" with the Adjustment and Mask tabs, and its row reads
//! "Levels:" with the field on the label's row and the slider under it.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};

use serde_json::json;

use super::{app_harness, label_rect, layer};

type H = egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>;

fn tab_count(h: &H, name: &str) -> usize {
    h.query_all_by_role(Role::Tab).filter(|tab| tab.accesskit_node().label().as_deref() == Some(name)).count()
}

fn click_tab(h: &mut H, name: &str) {
    h.query_all_by_role(Role::Tab).find(|tab| tab.accesskit_node().label().as_deref() == Some(name)).unwrap_or_else(|| panic!("the {name} tab")).click();
    h.run_steps(2);
}

/// Whether the Posterize controls show: the "Levels:" number field.
fn levels_field(h: &H) -> Option<egui::Rect> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.starts_with("Levels:"))).map(|n| n.rect())
}

#[test]
fn the_header_shows_the_kind_and_both_tabs_with_adjustment_first() {
    let h = app_harness("posterize", "rgb", 8);
    // The header sits above the tabs and names the kind, not the layer (whose name stays in the Layers panel).
    let tabs_top = h
        .query_all_by_role(Role::Tab)
        .filter(|tab| tab.accesskit_node().label().as_deref() == Some("Adjustment"))
        .map(|tab| tab.rect().top())
        .fold(f32::INFINITY, f32::min);
    let st = h.state().session.active().unwrap();
    let name = st.doc.layer(st.active_layer.unwrap()).unwrap().name.clone();
    let above_tabs = |text: &str| h.query_all(egui_kittest::kittest::by().label(text).include_labels()).any(|n| n.rect().bottom() <= tabs_top);
    assert_ne!(name, "Posterize", "the layer's name differs from its kind's");
    assert!(above_tabs("Posterize"), "the header is titled Posterize");
    assert!(!above_tabs(&name), "the header does not show the layer's name {name:?}");
    assert_eq!(tab_count(&h, "Adjustment"), 1, "one Adjustment tab");
    assert_eq!(tab_count(&h, "Mask"), 1, "one Mask tab");
    assert!(levels_field(&h).is_some(), "a new Posterize layer opens on its Adjustment page");
}

/// A new Posterize layer keeps its Adjustment page even when its vector mask is the target, as creation can leave it;
/// once the layer is no longer the new one, the targeted vector mask takes the page.
#[test]
fn a_new_posterize_layer_opens_on_adjustment_before_an_explicit_mask_target() {
    let shows_posterize = |new: bool| {
        let mut h = app_harness("posterize", "rgb", 8);
        let id = layer(&h).0;
        h.state_mut().run("layer.vectorMask.revealAll", json!({"layer": id.0})).unwrap();
        h.state_mut().ui.properties_layer = new.then_some(id.0);
        h.state_mut().ui.vector_mask_target = true;
        h.run_steps(2);
        levels_field(&h).is_some()
    };
    assert!(shows_posterize(true), "a new Posterize layer shows its Adjustment page");
    assert!(!shows_posterize(false), "a targeted vector mask takes the page from a layer that is not new");
}

#[test]
fn the_mask_tab_shows_the_mask_and_adjustment_brings_posterize_back() {
    let mut h = app_harness("posterize", "rgb", 8);
    click_tab(&mut h, "Mask");
    assert!(h.query_all_by_label("Density").next().is_some(), "the Mask tab shows the mask's Density");
    assert!(h.query_all_by_label("Feather").next().is_some(), "the Mask tab shows the mask's Feather");
    assert!(levels_field(&h).is_none(), "the Posterize controls give way to the mask's");
    click_tab(&mut h, "Adjustment");
    assert!(levels_field(&h).is_some(), "the Adjustment tab shows the Posterize controls again");
}

#[test]
fn the_row_reads_levels_with_its_field_on_the_row_and_the_slider_under_it() {
    let h = app_harness("posterize", "rgb", 8);
    let caption = label_rect(&h, "Levels:").expect("the row reads Levels:");
    let field = levels_field(&h).expect("the Levels: field");
    assert!(field.top() < caption.bottom() && field.bottom() > caption.top(), "the field {field:?} is on the caption's row {caption:?}");
    assert!(field.left() > caption.right(), "the field {field:?} is right of the caption {caption:?}");
    let slider = h.query_all_by_role(Role::Slider).map(|n| n.rect()).find(|r| r.top() >= caption.bottom() - 1.0).expect("a slider under the row");
    assert!(slider.top() >= field.bottom() - 1.0, "the slider {slider:?} is under the field {field:?}");
}

/// The Levels adjustment keeps its own word: its Properties show no "Levels:" caption.
#[test]
fn the_levels_layer_keeps_its_words() {
    let h = app_harness("levels", "rgb", 8);
    assert!(label_rect(&h, "Levels:").is_none(), "Levels does not take Posterize's caption");
}

#[test]
fn the_tabs_switch_by_keyboard() {
    let mut h = app_harness("posterize", "rgb", 8);
    h.query_all_by_role(Role::Tab).find(|tab| tab.accesskit_node().label().as_deref() == Some("Adjustment")).expect("the Adjustment tab").focus();
    h.run_steps(1);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(1);
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert!(h.query_all_by_label("Density").next().is_some(), "the keyboard reached and opened the Mask tab");
    h.key_press(egui::Key::ArrowLeft);
    h.run_steps(1);
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert!(levels_field(&h).is_some(), "the keyboard brought the Adjustment tab back");
}

/// #34495: with neither a pixel mask nor a vector mask there is no Mask tab: Properties shows the Adjustment page alone,
/// and a mask added afterwards opens on that page again, also when the Mask tab was open as the mask was deleted.
#[test]
fn a_layer_without_a_mask_has_no_tabs_and_comes_back_on_the_adjustment_page() {
    let mut h = app_harness("posterize", "rgb", 8);
    let id = layer(&h).0;
    assert_eq!(tab_count(&h, "Mask"), 1, "a new layer has its mask and the Mask tab");
    click_tab(&mut h, "Mask");
    assert!(levels_field(&h).is_none(), "the Mask page is open");
    h.query_all_by_role(Role::Tab).find(|tab| tab.accesskit_node().label().as_deref() == Some("Mask")).unwrap().focus();
    h.run_steps(2);

    h.state_mut().run("layer.layerMask.delete", json!({"layer": id.0})).unwrap();
    h.state_mut().run("channel.target.composite", json!({})).unwrap();
    h.state_mut().ui.mask_target = false;
    h.state_mut().ui.vector_mask_target = false;
    h.run_steps(3);
    let layer = h.state().session.active().unwrap().doc.layer(id).unwrap();
    assert!(layer.mask.is_none() && layer.vector_mask.is_none(), "the fixture has no mask");
    assert_eq!(tab_count(&h, "Mask"), 0, "no Mask tab without a mask");
    assert_eq!(tab_count(&h, "Adjustment"), 0, "no tabs at all without a mask");
    assert!(levels_field(&h).is_some(), "the Adjustment page shows instead of an empty one");
    let focused = h.query_all_by_role(Role::SpinButton).any(|n| n.accesskit_node().is_focused());
    assert!(focused, "the keyboard focus goes from the tab that is gone to the Levels field");

    h.state_mut().run("layer.layerMask.revealAll", json!({"layer": id.0})).unwrap();
    h.state_mut().ui.mask_target = false;
    h.run_steps(3);
    assert_eq!(tab_count(&h, "Mask"), 1, "the new mask brings the Mask tab back");
    assert!(levels_field(&h).is_some(), "and it opens on the Adjustment page");
}
