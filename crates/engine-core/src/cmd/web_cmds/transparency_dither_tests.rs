//! Save for Web's transparency dither (#26484): GIF and PNG-8 with transparency turn a half-transparent area into a
//! mix of transparent and opaque pixels with Diffusion, Pattern or Noise; No Transparency Dither cuts at half opacity
//! as before. The setting round-trips through the command parameters.

use super::*;
use photocraft_doc::Layer;

const COMMAND: &str = "file.export.saveForWebLegacy";

fn tmp(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("photocraft-web-transparency-dither-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().into_owned()
}

/// A 32×16 transparent document: a red square at half opacity on the left (x 0..16), a 40 % red one on the right.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 16, "name": "dither.psd", "background": "transparent"})).unwrap();
    s.edit("paint", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster("Half", fmt);
        let surf = l.surface_mut().unwrap();
        surf.fill_rect(Rect::new(0, 0, 16, 16), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 0.5]));
        surf.fill_rect(Rect::new(16, 0, 32, 16), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 0.4]));
        *active = Some(doc.insert_above(None, l));
        Ok(())
    })
    .unwrap();
    s
}

/// Exports with `params` to `path` and gives the file's bytes and the alpha of each pixel of the left square and of the
/// right one.
fn export(s: &mut Session, path: &str, params: Value) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut p = json!({"colors": 16, "dither": "none", "path": path});
    p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    s.execute(COMMAND, p).unwrap();
    let bytes = std::fs::read(path).unwrap();
    let img = photocraft_codecs::decode(&bytes).unwrap().convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8);
    let alpha = |x0: usize| (0..16).flat_map(|y| (x0..x0 + 16).map(move |x| (x, y))).map(|(x, y)| img.data()[(y * 32 + x) * 4 + 3]).collect();
    (bytes, alpha(0), alpha(16))
}

#[test]
fn each_transparency_dither_mixes_a_half_transparent_area_into_clear_and_opaque_pixels() {
    let dir = tmp("mix");
    let mut s = session();
    for format in ["gif", "png8"] {
        for method in ["diffusion", "pattern", "noise"] {
            let path = format!("{dir}/{method}.{}", if format == "gif" { "gif" } else { "png" });
            let (_, half, _) = export(&mut s, &path, json!({"format": format, "transparencyDither": method}));
            assert!(half.iter().all(|a| *a == 0 || *a == 255), "{format} {method}: every pixel transparent or opaque");
            assert!(half.contains(&0) && half.contains(&255), "{format} {method}: the half-opaque square mixes both: {half:?}");
        }
    }
}

#[test]
fn no_transparency_dither_cuts_at_half_opacity_as_before() {
    let dir = tmp("none");
    let mut s = session();
    let (plain, half, faint) = export(&mut s, &format!("{dir}/plain.gif"), json!({"format": "gif"}));
    assert!(half.iter().all(|a| *a == 255), "the half-opaque square is opaque");
    assert!(faint.iter().all(|a| *a == 0), "the 40 % square is transparent");
    let (none, ..) = export(&mut s, &format!("{dir}/none.gif"), json!({"format": "gif", "transparencyDither": "none", "transparencyDitherAmount": 40}));
    assert_eq!(none, plain, "No Transparency Dither is the default and ignores the amount");
    // Diffusion at no strength carries no error: it cuts at half opacity too.
    let (weak, ..) = export(&mut s, &format!("{dir}/weak.gif"), json!({"format": "gif", "transparencyDither": "diffusion", "transparencyDitherAmount": 0}));
    assert_eq!(weak, plain, "Diffusion at amount 0 writes the undithered file");
    // With transparency off nothing is cut, whatever the dither.
    let (_, half, faint) = export(&mut s, &format!("{dir}/off.gif"), json!({"format": "gif", "transparency": false, "transparencyDither": "pattern"}));
    assert!(half.iter().chain(&faint).all(|a| *a == 255), "transparency off: every pixel opaque");
}

#[test]
fn the_transparency_dither_setting_round_trips_and_clamps_its_amount() {
    let st = WebSettings::from_params(&json!({"transparencyDither": "pattern", "transparencyDitherAmount": 150}), "x").unwrap();
    assert_eq!(st.transparency_dither, Dither::Pattern);
    assert_eq!(st.transparency_dither_amount, 1.0, "an amount over 100 is 100");
    let low = WebSettings::from_params(&json!({"transparencyDither": "diffusion", "transparencyDitherAmount": -5}), "x").unwrap();
    assert_eq!(low.transparency_dither_amount, 0.0, "an amount under 0 is 0");
    for st in [st, low, WebSettings::from_params(&json!({"transparencyDither": "noise", "transparencyDitherAmount": 37}), "x").unwrap()] {
        let p = st.to_params();
        assert!(p["transparencyDither"].is_string() && p["transparencyDitherAmount"].is_number(), "{p}");
        assert_eq!(WebSettings::from_params(&p, "x").unwrap(), st, "{p} reads back the same settings");
    }
    assert_eq!(WebSettings::default().transparency_dither, Dither::None, "no transparency dither unless asked for");
    for preset in PRESETS {
        assert_eq!(preset_settings(preset).unwrap().transparency_dither, Dither::None, "{preset} uses No Transparency Dither");
    }
    assert!(WebSettings::from_params(&json!({"transparencyDither": "sparkle"}), "x").is_err(), "an unknown method is refused");
    // A value of the wrong type is refused too, instead of exporting with the default; null is "not given".
    for wrong in [json!({"transparencyDither": true}), json!({"transparencyDither": 2}), json!({"transparencyDitherAmount": "50"})] {
        assert!(WebSettings::from_params(&wrong, "x").is_err(), "{wrong} is refused");
    }
    let unset = WebSettings::from_params(&json!({"transparencyDither": null, "transparencyDitherAmount": null}), "x").unwrap();
    assert_eq!((unset.transparency_dither, unset.transparency_dither_amount), (Dither::None, 1.0), "null keeps the defaults");
}
