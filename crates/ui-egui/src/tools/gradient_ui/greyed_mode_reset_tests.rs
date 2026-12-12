//! #17543: the Classic gradient's Mode list greys what the active document can't use (Lab 16, Grayscale 16 and
//! Grayscale 32 too), and making a document active whose list greys the tool's mode sets the mode to Normal, for good.
//! A mode the document allows is kept; RGB and CMYK at 8 and 16 bit grey and reset nothing.

use photocraft_doc::BlendMode::{self, *};
use serde_json::json;

use super::mode_entries;
use crate::PhotocraftApp;
use crate::state::Tool;

const LAB: [BlendMode; 8] = [Darken, ColorBurn, Lighten, ColorDodge, Difference, Exclusion, Subtract, Divide];
const GRAY: [BlendMode; 6] = [DarkerColor, LighterColor, Hue, Saturation, Color, Luminosity];
const GRAY_32: [BlendMode; 18] = [
    ColorBurn,
    LinearBurn,
    DarkerColor,
    Screen,
    ColorDodge,
    LighterColor,
    Overlay,
    SoftLight,
    HardLight,
    VividLight,
    LinearLight,
    PinLight,
    HardMix,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = true;
    app
}

fn open(app: &mut PhotocraftApp, mode: &str, depth: u32) {
    app.run("file.new", json!({"width": 32, "height": 32, "mode": mode, "depth": depth})).unwrap();
    app.sync_views();
}

fn greyed(app: &PhotocraftApp) -> Vec<String> {
    let mut v: Vec<String> =
        mode_entries(app).iter().filter(|e| !e.is_enabled()).filter_map(|e| e.value().copied().flatten()).map(|m| m.label().to_owned()).collect();
    v.sort();
    v
}

fn labels(modes: &[BlendMode]) -> Vec<String> {
    let mut v: Vec<String> = modes.iter().map(|m| m.label().to_owned()).collect();
    v.sort();
    v
}

#[test]
fn lab_16_and_grayscale_16_and_32_grey_the_measured_entries() {
    for (mode, depth, expected) in [("lab", 16, &LAB[..]), ("grayscale", 16, &GRAY[..]), ("grayscale", 32, &GRAY_32[..])] {
        let mut app = app();
        open(&mut app, mode, depth);
        // Behind is greyed on a Background-only document too, which the Gradient list already did.
        let mut got = greyed(&app);
        got.retain(|m| m != "Behind");
        assert_eq!(got, labels(expected), "{mode} {depth}");
    }
}

#[test]
fn rgb_and_cmyk_grey_and_reset_nothing() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("cmyk", 8), ("cmyk", 16)] {
        let mut app = app();
        app.ui.tool_options.gradient_blend_mode = Darken;
        open(&mut app, mode, depth);
        let mut got = greyed(&app);
        got.retain(|m| m != "Behind");
        assert!(got.is_empty(), "{mode} {depth}: {got:?}");
        assert_eq!(app.ui.tool_options.gradient_blend_mode, Darken, "{mode} {depth}");
    }
}

#[test]
fn a_document_that_greys_the_mode_resets_it_to_normal_for_good() {
    let mut app = app();
    app.ui.tool_options.gradient_blend_mode = Overlay;
    open(&mut app, "rgb", 8);
    assert_eq!(app.ui.tool_options.gradient_blend_mode, Overlay);
    open(&mut app, "lab", 8);
    assert_eq!(app.ui.tool_options.gradient_blend_mode, Overlay, "Lab allows Overlay");
    open(&mut app, "grayscale", 32);
    assert_eq!(app.ui.tool_options.gradient_blend_mode, Normal);
    app.run("document.activate", json!({"document": 0})).unwrap();
    app.sync_views();
    assert_eq!(app.ui.tool_options.gradient_blend_mode, Normal, "back in an RGB document it stays Normal");
}

#[test]
fn switching_to_a_lab_document_resets_darken() {
    let mut app = app();
    open(&mut app, "rgb", 8);
    app.ui.tool_options.gradient_blend_mode = Darken;
    open(&mut app, "lab", 8);
    assert_eq!(app.ui.tool_options.gradient_blend_mode, Normal);
    app.run("document.activate", json!({"document": 0})).unwrap();
    app.sync_views();
    assert_eq!(app.ui.tool_options.gradient_blend_mode, Normal);
}
