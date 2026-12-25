//! #28559: with a layer mask, an alpha channel in 32 bits or some of the colour channels targeted, the Pencil greys the
//! modes the reference application greys there, in the options bar, the canvas menu and the keyboard cycle.

use craft::ui::patterns::blend_keys::BlendStep;
use craft::ui::runtime::commands::CommandRef;
use photocraft_doc::BlendMode;
use serde_json::{Value, json};

use super::brush_mode_mask_target_tests::{canvas_menu_rows, dropdown_rows};
use crate::brush_mode_menu::{self, Item};
use crate::{PhotocraftApp, state::Tool};

const EIGHT: [&str; 8] = ["Behind", "Clear", "Darker Color", "Lighter Color", "Hue", "Saturation", "Color", "Luminosity"];
const LAB_AB: [&str; 8] = ["Darken", "Color Burn", "Lighten", "Color Dodge", "Difference", "Exclusion", "Subtract", "Divide"];
/// All that a 32-bit mask or channel keeps.
const FLOAT_KEEPS: [&str; 9] = ["Normal", "Dissolve", "Darken", "Multiply", "Lighten", "Linear Dodge (Add)", "Difference", "Subtract", "Divide"];

/// Colour mode, depth, `channel.target` parameters, and whether a row is grey there.
type Case<'a> = (&'a str, u32, Vec<Value>, &'a dyn Fn(&str) -> bool);

/// A pixel layer with a mask above the Background, and an alpha channel; the composite is targeted.
pub(super) fn pencil_document(mode: &str, depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.ui.tool = Tool::Pencil;
    app
}

/// The greyed rows, the same in the options bar and in the canvas menu.
pub(super) fn greyed(app: &PhotocraftApp) -> Vec<&'static str> {
    let bar = dropdown_rows(app);
    let menu = canvas_menu_rows(app);
    assert_eq!(menu.iter().map(|(name, enabled)| (name.as_str(), *enabled)).collect::<Vec<_>>(), bar);
    bar.into_iter().filter_map(|(name, enabled)| (!enabled).then_some(name)).collect()
}

/// The document's own list, without a rule for the Pencil's target: what the Brush greys on the composite.
fn documents_list(app: &mut PhotocraftApp) -> Vec<&'static str> {
    app.ui.tool = Tool::Brush;
    let rows = greyed(app);
    app.ui.tool = Tool::Pencil;
    rows
}

#[test]
fn the_pencil_greys_the_measured_modes_per_target() {
    let mask = || json!({"channel": "mask"});
    let colors = |c: &[usize]| json!({"colors": c});
    let alpha = || json!({"channel": {"alpha": 0}});
    let eight = |name: &str| EIGHT.contains(&name);
    let lab_ab = |name: &str| EIGHT.contains(&name) || LAB_AB.contains(&name);
    let float = |name: &str| !FLOAT_KEEPS.contains(&name);
    let cases: [Case; 6] = [
        ("rgb", 8, vec![mask(), colors(&[1]), colors(&[0, 2])], &eight),
        ("cmyk", 8, vec![mask(), colors(&[0, 1])], &eight),
        ("lab", 8, vec![mask(), colors(&[0])], &eight),
        ("lab", 8, vec![colors(&[1, 2])], &lab_ab),
        ("rgb", 32, vec![mask(), alpha(), colors(&[0, 1])], &float),
        ("grayscale", 32, vec![mask()], &float),
    ];
    for (mode, depth, targets, grey) in cases {
        let mut app = pencil_document(mode, depth);
        let composite = greyed(&app);
        let rows: Vec<_> = dropdown_rows(&app).into_iter().map(|(name, _)| name).collect();
        for target in targets {
            app.run("channel.target", target.clone()).unwrap();
            let expected: Vec<_> = rows.iter().copied().filter(|name| grey(name)).collect();
            assert_eq!(greyed(&app), expected, "{mode}/{depth} {target}");
        }
        app.run("channel.target", json!({"channel": "composite"})).unwrap();
        assert_eq!(greyed(&app), composite, "{mode}/{depth}: back on the composite");
    }
}

#[test]
fn the_unmeasured_targets_keep_the_documents_list() {
    let colors: [(&str, u32, &[usize]); 6] = [("lab", 8, &[1]), ("lab", 8, &[2]), ("lab", 8, &[0, 1]), ("cmyk", 8, &[0]), ("rgb", 32, &[0]), ("rgb", 16, &[0])];
    for (mode, depth, channels) in colors {
        let mut app = pencil_document(mode, depth);
        let documents = documents_list(&mut app);
        app.run("channel.target", json!({"colors": channels})).unwrap();
        assert_eq!(greyed(&app), documents, "{mode}/{depth} {channels:?}");
    }
    // A mask that was not measured loses only what needs transparency.
    for (mode, depth) in [("grayscale", 8), ("rgb", 16)] {
        let mut app = pencil_document(mode, depth);
        app.run("channel.target", json!({"channel": "mask"})).unwrap();
        assert_eq!(greyed(&app), ["Behind", "Clear"], "{mode}/{depth} mask");
    }
}

/// Colour rows stay selected while the stroke goes to a mask: the list follows the mask, not the rows.
#[test]
fn an_adjustment_layers_mask_takes_the_mask_list_with_colour_rows_selected() {
    let cases: [(&str, u32, &[usize], &[&str]); 5] =
        [("rgb", 8, &[0], &EIGHT), ("cmyk", 8, &[0], &EIGHT), ("lab", 8, &[1, 2], &EIGHT), ("rgb", 16, &[0], &["Behind", "Clear"]), ("rgb", 32, &[0], &[])];
    for (mode, depth, channels, grey) in cases {
        let mut app = pencil_document(mode, depth);
        crate::paint_mouse::sync_tool_brush(&mut app);
        app.run("tools.setBrush", json!({"brush": {"behind": true}})).unwrap();
        app.run("channel.target", json!({"colors": channels})).unwrap();
        app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
        app.sync_views();
        assert_eq!(crate::canvas::paint_target(&app), json!("mask"), "{mode}/{depth}");
        let expected: Vec<_> =
            dropdown_rows(&app).into_iter().map(|(name, _)| name).filter(|name| grey.contains(name) || (depth == 32 && !FLOAT_KEEPS.contains(name))).collect();
        assert_eq!(greyed(&app), expected, "{mode}/{depth} {channels:?}");
        assert_eq!(brush_mode_menu::current(&app, Tool::Pencil), Some(Item::Blend(BlendMode::Normal)), "{mode}/{depth}: a stored Behind reads Normal");
    }
}

#[test]
fn a_shown_filter_mask_keeps_the_documents_list_with_colour_rows_selected() {
    for (mode, channels) in [("rgb", &[0][..]), ("lab", &[1, 2][..])] {
        let mut app = pencil_document(mode, 8);
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
        let documents = documents_list(&mut app);
        app.run("paint.stroke", json!({"points": [[4, 4]], "size": 4, "color": "#000000", "target": "filterMask"})).unwrap();
        app.run("channel.target", json!({"colors": channels})).unwrap();
        app.run("view.layerMask", json!({"mode": "gray", "mask": "filter"})).unwrap();
        app.sync_views();
        assert_eq!(crate::canvas::paint_target(&app), json!("filterMask"), "{mode}");
        assert_eq!(greyed(&app), documents, "{mode} {channels:?}");
    }
}

#[test]
fn the_blend_step_skips_what_a_colour_channel_greys_for_the_pencil_only() {
    let mut app = pencil_document("rgb", 8);
    app.run("channel.target", json!({"colors": [0]})).unwrap();
    // The Pencil has its own brush: load it first, or the key would replace the mode set here.
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"mode": "Dissolve", "behind": false}})).unwrap();
    assert!(crate::blend_keys::fired(&mut app, &crate::blend_keys::test_fired(CommandRef::from(BlendStep::Next))));
    assert_eq!((app.session.tools.brush.mode, app.session.tools.brush.behind), (BlendMode::Darken, false));
    assert!(crate::blend_keys::fired(&mut app, &crate::blend_keys::test_fired(CommandRef::from(BlendStep::Previous))));
    assert_eq!((app.session.tools.brush.mode, app.session.tools.brush.behind), (BlendMode::Dissolve, false));

    app.ui.tool = Tool::Brush;
    assert!(greyed(&app).is_empty(), "the Brush's list has no rule for colour channels");
}
