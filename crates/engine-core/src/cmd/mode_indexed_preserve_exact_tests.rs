//! Indexed Color Preserve Exact Colors (#29045):
//! - Diffusion leaves opaque pixels whose colour is in the table unchanged when `preserveExactColors`
//!   is true (at any Amount) while every other pixel comes out as with it off, and matches today
//!   when false or omitted.
//! - Pattern and Noise on 8-bit documents always leave those pixels unchanged, whatever
//!   `preserveExactColors` says, while dithering all other pixels as before; 16-bit documents keep
//!   today's dithering of every pixel.
//! - Opaque pixels never take the transparent entry added for clear pixels (the exclusion of a
//!   transparent index inside a table is covered in `photocraft-algo`'s quantize tests).

use crate::Session;
use photocraft_geom::Rect;
use serde_json::json;

/// Paints `pixels` (row-major `[r, g, b, a]` in 0..=255) onto a new `w × h` 8-bit document.
fn doc_from_rgba8(w: u32, h: u32, pixels: &[[u8; 4]]) -> Session {
    assert_eq!(pixels.len(), (w * h) as usize);
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for y in 0..h {
            for x in 0..w {
                let p = pixels[(y * w + x) as usize].map(|v| f32::from(v) / 255.0);
                let encoded = photocraft_raster::from_rgba(&fmt, p);
                surf.write_region(Rect::new(x as i32, y as i32, x as i32 + 1, y as i32 + 1), &encoded);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

/// Reads back the document's single layer as row-major 8-bit RGBA.
fn read_rgba8(s: &Session) -> Vec<[u8; 4]> {
    let doc = &s.active().unwrap().doc;
    let surf = doc.layers[0].surface().unwrap();
    let (w, h) = (doc.size.width, doc.size.height);
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            out.push(surf.rgba(x as i32, y as i32).map(|v| (v * 255.0).round() as u8));
        }
    }
    out
}

/// A 16×8 image whose even columns are off-palette `[25, 51, 51]` (nearest System Mac entry
/// `[0, 51, 51]`, error +25 in R, pushing +10.9 right into the 17-unit ramp) and whose odd columns
/// are exact System Mac ramp entries.
fn diffusion_fixture() -> (u32, u32, Vec<[u8; 4]>) {
    let (w, h) = (16u32, 8u32);
    let exacts: &[[u8; 3]] = &[[17, 0, 0], [34, 0, 0], [17, 17, 17], [0, 17, 0], [0, 0, 17], [51, 102, 153]];
    let mut px = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let rgb = if x % 2 == 0 { [25, 51, 51] } else { exacts[(y as usize) % exacts.len()] };
            px.push([rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    (w, h, px)
}

#[test]
fn indexed_diffusion_preserve_exact_keeps_table_pixels_unchanged_at_any_amount() {
    let (w, h, src) = diffusion_fixture();

    // Omitted equals false.
    let mut omitted = doc_from_rgba8(w, h, &src);
    omitted.execute("image.mode.indexedColor", json!({"palette": "systemMac", "forced": "none", "dither": "diffusion", "amount": 100})).unwrap();
    let mut off = doc_from_rgba8(w, h, &src);
    off.execute(
        "image.mode.indexedColor",
        json!({"palette": "systemMac", "forced": "none", "dither": "diffusion", "amount": 100, "preserveExactColors": false}),
    )
    .unwrap();
    let omitted_px = read_rgba8(&omitted);
    let off_px = read_rgba8(&off);
    assert_eq!(omitted_px, off_px, "omitting preserveExactColors must match false");

    // Sanity check: with preserveExactColors off, diffusion error from the even columns actually
    // perturbs at least one exact-table pixel in the odd columns.
    let perturbed_when_off = (0..h as usize).any(|y| {
        (0..w as usize).filter(|x| x % 2 == 1).any(|x| {
            let i = y * w as usize + x;
            off_px[i] != src[i]
        })
    });
    assert!(perturbed_when_off, "fixture should perturb at least one table pixel when preserveExactColors is off");

    // With preserveExactColors on, every exact-table pixel stays unchanged at any Amount.
    for amount in [0, 25, 75, 100] {
        let mut on = doc_from_rgba8(w, h, &src);
        on.execute(
            "image.mode.indexedColor",
            json!({"palette": "systemMac", "forced": "none", "dither": "diffusion", "amount": amount, "preserveExactColors": true}),
        )
        .unwrap();
        let on_px = read_rgba8(&on);
        for y in 0..h as usize {
            for x in (0..w as usize).filter(|x| x % 2 == 1) {
                let i = y * w as usize + x;
                assert_eq!(on_px[i], src[i], "amount {amount}: exact pixel ({x}, {y}) changed");
            }
        }
        // The error a held pixel would have passed on still reaches its neighbours: every other
        // pixel comes out as it does with the option off.
        let mut off_at = doc_from_rgba8(w, h, &src);
        off_at.execute("image.mode.indexedColor", json!({"palette": "systemMac", "forced": "none", "dither": "diffusion", "amount": amount})).unwrap();
        let off_at_px = read_rgba8(&off_at);
        for y in 0..h as usize {
            for x in (0..w as usize).filter(|x| x % 2 == 0) {
                let i = y * w as usize + x;
                assert_eq!(on_px[i], off_at_px[i], "amount {amount}: neighbour ({x}, {y}) differs from the option off");
            }
        }
    }
}

#[test]
fn indexed_pattern_and_noise_always_preserve_exact_colors_whatever_param_says() {
    // System Mac has closely spaced 17-step ramps (`[17, 0, 0]`, `[34, 0, 0]`, `[17, 17, 17]`, …),
    // so an unguarded Pattern/Noise shift perturbs exact table colours; off-palette colours still
    // dither normally.
    let (w, h) = (32u32, 16u32);
    let exacts: &[[u8; 3]] = &[[17, 0, 0], [34, 0, 0], [17, 17, 17], [51, 102, 153], [204, 204, 204]];
    let non_table = [91u8, 137, 179];
    let mut src = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let rgb = if x < w / 2 { exacts[(y as usize) % exacts.len()] } else { non_table };
            src.push([rgb[0], rgb[1], rgb[2], 255]);
        }
    }

    for dither in ["pattern", "noise"] {
        let mut results = Vec::new();
        for flag in [None, Some(false), Some(true)] {
            let mut s = doc_from_rgba8(w, h, &src);
            let mut params = json!({"palette": "systemMac", "forced": "none", "dither": dither, "amount": 100});
            if let Some(v) = flag {
                params["preserveExactColors"] = json!(v);
            }
            s.execute("image.mode.indexedColor", params).unwrap();
            let got = read_rgba8(&s);
            for y in 0..h as usize {
                for x in 0..(w as usize / 2) {
                    let i = y * w as usize + x;
                    assert_eq!(got[i], src[i], "{dither} (flag={flag:?}): exact pixel ({x}, {y}) changed");
                }
            }
            // Non-table pixels must still dither (more than one distinct output colour on the right half).
            let got_slice = got.as_slice();
            let mut right_colors: Vec<[u8; 4]> =
                (0..h as usize).flat_map(|y| (w as usize / 2..w as usize).map(move |x| got_slice[y * w as usize + x])).collect();
            right_colors.sort_unstable();
            right_colors.dedup();
            assert!(right_colors.len() > 1, "{dither} (flag={flag:?}): non-table pixels must still dither");
            results.push(got);
        }
        assert_eq!(results[0], results[1], "{dither}: omitted must match false");
        assert_eq!(results[1], results[2], "{dither}: false must match true");
    }
}

#[test]
fn indexed_pattern_and_noise_do_not_keep_table_colors_on_16_bit_documents() {
    // Same image as above, widened to 16 bits: the exact pass was only measured on 8-bit images, so
    // Pattern and Noise still dither every pixel there, table colours included.
    let (w, h) = (32u32, 16u32);
    let exacts: &[[u8; 3]] = &[[17, 0, 0], [34, 0, 0], [17, 17, 17], [51, 102, 153], [204, 204, 204]];
    let src: Vec<[u8; 4]> = (0..w * h)
        .map(|i| {
            let c = exacts[((i / w) as usize) % exacts.len()];
            [c[0], c[1], c[2], 255]
        })
        .collect();
    for dither in ["pattern", "noise"] {
        let mut s8 = doc_from_rgba8(w, h, &src);
        s8.execute("image.mode.indexedColor", json!({"palette": "systemMac", "forced": "none", "dither": dither, "amount": 100})).unwrap();
        assert_eq!(read_rgba8(&s8), src, "{dither}: 8-bit table colours stay");

        let mut s16 = doc_from_rgba8(w, h, &src);
        s16.execute("image.mode.bits16", json!({})).unwrap();
        s16.execute("image.mode.indexedColor", json!({"palette": "systemMac", "forced": "none", "dither": dither, "amount": 100, "preserveExactColors": true}))
            .unwrap();
        assert_ne!(read_rgba8(&s16), src, "{dither}: 16-bit table colours are dithered as before");
    }
}

#[test]
fn indexed_transparent_entry_is_not_treated_as_a_table_color() {
    // Matte `#123456` is NOT in the Uniform-8 cube; it only appears in the appended transparent
    // entry, which joins the table after quantising. An opaque `#123456` pixel must still be
    // quantised to the opaque cube, never kept as `#123456` or mapped to the transparent entry.
    let (w, h) = (8u32, 4u32);
    let matte_rgb = [0x12u8, 0x34, 0x56];
    let mut src = vec![[matte_rgb[0], matte_rgb[1], matte_rgb[2], 255]; (w * h) as usize];
    src[0] = [0, 0, 0, 0]; // Clear pixel triggers the transparent entry.

    for dither in ["diffusion", "pattern", "noise"] {
        let mut s = doc_from_rgba8(w, h, &src);
        s.execute(
            "image.mode.indexedColor",
            json!({
                "palette": "uniform",
                "colors": 8,
                "forced": "none",
                "transparency": true,
                "matte": "#123456",
                "dither": dither,
                "amount": 100,
                "preserveExactColors": true
            }),
        )
        .unwrap();
        let table = s.active().unwrap().doc.color_table.clone().unwrap();
        assert!(table.transparent.is_some(), "{dither}: clear pixel should produce a transparent entry");
        let got = read_rgba8(&s);
        assert_eq!(got[0][3], 0, "{dither}: clear pixel must remain transparent");
        for (i, &p) in got.iter().enumerate().skip(1) {
            assert_eq!(p[3], 255, "{dither}: opaque pixel {i} must stay opaque");
            assert_ne!([p[0], p[1], p[2]], matte_rgb, "{dither}: opaque pixel {i} must not match the transparent entry");
        }
    }
}

#[test]
fn indexed_preserve_exact_rejects_non_bool_param() {
    let (w, h, src) = diffusion_fixture();
    let mut s = doc_from_rgba8(w, h, &src);
    let err =
        s.execute("image.mode.indexedColor", json!({"palette": "uniform", "colors": 8, "dither": "diffusion", "preserveExactColors": "yes"})).unwrap_err();
    assert!(matches!(err, crate::EngineError::BadParams { .. }), "expected BadParams, got {err:?}");
}

#[test]
fn indexed_recorded_action_keeps_preserve_exact_colors() {
    let (w, h, src) = diffusion_fixture();
    let mut s = doc_from_rgba8(w, h, &src);
    s.execute("actions.record", json!({"name": "IndexExact", "set": "TestSet"})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "systemMac", "forced": "none", "dither": "diffusion", "amount": 100, "preserveExactColors": true}))
        .unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let recorded_px = read_rgba8(&s);

    // Inspect the recorded step's params.
    let action = s.execute("actions.get", json!({"action": "IndexExact", "set": "TestSet"})).unwrap();
    let step = &action["steps"][0];
    assert_eq!(step[0], json!("image.mode.indexedColor"));
    assert_eq!(step[1]["preserveExactColors"], json!(true));

    // Replaying on a fresh document in the same session yields the exact same preserved pixels.
    s.execute("file.new", json!({"width": w, "height": h, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for y in 0..h {
            for x in 0..w {
                let p = src[(y * w + x) as usize].map(|v| f32::from(v) / 255.0);
                let encoded = photocraft_raster::from_rgba(&fmt, p);
                surf.write_region(Rect::new(x as i32, y as i32, x as i32 + 1, y as i32 + 1), &encoded);
            }
        }
        Ok(())
    })
    .unwrap();
    s.execute("actions.play", json!({"action": "IndexExact", "set": "TestSet"})).unwrap();
    assert_eq!(read_rgba8(&s), recorded_px);
}
