//! TIFF and PSD frames of Render Video follow its Alpha Channel option as PNG frames do (#29400).

use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::*;

/// A 4 x 2 document whose left half is opaque red and right half transparent.
fn half_red(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "depth": depth, "background": "transparent"})).unwrap();
    s.edit("red", |doc, active| {
        let id = (*active).ok_or(EngineError::NoDocument)?;
        let surf = crate::pixels_mut(doc.layer_mut(id).ok_or(EngineError::NoDocument)?)?;
        let red = photocraft_raster::from_rgba(&surf.format(), [1.0, 0.0, 0.0, 1.0]);
        surf.fill_rect(Rect::new(0, 0, 2, 2), &red);
        Ok(())
    })
    .unwrap();
    s
}

/// The one frame Render Video writes for `params`.
fn render(s: &Session, params: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    render_video_with(
        s,
        params,
        |_, bytes| {
            out.push(bytes.to_vec());
            Ok(())
        },
        |_, _| true,
    )
    .unwrap();
    assert_eq!(out.len(), 1);
    out.remove(0)
}

/// The colour samples per pixel of a frame file, and its pixel at `x, y` in 0..255 with the alpha it opens with.
fn read(name: &str, bytes: &[u8], x: i32, y: i32) -> (usize, [u32; 4]) {
    let samples = match name {
        "f.psd" => usize::from(u16::from_be_bytes([bytes[12], bytes[13]])),
        _ => photocraft_codecs::decode(bytes).unwrap().layout().channels(),
    };
    let doc = photocraft_io::import(name, bytes).unwrap().document;
    let LayerContent::Raster(surf) = &doc.layers[0].content else { panic!("one raster layer") };
    assert_eq!(doc.layers.len(), 1);
    let mut px = [[0.0f32; 4]];
    surf.read_rgba_into(Rect::new(x, y, x + 1, y + 1), &mut px);
    (samples, px[0].map(|v| (v * 255.0).round() as u32))
}

#[test]
fn tiff_and_psd_frames_follow_the_choice_for_every_spelling() {
    let cases = [
        (json!({}), [0, 0, 0, 255]),
        (json!({"alpha": "none"}), [0, 0, 0, 255]),
        (json!({"alpha": "straight"}), [255, 255, 255, 0]),
        (json!({"alpha": "premultipliedBlack"}), [0, 0, 0, 0]),
        (json!({"alpha": "premultipliedWhite"}), [255, 255, 255, 0]),
        (json!({"alpha": "premultipliedColor", "matte": "#00ff00"}), [0, 255, 0, 0]),
    ];
    for depth in [8, 16] {
        let s = half_red(depth);
        for (choice, transparent) in &cases {
            for (name, format) in ["tif", "tiff", "TIF", ".tif"].map(|f| ("f.tif", f)).into_iter().chain(["psd", "PSD", ".psd"].map(|f| ("f.psd", f))) {
                let mut params = choice.clone();
                params["format"] = json!(format);
                let bytes = render(&s, &params);
                let what = format!("{format}, {choice} at {depth} bit");
                let samples = if transparent[3] == 0 { 4 } else { 3 };
                assert_eq!(read(name, &bytes, 3, 1), (samples, *transparent), "transparent pixel, {what}");
                assert_eq!(read(name, &bytes, 0, 0), (samples, [255, 0, 0, 255]), "opaque pixel, {what}");
            }
        }
    }
}

/// Not measured in the reference application, so as before: a document with a saved channel or a Quick Mask ignores the
/// choice. Its TIFF frame lies on white and its PSD frame keeps the transparency.
#[test]
fn a_document_with_its_own_channels_ignores_the_choice() {
    let with_channel = |s: &mut Session| {
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.saveSelection", json!({"name": "Mask"})).unwrap();
    };
    let with_quick_mask = |s: &mut Session| drop(s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap());
    for (what, prepare) in [("saved channel", &with_channel as &dyn Fn(&mut Session)), ("Quick Mask", &with_quick_mask)] {
        let mut s = half_red(8);
        prepare(&mut s);
        for (name, format, transparent) in [("f.tif", "tif", [255, 255, 255, 255]), ("f.psd", "psd", [255, 255, 255, 0])] {
            for alpha in ["none", "straight", "premultipliedBlack"] {
                let bytes = render(&s, &json!({"format": format, "alpha": alpha}));
                assert_eq!(read(name, &bytes, 3, 1).1, transparent, "{what}, {format}, {alpha}");
                let channels = photocraft_io::import(name, &bytes).unwrap().document.channels.len();
                assert_eq!(channels, s.active().unwrap().doc.channels.len(), "{what}, {format}, {alpha}: the saved channels");
            }
        }
    }
}

/// The matte and the black of a CMYK document are separated with its own profile, not with the built-in one.
#[test]
fn a_cmyk_document_paints_transparent_pixels_with_its_own_profile() {
    use photocraft_color::convert::{CmykSpace, rgb_to_cmyk, with_cmyk_space};
    let profile = Some(craft_cms::Builtin::CoatedFogra39.profile().to_bytes());
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "mode": "cmyk", "background": "transparent"})).unwrap();
    std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = profile.clone();
    for (alpha, painted) in [("none", [0.0, 0.0, 0.0]), ("premultipliedColor", [0.0, 1.0, 0.0])] {
        let inks = |space: Option<&std::sync::Arc<CmykSpace>>| with_cmyk_space(space, || rgb_to_cmyk(painted)).map(|ink| (ink * 255.0).round() as i32);
        let wanted = inks(CmykSpace::for_profile(profile.as_ref()).as_ref());
        assert_ne!(wanted, inks(None), "{alpha}: the profiles must differ");
        for (name, format) in [("f.psd", "psd"), ("f.tif", "tif")] {
            let bytes = render(&s, &json!({"format": format, "alpha": alpha, "matte": "#00ff00"}));
            let doc = photocraft_io::import(name, &bytes).unwrap().document;
            let LayerContent::Raster(surf) = &doc.layers[0].content else { panic!("one raster layer") };
            let got: Vec<i32> = surf.pixel(3, 1)[..4].iter().map(|ink| (ink * 255.0).round() as i32).collect();
            assert!(got.iter().zip(wanted).all(|(got, want)| (got - want).abs() <= 1), "{format}, {alpha}: {got:?}, not {wanted:?}");
        }
    }
}
