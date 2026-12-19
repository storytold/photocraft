//! #17368: "Fill with neutral color" on a CMYK 8-bit document fills the new layer with the very
//! neutral the New Layer dialog names for the mode (white, black, or 50 % gray) read as each
//! channel's own value, so the layer leaves the composite as it found it: the composite after
//! equals the composite before, within one 8-bit level, over different background colours. The
//! CMYK composite path ([`photocraft_compose::cmyk`]) blends each channel's brightness
//! (1 − ink), which is what these tests compare with and without the layer; with the mode's
//! neutral in every channel the blend reproduces the backdrop exactly. As a consequence of that
//! fill, each ink's channel histogram shows the mode's neutral level (white 255, black 0,
//! 50 % gray 128 as our 8-bit storage quantises the label's value).
//!
//! RGB, Grayscale and Lab keep their colour-managed fills, and CMYK at 16-bit (not measured in
//! the issue) keeps today's fill: pinned as guards below.

use photocraft_doc::{BlendMode, Document};
use serde_json::json;

use crate::Session;
use crate::new_layer::neutral_color;

/// The modes the New Layer dialog lists a neutral fill for.
fn neutral_modes() -> Vec<BlendMode> {
    BlendMode::LAYER_MODES.into_iter().filter(|m| neutral_color(*m).is_some()).collect()
}

/// A CMYK 8-bit document whose Background is the solid colour `rgb`, converted through the
/// document's profile as `file.new` callers get.
fn cmyk8(rgb: [f32; 3]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "cmyk", "depth": 8})).unwrap();
    s.edit("background", |doc, active| {
        let bounds = doc.bounds();
        let fmt = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().format();
        let px = photocraft_raster::from_rgba(&fmt, [rgb[0], rgb[1], rgb[2], 1.0]);
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(bounds, &px);
        Ok(())
    })
    .unwrap();
    s
}

/// The largest per-pixel, per-channel difference of the two documents as we composite them:
/// the native CMYK ink path when both documents take it (a non-separable blend layer puts one
/// of them on the fallback instead), the display composite otherwise.
fn max_composite_diff(a: &Document, b: &Document) -> f32 {
    let ca = photocraft_compose::cmyk::render_cmyk(a, a.bounds());
    let cb = photocraft_compose::cmyk::render_cmyk(b, b.bounds());
    match (ca, cb) {
        (Some(x), Some(y)) => x.px.iter().zip(&y.px).flat_map(|(p, q)| p.iter().zip(q).map(|(u, v)| (u - v).abs())).fold(0.0, f32::max),
        _ => {
            let ra = photocraft_compose::render(a, a.bounds());
            let rb = photocraft_compose::render(b, b.bounds());
            ra.px.iter().zip(&rb.px).flat_map(|(p, q)| p.iter().zip(q).map(|(u, v)| (u - v).abs())).fold(0.0, f32::max)
        }
    }
}

/// Done when (1): a CMYK 8-bit document, every mode that offers a neutral fill, two different
/// background colours: the composite after OK equals the composite before, within one level.
#[test]
fn the_cmyk_neutral_fill_leaves_the_composite_unchanged() {
    let backgrounds = [[0x40, 0x60, 0x80], [0x80, 0xC0, 0x40]];
    for [r, g, b] in backgrounds {
        let rgb = [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0];
        let base = cmyk8(rgb);
        let before = base.active().unwrap().doc.clone();
        for m in neutral_modes() {
            let mut s = cmyk8(rgb);
            s.execute("layer.new.layer", json!({"mode": m.label(), "fillNeutral": true})).unwrap();
            let st = s.active().unwrap();
            let top = st.doc.layers.last().unwrap();
            assert_eq!(top.blend, m, "{m:?}: the layer carries the mode");
            assert!(top.surface().is_some_and(|surf| surf.tile_count() > 0), "{m:?}: the fill covers the canvas");
            let d = max_composite_diff(&st.doc, &before);
            // One 8-bit level, as the acceptance puts it: storing 50 % gray quantises the neutral.
            assert!(d <= 1.0 / 255.0 + 1e-6, "background #{r:02X}{g:02X}{b:02X}, {m:?}: the composite moved by {d:.4}");
        }
    }
}

/// Done when (2): the filled channels hold the dialog's own neutral on every ink, as the channel
/// histogram counts it (a channel's stored brightness, 1 − ink): white shows 255, black 0,
/// and 50 % gray the 128 our 8-bit storage quantises the label to.
#[test]
fn the_cmyk_neutral_fill_shows_the_neutral_level_on_every_ink() {
    for m in neutral_modes() {
        let mut s = cmyk8([0x40 as f32 / 255.0, 0x60 as f32 / 255.0, 0x80 as f32 / 255.0]);
        s.execute("layer.new.layer", json!({"mode": m.label(), "fillNeutral": true})).unwrap();
        let st = s.active().unwrap();
        let surf = st.doc.layers.last().unwrap().surface().unwrap();
        // The neutral as this product blends: the mode's neutral brightness, quantised to 8 bits.
        let want = (neutral_color(m).unwrap().0[0] * 255.0).round();
        for y in 0..8 {
            for x in 0..8 {
                for c in 0..4 {
                    let level = ((1.0 - surf.sample_channel(x, y, c)).clamp(0.0, 1.0) * 255.0).round();
                    assert_eq!(level, want, "{m:?}: ink channel {c} shows level {level}, not {want}");
                }
                assert_eq!(surf.sample_channel(x, y, 4), 1.0, "{m:?}: the fill covers the canvas at full alpha");
            }
        }
    }
}

/// Done when (3) guard: RGB, Grayscale and Lab documents keep the colour-managed fill they get
/// today (the neutral RGB converted into the document's format).
#[test]
fn other_document_modes_keep_their_colour_managed_fill() {
    for (mode, depth) in [("rgb", 8), ("gray", 8), ("lab", 8)] {
        for m in [BlendMode::Multiply, BlendMode::Screen, BlendMode::Overlay] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 4, "height": 4, "mode": mode, "depth": depth})).unwrap();
            s.execute("layer.new.layer", json!({"mode": m.label(), "fillNeutral": true})).unwrap();
            let st = s.active().unwrap();
            let surf = st.doc.layers.last().unwrap().surface().unwrap();
            let fmt = surf.format();
            let rgb = neutral_color(m).unwrap().0;
            let want = photocraft_raster::from_rgba(&fmt, [rgb[0], rgb[1], rgb[2], 1.0]);
            let want = photocraft_raster::decode_pixel(&fmt, &encoded(&fmt, &want));
            let mut got = vec![0.0; fmt.channels()];
            for y in 0..4 {
                for x in 0..4 {
                    surf.read_pixel(x, y, &mut got);
                    assert_eq!(got, want, "{mode}/{depth} {m:?}: the fill is the converted neutral");
                }
            }
        }
    }
}

/// Not measured in #17368: CMYK at 16-bit. It keeps today's colour-managed fill, pinned against
/// the converted neutral as the document stores it.
#[test]
fn cmyk_at_16_bit_keeps_todays_fill() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "mode": "cmyk", "depth": 16})).unwrap();
    s.execute("layer.new.layer", json!({"mode": "Overlay", "fillNeutral": true})).unwrap();
    let st = s.active().unwrap();
    let surf = st.doc.layers.last().unwrap().surface().unwrap();
    let fmt = surf.format();
    let want = photocraft_raster::from_rgba(&fmt, [0.5, 0.5, 0.5, 1.0]);
    let want = photocraft_raster::decode_pixel(&fmt, &encoded(&fmt, &want));
    let mut got = vec![0.0; fmt.channels()];
    surf.read_pixel(0, 0, &mut got);
    assert_eq!(got, want, "CMYK 16-bit keeps its current fill");
}

/// `px` as the document stores it (sample bytes), through the encoder the surfaces use.
fn encoded(fmt: &photocraft_color::PixelFormat, px: &[f32]) -> Vec<u8> {
    let mut bytes = vec![0u8; fmt.channels() * fmt.sample.bytes()];
    photocraft_raster::encode_pixel(fmt, px, &mut bytes);
    bytes
}
