//! RAW Develop as an adjustment layer (#1755): the RAW Develop Filter's settings applied to the
//! composite below, kept with the layer, editable later and saved in `.pcraft`.

use photocraft_doc::{Adjustment, LayerContent};
use photocraft_engine::Session;
use photocraft_geom::Rect;
use serde_json::{Value, json};

/// Larger than one render tile each way, so the composite is developed in several parts.
const W: i32 = 600;
const H: i32 = 400;

/// A 16-bit RGB document whose Background is a busy ramp.
fn busy() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": W, "height": H, "depth": 16})).unwrap();
    s.edit("busy", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let mut data = Vec::new();
        for y in 0..H {
            for x in 0..W {
                let rgba = [0.15 + 0.7 * x as f32 / W as f32, 0.2 + 0.6 * y as f32 / H as f32, 0.1 + ((x * 7 + y * 3) % 97) as f32 / 120.0, 1.0];
                data.extend(photocraft_raster::from_rgba(&fmt, rgba));
            }
        }
        surf.write_region(Rect::new(0, 0, W, H), &data);
        Ok(())
    })
    .unwrap();
    s
}

/// Settings every part of the image develops with on its own: tone, colour, and the Vignette and
/// Grain that depend on where a pixel sits in the image.
fn look() -> Value {
    json!({"exposure": 0.6, "temperature": 12, "vibrance": 25, "vignetteAmount": -60, "grainAmount": 30})
}

fn composite(s: &Session) -> photocraft_compose::Buffer {
    let doc = s.active().unwrap().doc.clone();
    photocraft_compose::render(&doc, doc.bounds())
}

/// The largest difference of a colour channel between two composites of the same canvas.
fn max_diff(a: &photocraft_compose::Buffer, b: &photocraft_compose::Buffer) -> f32 {
    assert_eq!(a.px.len(), b.px.len());
    a.px.iter().zip(&b.px).flat_map(|(p, q)| p[..3].iter().zip(&q[..3]).map(|(x, y)| (x - y).abs())).fold(0.0, f32::max)
}

fn mean_light(b: &photocraft_compose::Buffer) -> f32 {
    b.px.iter().map(|p| p[0] + p[1] + p[2]).sum::<f32>() / b.px.len() as f32
}

/// The active layer's RAW Develop settings.
fn settings(s: &Session) -> photocraft_algo::camera_raw::CameraRaw {
    let st = s.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Adjustment(Adjustment::RawDevelop { settings }) => (**settings).clone(),
        other => panic!("not a RAW Develop layer: {}", other.kind_name()),
    }
}

/// The layer shows what the filter makes of the same image, in every render tile, and leaves the
/// pixels below as they were.
#[test]
fn a_raw_develop_layer_shows_what_the_filter_develops() {
    let mut layered = busy();
    let before = composite(&layered);
    let result = layered.execute("layer.newAdjustmentLayer.rawDevelop", look()).unwrap();
    assert!(result.get("warnings").is_none(), "{result}");
    let shown = composite(&layered);

    let mut filtered = busy();
    filtered.execute("filter.cameraRaw", look()).unwrap();
    let developed = composite(&filtered);

    assert!(max_diff(&developed, &before) > 0.05, "the settings change the image");
    let off = max_diff(&shown, &developed);
    assert!(off < 2e-3, "the layer composites as the filter develops the whole image: off by {off}");

    // Non-destructive: hiding the layer shows the image as it was.
    layered.execute("layer.setProps", json!({"visible": false})).unwrap();
    assert!(max_diff(&composite(&layered), &before) < 1e-6, "the pixels below are untouched");
}

/// In a Grayscale document the layer shows grey, as the filter's result in the grey surface does.
#[test]
fn a_raw_develop_layer_in_a_grayscale_document_matches_the_filter() {
    let grays = || {
        let mut s = busy();
        s.execute("image.mode.grayscale", json!({"flatten": true})).unwrap();
        s
    };
    let looks = [look(), json!({"temperature": 50}), json!({"gradeShadows": {"hue": 30, "sat": 60, "lum": 10}})];
    for params in looks {
        let mut layered = grays();
        layered.execute("layer.newAdjustmentLayer.rawDevelop", params.clone()).unwrap();
        let shown = composite(&layered);
        let grey = shown.px.iter().flat_map(|p| [(p[0] - p[1]).abs(), (p[1] - p[2]).abs()]).fold(0.0, f32::max);
        assert!(grey < 1e-6, "{params}: the layer's colours are grey, off by {grey}");

        let mut filtered = grays();
        filtered.execute("filter.cameraRaw", params.clone()).unwrap();
        let off = max_diff(&shown, &composite(&filtered));
        assert!(off < 2e-3, "{params}: the layer matches the filter in Grayscale: off by {off}");
    }
}

/// `layer.setAdjustment` changes the controls it names and keeps the others, and the layer's
/// settings survive a `.pcraft` save.
#[test]
fn a_raw_develop_layer_is_edited_later_and_saved() {
    let mut s = busy();
    let before = composite(&s);
    s.execute("layer.newAdjustmentLayer.rawDevelop", json!({"exposure": 0.6, "vibrance": 25})).unwrap();
    let brighter = mean_light(&composite(&s));
    assert!(brighter > mean_light(&before), "exposure +0.6 lightens the image");

    s.execute("layer.setAdjustment", json!({"exposure": -1.0})).unwrap();
    let edited = settings(&s);
    assert_eq!(edited.exposure, -1.0);
    assert_eq!(edited.vibrance, 25.0, "a control the edit doesn't name keeps its value");
    assert!(mean_light(&composite(&s)) < mean_light(&before), "exposure -1 darkens the image");

    // A grade wheel edited in part keeps the wheel's other keys.
    s.execute("layer.setAdjustment", json!({"gradeShadows": {"hue": 200, "sat": 40, "lum": -20}})).unwrap();
    s.execute("layer.setAdjustment", json!({"gradeShadows": {"sat": 10}})).unwrap();
    let edited = settings(&s);
    let wheel = &edited.grade_shadows;
    assert_eq!((wheel.hue, wheel.sat, wheel.lum), (200.0, 10.0, -20.0), "a wheel key the edit doesn't name keeps its value");

    let doc = s.active().unwrap().doc.clone();
    let bytes = photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap();
    let back = photocraft_format::load_from_bytes(&bytes).unwrap();
    let kept = back.layers.iter().find_map(|l| match &l.content {
        LayerContent::Adjustment(Adjustment::RawDevelop { settings }) => Some((**settings).clone()),
        _ => None,
    });
    assert_eq!(kept, Some(edited), "a .pcraft save keeps the layer's settings");
}

/// The controls a render tile can't develop alone are kept with the layer, and the command says
/// they are not applied rather than showing them as done.
#[test]
fn whole_image_controls_are_kept_and_reported() {
    let mut s = busy();
    let result = s.execute("layer.newAdjustmentLayer.rawDevelop", json!({"exposure": 0.5, "clarity": 30, "dehaze": 10})).unwrap();
    let warnings = result["warnings"].to_string();
    assert!(warnings.contains("Clarity") && warnings.contains("Dehaze"), "{result}");
    assert!(!warnings.contains("Exposure"), "{result}");
    let kept = settings(&s);
    assert_eq!((kept.clarity, kept.dehaze), (30.0, 10.0));
}

/// A noise reduction amount below the 0..100 range is kept as 0, which the layer applies as it is, so the command
/// doesn't report it as left out; a positive amount still is, on creation and on a later edit.
#[test]
fn a_control_clamped_to_neutral_is_not_reported() {
    let mut s = busy();
    let result = s.execute("layer.newAdjustmentLayer.rawDevelop", json!({"noiseLuminance": -10, "noiseColor": -5})).unwrap();
    assert!(result.get("warnings").is_none(), "{result}");
    let kept = settings(&s);
    assert_eq!((kept.noise_luminance, kept.noise_color), (0.0, 0.0));

    let edited = s.execute("layer.setAdjustment", json!({"noiseColor": -20})).unwrap();
    assert!(edited.get("warnings").is_none(), "{edited}");

    let edited = s.execute("layer.setAdjustment", json!({"noiseLuminance": 20})).unwrap();
    assert!(edited["warnings"].to_string().contains("Luminance Noise Reduction"), "{edited}");
}

#[test]
fn a_null_param_does_not_hide_the_unapplied_controls() {
    let mut s = busy();
    let result = s.execute("layer.newAdjustmentLayer.rawDevelop", json!({"clarity": 30, "exposure": null})).unwrap();
    assert!(result["warnings"].to_string().contains("Clarity"), "{result}");
    assert!(settings(&s).clarity > 0.0);

    let edited = s.execute("layer.setAdjustment", json!({"texture": 20, "gradeShadows": {"hue": null, "sat": 10}})).unwrap();
    assert!(edited["warnings"].to_string().contains("Texture"), "{edited}");
}

/// A value outside a control's range, or one that doesn't fit the settings' floats, is refused on creation and on a
/// later edit, so the layer stays editable and saveable.
#[test]
fn out_of_range_and_non_finite_settings_are_refused() {
    let mut s = busy();
    let layers = s.active().unwrap().doc.layers.len();
    for params in [
        json!({"temperature": 1e39}),
        json!({"temperature": 500}),
        json!({"grainSize": -25}),
        json!({"gradeShadows": {"hue": 1e39}}),
        json!({"hslHue": [1e39, 0, 0, 0, 0, 0, 0, 0]}),
    ] {
        assert!(s.execute("layer.newAdjustmentLayer.rawDevelop", params.clone()).is_err(), "{params}");
    }
    assert_eq!(s.active().unwrap().doc.layers.len(), layers, "a refused call adds no layer");

    s.execute("layer.newAdjustmentLayer.rawDevelop", json!({"exposure": 0.2})).unwrap();
    let kept = settings(&s);
    for params in [json!({"temperature": 1e39}), json!({"grainSize": -25}), json!({"gradeShadows": {"hue": 1e39}})] {
        assert!(s.execute("layer.setAdjustment", params.clone()).is_err(), "{params}");
    }
    assert_eq!(settings(&s), kept, "a refused edit changes nothing");
}

/// A grain size outside its range, as a hand-edited file can hold, doesn't stop the layer's other controls.
#[test]
fn a_stored_grain_size_out_of_range_still_develops() {
    let mut s = busy();
    let before = composite(&s);
    s.execute("layer.newAdjustmentLayer.rawDevelop", json!({"exposure": 1.0, "grainAmount": 30})).unwrap();
    s.edit("hand edit", |doc, active| {
        let LayerContent::Adjustment(Adjustment::RawDevelop { settings }) = &mut doc.layer_mut(active.unwrap()).unwrap().content else {
            panic!("not a RAW Develop layer")
        };
        settings.grain_size = -25.0;
        Ok(())
    })
    .unwrap();
    assert!(max_diff(&composite(&s), &before) > 0.05, "exposure +1 is still applied");
}

/// The layer needs the modes the RAW Develop Filter needs.
#[test]
fn a_raw_develop_layer_is_refused_where_the_filter_is() {
    let mut s = busy();
    assert!(s.is_enabled("layer.newAdjustmentLayer.rawDevelop"));
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("image.mode.cmyk", json!({})).unwrap();
    assert!(!s.is_enabled("filter.cameraRaw"));
    assert!(s.execute("layer.newAdjustmentLayer.rawDevelop", json!({"exposure": 1.0})).is_err());
}

/// A grade wheel or calibration value outside its documented range is refused, on creation and on an edit, while a
/// partial wheel edit inside the range still merges over the stored wheel.
#[test]
fn nested_settings_out_of_range_are_refused() {
    let mut s = busy();
    let layers = s.active().unwrap().doc.layers.len();
    for params in [json!({"gradeShadows": {"sat": 150}}), json!({"gradeGlobal": {"lum": -101}}), json!({"calibrationSat": [0, 120, 0]})] {
        assert!(s.execute("layer.newAdjustmentLayer.rawDevelop", params.clone()).is_err(), "{params}");
    }
    assert_eq!(s.active().unwrap().doc.layers.len(), layers, "a refused call adds no layer");

    s.execute("layer.newAdjustmentLayer.rawDevelop", json!({"gradeShadows": {"hue": 40, "sat": 20}})).unwrap();
    let kept = settings(&s);
    for params in [json!({"gradeShadows": {"sat": 150}}), json!({"gradeHighlights": {"lum": 200}}), json!({"calibrationHue": [-101, 0, 0]})] {
        assert!(s.execute("layer.setAdjustment", params.clone()).is_err(), "{params}");
    }
    assert_eq!(settings(&s), kept, "a refused edit changes nothing");

    s.execute("layer.setAdjustment", json!({"gradeShadows": {"sat": 60}})).unwrap();
    let edited = settings(&s);
    assert_ne!(edited, kept, "an edit in range is taken");
    assert_eq!(edited.grade_shadows.hue, kept.grade_shadows.hue, "a partial wheel edit keeps the other parts");
}

/// A RAW Develop layer kept through a conversion to a mode the filter refuses can't be edited or reset there.
#[test]
fn a_raw_develop_layer_is_not_edited_in_a_mode_the_filter_refuses() {
    let mut s = busy();
    s.execute("layer.newAdjustmentLayer.rawDevelop", json!({"exposure": 0.5})).unwrap();
    s.execute("layer.setAdjustment", json!({"exposure": 0.7})).unwrap();
    s.execute("image.mode.cmyk", json!({})).unwrap();
    // The conversion keeps the layer (`settings` reads it from the active layer).
    let kept = settings(&s);
    assert!(s.execute("layer.setAdjustment", json!({"exposure": 1.0})).is_err(), "an edit in CMYK is refused");
    assert!(s.execute("layer.setAdjustment", json!({})).is_err(), "a reset in CMYK is refused");
    assert_eq!(settings(&s), kept);
}
