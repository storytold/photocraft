//! #25888: a Posterize layer's Properties are headed "Posterize" with the Adjustment and Mask tabs, and its row reads
//! "Levels:" with the field on the label's row and the slider under it.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};

use super::{app_harness, label_rect};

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
    assert!(label_rect(&h, "Posterize").is_some(), "the header is titled Posterize");
    assert_eq!(tab_count(&h, "Adjustment"), 1, "one Adjustment tab");
    assert_eq!(tab_count(&h, "Mask"), 1, "one Mask tab");
    assert!(levels_field(&h).is_some(), "a new Posterize layer opens on its Adjustment page");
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
