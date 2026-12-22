//! #26487: Save for Web's JPEG Blur. `"blur"` (0 to 2, two decimals) softens the image before it is encoded: Blur 0
//! writes the same file as no Blur, a non-zero Blur a smaller file with other pixels; values outside 0..2 clamp, the
//! JPEG presets carry Blur 0, and the export remembers it with the other settings.

use super::*;

const COMMAND: &str = "file.export.saveForWebLegacy";

fn tmp(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("photocraft-jpeg-blur-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().into_owned()
}

/// A noisy grey document: fine detail a blur visibly removes and the encoder pays for.
fn noisy() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "background": "#808080"})).unwrap();
    s.execute("filter.noise.addNoise", json!({"amount": 60, "seed": 7})).unwrap();
    s
}

/// The JPEG Save for Web writes with Quality 60 and `extra` parameters.
fn jpeg(s: &mut Session, dir: &str, name: &str, extra: Value) -> Vec<u8> {
    let path = format!("{dir}/{name}.jpg");
    let mut p = json!({"format": "jpeg", "quality": 60, "metadata": "none", "path": path});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    s.execute(COMMAND, p).unwrap();
    std::fs::read(&path).unwrap()
}

fn pixels(bytes: &[u8]) -> Vec<u8> {
    let img = photocraft_codecs::decode(bytes).unwrap();
    img.convert(photocraft_codecs::ChannelLayout::Rgb, photocraft_codecs::SampleType::U8).data().to_vec()
}

#[test]
fn blur_zero_writes_the_same_file_as_no_blur() {
    let dir = tmp("zero");
    let mut s = noisy();
    let plain = jpeg(&mut s, &dir, "plain", json!({}));
    let zero = jpeg(&mut s, &dir, "zero", json!({"blur": 0.0}));
    assert!(plain == zero, "Blur 0 must leave the encode as it is");
}

#[test]
fn a_blur_softens_the_image_into_a_smaller_file() {
    let dir = tmp("one");
    let mut s = noisy();
    let sharp = jpeg(&mut s, &dir, "sharp", json!({"blur": 0.0}));
    let soft = jpeg(&mut s, &dir, "soft", json!({"blur": 1.0}));
    assert!(soft.len() < sharp.len(), "Blur 1 file {} bytes, Blur 0 file {} bytes", soft.len(), sharp.len());
    assert!(pixels(&soft) != pixels(&sharp), "the blurred file shows other pixels");
    // A stronger blur softens more.
    let softer = jpeg(&mut s, &dir, "softer", json!({"blur": 2.0}));
    assert!(softer.len() < soft.len(), "Blur 2 file {} bytes, Blur 1 file {} bytes", softer.len(), soft.len());
}

#[test]
fn blur_outside_its_range_clamps() {
    let dir = tmp("clamp");
    let mut s = noisy();
    assert!(jpeg(&mut s, &dir, "five", json!({"blur": 5})) == jpeg(&mut s, &dir, "two", json!({"blur": 2})), "Blur 5 writes as Blur 2");
    assert!(jpeg(&mut s, &dir, "minus", json!({"blur": -1})) == jpeg(&mut s, &dir, "none", json!({"blur": 0})), "Blur -1 writes as Blur 0");
    let read = |blur: Value| WebSettings::from_params(&json!({ "blur": blur }), COMMAND).unwrap().blur;
    assert!(read(json!(5)) <= 2.0 && read(json!(-1)) >= 0.0, "the settings hold Blur inside 0..2");
}

#[test]
fn the_jpeg_presets_carry_blur_zero_and_the_export_remembers_blur() {
    for name in ["JPEG High", "JPEG Medium", "JPEG Low"] {
        let params = preset_settings(name).unwrap().to_params();
        assert_eq!(params["blur"].as_f64(), Some(0.0), "{name}: {params}");
    }
    let dir = tmp("remember");
    let mut s = noisy();
    jpeg(&mut s, &dir, "kept", json!({"blur": 1.25}));
    let remembered = s.prefs().dialogs.get(COMMAND).cloned().unwrap();
    assert_eq!(remembered["blur"].as_f64(), Some(1.25), "{remembered}");
    // The remembered settings write with the same Blur.
    let again = WebSettings::from_params(&remembered, COMMAND).unwrap();
    assert!(again.blur > 1.2 && again.blur < 1.3, "{again:?}");
    assert!(WebSettings::from_params(&again.to_params(), COMMAND).unwrap() == again, "Blur round-trips through the parameters");
}
