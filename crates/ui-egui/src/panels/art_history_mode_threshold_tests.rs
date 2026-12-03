//! #18509: in Indexed Color and Bitmap documents the Art History Brush Mode list reads
//! "Threshold" for Normal and enables only the reference's rows. RGB, Grayscale, CMYK and Lab keep
//! "Normal" with every entry enabled.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{BlendMode, ColorMode};
use serde_json::json;

use super::fill::art_history_mode_entries;
use super::paint::PaintMode;
use crate::PhotocraftApp;
use crate::options_bar_mode_wheel_tests::harness;
use crate::state::Tool;

fn convert(app: &mut PhotocraftApp, mode: ColorMode) {
    match mode {
        ColorMode::Indexed => {
            app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
        }
        ColorMode::Bitmap => {
            app.run("image.mode.grayscale", json!({})).unwrap();
            app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
        }
        _ => {}
    }
}

fn option<'a>(h: &'a egui_kittest::Harness<'_, Box<PhotocraftApp>>, label: &str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::ListBoxOption, label)
}

/// Labels and enabled flags of the Mode list; a separator is "|".
fn rows(mode: Option<ColorMode>) -> Vec<(String, bool)> {
    art_history_mode_entries(mode)
        .iter()
        .map(|e| if e.is_separator() { ("|".into(), false) } else { (e.label().as_str().to_owned(), e.is_enabled()) })
        .collect()
}

#[test]
fn indexed_and_bitmap_lists_read_threshold_with_the_measured_enabled_rows() {
    let indexed = rows(Some(ColorMode::Indexed));
    assert_eq!(
        indexed.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(),
        ["Threshold", "|", "Darken", "Lighten", "|", "Hue", "Saturation", "Color", "Luminosity"]
    );
    assert_eq!(indexed.iter().filter(|(_, on)| *on).map(|(l, _)| l.as_str()).collect::<Vec<_>>(), ["Threshold"]);

    let bitmap = rows(Some(ColorMode::Bitmap));
    assert_eq!(
        bitmap.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(),
        ["Threshold", "|", "Darken", "Lighten", "|", "Hue", "Saturation", "Color", "Luminosity"]
    );
    assert_eq!(
        bitmap.iter().filter(|(_, on)| *on).map(|(l, _)| l.as_str()).collect::<Vec<_>>(),
        ["Threshold", "Darken", "Lighten"]
    );
    assert!(art_history_mode_entries(Some(ColorMode::Indexed)).iter().any(|e| e.value() == Some(&PaintMode::Blend(BlendMode::Normal))));
}

#[test]
fn rgb_grayscale_cmyk_and_lab_keep_normal_with_every_entry_enabled() {
    for mode in [None, Some(ColorMode::Rgb), Some(ColorMode::Grayscale), Some(ColorMode::Cmyk), Some(ColorMode::Lab)] {
        let list = rows(mode);
        assert_eq!(list.first().map(|(l, _)| l.as_str()), Some("Normal"), "{mode:?}");
        assert!(list.iter().filter(|(l, _)| l != "|").all(|(_, on)| *on), "{mode:?}: every blend mode enabled");
        assert_eq!(
            list.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(),
            ["Normal", "|", "Darken", "Lighten", "|", "Hue", "Saturation", "Color", "Luminosity"],
            "{mode:?}"
        );
    }
}

#[test]
fn options_bar_exposes_threshold_and_disabled_rows_in_the_accessibility_tree() {
    for mode in [ColorMode::Indexed, ColorMode::Bitmap] {
        let mut h = harness(Tool::ArtHistoryBrush);
        convert(h.state_mut(), mode);
        h.run_steps(4);
        let combo = h.get_by_role_and_label(Role::ComboBox, "Mode");
        assert_eq!(combo.accesskit_node().value().as_deref(), Some("Threshold"), "{mode:?}");
        assert_eq!(h.state().session.tools.brush.mode, BlendMode::Normal, "{mode:?}: stored mode stays Normal");

        combo.click();
        h.run_steps(2);
        assert!(option(&h, "Darken").accesskit_node().is_disabled() == (mode == ColorMode::Indexed), "{mode:?} Darken");
        assert!(option(&h, "Lighten").accesskit_node().is_disabled() == (mode == ColorMode::Indexed), "{mode:?} Lighten");
        for colour in ["Hue", "Saturation", "Color", "Luminosity"] {
            assert!(option(&h, colour).accesskit_node().is_disabled(), "{mode:?} {colour}");
        }

        if mode == ColorMode::Indexed {
            option(&h, "Darken").click();
            h.run_steps(3);
            assert_eq!(h.state().session.tools.brush.mode, BlendMode::Normal, "a disabled pick is ignored");
        } else {
            option(&h, "Lighten").click();
            h.run_steps(3);
            assert_eq!(h.state().session.tools.brush.mode, BlendMode::Lighten, "Bitmap Lighten stays pickable");
        }
    }
}