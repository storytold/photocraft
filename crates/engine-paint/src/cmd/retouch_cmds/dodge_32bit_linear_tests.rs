//! Dodge in a 32-bit document tones the linear values it holds, with the reference's curve
//! for each range (#12687, #33513); 8- and 16-bit RGB documents take the Protect Tones curve (#12680).

use crate::Session;
use photocraft_color::convert::linear_to_srgb;
use serde_json::{Value, json};

/// The reference's test colours (8-bit RGB): grey 32, 128 and 224, red, skin and pastel.
const PATCHES: [[u8; 3]; 6] = [[32, 32, 32], [128, 128, 128], [224, 224, 224], [200, 40, 40], [220, 170, 140], [180, 200, 230]];
const SIDE: i32 = 60;

/// An 8-bit RGB document of `PATCHES` side by side, converted to `depth` bits.
fn patches(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": SIDE * PATCHES.len() as i32, "height": SIDE, "depth": 8, "mode": "rgb"})).unwrap();
    s.edit("patches", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let mut data = Vec::new();
        for _ in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                let c = PATCHES[(x / SIDE) as usize].map(|v| f32::from(v) / 255.0);
                data.extend(photocraft_raster::from_rgba(&fmt, [c[0], c[1], c[2], 1.0]));
            }
        }
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    if depth != 8 {
        s.execute(&format!("image.mode.bits{depth}"), json!({})).unwrap();
    }
    s
}

fn rgb(s: &Session, x: i32, y: i32) -> [f32; 3] {
    let d = s.active().unwrap();
    let p = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    [p[0], p[1], p[2]]
}

/// One default Dodge click (Midtones, Protect Tones, 50 %) with a hard 40 px tip on each patch's
/// centre; the stored values there.
fn dodge_each(s: &mut Session, extra: Value) -> Vec<[f32; 3]> {
    (0..PATCHES.len() as i32)
        .map(|i| {
            let (x, y) = (i * SIDE + SIDE / 2, SIDE / 2);
            let mut p = json!({"points": [[x, y]], "size": 40, "hardness": 100});
            if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
                p.extend(e.clone());
            }
            s.execute("paint.dodge", p).unwrap();
            rgb(s, x, y)
        })
        .collect()
}

/// A 32-bit document's linear values as 8-bit RGB, as the reference reads them.
fn as_8bit(c: [f32; 3]) -> [i32; 3] {
    c.map(|v| (linear_to_srgb(v).clamp(0.0, 1.0) * 255.0).round() as i32)
}

#[test]
fn dodge_tones_linear_values_in_32_bit() {
    // Measured in the reference: one default click in a 32-bit RGB document, read as 8-bit.
    let expected = [[32, 32, 32], [134, 134, 134], [230, 230, 230], [210, 40, 40], [227, 177, 147], [191, 209, 235]];
    let mut s = patches(32);
    let got: Vec<_> = dodge_each(&mut s, json!({})).into_iter().map(as_8bit).collect();
    for ((g, e), p) in got.iter().zip(expected).zip(PATCHES) {
        assert!(g.iter().zip(e).all(|(g, e)| (g - e).abs() <= 2), "32-bit Dodge of {p:?}: got {g:?}, expected {e:?} (+-2); all: {got:?}");
    }
}

#[test]
fn dodge_in_8_and_16_bit_matches_the_reference() {
    // Measured in the reference: one default click in an 8-bit (#12680) and a 16-bit RGB document.
    let expected = [
        (8, [[34, 34, 34], [145, 145, 145], [230, 230, 230], [210, 43, 43], [226, 183, 158], [194, 210, 235]]),
        (16, [[34, 34, 34], [146, 146, 146], [230, 230, 230], [210, 42, 42], [226, 183, 157], [194, 210, 234]]),
    ];
    for (depth, expected) in expected {
        let got: Vec<_> = dodge_each(&mut patches(depth), json!({})).into_iter().map(|c| c.map(|v| (v * 255.0).round() as i32)).collect();
        for ((g, e), p) in got.iter().zip(expected).zip(PATCHES) {
            assert!(g.iter().zip(e).all(|(g, e)| (g - e).abs() <= 2), "{depth}-bit Dodge of {p:?}: got {g:?}, expected {e:?} (+-2)");
        }
    }
}

/// Fill the first patch with light above white (4.0, 1.5, 0.2, linear).
fn above_white(s: &mut Session) {
    s.edit("bright", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let r = photocraft_geom::Rect::new(0, 0, SIDE, SIDE);
        let px = photocraft_raster::from_rgba(&surf.format(), [4.0, 1.5, 0.2, 1.0]);
        surf.write_region(r, &px.repeat((SIDE * SIDE) as usize));
        Ok(())
    })
    .unwrap();
}

#[test]
fn dodge_keeps_light_above_white_in_32_bit() {
    let mut s = patches(32);
    above_white(&mut s);
    let c = dodge_each(&mut s, json!({}))[0];
    assert_eq!([c[0], c[1]], [4.0, 1.5], "light above white must stay as it was: {c:?}");
    assert!(c[2] > 0.2, "the in-range channel is still dodged: {c:?}");
}

#[test]
fn dodge_takes_the_linear_curve_of_each_range_and_exposure_in_32_bit() {
    // Measured in the reference (#33513), read as 8-bit: one click on greys 0, 32, .. 224, 255, and
    // on red 200,40,40 at 100 %. Protect Tones makes no difference there.
    const BAND: i32 = 8;
    let greys: Vec<f32> = [0u8, 32, 64, 96, 128, 160, 192, 224, 255].iter().map(|&g| f32::from(g) / 255.0).collect();
    let mut colours: Vec<[f32; 3]> = greys.iter().map(|&g| [g; 3]).collect();
    colours.push([200.0, 40.0, 40.0].map(|v: f32| v / 255.0));
    let cases = [
        ("shadows", 50, [0, 37, 71, 105, 137, 167, 195, 224, 255], None),
        ("shadows", 100, [0, 40, 78, 113, 146, 173, 198, 224, 255], Some([204, 50, 50])),
        ("midtones", 50, [0, 32, 65, 99, 134, 170, 203, 230, 255], None),
        ("midtones", 100, [0, 32, 65, 101, 139, 179, 213, 237, 255], Some([220, 40, 40])),
        ("highlights", 50, [0, 32, 64, 96, 129, 166, 208, 247, 255], None),
        ("highlights", 100, [0, 32, 64, 96, 130, 172, 224, 255, 255], Some([235, 40, 40])),
    ];
    for (range, exposure, expected, red) in cases {
        for protect in [true, false] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": BAND * colours.len() as i32, "height": BAND, "depth": 32, "mode": "rgb"})).unwrap();
            s.edit("bands", |doc, active| {
                let b = doc.bounds();
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                let fmt = surf.format();
                let row = colours.iter().flat_map(|c| {
                    let [r, g, b] = c.map(photocraft_color::convert::srgb_to_linear);
                    photocraft_raster::from_rgba(&fmt, [r, g, b, 1.0]).repeat(BAND as usize)
                });
                let data: Vec<f32> = row.collect::<Vec<_>>().repeat(BAND as usize);
                surf.write_region(b, &data);
                Ok(())
            })
            .unwrap();
            let expected = expected.map(|g| Some([g; 3])).into_iter().chain([red]);
            for (i, e) in (0i32..).zip(expected) {
                let Some(e) = e else { continue };
                let (x, y) = (i * BAND + BAND / 2, BAND / 2);
                let p = json!({"points": [[x, y]], "size": 6, "hardness": 100, "range": range, "exposure": exposure, "protectTones": protect});
                s.execute("paint.dodge", p).unwrap();
                let g = as_8bit(rgb(&s, x, y));
                assert!(
                    g.iter().zip(e).all(|(g, e)| (g - e).abs() <= 3),
                    "{range} {exposure} %, Protect Tones {protect}, colour {i}: got {g:?}, expected {e:?} (+-3)"
                );
            }
        }
    }
}

#[test]
fn dodge_keeps_light_above_white_with_every_setting_in_32_bit() {
    for extra in [json!({"exposure": 100}), json!({"range": "shadows"}), json!({"range": "highlights"}), json!({"protectTones": false})] {
        let mut s = patches(32);
        above_white(&mut s);
        let c = dodge_each(&mut s, extra.clone())[0];
        assert_eq!([c[0], c[1]], [4.0, 1.5], "Dodge with {extra} moved light above white: {c:?}");
    }
    let mut s = crate::session();
    s.execute("file.new", json!({"width": SIDE, "height": SIDE, "depth": 32, "mode": "gray"})).unwrap();
    s.edit("bright", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surf.format(), [2.0, 2.0, 2.0, 1.0]);
        surf.write_region(photocraft_geom::Rect::new(0, 0, SIDE, SIDE), &px.repeat((SIDE * SIDE) as usize));
        Ok(())
    })
    .unwrap();
    let before = rgb(&s, SIDE / 2, SIDE / 2)[0];
    assert!(before > 1.0, "{before}");
    s.execute("paint.dodge", json!({"points": [[SIDE / 2, SIDE / 2]], "size": 40, "hardness": 100})).unwrap();
    let after = rgb(&s, SIDE / 2, SIDE / 2)[0];
    assert!(after >= before, "32-bit Grayscale Dodge clipped {before} to {after}");
}

#[test]
fn dodge_keeps_light_above_white_when_luma_is_not_positive_in_32_bit() {
    // A channel above white next to a negative one: both are outside the curve and stay as they are.
    for exposure in [25, 100] {
        for o in [[1.2f32, -0.7, 0.2], [1.01, -0.52, 0.02]] {
            let mut s = patches(32);
            s.edit("bright", |doc, active| {
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                let px = photocraft_raster::from_rgba(&surf.format(), [o[0], o[1], o[2], 1.0]);
                surf.write_region(photocraft_geom::Rect::new(0, 0, SIDE, SIDE), &px.repeat((SIDE * SIDE) as usize));
                Ok(())
            })
            .unwrap();
            assert_eq!(rgb(&s, SIDE / 2, SIDE / 2), o);
            let c = dodge_each(&mut s, json!({"exposure": exposure}))[0];
            assert_eq!([c[0], c[1]], [o[0], o[1]], "{exposure} % Dodge of {o:?} moved a value outside 0..1: {c:?}");
            assert!(c[2] > o[2], "{exposure} % Dodge of {o:?} did not lighten the channel in range: {c:?}");
        }
    }
}

#[test]
fn dodge_keeps_tones_in_order_in_32_bit() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 256, "height": 8, "depth": 32, "mode": "rgb"})).unwrap();
    s.edit("ramp", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data: Vec<f32> = (0..8).flat_map(|_| (0..256).flat_map(|x| photocraft_raster::from_rgba(&fmt, [x as f32 / 255.0; 4]))).collect();
        surf.write_region(photocraft_geom::Rect::new(0, 0, 256, 8), &data);
        Ok(())
    })
    .unwrap();
    s.execute("paint.dodge", json!({"points": [[-20, 4], [276, 4]], "size": 40, "hardness": 100})).unwrap();
    let row: Vec<f32> = (0..256).map(|x| rgb(&s, x, 4)[0]).collect();
    assert!(row.windows(2).all(|w| w[1] >= w[0]), "{row:?}");
    assert!(row.iter().all(|v| (0.0..=1.0).contains(v)) && row[0] == 0.0 && row[255] == 1.0, "{row:?}");
}
