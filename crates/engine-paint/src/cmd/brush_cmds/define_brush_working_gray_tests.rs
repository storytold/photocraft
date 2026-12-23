//! #18230: RGB brush definitions follow the working Gray used by Mode > Grayscale.

use super::*;
use craft_cms::Builtin;

const COMMANDS: [&str; 2] = ["brush.defineFromSelection", "edit.defineBrushPreset"];

fn rgb_source(depth: u32, rgb: [f32; 3], profile: Builtin) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth, "background": "white"})).unwrap();
    s.edit("RGB source", |doc, active| {
        doc.icc_profile = Some(profile.profile().to_bytes());
        let bounds = doc.bounds();
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(bounds, &[rgb[0], rgb[1], rgb[2], 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn define(s: &mut Session, command: &str) -> f32 {
    let doc = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    s.execute(command, json!({"name": "Working gray"})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().history.past_len(), history);
    let TipShape::Sampled(tip) = &*s.tools.brush.tip else { panic!("expected a sampled tip") };
    (1.0 - tip.get(4, 4)) * 255.0
}

#[test]
fn default_working_gray_matches_measured_dab_values_at_each_depth() {
    for command in COMMANDS {
        for depth in [8, 16, 32] {
            for (rgb, expected) in [([128, 128, 128], 106.0), ([255, 0, 0], 108.0), ([0, 0, 255], 51.0)] {
                let mut s = rgb_source(depth, rgb.map(|v| v as f32 / 255.0), Builtin::Srgb);
                let value = define(&mut s, command);
                assert!((value - expected).abs() <= 2.0, "{command}, depth {depth}, {rgb:?}: {value}");
            }
        }
    }
}

#[test]
fn gray_gamma_22_and_the_document_profile_control_density() {
    for command in COMMANDS {
        for (profile, rgb, expected) in [
            (Builtin::Srgb, [255, 0, 0], 129.0),
            (Builtin::Srgb, [0, 255, 0], 219.0),
            (Builtin::Srgb, [0, 0, 255], 72.0),
            (Builtin::Srgb, [128, 128, 128], 127.0),
            (Builtin::AdobeRgbCompat, [255, 0, 0], 150.0),
        ] {
            let mut s = rgb_source(16, rgb.map(|v| v as f32 / 255.0), profile);
            s.execute("edit.colorSettings", json!({"workingGray": Builtin::GrayGamma22.id()})).unwrap();
            let value = define(&mut s, command);
            assert!((value - expected).abs() <= 2.0, "{command}, {profile:?}, {rgb:?}: {value}");
        }
    }
}

#[test]
fn rgb_density_matches_mode_grayscale_with_the_same_conversion_settings() {
    for command in COMMANDS {
        for gray in [Builtin::DotGain20Compat, Builtin::GrayGamma22] {
            for (intent, bpc) in [("relative", true), ("absolute", false)] {
                let mut s = rgb_source(16, [0.25, 0.5, 0.75], Builtin::AdobeRgbCompat);
                s.execute("edit.colorSettings", json!({"workingGray": gray.id(), "intent": intent, "bpc": bpc})).unwrap();
                let captured = define(&mut s, command);
                s.execute("image.mode.grayscale", json!({})).unwrap();
                let st = s.active().unwrap();
                let expected = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(4, 4)[0] * 255.0;
                assert!((captured - expected).abs() <= 1.0, "{command}, {gray:?}, {intent}, BPC {bpc}: {captured} vs {expected}");
            }
        }
    }
}

#[test]
fn changing_working_gray_keeps_the_existing_preset() {
    let mut s = rgb_source(8, [0.5; 3], Builtin::Srgb);
    let default = define(&mut s, COMMANDS[0]);
    let captured = (*s.tools.brush).clone();
    // The tool's brush keeps its own Smoothing, so the stored preset is read apart from it.
    let stored = s.tools.presets.iter().find(|preset| preset.name == "Working gray").unwrap().brush.clone();
    s.execute("edit.colorSettings", json!({"workingGray": Builtin::GrayGamma22.id()})).unwrap();
    assert_eq!(*s.tools.brush, captured);
    assert_eq!(s.tools.presets.iter().find(|preset| preset.name == "Working gray").unwrap().brush, stored);
    let gamma_22 = define(&mut s, COMMANDS[0]);
    assert!((default - gamma_22).abs() > 15.0, "the next definition follows the new working Gray");
}

#[test]
fn untagged_rgb_keeps_its_existing_source_profile_fallback() {
    let mut tagged = rgb_source(16, [0.25, 0.5, 0.75], Builtin::Srgb);
    let mut untagged = rgb_source(16, [0.25, 0.5, 0.75], Builtin::Srgb);
    untagged
        .edit("Remove source profile", |doc, _| {
            doc.icc_profile = None;
            Ok(())
        })
        .unwrap();
    assert!((define(&mut tagged, COMMANDS[0]) - define(&mut untagged, COMMANDS[0])).abs() <= 1.0 / 255.0);
}

#[test]
fn grayscale_uses_its_stored_channel_with_either_working_gray() {
    for command in COMMANDS {
        for depth in [8, 16, 32] {
            for gray in [Builtin::DotGain20Compat, Builtin::GrayGamma22] {
                let mut s = crate::session();
                s.execute("edit.colorSettings", json!({"workingGray": gray.id()})).unwrap();
                s.execute("file.new", json!({"width": 8, "height": 8, "mode": "gray", "depth": depth, "background": "white"})).unwrap();
                s.edit("Native gray source", |doc, active| {
                    doc.icc_profile = Some(Builtin::DotGain20Compat.profile().to_bytes());
                    let bounds = doc.bounds();
                    doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(bounds, &[0.4, 1.0]);
                    Ok(())
                })
                .unwrap();
                let value = define(&mut s, command);
                assert!((value - 102.0).abs() <= 1.0, "{command}, depth {depth}, {gray:?}: {value}");
            }
        }
    }
}

#[test]
fn a_chromatic_artboard_background_in_a_gray_document_uses_legacy_gray_conversion() {
    use photocraft_color::{Color, ColorMode};
    use photocraft_doc::{Artboard, ArtboardBackground, Layer, LayerContent};

    for command in COMMANDS {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": "gray", "depth": 32, "background": "white"})).unwrap();
        s.edit("Red artboard", |doc, _| {
            let mut layer = Layer::group("Red", Vec::new());
            let LayerContent::Group(group) = &mut layer.content else { panic!("expected an artboard group") };
            let mut artboard = Artboard::new(doc.bounds());
            artboard.background = ArtboardBackground::Custom(Color::rgb(1.0, 0.0, 0.0));
            group.artboard = Some(artboard);
            doc.layers.push(layer);
            Ok(())
        })
        .unwrap();
        let doc = &s.active().unwrap().doc;
        let composite = photocraft_compose::render(doc, doc.bounds());
        assert_eq!(composite.px[0], [1.0, 0.0, 0.0, 1.0]);
        let source = crate::color_cmds::working_profile(ColorMode::Rgb);
        let options = craft_cms::TransformOptions { intent: craft_cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
        let transform = craft_cms::cached(&source, Builtin::SGray.profile(), options).unwrap();
        let mut converted = [0.0; 16];
        transform.eval(&[1.0, 0.0, 0.0], &mut converted).unwrap();
        let actual = define(&mut s, command);
        assert!((actual - converted[0] * 255.0).abs() <= 1.0, "{command}: {actual}, expected {}", converted[0] * 255.0);
    }
}

#[test]
fn native_band_budget_counts_backdrop_projected_pixels_samples_and_coverage() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 512, "height": 256, "mode": "cmyk", "background": "white"})).unwrap();
    let doc = &s.active().unwrap().doc;
    let tile = 256 * 256;
    // Density (4) and the live tile backdrop (16), projected RGBA (16), CMYK+A (20), coverage (4).
    assert_eq!(brush_capture_working_bytes(doc, Rect::new(0, 0, 256, 256), true), tile * 60);
    // With two tiles, the compositor also retains a separate output band (16).
    assert_eq!(brush_capture_working_bytes(doc, Rect::new(0, 0, 512, 256), true), 2 * tile * 76);
}
