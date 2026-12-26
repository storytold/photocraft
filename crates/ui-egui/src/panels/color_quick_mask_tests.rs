//! #31904: in Quick Mask of an RGB 8-bit document (Quick Mask row active) the Color panel shows one K slider, as it
//! does with an alpha channel targeted; the K slider view is never stored, and leaving Quick Mask brings the stored
//! view back. A layer mask, a spot channel, a picked colour channel and other depths and modes were not measured and
//! keep today's panel.

use craft::color_ui::ui::ColorPanelMode;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

/// A document with a pixel layer "Top", foreground 0,200,0 and the panel in RGB Sliders.
fn app_with(new: serde_json::Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", new).unwrap();
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#00c800"})).unwrap();
    app.ui.color_panel.panel.mode = ColorPanelMode::RgbSliders;
    app
}

fn base() -> Box<PhotocraftApp> {
    app_with(json!({"width": 80, "height": 60, "background": "white"}))
}

/// The Color tab for `app` in a 300 x 200 pt group.
fn color_tab(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(300.0, 200.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::panels::color::panel(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(3);
    h
}

/// The channels of the panel's slider rows, by their accessible names (the K row is named "Gray").
fn letters(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    ["Red", "Green", "Blue", "Gray", "Cyan", "Magenta", "Yellow", "Black"]
        .into_iter()
        .filter(|l| h.query_all_by_role(Role::Slider).any(|n| n.accesskit_node().label().is_some_and(|label| label == *l)))
        .map(str::to_owned)
        .collect()
}

fn quick_mask(h: &mut Harness<'_, Box<PhotocraftApp>>, on: bool) {
    h.state_mut().run("select.editInQuickMaskMode", json!({"on": on})).unwrap();
    h.run_steps(3);
}

#[test]
fn quick_mask_in_rgb8_shows_one_k_slider_and_leaving_restores_the_panel() {
    let mut h = color_tab(base());
    assert_eq!(letters(&h), ["Red", "Green", "Blue"]);
    quick_mask(&mut h, true);
    assert_eq!(letters(&h), ["Gray"], "one K slider");
    assert_eq!(h.state().ui.color_panel.panel.mode, ColorPanelMode::RgbSliders, "the stored mode is kept");
    let stored = h.state().ui.color_panel;

    // Drag along the K slider: the Quick Mask foreground becomes a mid grey, and the toolbar chip draws a grey too.
    let rect = h.query_all_by_role(Role::Slider).find(|n| n.accesskit_node().label().is_some_and(|l| l == "Gray")).expect("the K slider").rect();
    let (from, to) = (rect.left_center() + vec2(2.0, 0.0), rect.center());
    h.hover_at(from);
    h.run_steps(1);
    h.drag_at(from);
    h.run_steps(1);
    for i in 1..=6 {
        h.hover_at(from + (to - from) * (i as f32 / 6.0));
        h.run_steps(1);
    }
    h.drop_at(to);
    h.run_steps(3);
    let [r, g, b, _] = h.state().session.tools.foreground;
    assert!((r - g).abs() < 1e-3 && (g - b).abs() < 1e-3, "a grey foreground: {:?}", [r, g, b]);
    assert!(r > 0.05 && r < 0.95, "K moved to a mid grey: {r}");
    let [cr, cg, cb, _] = crate::panels::toolbar::chip_colors(h.state())[0];
    assert!((cr - cg).abs() < 1e-3 && (cg - cb).abs() < 1e-3, "the chip is grey: {:?}", [cr, cg, cb]);
    assert_eq!(h.state().ui.color_panel, stored, "the K slider view is not stored");

    quick_mask(&mut h, false);
    assert_eq!(letters(&h), ["Red", "Green", "Blue"], "leaving Quick Mask shows RGB Sliders again");
    assert_eq!(h.state().session.tools.foreground, [0.0, 200.0 / 255.0, 0.0, 1.0], "the earlier foreground is back");
    assert_eq!(h.state().ui.color_panel, stored);
}

#[test]
fn the_k_slider_in_quick_mask_is_the_alpha_targets_view() {
    let mut app = base();
    app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    app.run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    let alpha = letters(&color_tab(app));
    let mut h = color_tab(base());
    quick_mask(&mut h, true);
    assert_eq!(letters(&h), alpha);
    assert_eq!(alpha, ["Gray"]);
}

/// Quick Mask on and off show the same sliders: the case is not measured and keeps today's panel.
fn assert_unchanged_in_quick_mask(mut h: Harness<'static, Box<PhotocraftApp>>, what: &str) {
    let before = letters(&h);
    assert!(!before.is_empty(), "{what}: the panel shows sliders");
    quick_mask(&mut h, true);
    assert_eq!(letters(&h), before, "{what}: Quick Mask keeps the panel");
}

#[test]
fn not_measured_depth_and_mode_keep_the_panel() {
    let new = json!({"width": 80, "height": 60, "background": "white", "depth": 16});
    assert_unchanged_in_quick_mask(color_tab(app_with(new)), "16 bit");
    for mode in ["image.mode.grayscale", "image.mode.cmyk"] {
        let mut app = base();
        app.run(mode, json!({})).unwrap();
        assert_unchanged_in_quick_mask(color_tab(app), mode);
    }
}

#[test]
fn not_measured_targets_keep_the_panel() {
    // A layer mask targeted while Quick Mask is on.
    let mut app = base();
    let top = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.layerMask.revealAll", json!({"layer": top.0})).unwrap();
    app.run("channel.target", json!({"channel": "mask"})).unwrap();
    let mut h = color_tab(app);
    let before = letters(&h);
    quick_mask(&mut h, true);
    h.state_mut().run("channel.target", json!({"channel": "mask"})).unwrap();
    h.run_steps(3);
    assert_eq!(letters(&h), before, "a layer mask");

    // A spot channel targeted while Quick Mask is on.
    let mut app = base();
    app.run("channel.newSpot", json!({"name": "Ink", "color": "#c8102e"})).unwrap();
    let mut h = color_tab(app);
    let before = letters(&h);
    quick_mask(&mut h, true);
    h.state_mut().run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    h.run_steps(3);
    assert_eq!(letters(&h), before, "a spot channel");

    // A colour channel picked while Quick Mask is on.
    let mut h = color_tab(base());
    let before = letters(&h);
    quick_mask(&mut h, true);
    h.state_mut().run("channel.target", json!({"channel": "red"})).unwrap();
    h.run_steps(3);
    assert_eq!(letters(&h), before, "a picked colour channel");
}
