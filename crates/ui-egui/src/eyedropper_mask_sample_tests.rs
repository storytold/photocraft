use craft::color_ui::ui::{SampleSize, SampleSource};
use egui::Modifiers;
use photocraft_geom::Rect;
use serde_json::json;

use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// Select the Eyedropper and target a fully revealed mask on a red pixel layer or an Invert adjustment above it.
fn app_with_mask(adjustment: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    app.session
        .edit("Paint red", |doc, _| {
            let surface = doc.layers[0].surface_mut().unwrap();
            surface.fill_rect(Rect::new(0, 0, 8, 8), &photocraft_raster::from_rgba(&surface.format(), RED));
            Ok(())
        })
        .unwrap();
    let add = if adjustment { "layer.newAdjustmentLayer.invert" } else { "layer.layerMask.revealAll" };
    app.run(add, json!({})).unwrap();
    assert!(app.ui.mask_target);
    app.ui.tool = Tool::Eyedropper;
    app
}

/// Set the Sample setting from its `sampleLayer` id.
fn set_source(app: &mut PhotocraftApp, id: &str) {
    app.ui.tool_options.eyedropper.source = SampleSource::from_id(id).unwrap();
}

fn paint_mask(app: &mut PhotocraftApp, rect: Rect, gray: f32) {
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("Paint mask", |doc, _| {
            doc.layer_mut(layer).unwrap().mask.as_mut().unwrap().surface.fill_rect(rect, &[gray]);
            Ok(())
        })
        .unwrap();
}

fn click(app: &mut PhotocraftApp, x: f64, y: f64, mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x, y }, mods);
}

fn gray(value: f32) -> [f32; 4] {
    [value, value, value, 1.0]
}

/// Every Sample mode picks white, mid-grey and black from the selected mask on either layer kind, and so does the
/// Brush's Alt-click (#32942).
#[test]
fn targeted_pixel_and_adjustment_masks_supply_point_samples() {
    for adjustment in [false, true] {
        let mut app = app_with_mask(adjustment);
        paint_mask(&mut app, Rect::new(2, 2, 3, 3), 0.5);
        paint_mask(&mut app, Rect::new(4, 4, 5, 5), 0.0);
        for (tool, mods) in [(Tool::Eyedropper, Modifiers::NONE), (Tool::Brush, Modifiers::ALT)] {
            app.ui.tool = tool;
            for mode in ["all", "allNoAdjustments", "current", "currentAndBelow", "currentAndBelowNoAdjustments"] {
                set_source(&mut app, mode);
                app.run("tools.setColors", json!({"foreground": "#222222"})).unwrap();
                for (at, want) in [(1.5, 1.0), (2.5, 128.0 / 255.0), (4.5, 0.0)] {
                    click(&mut app, at, at, mods);
                    assert_eq!(app.session.tools.foreground, gray(want), "adjustment={adjustment} {tool:?} {mode} at {at}");
                }
            }
        }
    }
}

/// The average at the corner counts only four in-canvas mask pixels and Alt writes background.
#[test]
fn mask_average_clips_at_canvas_edge_and_alt_sets_background() {
    let mut app = app_with_mask(false);
    paint_mask(&mut app, Rect::new(0, 0, 1, 2), 0.0);
    set_source(&mut app, "currentAndBelow");
    app.ui.tool_options.eyedropper.size = SampleSize::from_pixels(3).unwrap();
    app.run("tools.setColors", json!({"foreground": [0.2, 0.2, 0.2, 1.0], "background": [0.8, 0.8, 0.8, 1.0]})).unwrap();
    let foreground = app.session.tools.foreground;
    click(&mut app, 0.5, 0.5, Modifiers::ALT);
    assert_eq!(app.session.tools.background, gray(0.5));
    assert_eq!(app.session.tools.foreground, foreground);
}

/// Selecting the contents samples the image, not the mask beside them.
#[test]
fn pixel_targets_still_sample_the_image() {
    let mut app = app_with_mask(true);
    // An adjustment's content thumbnail can still route painting to its mask. That is not an
    // explicit Eyedropper target.
    app.run("channel.target.composite", json!({})).unwrap();
    assert!(!app.ui.mask_target);
    set_source(&mut app, "current");
    let before = app.session.tools.foreground;
    click(&mut app, 4.5, 4.5, Modifiers::NONE);
    assert_eq!(app.session.tools.foreground, before, "the adjustment alone has no image pixels");
    // The colour shown, red inverted, not its grey (#32923).
    for mode in ["all", "currentAndBelow"] {
        set_source(&mut app, mode);
        app.run("tools.setColors", json!({"foreground": "#222222"})).unwrap();
        click(&mut app, 4.5, 4.5, Modifiers::NONE);
        assert_eq!(app.session.tools.foreground, [0.0, 1.0, 1.0, 1.0], "{mode}");
    }

    let mut app = app_with_mask(false);
    app.run("channel.target.composite", json!({})).unwrap();
    for mode in ["all", "current", "currentAndBelow"] {
        set_source(&mut app, mode);
        click(&mut app, 4.5, 4.5, Modifiers::NONE);
        assert_eq!(app.session.tools.foreground, RED, "{mode}");
    }
}

/// A white raster mask beside another selected target cannot take over that target's sample.
#[test]
fn vector_alpha_and_quick_mask_targets_keep_their_source() {
    let red_gray = gray(photocraft_color::convert::rgb_to_gray([1.0, 0.0, 0.0]));
    let mut app = app_with_mask(false);
    set_source(&mut app, "current");
    app.run("layer.vectorMask.revealAll", json!({})).unwrap();
    assert!(app.ui.vector_mask_target);
    click(&mut app, 4.5, 4.5, Modifiers::NONE);
    assert_eq!(app.session.tools.foreground, RED, "a vector target does not pick the raster mask");

    app.run("channel.new", json!({"name": "Alpha"})).unwrap();
    app.run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    click(&mut app, 4.5, 4.5, Modifiers::NONE);
    assert_eq!(app.session.tools.foreground, red_gray, "an alpha target does not pick the raster mask");

    app.run("channel.target.layerMask", json!({})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    click(&mut app, 4.5, 4.5, Modifiers::NONE);
    assert_eq!(app.session.tools.foreground, red_gray, "Quick Mask does not pick the raster mask");
}

/// A smart filter's mask keeps its image-based sample even when the same layer has a raster mask.
#[test]
fn filter_mask_target_keeps_the_image_based_sample() {
    let mut app = app_with_mask(false);
    app.background_jobs = false;
    app.run("channel.target.composite", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    assert!(app.session.active().unwrap().doc.layer(layer).unwrap().mask.is_some());
    app.select_filter_mask_target(Some(layer.0));
    assert!(app.filter_mask_targeted());
    set_source(&mut app, "current");
    let sample = app.run("document.sampleColor", json!({"x": 4.5, "y": 4.5, "sampleLayer": "current"})).unwrap();
    let [r, g, b, a]: [f32; 4] = serde_json::from_value(sample).unwrap();
    let want = gray(photocraft_color::convert::rgb_to_gray([r, g, b]));
    assert!(a > 0.0 && want != gray(1.0), "the image and layer mask are distinct");
    click(&mut app, 4.5, 4.5, Modifiers::NONE);
    assert_eq!(app.session.tools.foreground, want);
}

/// Out-of-canvas and non-finite points leave both swatches intact.
#[test]
fn invalid_mask_samples_leave_both_swatches_unchanged() {
    let mut app = app_with_mask(false);
    set_source(&mut app, "current");
    app.run("tools.setColors", json!({"foreground": [0.2, 0.2, 0.2, 1.0], "background": [0.8, 0.8, 0.8, 1.0]})).unwrap();
    let before = (app.session.tools.foreground, app.session.tools.background);
    let assert_unchanged = |app: &PhotocraftApp| assert_eq!((app.session.tools.foreground, app.session.tools.background), before);
    for (x, y) in [(-0.1, 1.0), (1.0, 8.0)] {
        for mods in [Modifiers::NONE, Modifiers::ALT] {
            click(&mut app, x, y, mods);
            assert_unchanged(&app);
        }
    }
    // A point with no screen position (the pointer cannot be put there): the pick itself refuses it.
    let options = app.ui.tool_options.eyedropper;
    for at in [[f64::NAN, 1.0], [1.0, f64::INFINITY]] {
        assert_eq!(super::pick(&mut app, at, options.size, options.source), None, "{at:?}");
    }
    assert_unchanged(&app);
}

/// A document sampled without activating it gives its shown mask in every Sample mode too.
#[test]
fn inactive_shown_mask_is_read_in_every_sample_mode() {
    let mut app = app_with_mask(false);
    paint_mask(&mut app, Rect::new(2, 2, 3, 3), 0.5);
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.run(photocraft_engine::mask_view_cmds::ID, json!({"layer": layer.0, "mode": "gray"})).unwrap();
    for mode in ["all", "allNoAdjustments", "current", "currentAndBelow", "currentAndBelowNoAdjustments"] {
        set_source(&mut app, mode);
        let (rgb, inks) = super::inactive_pick(&app, crate::state::ViewKey::first(app.session.documents()[0].doc.id), [2.5, 2.5]).unwrap();
        assert!((rgb[0] - 0.5).abs() < 0.01 && rgb[0] == rgb[1] && rgb[1] == rgb[2], "{mode}: {rgb:?}");
        assert!(inks.is_none());
    }
}
