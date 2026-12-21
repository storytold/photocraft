//! Transparency & Gamut (#25985): the swatches and the page sample follow the unsaved grid.
use craft::ui::patterns::preferences::PrefValue;
use craft::ui::primitives::{Checker, CheckerArea};
use craft::ui::style::{DataColor, StyleCx};
use egui::accesskit::Role;
use egui::{Color32, CornerRadius, Shape, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::{CheckerColors, TransparencyAndGamut};
use serde_json::json;

use crate::prefs_ui::tests::{app_with_store, prefs_harness};
use crate::prefs_ui::{apply_window, set_draft};

type H = Harness<'static, Box<crate::PhotocraftApp>>;
const FIRST: &str = "First transparency background color";
const SECOND: &str = "Second transparency background color";
const SIZE: &str = "transparencyAndGamut.gridSize";

fn page() -> H {
    let (_, files) = app_with_store();
    prefs_harness(&files, "transparencyAndGamut", egui::vec2(1400.0, 1000.0), |app| {
        app.background_jobs = false;
        app.run(
            "prefs.set",
            json!({"values": {
                "interface.language": "en",
                "transparencyAndGamut.customLight": "#123456",
                "transparencyAndGamut.customDark": "#abcdef"
            }}),
        )
        .unwrap();
    })
}

#[test]
fn groups_expose_the_controls_and_their_hover_descriptions() {
    let h = page();
    let grid = h.get_by_role_and_label(Role::Group, "Transparency Settings");
    let gamut = h.get_by_role_and_label(Role::Group, "Gamut Warning");
    assert!(grid.rect().bottom() <= gamut.rect().top());
    for label in ["Grid Size:", "Grid Colors:", "Color:", "Opacity:", "%"] {
        assert!(painted(&h, &|shape| matches!(shape, Shape::Text(t) if t.galley.text() == label)), "missing {label}");
    }
    assert!(grid.query_all_by_role(Role::ComboBox).any(|n| n.accesskit_node().label().is_some_and(|s| s.trim_end_matches(':') == "Grid Size")));
    for (group, role, label, tip) in [
        (&grid, Role::ComboBox, "Grid Colors", "Colors to use for the transparency background"),
        (&grid, Role::ColorWell, FIRST, FIRST),
        (&grid, Role::ColorWell, SECOND, SECOND),
        (&gamut, Role::ColorWell, "Color", "Color to use for out of gamut image areas"),
        (&gamut, Role::SpinButton, "Gamut warning opacity", "Opacity for the out of gamut colored areas"),
    ] {
        let node = group.get_by_role_and_label(role, label);
        assert_eq!(node.accesskit_node().description().as_deref(), Some(tip), "{label}");
    }
}

fn painted(h: &H, matches: &dyn Fn(&Shape) -> bool) -> bool {
    fn contains(shape: &Shape, matches: &dyn Fn(&Shape) -> bool) -> bool {
        match shape {
            Shape::Vec(items) => items.iter().any(|s| contains(s, matches)),
            Shape::PaintChunk(items) => items.iter().any(|s| contains(&s.shape, matches)),
            _ => matches(shape),
        }
    }
    h.output().shapes.iter().any(|s| contains(&s.shape, matches))
}

/// Compare the painted sample's texture and repeats with the requested pair and cell size.
fn check_sample(h: &H, pair: [[u8; 3]; 2], side: Option<f32>) {
    let preview = h.get_by_role_and_label(Role::Image, "Transparency preview").rect();
    assert_eq!(preview.size(), Vec2::splat(94.0));
    for (label, [r, g, b]) in [FIRST, SECOND].into_iter().zip(pair) {
        let well = h.get_by_role_and_label(Role::ColorWell, label);
        assert_eq!(well.rect().size(), Vec2::splat(42.0));
        assert!(well.rect().right() <= preview.left());
        let node = well.accesskit_node();
        assert_eq!(node.is_disabled(), side.is_none());
        if side.is_some() {
            assert_eq!(node.value(), Some(format!("#{r:02x}{g:02x}{b:02x}")));
        } else {
            assert!(!node.value().is_some_and(|v| v.starts_with('#')));
        }
    }
    let expected = if let Some(side) = side {
        let [light, dark] = pair.map(|[r, g, b]| DataColor::new(Color32::from_rgb(r, g, b)));
        let checker = Checker::new().size(side).colors(light, dark);
        StyleCx::with_root(&h.ctx, |cx| checker.shape(&h.ctx, cx.tokens, CheckerArea::Rect(preview, CornerRadius::ZERO), preview.min))
    } else {
        Shape::rect_filled(preview, 0.0, Color32::WHITE)
    };
    assert!(painted(h, &|shape| *shape == expected), "missing {expected:?}");
}

#[test]
fn every_preset_and_custom_update_the_sample_before_apply() {
    use CheckerColors::*;
    let mut h = page();
    let saved = h.state().session.prefs().transparency_and_gamut.clone();
    for choice in [Light, Medium, Dark, Red, Orange, Green, Blue, Purple, Custom] {
        assert!(set_draft(h.state_mut(), super::GRID_COLORS, PrefValue::Text(choice.name().into())));
        h.run_steps(3);
        let expected = TransparencyAndGamut { grid_colors: choice, ..saved.clone() };
        check_sample(&h, expected.colors(), Some(8.0));
        assert_eq!(h.state().session.prefs().transparency_and_gamut, saved);
    }
    apply_window(h.state_mut()).unwrap();
    let applied = &h.state().session.prefs().transparency_and_gamut;
    assert_eq!(applied.grid_colors, Custom);
    assert_eq!(applied.colors(), [[0x12, 0x34, 0x56], [0xab, 0xcd, 0xef]]);
}

#[test]
fn none_blanks_and_disables_the_pair_then_the_selected_colors_return() {
    let mut h = page();
    let pair = h.state().session.prefs().transparency_and_gamut.colors();
    for (size, side) in [("small", Some(4.0)), ("none", None), ("large", Some(16.0))] {
        assert!(set_draft(h.state_mut(), SIZE, PrefValue::Choice(size.into())));
        h.run_steps(3);
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Grid Colors").accesskit_node().is_disabled(), side.is_none());
        check_sample(&h, pair, side);
    }
}
