//! #14917: the Inner Glow page shows its rows in the reference application's three titled groups, Structure, Elements
//! and Quality, with Noise right under Opacity and Source as a Center / Edge radio pair.

use craft::imaging::layer_style::EffectKind;
use egui::Rect;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_doc::Effect;
use photocraft_doc::effects::GlowSource;

use super::open;
use super::tests::{DialogId, app_with_layer, harness, layer_effects, ok};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Layer > Layer Style > Inner Glow... on a layer without one, drawn.
fn inner_glow_page() -> (H, DialogId) {
    let mut app = app_with_layer(32);
    let id = open(&mut app, Some(EffectKind::InnerGlow.key())).expect("the Layer Style dialog opens");
    let mut h = harness(app);
    h.run_steps(3);
    (h, id)
}

/// The area of the group titled `title`: its section and the field group inside it.
fn group(h: &H, title: &str) -> Rect {
    h.query_all_by_role_and_label(Role::Group, title).map(|n| n.rect()).reduce(|a, b| a.union(b)).unwrap_or_else(|| panic!("a {title} group"))
}

/// The one control with `role` and `label`.
fn control(h: &H, role: Role, label: &str) -> Rect {
    h.get_by_role_and_label(role, label).rect()
}

fn selected(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True)
}

/// Done when: the page shows the Structure, Elements and Quality group titles, Noise right under Opacity, and Source as
/// a Center / Edge radio pair.
#[test]
fn the_inner_glow_page_groups_its_rows_under_three_titles() {
    let (h, _) = inner_glow_page();
    let [structure, elements, quality] = ["Structure", "Elements", "Quality"].map(|title| group(&h, title));
    assert!(structure.bottom() <= elements.top() && elements.bottom() <= quality.top(), "the groups stack Structure, Elements, Quality");
    let rows = [
        ("Structure", Role::ComboBox, "Blend Mode"),
        ("Structure", Role::Slider, "Opacity"),
        ("Structure", Role::Slider, "Noise"),
        ("Structure", Role::ColorWell, "Color"),
        ("Elements", Role::ComboBox, "Technique"),
        ("Elements", Role::RadioButton, "Center"),
        ("Elements", Role::RadioButton, "Edge"),
        ("Elements", Role::Slider, "Choke"),
        ("Elements", Role::Slider, "Size"),
        ("Quality", Role::Slider, "Range"),
    ];
    for (title, role, label) in rows {
        assert!(group(&h, title).contains_rect(control(&h, role, label)), "{label} sits in the {title} group");
    }
    assert!(control(&h, Role::Slider, "Opacity").top() < control(&h, Role::Slider, "Noise").top(), "Noise is under Opacity");
    assert!(h.query_all_by_role_and_label(Role::ComboBox, "Source").next().is_none(), "Source is a radio pair, not a dropdown");
}

/// Done when: a new Inner Glow's Source is Edge, shown as the selected radio; a click on Center selects it and OK stores
/// a centre glow.
#[test]
fn a_click_on_center_selects_it_and_ok_stores_a_center_glow() {
    let (mut h, id) = inner_glow_page();
    assert!(selected(&h, "Edge") && !selected(&h, "Center"), "a new Inner Glow starts at Edge");
    h.get_by_role_and_label(Role::RadioButton, "Center").click();
    h.run_steps(3);
    assert!(selected(&h, "Center") && !selected(&h, "Edge"), "the click selects Center");
    ok(h.state_mut(), id);
    let effects = layer_effects(&h.state().session);
    let Some(Effect::InnerGlow(glow)) = effects.first() else { panic!("OK stored an Inner Glow: {effects:?}") };
    assert_eq!(glow.source, GlowSource::Center, "OK stores the picked Source");
}
