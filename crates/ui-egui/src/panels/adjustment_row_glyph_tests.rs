//! An adjustment layer's Layers panel row shows its own adjustment's glyph, not one shared by every
//! adjustment (#9038).

use std::collections::HashSet;

use craft::behavior::IconId;
use craft::imaging::ui::adjust::AdjustmentKind;
use craft::layers::ui::tree::LayerTree;
use craft::ui::primitives::IconSpec;
use photocraft_doc::{Adjustment, Layer, LayerContent};
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn every_new_adjustment_layer_row_shows_its_own_glyph() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    let mut layers = Vec::new();
    for spec in photocraft_engine::command_specs().iter().filter(|c| c.id.starts_with("layer.newAdjustmentLayer.")) {
        s.execute(spec.id, json!({})).unwrap();
        layers.push((spec.id, s.active().unwrap().active_layer().unwrap()));
    }
    assert!(layers.len() > 10, "the sweep found {} adjustment commands", layers.len());
    let mystery = Layer::new("Mystery", LayerContent::Adjustment(Adjustment::Unsupported { psd_key: "xyzw".into(), raw: vec![1, 2, 3].into() }));
    let mystery_id = mystery.id;
    s.edit("unsupported fixture", |doc, _| {
        doc.layers.push(mystery);
        Ok(())
    })
    .unwrap();
    let app = PhotocraftApp::new(s, crate::Services::default());
    let tree = super::layers_tree::PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
    let mut seen = HashSet::new();
    for (command, id) in layers {
        let icon = tree.info(&id).icon.unwrap_or_else(|| panic!("{command}: the row shows the generic glyph"));
        assert!(seen.insert(icon.name().to_owned()), "{command} shares {} with another adjustment", icon.name());
    }
    assert!(tree.info(&mystery_id).icon.is_none(), "an adjustment kept as imported keeps the generic glyph");
}

#[test]
fn pattern_fill_menus_follow_the_active_document_mode() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let command = photocraft_engine::pattern_fill_cmds::CREATE;
    for (mode, enabled) in [("rgb", true), ("bitmap", false), ("indexed", false), ("rgb", true)] {
        let initial = if mode == "indexed" { "rgb" } else { mode };
        app.run("file.new", json!({"width": 16, "height": 16, "mode": initial, "background": "white"})).unwrap();
        if mode == "indexed" {
            app.run("image.mode.indexedColor", json!({})).unwrap();
        }
        let tree = super::layers_tree::PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
        let menu = tree.footer().adjustment_menu;
        let pattern = menu.iter().find(|e| e.value().is_some_and(|id| id == command)).unwrap();
        assert_eq!(pattern.is_enabled(), enabled, "Layers panel in {mode}");
        assert_eq!(crate::menus::is_enabled(&app, command), enabled, "Layer menu in {mode}");
    }
}

#[test]
fn footer_menu_keeps_adjustments_and_fills_grouped_with_their_icons() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    let app = PhotocraftApp::new(session, crate::Services::default());
    let tree = super::layers_tree::PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
    let footer = tree.footer();
    // Every catalog kind's command, and Light (#6543), Clarity and Dehaze (#22746) and Grain (#1748), which the catalog doesn't have. RAW Develop
    // layers are made by command only until the RAW Develop window edits them (#1755), so the footer leaves them out.
    let commands: Vec<_> = photocraft_engine::command_specs()
        .iter()
        .filter_map(|spec| spec.id.strip_prefix("layer.newAdjustmentLayer."))
        .filter(|key| *key != "rawDevelop")
        .collect();
    assert_eq!(commands.len(), AdjustmentKind::ALL.len() + 3, "shared adjustment kinds plus Light, Clarity and Dehaze and Grain");
    let divider = footer.adjustment_menu.iter().position(|e| e.is_emphasized_separator()).expect("divider before the fills");
    let (adjustments, rest) = footer.adjustment_menu.split_at(divider);
    assert_eq!(adjustments.iter().filter(|e| !e.is_separator()).count(), commands.len());
    let (separator, fills) = rest.split_first().expect("divider before the fills");
    for key in commands {
        let id = format!("layer.newAdjustmentLayer.{key}");
        let entry = adjustments.iter().find(|e| e.value() == Some(&id)).unwrap_or_else(|| panic!("missing {id}"));
        let icon = match (AdjustmentKind::ALL.into_iter().find(|kind| kind.key() == key), key) {
            (Some(kind), _) => kind.icon(),
            (None, "light") => IconId::new(super::layers_tree::LIGHT_ICON),
            (None, "clarityDehaze") => IconId::new(super::layers_tree::CLARITY_DEHAZE_ICON),
            (None, "grain") => IconId::new("grip"),
            (None, other) => panic!("{other} has no catalog kind"),
        };
        assert_eq!(entry.icon_spec(), Some(&IconSpec::svg(icon)));
    }
    assert!(separator.is_separator());
    // The divider between the two groups must be visible on the menu surface (#18699), not the faint default rule.
    assert!(separator.is_emphasized_separator(), "the adjustments/fills divider is the emphasized separator");
    let expected_fills = [("solidColor", "circle_filled"), ("gradient", "gradient"), ("pattern", "grid")];
    assert_eq!(fills.len(), expected_fills.len());
    for (entry, (key, icon)) in fills.iter().zip(expected_fills) {
        assert_eq!(entry.value().unwrap(), &format!("layer.newFillLayer.{key}"));
        assert_eq!(entry.icon_spec(), Some(&IconSpec::svg(IconId::new(icon))));
    }
}
