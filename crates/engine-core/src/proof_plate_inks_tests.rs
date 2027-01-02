//! #32401: the plate previews of a CMYK document show the inks it has.

use photocraft_doc::Document;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::color_cmds::ColorExt;

/// Patches of 2 x 2 px, in % C, M, Y, K, with the grays of Working Cyan Plate and Working Black Plate: as measured, except
/// 93 % cyan, which measured 9. How dark an ink shows is #32402; here it is linear in the ink.
const PATCHES: [([u8; 4], u8, u8); 8] = [
    ([0, 95, 91, 0], 255, 255),
    ([65, 0, 100, 0], 90, 255),
    ([93, 75, 0, 0], 18, 255),
    ([49, 39, 39, 20], 130, 204),
    ([57, 0, 16, 0], 110, 255),
    ([4, 62, 94, 0], 244, 255),
    ([0, 0, 0, 50], 255, 128),
    ([0, 0, 0, 100], 255, 0),
];
const WIDTH: i32 = 2 * PATCHES.len() as i32;

fn patches(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": WIDTH, "height": 2, "depth": depth, "mode": "cmyk", "background": "transparent"})).unwrap();
    paint(&mut s, |x| {
        let inks = PATCHES[x as usize / 2].0.map(|ink| f32::from(ink) / 100.0);
        [inks[0], inks[1], inks[2], inks[3], 1.0]
    });
    s
}

fn paint(s: &mut Session, pixel: impl Fn(i32) -> [f32; 5]) {
    s.edit("inks", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        (0..WIDTH).for_each(|x| (0..2).for_each(|y| surface.write_pixel(x, y, &pixel(x))));
        Ok(())
    })
    .unwrap();
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// The preview's RGBA pixels, one per `factor` document pixels, of the first row; `None` where the picture is separated.
fn preview(s: &Session, factor: u32) -> Option<Vec<[u8; 4]>> {
    let proof = super::ink_proof(s.color(), doc(s), doc(s), None)?;
    let image = proof.picture(doc(s), doc(s).bounds(), factor, false);
    Some(image.pixels.as_chunks::<4>().0[..image.width as usize].to_vec())
}

fn set(s: &mut Session, setup: &str) {
    s.execute(&format!("view.proofSetup.{setup}"), json!({})).unwrap();
}

#[test]
fn a_plate_shows_its_own_ink_only() {
    for depth in [8, 16, 32] {
        let mut s = patches(depth);
        for (setup, plate) in [("workingCyanPlate", 0), ("workingMagentaPlate", 1), ("workingYellowPlate", 2), ("workingBlackPlate", 3)] {
            set(&mut s, setup);
            // Zoomed out, a texel per patch.
            let (full, reduced) = (preview(&s, 1).unwrap(), preview(&s, 2).unwrap());
            for (k, (inks, cyan, black)) in PATCHES.into_iter().enumerate() {
                let gray = match plate {
                    0 => cyan,
                    3 => black,
                    _ => ((1.0 - f32::from(inks[plate]) / 100.0) * 255.0).round() as u8,
                };
                for px in [full[2 * k], full[2 * k + 1], reduced[k]] {
                    assert!(px[..3].iter().all(|v| v.abs_diff(gray) <= 1) && px[3] == 255, "{setup}, {depth} bits, {inks:?}: {px:?}, not {gray}");
                }
            }
        }
    }
}

#[test]
fn the_cmy_preview_leaves_the_black_ink_out() {
    let mut s = patches(8);
    set(&mut s, "workingCmyPlate");
    let shown = preview(&s, 1).unwrap();
    // As the same patches without black look.
    paint(&mut s, |x| {
        let inks = PATCHES[x as usize / 2].0.map(|ink| f32::from(ink) / 100.0);
        [inks[0], inks[1], inks[2], 0.0, 1.0]
    });
    let without_black = s.color().canvas_display_for(doc(&s), None).unwrap().to_rgba8(&photocraft_compose::flatten(doc(&s)));
    for (x, (px, want)) in shown.iter().zip(without_black.pixels.as_chunks::<4>().0).enumerate() {
        assert!(px.iter().zip(want).all(|(a, b)| a.abs_diff(*b) <= 2), "{:?}: {px:?}, not {want:?}", PATCHES[x / 2].0);
    }
    assert_eq!(shown[12..], [[255; 4]; 4], "black ink alone is white");
}

#[test]
fn transparent_pixels_stay_transparent_and_weigh_nothing() {
    let mut s = patches(8);
    set(&mut s, "workingBlackPlate");
    paint(&mut s, |x| [0.0, 0.0, 0.0, if x % 2 == 0 { 0.4 } else { 1.0 }, if x % 2 == 0 { 1.0 } else { 0.0 }]);
    let shown = preview(&s, 1).unwrap();
    assert_eq!((shown[0], shown[1][3]), ([153, 153, 153, 255], 0));
    assert_eq!(preview(&s, 2).unwrap()[0], [153, 153, 153, 128]);
}

#[test]
fn a_part_of_the_document_is_the_same_as_in_the_whole() {
    let mut s = patches(8);
    set(&mut s, "workingCyanPlate");
    let proof = super::ink_proof(s.color(), doc(&s), doc(&s), None).unwrap();
    let whole = proof.picture(doc(&s), doc(&s).bounds(), 1, false);
    let part = proof.picture(doc(&s), Rect::new(3, 1, 8, 2), 1, false);
    let from = (WIDTH as usize + 3) * 4;
    assert_eq!((part.width, part.height), (5, 1));
    assert_eq!(part.pixels, whole.pixels[from..from + 20]);
    // Pixel Art Preview takes the first pixel of each cell, also past the last whole one.
    assert_eq!(proof.picture(doc(&s), Rect::new(3, 0, 8, 2), 3, true).pixels[4..8], whole.pixels[6 * 4..7 * 4]);
}

#[test]
fn only_a_cmyk_document_in_the_previews_profile_shows_its_inks() {
    let mut s = patches(8);
    assert!(preview(&s, 1).is_none(), "Proof Colors off");
    set(&mut s, "workingBlackPlate");
    let black = super::ink_proof(s.color(), doc(&s), doc(&s), None).unwrap().key;
    set(&mut s, "workingCyanPlate");
    assert_ne!(super::ink_proof(s.color(), doc(&s), doc(&s), None).unwrap().key, black);
    s.execute("view.proofColors", json!({})).unwrap();
    assert!(preview(&s, 1).is_none(), "turned off again");
    set(&mut s, "colorBlindnessProtanopia");
    assert!(preview(&s, 1).is_none(), "no plate");

    // Another profile than the working CMYK was not measured: the picture is separated.
    set(&mut s, "workingBlackPlate");
    s.execute("edit.assignProfile", json!({"profile": "coated-fogra39"})).unwrap();
    assert!(preview(&s, 1).is_none(), "another profile");
    s.execute("edit.assignProfile", json!({"profile": "working-cmyk"})).unwrap();
    assert!(preview(&s, 1).is_some(), "tagged with the working CMYK");
    s.execute("layer.duplicate", json!({})).unwrap();
    s.execute("layer.setProps", json!({"blend": "luminosity"})).unwrap();
    assert!(preview(&s, 1).is_none(), "a layer that blends in RGB");
    for mode in ["rgb", "grayscale", "lab"] {
        s.execute("file.new", json!({"width": 4, "height": 4, "mode": mode})).unwrap();
        set(&mut s, "workingBlackPlate");
        assert!(preview(&s, 1).is_none(), "{mode}");
        assert!(super::display_lut(s.color(), doc(&s), 9).unwrap().is_some(), "{mode}");
    }
}

/// Exposure and gamma change the picture, not the inks: the plate is separated from the changed picture, as for other modes.
#[test]
fn a_32_bit_preview_that_changes_the_picture_separates_it() {
    let mut s = patches(32);
    set(&mut s, "workingCyanPlate");
    let plain = super::display_lut(s.color(), doc(&s), 9).unwrap().unwrap().to_rgba8();
    for options in
        [json!({"exposure": 1, "gamma": 1}), json!({"exposure": -2, "gamma": 1}), json!({"exposure": 0, "gamma": 2}), json!({"exposure": 1, "gamma": 0.5})]
    {
        s.execute("view.thirtyTwoBitPreviewOptions", options.clone()).unwrap();
        assert!(preview(&s, 1).is_none(), "{options}");
        assert_ne!(super::display_lut(s.color(), doc(&s), 9).unwrap().unwrap().to_rgba8(), plain, "{options} changes the plate");
    }
    // Highlight Compression passes the picture through, and so do the defaults.
    for options in [json!({"method": "highlightCompression"}), json!({"method": "exposureGamma", "exposure": 0, "gamma": 1})] {
        s.execute("view.thirtyTwoBitPreviewOptions", options.clone()).unwrap();
        assert!(preview(&s, 1).is_some(), "{options}");
    }
    // The options stay with a document that leaves 32 bits, without an effect.
    s.execute("view.thirtyTwoBitPreviewOptions", json!({"exposure": 1})).unwrap();
    for mode in ["image.mode.bits16", "image.mode.bits8"] {
        s.execute(mode, json!({})).unwrap();
        assert!(preview(&s, 1).is_some(), "{mode}");
    }
}
