//! #16723: the Inner Glow page groups its rows under Structure, Elements and Quality, and Source is a Center / Edge
//! radio pair with Edge selected for a new glow.

use craft::imaging::layer_style::{EffectKind, EffectSpec, FieldKind, StyleValue};
use egui::Rect;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_doc::Effect;
use photocraft_doc::effects::GlowSource;

use super::tests::{app_with_layer, draft, first_of, harness, layer_effects, ok};
use super::{blend_keys, open, specs};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Inner Glow page as the dialog gets it from the host.
fn inner_glow_page() -> EffectSpec {
    specs(&blend_keys(), &serde_json::Map::new(), 120.0).into_iter().find(|s| s.kind == EffectKind::InnerGlow).expect("the Inner Glow page")
}

/// Done when: the page has the Structure, Elements and Quality titles over their rows, as the reference application
/// groups them; every row sits under a title. This walks the rows [`specs`] hands the dialog, so it also catches a
/// host-side row move that would pull a row out of its group.
#[test]
fn the_inner_glow_rows_sit_under_structure_elements_and_quality() {
    let spec = inner_glow_page();
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for field in &spec.fields {
        if matches!(field.kind, FieldKind::Group) {
            groups.push((field.label.to_string(), Vec::new()));
        } else {
            let Some((_, rows)) = groups.last_mut() else { panic!("{} sits above the first group title", field.key) };
            rows.push(field.key.to_string());
        }
    }
    let titles: Vec<&str> = groups.iter().map(|(title, _)| title.as_str()).collect();
    assert_eq!(titles, ["Structure", "Elements", "Quality"], "the titles, top to bottom");
    let expected: [(&str, &[&str]); 3] = [
        ("Structure", &["blend", "opacity", "noise", "color"][..]),
        ("Elements", &["technique", "source", "choke", "size"][..]),
        ("Quality", &["contour", "range"][..]),
    ];
    for ((title, rows), (want_title, want_rows)) in groups.iter().zip(expected) {
        assert_eq!(title, want_title);
        for key in want_rows {
            assert!(rows.iter().any(|row| row == key), "{key} sits under {title}: {rows:?}");
        }
    }
    let structure = &groups[0].1;
    let at = |key: &str| structure.iter().position(|row| row == key);
    assert_eq!(at("noise"), at("opacity").map(|i| i + 1), "Noise is right under Opacity: {structure:?}");
}

/// The union of the rects of the groups named `title` (the section and the field group inside it).
fn group(h: &H, title: &str) -> Rect {
    h.query_all_by_role_and_label(Role::Group, title).map(|n| n.rect()).reduce(|a, b| a.union(b)).unwrap_or_else(|| panic!("a {title} group"))
}

/// The rect of the first `role` control named `label`.
fn control(h: &H, role: Role, label: &str) -> Rect {
    h.query_all_by_role_and_label(role, label).next().unwrap_or_else(|| panic!("a {role:?} named {label}")).rect()
}

fn picked(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True)
}

/// Done when: the dialog shows the three titles over their rows and Source as radios with Edge selected; a click on
/// Center selects it, stores `source` in the draft as before, and OK keeps it on the layer.
#[test]
fn the_inner_glow_page_shows_the_groups_and_a_click_on_center_stores_it() {
    let mut app = app_with_layer(32);
    let id = open(&mut app, Some(EffectKind::InnerGlow.key())).unwrap();
    let glow = first_of(&app, id, EffectKind::InnerGlow);
    let mut h = harness(app);
    h.run_steps(3);

    let [structure, elements, quality] = ["Structure", "Elements", "Quality"].map(|title| group(&h, title));
    assert!(structure.bottom() <= elements.top() && elements.bottom() <= quality.top(), "the groups stack Structure, Elements, Quality");
    let rows: [(&str, Role, &str); 8] = [
        ("Structure", Role::ComboBox, "Blend Mode"),
        ("Structure", Role::Slider, "Opacity"),
        ("Structure", Role::Slider, "Noise"),
        ("Elements", Role::ComboBox, "Technique"),
        ("Elements", Role::RadioButton, "Center"),
        ("Elements", Role::RadioButton, "Edge"),
        ("Elements", Role::Slider, "Size"),
        ("Quality", Role::Slider, "Range"),
    ];
    for (title, role, label) in rows {
        assert!(group(&h, title).contains_rect(control(&h, role, label)), "{label} sits in the {title} group");
    }
    assert_eq!(h.query_all_by_role_and_label(Role::ComboBox, "Source").count(), 0, "Source is not a dropdown");

    assert!(picked(&h, "Edge") && !picked(&h, "Center"), "Edge, the default, is the selected radio");
    h.get_by_role_and_label(Role::RadioButton, "Center").click();
    h.run_steps(3);
    assert!(picked(&h, "Center") && !picked(&h, "Edge"), "a click selects Center");
    let stored = draft(h.state(), id).style.effect(glow).and_then(|e| e.params.get("source").cloned());
    assert_eq!(stored, Some(StyleValue::Text("center".into())), "the click stores source = center");

    ok(h.state_mut(), id);
    let effects = layer_effects(&h.state().session);
    assert!(effects.iter().any(|e| matches!(e, Effect::InnerGlow(g) if g.source == GlowSource::Center)), "OK keeps Center: {effects:?}");
}
