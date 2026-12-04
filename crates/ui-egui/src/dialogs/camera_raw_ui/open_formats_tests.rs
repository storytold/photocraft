//! RAW Defaults › JPEG and TIFF Handling (#17779): which JPEG and TIFF opens show the open-time RAW Develop dialog,
//! and what its Open does to one.

use super::*;

/// A small picture, mid-grey with a gradient, as `format`.
fn picture(format: photocraft_codecs::Format) -> Vec<u8> {
    use photocraft_codecs::{ChannelLayout, EncodeOptions, Image, SampleType};
    let px: Vec<u8> = (0..32u32 * 24).flat_map(|i| [(60 + i % 32 * 2) as u8, 90, (100 + i / 32 * 2) as u8]).collect();
    let img = Image::from_raw(32, 24, ChannelLayout::Rgb, SampleType::U8, px).unwrap();
    photocraft_codecs::encode(&img, format, &EncodeOptions::default()).unwrap()
}

/// A JPEG whose XMP carries develop settings (Exposure +1), as a raw editor embeds them.
fn jpeg_with_settings() -> Vec<u8> {
    let jpeg = picture(photocraft_codecs::Format::Jpeg);
    let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Exposure2012="+1.00"/></rdf:RDF></x:xmpmeta>"#;
    let mut payload = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
    payload.extend_from_slice(xmp.as_bytes());
    let len = u16::try_from(payload.len() + 2).unwrap();
    // SOI, then the APP1 segment, then the rest of the file.
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&payload);
    out.extend_from_slice(&jpeg[2..]);
    out
}

/// Opens `bytes` as `name` and says whether it waits for the open-time dialog.
fn queued(app: &mut PhotocraftApp, name: &str, bytes: &[u8]) -> bool {
    app.raw_shelf.clear();
    app.open_bytes(name, bytes).unwrap();
    !app.raw_shelf.is_empty()
}

fn set(app: &mut PhotocraftApp, jpeg: &str, tiff: &str) {
    app.run("prefs.set", json!({"values": {"rawDefaults.jpegHandling": jpeg, "rawDefaults.tiffHandling": tiff}})).unwrap();
}

#[test]
fn each_handling_choice_decides_which_jpegs_and_tiffs_open_in_the_dialog() {
    let (mut app, _) = raw_app();
    let (plain, with_settings, tiff) = (picture(photocraft_codecs::Format::Jpeg), jpeg_with_settings(), picture(photocraft_codecs::Format::Tiff));
    // The default: only a file with develop settings.
    assert!(!queued(&mut app, "plain.jpg", &plain), "a JPEG without settings opens as it is");
    assert!(queued(&mut app, "edited.jpg", &with_settings), "a JPEG with settings opens in the dialog");
    assert!(!queued(&mut app, "scan.tif", &tiff), "a TIFF without settings opens as it is");

    set(&mut app, "allSupported", "disable");
    assert!(queued(&mut app, "plain.jpg", &plain), "every JPEG opens in the dialog");
    assert!(!queued(&mut app, "scan.tif", &tiff), "TIFF has its own choice");

    set(&mut app, "disable", "allSupported");
    assert!(!queued(&mut app, "edited.jpg", &with_settings), "Disable ignores even a JPEG with settings");
    assert!(queued(&mut app, "scan.tif", &tiff), "every TIFF opens in the dialog");
}

#[test]
fn an_automation_open_never_shows_the_dialog() {
    let (mut app, _) = raw_app();
    set(&mut app, "allSupported", "allSupported");
    app.open_automation_bytes("plain.jpg", &picture(photocraft_codecs::Format::Jpeg)).unwrap();
    assert!(app.raw_shelf.is_empty() && app.raw.is_none());
}

/// Open applies the embedded settings to the pixels as one step, keeps the file's depth (the raw conversions are not
/// for a JPEG) and leaves the document unmodified; nothing is written beside the file.
#[test]
fn open_applies_a_jpegs_settings_to_its_pixels_and_keeps_its_depth() {
    let (mut app, _) = raw_app();
    let ctx = app.ctx().clone();
    let mean = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let px = open::sample_pixels(st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap(), 64);
        px.iter().map(|p| p[0] + p[1] + p[2]).sum::<f32>() / px.len() as f32
    };
    app.open_bytes("plain.jpg", &picture(photocraft_codecs::Format::Jpeg)).unwrap();
    let before = mean(&app);
    app.open_bytes("edited.jpg", &jpeg_with_settings()).unwrap();
    let raw = take_queued(&mut app).unwrap();
    open_raw(&mut app, &ctx, raw).unwrap();
    assert!(shown(&app).exposure > 0.0, "the dialog starts from the embedded settings");
    let r = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert_eq!(r["redeveloped"], json!(false), "{r}");
    assert!(r.get("defaults").is_none(), "no RAW Defaults conversion: {r}");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.depth, photocraft_color::SampleType::U8, "a JPEG stays 8-bit");
    assert_eq!(st.saved_revision, st.revision, "opening leaves it unmodified");
    assert!(mean(&app) > before, "Exposure +1 brightens the picture");
}

#[test]
fn saved_raw_defaults_without_the_handling_choices_load_with_settings() {
    let old: photocraft_engine::prefs::RawDefaults = serde_json::from_value(json!({"openInCameraRaw": true})).unwrap();
    assert_eq!(old.jpeg_handling, photocraft_engine::prefs::RenderedHandling::WithSettings);
    assert_eq!(old.tiff_handling, photocraft_engine::prefs::RenderedHandling::WithSettings);
}
