//! #26965: a hex colour given to Color Range in a 32-bit document is the colour it names, although
//! the document holds linear light. The fixture is the issue's: a 256 px gray ramp, column x = gray x.

use super::*;

const W: i32 = 256;

/// The gray ramp, painted at `depth` with the values the document stores.
fn ramp(depth: u32) -> Session {
    ramp_in(depth, "working")
}

/// [`ramp`] in a document created with `profile`.
fn ramp_in(depth: u32, profile: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": 2, "depth": depth, "profile": profile})).unwrap();
    s.edit("paint", |doc, _| {
        let bg = doc.layers[0].surface_mut().unwrap();
        for x in 0..W {
            let v = x as f32 / 255.0;
            bg.fill_rect(Rect::new(x, 0, x + 1, 2), &[v, v, v, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The 8-bit ramp after Image > Mode > 32 Bits/Channel.
fn ramp_converted_to_32_bits() -> Session {
    let mut s = ramp(8);
    s.execute("image.mode.bits32", json!({})).unwrap();
    s
}

/// The selection along the ramp, 0..255.
fn mask(s: &mut Session, params: Value) -> Vec<i32> {
    // An earlier selection would limit this one.
    s.edit("deselect", |doc, _| {
        doc.selection = None;
        Ok(())
    })
    .unwrap();
    s.execute("select.colorRange", params).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref();
    (0..W).map(|x| selection.map_or(0, |m| (m.sample_channel(x, 1, 0) * 255.0).round() as i32)).collect()
}

/// The darkest and the lightest selected gray.
fn ends(mask: &[i32]) -> (i32, i32) {
    let at = |x: Option<usize>| x.map_or(-1, |x| x as i32);
    (at(mask.iter().position(|v| *v > 0)), at(mask.iter().rposition(|v| *v > 0)))
}

/// Gray 128 at fuzziness 40 selects the grays it selects when it is sampled in the 8-bit ramp.
fn assert_as_in_8_bits(mask: &[i32], what: &str) {
    let (want, got) = (ends(&self::mask(&mut ramp(8), json!({"points": [[128, 0]], "fuzziness": 40}))), ends(mask));
    assert!((got.0 - want.0).abs() <= 2 && (got.1 - want.1).abs() <= 2, "{what}: grays {got:?} for {want:?}");
}

#[test]
fn a_hex_colour_in_a_32_bit_document_selects_the_grays_around_it() {
    let mut s = ramp_converted_to_32_bits();
    let named = mask(&mut s, json!({"color": "#808080", "fuzziness": 40}));
    assert_as_in_8_bits(&named, "color");
    // The same selection as clicking gray 128 itself, not only the same ends.
    let clicked = mask(&mut s, json!({"points": [[128, 0]], "fuzziness": 40}));
    assert!(named.iter().zip(&clicked).all(|(n, c)| (n - c).abs() <= 1), "named {named:?}, clicked {clicked:?}");
}

#[test]
fn a_hex_entry_in_colors_matches_as_the_same_color_does_in_32_bits() {
    let mut s = ramp_converted_to_32_bits();
    let listed = mask(&mut s, json!({"colors": ["#808080"], "fuzziness": 40}));
    assert_as_in_8_bits(&listed, "colors");
    assert_eq!(listed, mask(&mut s, json!({"color": "#808080", "fuzziness": 40})));
}

#[test]
fn a_hex_colour_keeps_its_match_in_8_and_16_bits() {
    let mut s = ramp(8);
    assert_as_in_8_bits(&mask(&mut s, json!({"color": "#808080", "fuzziness": 40})), "8 bits");
    s.execute("image.mode.bits16", json!({})).unwrap();
    assert_as_in_8_bits(&mask(&mut s, json!({"color": "#808080", "fuzziness": 40})), "16 bits");
}

#[test]
fn a_new_32_bit_document_with_or_without_a_profile_takes_the_hex_value_as_stored() {
    for profile in ["none", "working"] {
        let mut s = ramp_in(32, profile);
        assert_eq!(s.active().unwrap().doc.icc_profile.is_none(), profile == "none");
        assert_as_in_8_bits(&mask(&mut s, json!({"color": "#808080", "fuzziness": 40})), profile);
    }
}

#[test]
fn arrays_samples_and_the_foreground_stay_linear_in_32_bits() {
    let mut s = ramp_converted_to_32_bits();
    // Gray 128 as the document stores it.
    let linear = photocraft_color::convert::srgb_to_linear(128.0 / 255.0);
    assert_as_in_8_bits(&mask(&mut s, json!({"color": [linear, linear, linear], "fuzziness": 40})), "array in color");
    assert_as_in_8_bits(&mask(&mut s, json!({"colors": [[linear, linear, linear]], "fuzziness": 40})), "array in colors");
    assert_as_in_8_bits(&mask(&mut s, json!({"points": [[128, 0]], "fuzziness": 40})), "point");
    s.tools.foreground = [linear, linear, linear, 1.0];
    assert_as_in_8_bits(&mask(&mut s, json!({"fuzziness": 40})), "foreground");
}
