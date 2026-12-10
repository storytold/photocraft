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

#[test]
fn a_grayscale_16_bit_sheet_gets_the_reference_grey_values() {
    let dir = colour_files("gray-reference");
    let mut s = crate::session();
    // The reference run's working grey, which its sheet carries.
    s.execute("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2"})).unwrap();
    let centres = sheet_centres(&mut s, &dir, "gray", 16);
    for (name, k) in [("red", 49.5), ("green", 14.0), ("blue", 72.0), ("black", 100.0), ("grey", 50.2)] {
        let got = (1.0 - centre_of(&centres, name)[0]) * 100.0;
        assert!((got - k).abs() <= 1.0, "{name}: K {got:.1} %, reference {k} %");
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
