//! #30999: a GIF with one frame and no transparent colour opens with a locked Background; any other keeps `Layer 0`.

use photocraft_color::ColorMode;

use crate::import;

/// A GIF with a 2 x 2 canvas and `frames` equal frames `width` px wide, with colour 0 as the transparent one if asked.
fn gif(frames: usize, width: u8, transparent: bool) -> Vec<u8> {
    let mut b = b"GIF89a".to_vec();
    b.extend([2, 0, 2, 0, 0x81, 0, 0]);
    b.extend([10, 20, 30, 200, 100, 50, 7, 8, 9, 0, 255, 0]);
    for _ in 0..frames {
        if transparent {
            b.extend([0x21, 0xF9, 4, 0x01, 0, 0, 0, 0]);
        }
        b.extend([0x2C, 0, 0, 0, 0, width, 0, 2, 0, 0]);
        // Codes of 3 bits: a clear before each pixel of colour 1, and the end. The pixels: 2 * width.
        let codes = (0..2 * width).flat_map(|_| [4u32, 1]).chain([5]);
        let (mut bits, mut n, mut data) = (0u32, 0, Vec::new());
        for code in codes {
            bits |= code << n;
            n += 3;
            while n >= 8 {
                data.push(bits as u8);
                bits >>= 8;
                n -= 8;
            }
        }
        data.push(bits as u8);
        b.extend([2, data.len() as u8]);
        b.extend(&data);
        b.push(0);
    }
    b.push(0x3B);
    b
}

#[test]
fn only_an_opaque_picture_opens_as_the_background() {
    for (what, bytes, background) in [
        ("one opaque frame", gif(1, 2, false), true),
        ("a transparent colour", gif(1, 2, true), false),
        ("a frame smaller than the canvas", gif(1, 1, false), false),
        ("two frames", gif(2, 2, false), false),
    ] {
        let doc = import("a.gif", &bytes).unwrap().document;
        assert_eq!(doc.mode, ColorMode::Indexed, "{what}");
        let layer = &doc.layers[0];
        assert_eq!(layer.name, if background { "Background" } else { "Layer 0" }, "{what}");
        assert_eq!(doc.is_background(layer.id), background, "{what}");
        assert_eq!((layer.locks.transparency, layer.locks.position), (background, background), "{what}");
        let shown = layer.surface().unwrap().rgba(0, 0).map(|v| (v * 255.0).round());
        assert_eq!(shown, [200.0, 100.0, 50.0, 255.0], "{what}");
    }
}
