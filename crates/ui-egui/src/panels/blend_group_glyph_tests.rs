//! One glyph per blend group (#18374): every mode in the blend lists shows its group's glyph before its label, the
//! Layers panel's mode list keeps it, and a blended layer's row shows it before the mode's label.

use std::collections::HashSet;

use craft::layers::ui::tree::LayerTree;
use craft::ui::contract::Entry;
use craft::ui::patterns::form_dialogs::ParamKind;
use craft::ui::primitives::{IconSpec, has_icon};
use photocraft_color::BlendMode;
use serde_json::json;

use crate::PhotocraftApp;

/// The glyph names of `entries`, split where the list puts a separator: one `Vec` per group.
fn glyphs_by_group(entries: &[Entry<String>]) -> Vec<Vec<Option<String>>> {
    let mut groups = vec![Vec::new()];
    for entry in entries {
        if entry.is_separator() {
            groups.push(Vec::new());
        } else if let Some(group) = groups.last_mut() {
            group.push(entry.icon_spec().map(|icon| format!("{icon:?}")));
        }
    }
    groups
}

fn app_with_layer() -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    PhotocraftApp::new(s, crate::Services::default())
}

#[test]
fn layers_panel_mode_list_shows_one_glyph_per_group() {
    crate::icons::register();
    let app = app_with_layer();
    let tree = super::layers_tree::PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
    for group_layer in [false, true] {
        let entries = tree.blend_modes(group_layer, BlendMode::Normal.key());
        let groups = glyphs_by_group(&entries);
        assert!(groups.len() >= 6, "the list keeps its separators: {} groups", groups.len());
        let mut seen = HashSet::new();
        for group in &groups {
            let first = group.first().cloned().flatten().expect("every mode of the list shows a glyph");
            assert!(group.iter().all(|g| g.as_ref() == Some(&first)), "a group shares one glyph: {group:?}");
            assert!(seen.insert(first.clone()), "each group has its own glyph: {first} repeats");
        }
    }
    // A Paint.NET mode kept as the layer's own mode gets its group's glyph too.
    let own = tree.blend_modes(false, BlendMode::Reflect.key());
    let reflect = own.iter().find(|e| e.value() == Some(&BlendMode::Reflect.key().to_string())).expect("the layer's own mode is listed");
    let lighten = IconSpec::svg(super::BlendGroup::Lighten.icon());
    assert_eq!(reflect.icon_spec(), Some(&lighten), "Reflect lightens, so the layer's own mode shows the Lighten group's glyph");
    // It heads a group of its own after Luminosity, so the modes between two separators still share a glyph.
    for own_mode in [BlendMode::Reflect, BlendMode::Negation] {
        let groups = glyphs_by_group(&tree.blend_modes(false, own_mode.key()));
        for group in &groups {
            let first = group.first().cloned().flatten().expect("every mode of the list shows a glyph");
            assert!(group.iter().all(|g| g.as_ref() == Some(&first)), "{own_mode:?}: a group shares one glyph: {group:?}");
        }
        let [.., component, last] = groups.as_slice() else { panic!("{own_mode:?}: the list keeps its groups") };
        assert_eq!(last.len(), 1, "{own_mode:?} sits in a group of its own");
        assert!(component.first().is_some_and(Option::is_some) && last.first().is_some_and(Option::is_some), "{own_mode:?}: both groups show a glyph");
        assert_ne!(component.first(), last.first(), "{own_mode:?} does not share the Component group's glyph");
    }
}

#[test]
fn every_group_glyph_resolves() {
    crate::icons::register();
    for m in BlendMode::layer_modes().chain([BlendMode::PassThrough]) {
        let icon = super::blend_glyph(m);
        assert!(has_icon(&icon), "{m:?}: {} does not resolve", icon.name());
    }
}

#[test]
fn blended_layer_row_shows_its_group_glyph_before_the_label() {
    let mut app = app_with_layer();
    let id = app.session.active().unwrap().active_layer().unwrap();
    let row = |app: &PhotocraftApp| {
        let tree = super::layers_tree::PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None);
        tree.info(&id)
    };
    let normal = row(&app);
    assert!(normal.blend_label.is_none() && normal.blend_icon.is_none(), "a Normal layer shows neither label nor glyph");

    let mut glyphs = Vec::new();
    for mode in ["Multiply", "Darken", "Screen", "Hue"] {
        app.session.execute("layer.setProps", json!({"layer": id.0, "blend": mode})).unwrap();
        let info = row(&app);
        assert!(info.blend_label.is_some(), "{mode}: the row shows its label");
        let glyph = info.blend_icon.unwrap_or_else(|| panic!("{mode}: the row shows no glyph"));
        assert!(!glyph.name.is_empty(), "{mode}: the glyph has a name for a screen reader");
        glyphs.push(glyph);
    }
    assert_eq!(glyphs[0], glyphs[1], "Multiply and Darken are both darken modes");
    assert_ne!(glyphs[0].icon, glyphs[2].icon, "Screen lightens, Multiply darkens");
    assert_ne!(glyphs[2].icon, glyphs[3].icon, "Hue is a component mode, Screen lightens");
}

#[test]
fn every_list_sets_a_layers_own_mode_apart_from_the_component_group() {
    // The parameter dialogs (Smart Filter Blending Options) and Layer Style take the same entries as the Layers panel.
    let row = crate::dialogs::blend_options::blend_param("blend", "Mode", false, BlendMode::Reflect);
    let ParamKind::Blend { modes, .. } = &row.kind else { panic!("the Blending row is a blend row") };
    let own = modes.iter().find(|(entry, _)| entry.key == BlendMode::Reflect.key()).map(|(entry, _)| entry).expect("the layer's own mode is listed");
    assert!(own.is_group_head(), "Reflect heads a group, so a separator goes above it");
    let unlettered_heads = modes.iter().filter(|(entry, _)| entry.shortcut.is_none() && entry.is_group_head()).count();
    assert_eq!(unlettered_heads, 1, "Darker Color, Lighter Color, Subtract and Divide stay inside their groups");
}

#[test]
fn fill_mode_list_marks_behind_and_clear_with_the_normal_glyph() {
    let row = crate::dialogs::blend_options::blend_param("mode", "Mode", false, BlendMode::Normal);
    let row = crate::dialogs::blend_options::with_painting_modes(row, true);
    let ParamKind::Blend { modes, .. } = &row.kind else { panic!("Fill's Mode row is a blend row") };
    let normal = IconSpec::svg(super::blend_glyph(BlendMode::Normal));
    for key in [crate::dialogs::blend_options::BEHIND, crate::dialogs::blend_options::CLEAR] {
        let (entry, _) = modes.iter().find(|(entry, _)| entry.key == key).unwrap_or_else(|| panic!("{key}: the list has no such entry"));
        let icon = entry.icon.clone().unwrap_or_else(|| panic!("{key}: no glyph"));
        assert_eq!(IconSpec::svg(icon), normal, "{key} sits in the Normal group");
    }
    for (entry, _) in modes {
        assert!(entry.icon.is_some(), "{}: no glyph", entry.key);
    }
}
