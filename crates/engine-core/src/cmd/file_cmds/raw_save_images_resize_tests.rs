//! How Save Images resizes a photo (#28745): fine detail keeps its brightness, whatever colour space and depth the file
//! gets, and flat areas keep their value.

use std::sync::Arc;

use craft::imaging::save_images::{SaveDepth, SaveFit, SaveFormat, SaveImagesOptions, SaveSpace};
use photocraft_color::SampleType;
use photocraft_color::convert::srgb_to_linear;
use photocraft_geom::Rect;
use serde_json::json;

use super::finish;
use crate::Session;

const SIDE: i32 = 64;

fn options(space: SaveSpace, depth: SaveDepth, percent: Option<f64>) -> SaveImagesOptions {
    let mut options = SaveImagesOptions::default();
    // TIFF holds either depth.
    (options.format, options.space, options.depth) = (SaveFormat::Tiff, space, depth);
    (options.resize, options.fit, options.percent) = (percent.is_some(), SaveFit::Percentage, percent.unwrap_or(100.0) as _);
    options
}

/// A developed raw as RAW Develop hands it over, 16-bit in the built-in ProPhoto-compatible profile, with `grey` for
/// each column.
fn developed(grey: impl Fn(i32) -> f32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": SIDE, "height": SIDE, "depth": 16, "background": "white"})).unwrap();
    let state = s.active_mut().unwrap();
    let doc = Arc::make_mut(state.doc_mut());
    doc.icc_profile = Some(Arc::new(craft_cms::Builtin::ProPhotoCompat.profile().to_bytes().to_vec()));
    let surface = doc.layers[0].surface_mut().unwrap();
    for x in 0..SIDE {
        let v = grey(x);
        let mut px = vec![v; surface.format().channels()];
        if surface.format().alpha {
            *px.last_mut().unwrap() = 1.0;
        }
        surface.fill_rect(Rect::new(x, 0, x + 1, SIDE), &px);
    }
    s
}

/// The green value, 0 to 255, of the finished file's middle pixels, all of which must agree within `spread`.
fn middle(s: &Session, spread: f32) -> f32 {
    let doc = &s.active().unwrap().doc;
    let flat = photocraft_compose::flatten(doc);
    let (w, h) = (doc.size.width as usize, doc.size.height as usize);
    let row = &flat.px[h / 2 * w + w / 4..h / 2 * w + 3 * w / 4];
    let (low, high) = row.iter().fold((f32::MAX, f32::MIN), |(low, high), p| (low.min(p[1] * 255.0), high.max(p[1] * 255.0)));
    assert!(high - low <= spread, "an even grey, not {low} to {high}");
    (low + high) / 2.0
}

/// The measured value, for a file whose curve is a plain 2.2 power as in the measurement: lines a pixel wide become an
/// even 142.8 (the stored values would average to 127.5, linear light to 186).
#[test]
fn lines_one_pixel_wide_turn_the_measured_grey_at_half_and_quarter_size() {
    for depth in [SaveDepth::Bits8, SaveDepth::Bits16] {
        for percent in [50.0, 25.0] {
            let mut s = developed(|x| (x % 2) as f32);
            finish(&mut s, &options(SaveSpace::AdobeRgb, depth, Some(percent))).unwrap();
            assert_eq!(s.active().unwrap().doc.depth == SampleType::U8, depth == SaveDepth::Bits8);
            let grey = middle(&s, 1.0);
            assert!((grey - 143.0).abs() <= 2.0, "{percent} % gives {grey}");
        }
    }
}

/// The same light in every colour space: the file's own curve must not take part in the blending.
#[test]
fn the_colour_space_of_the_file_does_not_change_the_resize() {
    let light = |space: SaveSpace, decode: fn(f32) -> f32| {
        let mut s = developed(|x| (x % 2) as f32);
        finish(&mut s, &options(space, SaveDepth::Bits16, Some(50.0))).unwrap();
        decode(middle(&s, 1.0) / 255.0)
    };
    let expected = light(SaveSpace::ProPhoto, |v| v.powf(1.8));
    for (space, decode) in
        [(SaveSpace::AdobeRgb, (|v| v.powf(563.0 / 256.0)) as fn(f32) -> f32), (SaveSpace::Srgb, srgb_to_linear), (SaveSpace::DisplayP3, srgb_to_linear)]
    {
        let got = light(space, decode);
        assert!((got - expected).abs() < 0.004, "{space:?}: {got}, not {expected}");
    }
}

/// The same light has another number in a ProPhoto file, whose curve is a 1.8 power.
#[test]
fn a_prophoto_file_holds_the_same_light() {
    let mut s = developed(|x| (x % 2) as f32);
    finish(&mut s, &options(SaveSpace::ProPhoto, SaveDepth::Bits16, Some(50.0))).unwrap();
    let grey = middle(&s, 1.0);
    assert!((grey - 125.6).abs() <= 1.0, "{grey}");
}

/// Without a resize the photo is converted once and nothing else touches its values.
#[test]
fn a_photo_kept_at_its_size_is_only_converted() {
    let ramp = |x: i32| x as f32 / (SIDE - 1) as f32;
    let options = options(SaveSpace::Srgb, SaveDepth::Bits16, None);
    let mut s = developed(ramp);
    finish(&mut s, &options).unwrap();
    let mut converted = developed(ramp);
    converted.execute("edit.convertToProfile", json!({"profile": super::profile_id(options.space), "intent": super::intent_id(options.intent)})).unwrap();
    converted.execute("image.mode.bits16", json!({})).unwrap();
    let pixels = |s: &Session| photocraft_compose::flatten(&s.active().unwrap().doc).px.clone();
    assert!(pixels(&s) == pixels(&converted), "every pixel is the converted one");
}

/// An embedded preview opens at 8 bits with the sRGB curve; it is resized by the same rule.
#[test]
fn an_8_bit_photo_is_resized_by_the_same_rule() {
    let mut s = developed(|x| (x % 2) as f32);
    let doc = Arc::make_mut(s.active_mut().unwrap().doc_mut());
    doc.icc_profile = Some(Arc::new(craft_cms::Builtin::Srgb.profile().to_bytes().to_vec()));
    s.execute("image.mode.bits8", json!({})).unwrap();
    finish(&mut s, &options(SaveSpace::AdobeRgb, SaveDepth::Bits8, Some(50.0))).unwrap();
    assert_eq!(s.active().unwrap().doc.depth, SampleType::U8);
    let grey = middle(&s, 1.0);
    assert!((grey - 143.0).abs() <= 2.0, "{grey}");
}

#[test]
fn a_flat_area_keeps_its_value() {
    for grey in [0.0, 0.02, 0.18, 0.5, 0.9, 1.0] {
        let saved = |percent| {
            let mut s = developed(|_| grey);
            finish(&mut s, &options(SaveSpace::Srgb, SaveDepth::Bits16, percent)).unwrap();
            middle(&s, 0.1)
        };
        let (full, half) = (saved(None), saved(Some(50.0)));
        assert!((full - half).abs() < 0.1, "{grey}: {full} at full size, {half} at half");
    }
}
