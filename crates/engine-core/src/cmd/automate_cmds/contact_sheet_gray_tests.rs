//! #13703: Contact Sheet II converts the thumbnails into the sheet's mode through
//! `photocraft-cms`, as Image › Mode does, not by per-pixel luma.

use super::tests::tmp;
use super::*;
use crate::color_cmds::ColorExt;

const COLOURS: [(&str, [u8; 3]); 5] = [("red", [255, 0, 0]), ("green", [0, 255, 0]), ("blue", [0, 0, 255]), ("black", [0, 0, 0]), ("grey", [128, 128, 128])];

/// One flat 24×24 PNG per entry of [`COLOURS`] in a fresh folder.
fn colour_files(name: &str) -> String {
    let dir = tmp(name);
    for (stem, [r, g, b]) in COLOURS {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 24, "height": 24, "background": format!("#{r:02x}{g:02x}{b:02x}")})).unwrap();
        crate::file_cmds::save_doc(&s.active().unwrap().doc, &format!("{dir}/{stem}.png"), None).unwrap();
    }
    dir
}

/// Runs Contact Sheet II on `dir` with Flatten All Layers off and returns each thumbnail layer's
/// centre pixel by name.
fn sheet_centres(s: &mut Session, dir: &str, mode: &str, depth: u32) -> Vec<(String, Vec<f32>)> {
    let p = json!({"input": dir, "units": "pixels", "width": 500, "height": 120, "resolution": 72, "columns": 5, "rows": 1, "caption": false, "mode": mode, "depth": depth, "flatten": false});
    s.execute("file.automate.contactSheetII", p).unwrap();
    let d = &s.active().unwrap().doc;
    d.layers
        .iter()
        .filter_map(|l| {
            let surf = l.surface().filter(|_| !d.is_background(l.id))?;
            let b = surf.content_bounds();
            Some((l.name.clone(), surf.pixel((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2)))
        })
        .collect()
}

fn centre_of<'a>(centres: &'a [(String, Vec<f32>)], name: &str) -> &'a [f32] {
    &centres.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no {name} thumbnail in {centres:?}")).1
}

// Independent sRGB decoding and D50 PCS luminance from the public ICC sRGB specification:
// https://registry.color.org/rgb-registry/files/sRGB.pdf (2015, equations defining the ICC PCS).
// The selected Gray Gamma 2.2 destination encodes that luminance with exponent 1/2.2.
fn srgb_gray_gamma22(rgb: [u8; 3]) -> f32 {
    let linear = rgb.map(|v| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    let y = linear[0] * 0.222438466210245 + linear[1] * 0.716942745571917 + linear[2] * 0.060618777416563;
    y.powf(1.0 / 2.2) as f32
}

#[test]
fn a_grayscale_16_bit_sheet_follows_the_public_srgb_d50_gamma_model() {
    let dir = colour_files("gray-gamma-model");
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2"})).unwrap();
    let centres = sheet_centres(&mut s, &dir, "gray", 16);
    // These are public acceptance observations from #13703, separate from the independent model.
    // Report the actual samples; never adjust the model coefficients to fit this table.
    for ((name, rgb), accepted_k) in COLOURS.into_iter().zip([49.5f32, 14.0, 72.0, 100.0, 50.2]) {
        let got = centre_of(&centres, name)[0];
        let expected = srgb_gray_gamma22(rgb);
        let k = (1.0 - got) * 100.0;
        println!("{name}: actual K {k:.4}%, issue K {accepted_k:.4}%, model K {:.4}%", (1.0 - expected) * 100.0);
        assert!((got - expected).abs() <= 0.01, "{name}: sheet {got}, ICC D50 gamma model {expected}");
        assert!((k - accepted_k).abs() <= 1.0, "{name}: actual K {k:.4}%, issue acceptance K {accepted_k:.4}%");
    }
}

/// A 16-bit `mode` sheet holds what `image.mode.bits16` and then `command` make of each file.
fn assert_sheet_matches_image_mode(name: &str, mode: &str, command: &str) {
    let dir = colour_files(name);
    let mut s = crate::session();
    let centres = sheet_centres(&mut s, &dir, mode, 16);
    for (name, _) in COLOURS {
        let path = format!("{dir}/{name}.png");
        let mut t = crate::session();
        t.add_document(import(&file_name(&path), &read_file(&path).unwrap()).unwrap(), None);
        t.execute("image.mode.bits16", json!({})).unwrap();
        t.execute(command, json!({})).unwrap();
        let want = t.active().unwrap().doc.layers[0].surface().unwrap().pixel(12, 12);
        let got = centre_of(&centres, name);
        let n = got.len() - 1;
        assert!(got[..n].iter().zip(&want[..n]).all(|(g, w)| (g - w).abs() <= 0.005), "{mode} {name}: sheet {got:?}, {command} {want:?}");
        assert_eq!(got[n], 1.0, "{mode} {name}: opaque");
    }
}

#[test]
fn a_grayscale_sheet_matches_image_mode_grayscale() {
    assert_sheet_matches_image_mode("mode-gray", "gray", "image.mode.grayscale");
}

#[test]
fn a_cmyk_sheet_matches_image_mode_cmyk() {
    assert_sheet_matches_image_mode("mode-cmyk", "cmyk", "image.mode.cmyk");
}

#[test]
fn a_lab_sheet_matches_image_mode_lab() {
    assert_sheet_matches_image_mode("mode-lab", "lab", "image.mode.lab");
}

#[test]
fn an_rgb_sheet_keeps_the_file_colours() {
    let dir = colour_files("rgb-same");
    let mut s = crate::session();
    let centres = sheet_centres(&mut s, &dir, "rgb", 8);
    for (name, rgb) in COLOURS {
        let [r, g, b] = rgb.map(|v| f32::from(v) / 255.0);
        assert_eq!(centre_of(&centres, name), [r, g, b, 1.0], "{name}");
    }
}

#[test]
fn an_rgb_sheet_keeps_srgb_file_colours_whatever_the_working_rgb() {
    // The untagged sheet is shown in Working RGB, so the sRGB files are converted into it; read back
    // as Working RGB, each thumbnail is the file's colour.
    let dir = colour_files("rgb-working-srgb");
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"workingRgb": "adobe-rgb-compat"})).unwrap();
    let centres = sheet_centres(&mut s, &dir, "rgb", 8);
    let opts = craft_cms::TransformOptions { intent: s.color().settings.intent(), bpc: s.color().settings.bpc, ..Default::default() };
    let back = craft_cms::cached(&s.color().working(photocraft_color::ColorMode::Rgb), craft_cms::Builtin::Srgb.profile(), opts).unwrap();
    for (name, rgb) in COLOURS {
        let got = centre_of(&centres, name);
        let mut out = [0.0f32; 3];
        back.eval(&[got[0], got[1], got[2]], &mut out).unwrap();
        assert!(out.iter().zip(rgb).all(|(g, w)| (g - f32::from(w) / 255.0).abs() <= 0.02), "{name}: sheet {got:?} reads as sRGB {out:?}");
    }
}

#[test]
fn an_untagged_rgb_file_keeps_its_numbers_on_a_sheet_shown_in_the_working_rgb() {
    // The untagged sheet is shown in Working RGB and so is an untagged file, so the file's numbers carry over;
    // converting the file into the built-in sRGB instead would shift them.
    let dir = tmp("rgb-working");
    let path = format!("{dir}/rust.ppm");
    std::fs::write(&path, [b"P6 24 24 255\n".as_slice(), &[200u8, 30, 30].repeat(24 * 24)].concat()).unwrap();
    let file = import(&file_name(&path), &read_file(&path).unwrap()).unwrap();
    assert!(file.icc_profile.is_none(), "the test file must be untagged");
    let want = file.layers[0].surface().unwrap().pixel(12, 12);
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"workingRgb": "adobe-rgb-compat"})).unwrap();
    let centres = sheet_centres(&mut s, &dir, "rgb", 8);
    let got = centre_of(&centres, "rust");
    assert!(got.iter().zip(&want).all(|(g, w)| (g - w).abs() <= 0.5 / 255.0), "sheet {got:?}, file {want:?}");
}

#[test]
fn an_untagged_grey_file_is_taken_in_the_working_grey() {
    // As File › Open assigns Working Gray to an untagged file, a sheet in that profile copies it.
    let dir = tmp("gray-untagged");
    // A binary PGM: grey 102 with no room for a profile.
    let path = format!("{dir}/grey.pgm");
    std::fs::write(&path, [b"P5 24 24 255\n".as_slice(), &[102u8; 24 * 24]].concat()).unwrap();
    let file = import(&file_name(&path), &read_file(&path).unwrap()).unwrap();
    assert!(file.icc_profile.is_none(), "the test file must be untagged");
    let want = file.layers[0].surface().unwrap().pixel(12, 12)[0];
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2"})).unwrap();
    let centres = sheet_centres(&mut s, &dir, "gray", 16);
    let got = centre_of(&centres, "grey")[0];
    assert!((got - want).abs() <= 0.5 / 255.0, "sheet {got}, file {want}");
}

#[test]
fn color_management_off_takes_an_adobe_rgb_file_as_file_open_does() {
    // Off discards an embedded profile other than the working one, so File › Open shows the file's own numbers.
    let dir = tmp("rgb-off");
    let path = format!("{dir}/red.png");
    let mut t = crate::session();
    t.execute("file.new", json!({"width": 24, "height": 24, "background": "#c81e1e"})).unwrap();
    t.execute("edit.assignProfile", json!({"profile": "adobe-rgb-compat"})).unwrap();
    crate::file_cmds::save_doc(&t.active().unwrap().doc, &path, None).unwrap();
    let file = import(&file_name(&path), &read_file(&path).unwrap()).unwrap();
    assert!(file.icc_profile.is_some(), "the test file must carry its Adobe RGB profile");
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"policyRgb": "off"})).unwrap();
    s.open_document(file, None);
    let want = s.active().unwrap().doc.layers[0].surface().unwrap().pixel(12, 12);
    let centres = sheet_centres(&mut s, &dir, "rgb", 8);
    let got = centre_of(&centres, "red");
    assert!(got.iter().zip(&want).all(|(g, w)| (g - w).abs() <= 0.5 / 255.0), "sheet {got:?}, File › Open {want:?}");
}

#[test]
fn an_untagged_camera_jpeg_with_an_exif_srgb_tag_is_srgb_as_file_open_takes_it() {
    // Cameras write no ICC profile and EXIF ColorSpace = sRGB. File › Open reads that as sRGB, whatever the
    // Working RGB; Ignore EXIF Profile Tag reads it as untagged, i.e. in the Working RGB.
    let dir = tmp("rgb-exif-srgb");
    let mut t = crate::session();
    t.execute("file.new", json!({"width": 24, "height": 24, "background": "#c81e1e"})).unwrap();
    let mut doc = (*t.active().unwrap().doc).clone();
    doc.icc_profile = None;
    let mut exif = b"Exif\0\0II\x2a\0\x08\0\0\0".to_vec();
    exif.extend([1, 0, 0x69, 0x87, 4, 0, 1, 0, 0, 0, 26, 0, 0, 0, 0, 0, 0, 0]);
    exif.extend([1, 0, 0x01, 0xA0, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
    doc.metadata.exif = Some(std::sync::Arc::new(exif));
    let mut opts = photocraft_io::ExportOptions::default();
    opts.encode.embed_icc = false;
    let bytes = photocraft_io::export(&doc, "camera.jpg", &opts).unwrap().bytes;
    let path = format!("{dir}/camera.jpg");
    std::fs::write(&path, &bytes).unwrap();
    let file = import(&file_name(&path), &bytes).unwrap();
    assert!(file.icc_profile.is_none(), "the test file must be untagged");
    let want = file.layers[0].surface().unwrap().pixel(12, 12);
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"workingRgb": "adobe-rgb-compat"})).unwrap();
    let opts = craft_cms::TransformOptions { intent: s.color().settings.intent(), bpc: s.color().settings.bpc, ..Default::default() };
    let back = craft_cms::cached(&s.color().working(photocraft_color::ColorMode::Rgb), craft_cms::Builtin::Srgb.profile(), opts).unwrap();
    let centres = sheet_centres(&mut s, &dir, "rgb", 8);
    let got = centre_of(&centres, "camera");
    let mut out = [0.0f32; 3];
    back.eval(&[got[0], got[1], got[2]], &mut out).unwrap();
    assert!(out.iter().zip(&want).all(|(g, w)| (g - w).abs() <= 0.02), "sheet {got:?} reads as sRGB {out:?}, file {want:?}");
    s.execute("prefs.set", json!({"path": "fileHandling.ignoreExifProfileTag", "value": true})).unwrap();
    let centres = sheet_centres(&mut s, &dir, "rgb", 8);
    let got = centre_of(&centres, "camera");
    assert!(got.iter().zip(&want).all(|(g, w)| (g - w).abs() <= 0.02), "ignored: sheet {got:?}, file {want:?}");
}

#[test]
fn a_cmyk_sheet_is_filled_in_the_profile_it_is_read_in_whatever_the_working_cmyk() {
    // The untagged CMYK sheet is read in the built-in CMYK, so the thumbnails are converted into that, not Working CMYK.
    let dir = colour_files("cmyk-working");
    let mut s = crate::session();
    let default = sheet_centres(&mut s, &dir, "cmyk", 16);
    let mut t = crate::session();
    t.execute("edit.colorSettings", json!({"workingCmyk": "coated-fogra39"})).unwrap();
    let other = sheet_centres(&mut t, &dir, "cmyk", 16);
    for (name, _) in COLOURS {
        let (a, b) = (centre_of(&default, name), centre_of(&other, name));
        assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 0.005), "{name}: default {a:?}, other Working CMYK {b:?}");
    }
}
