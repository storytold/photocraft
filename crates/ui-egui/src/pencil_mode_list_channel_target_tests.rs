//! #28559: with a layer mask, an alpha channel in 32 bits or some of the colour channels targeted, the Pencil greys the
//! modes the reference application greys there, in the options bar, the canvas menu and the keyboard cycle.

use craft::ui::patterns::blend_keys::BlendStep;
use craft::ui::runtime::commands::CommandRef;
use photocraft_doc::BlendMode;
use serde_json::{Value, json};

use super::brush_mode_mask_target_tests::{canvas_menu_rows, dropdown_rows};
use crate::{PhotocraftApp, state::Tool};

const EIGHT: [&str; 8] = ["Behind", "Clear", "Darker Color", "Lighter Color", "Hue", "Saturation", "Color", "Luminosity"];
const LAB_AB: [&str; 8] = ["Darken", "Color Burn", "Lighten", "Color Dodge", "Difference", "Exclusion", "Subtract", "Divide"];
/// All that a 32-bit mask or channel keeps.
const FLOAT_KEEPS: [&str; 9] = ["Normal", "Dissolve", "Darken", "Multiply", "Lighten", "Linear Dodge (Add)", "Difference", "Subtract", "Divide"];

/// Colour mode, depth, `channel.target` parameters, and whether a row is grey there.
type Case<'a> = (&'a str, u32, Vec<Value>, &'a dyn Fn(&str) -> bool);

/// A pixel layer with a mask above the Background, and an alpha channel; the composite is targeted.
fn pencil_document(mode: &str, depth: u32) -> Box<PhotocraftApp> {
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
fn greyed(app: &PhotocraftApp) -> Vec<&'static str> {
    let bar = dropdown_rows(app);
    let menu = canvas_menu_rows(app);
    assert_eq!(menu.iter().map(|(name, enabled)| (name.as_str(), *enabled)).collect::<Vec<_>>(), bar);
    bar.into_iter().filter_map(|(name, enabled)| (!enabled).then_some(name)).collect()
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
fn the_blend_step_skips_what_a_colour_channel_greys_for_the_pencil_only() {
    let mut app = pencil_document("rgb", 8);
    app.run("channel.target", json!({"colors": [0]})).unwrap();
    // The Pencil has its own brush: load it first, or the key would replace the mode set here.
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"mode": "Dissolve", "behind": false}})).unwrap();
    assert!(crate::blend_keys::fired(&mut app, &crate::blend_keys::test_fired(CommandRef::from(BlendStep::Next))));
    assert_eq!((app.session.tools.brush.mode, app.session.tools.brush.behind), (BlendMode::Darken, false));

    app.ui.tool = Tool::Brush;
    assert!(greyed(&app).is_empty(), "the Brush's list has no rule for colour channels");
}
