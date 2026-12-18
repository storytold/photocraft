//! Edit › Fill at 50 %: an exact 8-bit half rounds down only in a mask or channel target, the
//! case #17486 measured (Black at 50 % over a 255 Quick Mask gives 127). A pixel layer keeps
//! rounding the half up, even a one-channel 8-bit one (a Grayscale layer with no alpha).

use super::*;
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_raster::Surface;
use serde_json::json;

fn grayscale_doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "grayscale", "depth": 8, "background": "white"})).unwrap();
    s
}

fn white_gray8() -> Surface {
    let mut surf = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    surf.fill_rect(Rect::new(0, 0, 8, 8), &[1.0]);
    surf
}

fn level(surf: &Surface) -> u8 {
    (surf.sample_channel(4, 4, 0) * 255.0).round() as u8
}

#[test]
fn black_at_50_percent_over_a_gray8_layer_without_alpha_stays_128() {
    let mut s = grayscale_doc();
    s.edit("seed", |doc, _| {
        // A one-channel 8-bit pixel layer, as a .pcraft file can store one.
        *doc.layers[0].surface_mut().unwrap() = white_gray8();
        Ok(())
    })
    .unwrap();
    s.execute(CMD, json!({"contents": "black", "opacity": 50})).unwrap();
    let st = s.active().unwrap();
    let surf = st.doc.layers[0].surface().unwrap();
    assert_eq!(surf.format().channels(), 1, "the layer is still one channel");
    assert_eq!(level(surf), 128, "a pixel layer rounds 127.5 up, as today");
}

#[test]
fn black_at_50_percent_over_a_white_quick_mask_gives_127() {
    let mut s = grayscale_doc();
    s.edit("seed", |doc, _| {
        doc.quick_mask = Some(photocraft_doc::AlphaChannel::new("Quick Mask", white_gray8()));
        Ok(())
    })
    .unwrap();
    s.execute(CMD, json!({"contents": "black", "opacity": 50, "target": "quickMask"})).unwrap();
    let st = s.active().unwrap();
    let qm = st.doc.quick_mask.as_ref().unwrap();
    assert_eq!(level(&qm.surface), 127, "#17486: the Quick Mask rounds 127.5 down");
}
