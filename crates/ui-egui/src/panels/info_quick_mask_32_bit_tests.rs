//! In Quick Mask on an RGB 32-bit document the Info panel's first cell shows the mask value as
//! 0.000 to 1.000 with three decimals. 8- and 16-bit documents, other colour modes, mask values
//! outside 0..=1 and the readout out of Quick Mask keep today's 8-bit K / RGB behaviour, and the
//! second CMYK cell is unchanged.

use serde_json::json;

use super::{FirstColorReadout, first_color_readout, quick_mask_k32_text, readings};
use crate::PhotocraftApp;

fn app(depth: u32, mode: &str, region: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.framework.use_number_region(region);
    app.run("file.new", json!({"width": 32, "height": 32, "background": "#c81e1e", "mode": mode, "depth": depth})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(app.session.active().unwrap().doc.quick_mask.is_some());
    app
}

fn set_mask(app: &mut PhotocraftApp, value: f32) {
    app.session
        .edit("paint quick mask", |doc, _| {
            doc.quick_mask.as_mut().expect("Quick Mask").surface.fill_rect(photocraft_geom::Rect::new(8, 8, 24, 24), &[value]);
            Ok(())
        })
        .unwrap();
}

/// The first readout with the pointer over the painted patch.
fn first(app: &mut PhotocraftApp) -> Option<FirstColorReadout> {
    app.hover_doc = Some([16.5, 16.5]);
    let color = readings(app, &[]).color;
    first_color_readout(app, color)
}

#[test]
fn rgb32_quick_mask_first_cell_is_the_mask_with_three_decimals() {
    for (mask, text) in [(0.0, "0.000"), (1.0, "1.000"), (0.317647, "0.318"), (0.5, "0.500")] {
        let mut app = app(32, "rgb", "en-US");
        set_mask(&mut app, mask);
        match first(&mut app) {
            Some(FirstColorReadout::K32(value)) => {
                assert!((value - mask).abs() < 0.001, "mask {mask}: got {value}");
                assert_eq!(quick_mask_k32_text(&app.framework.host().i18n().unwrap().format(), value), text, "mask {mask}");
            }
            other => panic!("mask {mask}: expected K32, got {other:?}"),
        }
    }
}

#[test]
fn rgb32_quick_mask_first_cell_uses_the_regions_decimal_separator() {
    // de-DE writes the decimal separator as a comma, like the ruler measurements.
    for (mask, text) in [(0.317647, "0,318"), (0.5, "0,500"), (0.0, "0,000"), (1.0, "1,000")] {
        let mut app = app(32, "rgb", "de-DE");
        set_mask(&mut app, mask);
        match first(&mut app) {
            Some(FirstColorReadout::K32(value)) => {
                assert!((value - mask).abs() < 0.001, "mask {mask}: got {value}");
                assert_eq!(quick_mask_k32_text(&app.framework.host().i18n().unwrap().format(), value), text, "mask {mask}");
            }
            other => panic!("mask {mask}: expected K32, got {other:?}"),
        }
    }
}

#[test]
fn rgb32_quick_mask_second_cmyk_cell_is_unchanged() {
    let mut app = app(32, "rgb", "en-US");
    set_mask(&mut app, 0.317647);
    app.hover_doc = Some([16.5, 16.5]);
    assert_eq!(readings(&mut app, &[]).color.unwrap().cmyk, [0, 0, 0, 68]);
}

#[test]
fn other_depths_and_modes_keep_the_8_bit_k() {
    for (depth, mode) in [(8, "rgb"), (16, "rgb"), (32, "grayscale")] {
        let mut app = app(depth, mode, "en-US");
        set_mask(&mut app, 0.5);
        assert_eq!(first(&mut app), Some(FirstColorReadout::K(128)), "{mode} {depth}-bit");
    }
    // Mask values outside 0..=1 were not measured: they keep the clamped 8-bit value.
    for (mask, k) in [(-0.5, 0), (1.5, 255)] {
        let mut app = app(32, "rgb", "en-US");
        set_mask(&mut app, mask);
        assert_eq!(first(&mut app), Some(FirstColorReadout::K(k)), "mask {mask}");
    }
}

#[test]
fn out_of_quick_mask_the_first_readout_stays_rgb() {
    let mut app = app(32, "rgb", "en-US");
    set_mask(&mut app, 0.5);
    app.run("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert!(matches!(first(&mut app), Some(FirstColorReadout::Rgb(_))));
}

#[test]
fn rgb32_quick_mask_first_cell_uses_the_live_gradient_start_not_the_pointer() {
    let mut app = app(32, "rgb", "en-US");
    // Start patch (0.250) where the live Gradient drag began; pointer patch (0.750) under the pointer.
    app.session
        .edit("paint quick mask patches", |doc, _| {
            let mask = doc.quick_mask.as_mut().expect("Quick Mask");
            mask.surface.fill_rect(photocraft_geom::Rect::new(8, 8, 20, 20), &[0.25]);
            mask.surface.fill_rect(photocraft_geom::Rect::new(20, 20, 32, 32), &[0.75]);
            Ok(())
        })
        .unwrap();
    // Quick Mask present, but its row is inactive, so the paint target is pixels and a live Gradient drag reports its start.
    app.session.active_mut().unwrap().channel_view.quick_mask_inactive = true;
    app.ui.tool = crate::state::Tool::Gradient;
    app.ui.tool_options.gradient_classic = false;
    app.canvas_tools.gradient.from = Some([12.5, 12.5]);
    app.canvas_tools.gradient.to = [24.5, 24.5];
    app.canvas_tools.gradient.started = true;
    app.hover_doc = Some([24.5, 24.5]);
    let result = readings(&mut app, &[]);
    // The other readouts already follow the start: X/Y at the start and the second cell's K from the start mask.
    assert_eq!(result.position.as_ref().map(|p| [p[0].as_str(), p[1].as_str()]), Some(["12", "12"]));
    let color = result.color;
    assert_eq!(color.unwrap().cmyk, [0, 0, 0, 75]);
    let color = readings(&mut app, &[]).color;
    match first_color_readout(&app, color) {
        Some(FirstColorReadout::K32(value)) => assert!((value - 0.25).abs() < 0.001, "first cell must use the gradient start, got {value}"),
        other => panic!("expected K32 from the gradient start, got {other:?}"),
    }
}
