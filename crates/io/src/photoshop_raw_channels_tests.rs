//! Multi-channel Photoshop Raw import tests (#29358): RGB, CMYK, Multichannel, Grayscale+Alpha,
//! RGBA, RGB + 13 alpha channels, interleaved vs planar, and refusal of unmeasured layouts.

use photocraft_color::{ColorMode, SampleType};

use crate::IoError;
use crate::photoshop_raw::{ByteOrder, RawLayout, import, import_with_memory};

fn layout(width: u32, height: u32, channels: u32, interleaved: bool, transparency: bool) -> RawLayout {
    RawLayout { width, height, channels, depth: 8, byte_order: ByteOrder::Mac, interleaved, transparency, header: 0 }
}

fn px_u8(px: &[f32]) -> Vec<u8> {
    px.iter().map(|v| (v * 255.0).round() as u8).collect()
}

#[test]
fn rgb_interleaved_opens_as_background_with_exact_pixels() {
    let bytes: Vec<u8> = [200u8, 30, 30].repeat(16);
    let r = import("rgb.raw", &bytes, &layout(4, 4, 3, true, false)).unwrap();
    let doc = &r.document;
    assert!(r.source_read_only);
    assert_eq!((doc.mode, doc.depth), (ColorMode::Rgb, SampleType::U8));
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].name, "Background");
    assert!(doc.background().is_some());
    assert!(doc.channels.is_empty());
    let surface = doc.layers[0].surface().unwrap();
    for y in 0..4 {
        for x in 0..4 {
            assert_eq!(px_u8(&surface.pixel(x, y)), [200, 30, 30, 255], "({x}, {y})");
        }
    }
}

#[test]
fn rgb_planar_and_interleaved_order_bytes_as_selected() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&[200; 4]);
    bytes.extend_from_slice(&[100; 4]);
    bytes.extend_from_slice(&[50; 4]);

    let planar = import("planar.raw", &bytes, &layout(2, 2, 3, false, false)).unwrap().document;
    assert_eq!(planar.mode, ColorMode::Rgb);
    let surface = planar.layers[0].surface().unwrap();
    for y in 0..2 {
        for x in 0..2 {
            assert_eq!(px_u8(&surface.pixel(x, y)), [200, 100, 50, 255], "planar ({x}, {y})");
        }
    }

    let interleaved = import("interleaved.raw", &bytes, &layout(2, 2, 3, true, false)).unwrap().document;
    let surface = interleaved.layers[0].surface().unwrap();
    assert_eq!(px_u8(&surface.pixel(0, 0)), [200, 200, 200, 255]);
    assert_eq!(px_u8(&surface.pixel(1, 0)), [200, 100, 100, 255]);
    assert_eq!(px_u8(&surface.pixel(0, 1)), [100, 100, 50, 255]);
    assert_eq!(px_u8(&surface.pixel(1, 1)), [50, 50, 50, 255]);
}

#[test]
fn four_channels_open_as_cmyk_with_inverted_inks_or_rgba_layer_0_with_transparency() {
    let bytes: Vec<u8> = [255u8, 0, 0, 128].repeat(4);

    // Without transparency: CMYK, Background, ink = 255 - byte (0, 255, 255, 127 => 0/100/100/49.8%).
    let cmyk = import("cmyk.raw", &bytes, &layout(2, 2, 4, true, false)).unwrap().document;
    assert_eq!((cmyk.mode, cmyk.depth), (ColorMode::Cmyk, SampleType::U8));
    assert_eq!(cmyk.layers.len(), 1);
    assert_eq!(cmyk.layers[0].name, "Background");
    assert!(cmyk.background().is_some());
    let surface = cmyk.layers[0].surface().unwrap();
    for y in 0..2 {
        for x in 0..2 {
            assert_eq!(px_u8(&surface.pixel(x, y)), [0, 255, 255, 127, 255], "cmyk ({x}, {y})");
        }
    }

    // With transparency: RGB, Layer 0 (not locked Background), (255, 0, 0) at alpha 128.
    let rgba = import("rgba.raw", &bytes, &layout(2, 2, 4, true, true)).unwrap().document;
    assert_eq!((rgba.mode, rgba.depth), (ColorMode::Rgb, SampleType::U8));
    assert_eq!(rgba.layers.len(), 1);
    assert_eq!(rgba.layers[0].name, "Layer 0");
    assert!(rgba.background().is_none());
    let surface = rgba.layers[0].surface().unwrap();
    for y in 0..2 {
        for x in 0..2 {
            assert_eq!(px_u8(&surface.pixel(x, y)), [255, 0, 0, 128], "rgba ({x}, {y})");
        }
    }

    // Planar 4-channel CMYK and RGBA also match.
    let mut planar_bytes = Vec::new();
    planar_bytes.extend_from_slice(&[255; 4]);
    planar_bytes.extend_from_slice(&[0; 4]);
    planar_bytes.extend_from_slice(&[0; 4]);
    planar_bytes.extend_from_slice(&[128; 4]);
    let cmyk_planar = import("cmyk-p.raw", &planar_bytes, &layout(2, 2, 4, false, false)).unwrap().document;
    assert_eq!(px_u8(&cmyk_planar.layers[0].surface().unwrap().pixel(1, 1)), [0, 255, 255, 127, 255]);
    let rgba_planar = import("rgba-p.raw", &planar_bytes, &layout(2, 2, 4, false, true)).unwrap().document;
    assert_eq!(px_u8(&rgba_planar.layers[0].surface().unwrap().pixel(1, 1)), [255, 0, 0, 128]);
}

#[test]
fn two_channels_open_as_multichannel_or_grayscale_with_transparency() {
    let bytes = [10u8, 200, 20, 180, 30, 160, 40, 140];

    // Without transparency: Multichannel, Alpha 1 and Alpha 2, empty locked Background.
    let multi = import("multi2.raw", &bytes, &layout(2, 2, 2, true, false)).unwrap().document;
    assert_eq!((multi.mode, multi.depth), (ColorMode::Multichannel, SampleType::U8));
    assert_eq!(multi.layers.len(), 1);
    assert_eq!(multi.layers[0].name, "Background");
    assert!(multi.background().is_some());
    assert!(multi.is_multichannel_inks_only());
    let names: Vec<&str> = multi.channels.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Alpha 1", "Alpha 2"]);
    assert_eq!(px_u8(&multi.channels[0].surface.pixel(0, 0)), [10]);
    assert_eq!(px_u8(&multi.channels[1].surface.pixel(0, 0)), [200]);
    assert_eq!(px_u8(&multi.channels[0].surface.pixel(1, 1)), [40]);
    assert_eq!(px_u8(&multi.channels[1].surface.pixel(1, 1)), [140]);

    // With transparency: Grayscale, normal Layer 0, transparency from channel 2.
    let gray_a = import("graya.raw", &bytes, &layout(2, 2, 2, true, true)).unwrap().document;
    assert_eq!((gray_a.mode, gray_a.depth), (ColorMode::Grayscale, SampleType::U8));
    assert_eq!(gray_a.layers.len(), 1);
    assert_eq!(gray_a.layers[0].name, "Layer 0");
    assert!(gray_a.background().is_none());
    assert!(gray_a.channels.is_empty());
    let surface = gray_a.layers[0].surface().unwrap();
    assert_eq!(px_u8(&surface.pixel(0, 0)), [10, 200]);
    assert_eq!(px_u8(&surface.pixel(1, 0)), [20, 180]);
    assert_eq!(px_u8(&surface.pixel(0, 1)), [30, 160]);
    assert_eq!(px_u8(&surface.pixel(1, 1)), [40, 140]);

    // Planar 2-channel check.
    let planar_bytes = [10u8, 20, 30, 40, 200, 180, 160, 140];
    let multi_p = import("multi2-p.raw", &planar_bytes, &layout(2, 2, 2, false, false)).unwrap().document;
    assert_eq!(px_u8(&multi_p.channels[0].surface.pixel(1, 1)), [40]);
    assert_eq!(px_u8(&multi_p.channels[1].surface.pixel(1, 1)), [140]);
    let gray_p = import("graya-p.raw", &planar_bytes, &layout(2, 2, 2, false, true)).unwrap().document;
    assert_eq!(px_u8(&gray_p.layers[0].surface().unwrap().pixel(1, 1)), [40, 140]);
}

#[test]
fn three_channels_with_transparency_open_as_multichannel_alpha_1_to_3() {
    let bytes = [10u8, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];
    let doc = import("multi3.raw", &bytes, &layout(2, 2, 3, true, true)).unwrap().document;
    assert_eq!((doc.mode, doc.depth), (ColorMode::Multichannel, SampleType::U8));
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].name, "Background");
    assert!(doc.background().is_some());
    assert!(doc.is_multichannel_inks_only());
    let names: Vec<&str> = doc.channels.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Alpha 1", "Alpha 2", "Alpha 3"]);
    assert_eq!(px_u8(&doc.channels[0].surface.pixel(0, 0)), [10]);
    assert_eq!(px_u8(&doc.channels[1].surface.pixel(0, 0)), [20]);
    assert_eq!(px_u8(&doc.channels[2].surface.pixel(0, 0)), [30]);
    assert_eq!(px_u8(&doc.channels[2].surface.pixel(1, 1)), [120]);
}

#[test]
fn sixteen_channels_open_as_rgb_plus_alpha_1_to_13() {
    let bytes: Vec<u8> = (10..26).collect();
    let doc = import("ch16.raw", &bytes, &layout(1, 1, 16, true, false)).unwrap().document;
    assert_eq!((doc.mode, doc.depth), (ColorMode::Rgb, SampleType::U8));
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].name, "Background");
    assert!(doc.background().is_some());
    assert_eq!(px_u8(&doc.layers[0].surface().unwrap().pixel(0, 0)), [10, 11, 12, 255]);
    let names: Vec<&str> = doc.channels.iter().map(|c| c.name.as_str()).collect();
    let expected: Vec<String> = (1..=13).map(|i| format!("Alpha {i}")).collect();
    assert_eq!(names, expected);
    for (k, ch) in doc.channels.iter().enumerate() {
        assert_eq!(px_u8(&ch.surface.pixel(0, 0)), [bytes[3 + k]], "Alpha {}", k + 1);
    }

    // Two pixels in planar layout: channel c has bytes [c*2, c*2 + 1].
    let planar: Vec<u8> = (0..32).collect();
    let doc_p = import("ch16-p.raw", &planar, &layout(2, 1, 16, false, false)).unwrap().document;
    assert_eq!(px_u8(&doc_p.layers[0].surface().unwrap().pixel(0, 0)), [0, 2, 4, 255]);
    assert_eq!(px_u8(&doc_p.layers[0].surface().unwrap().pixel(1, 0)), [1, 3, 5, 255]);
    assert_eq!(px_u8(&doc_p.channels[0].surface.pixel(0, 0)), [6]);
    assert_eq!(px_u8(&doc_p.channels[0].surface.pixel(1, 0)), [7]);
    assert_eq!(px_u8(&doc_p.channels[12].surface.pixel(1, 0)), [31]);
}

#[test]
fn unmeasured_channel_counts_depths_and_16_channel_transparency_are_refused() {
    // 5..=15 and 17..=56 (both transparency settings) stay refused.
    for channels in (5..=15).chain([17, 24, 56]) {
        let bytes = vec![0u8; channels as usize];
        for transparency in [false, true] {
            let err = import("unmeasured.raw", &bytes, &layout(1, 1, channels, true, transparency)).unwrap_err();
            assert!(matches!(err, IoError::Unsupported(_)), "channels={channels} transparency={transparency}: {err}");
        }
    }
    // 16 channels with transparency stays refused.
    let err = import("ch16-t.raw", &[0u8; 16], &layout(1, 1, 16, true, true)).unwrap_err();
    assert!(matches!(err, IoError::Unsupported(_)), "{err}");

    // Last Channel is Transparency with one channel has no channel to take it from.
    let err = import("gray-t.raw", &[0u8; 1], &layout(1, 1, 1, false, true)).unwrap_err();
    assert!(matches!(err, IoError::Unsupported(_)), "{err}");

    // 16-bit and 32-bit stay refused for both 1 and several channels.
    for (depth, channels) in [(16, 1), (16, 3), (16, 4), (32, 1), (32, 4)] {
        let bytes = vec![0u8; (channels * (depth / 8)) as usize];
        let l = RawLayout { width: 1, height: 1, channels, depth, byte_order: ByteOrder::Mac, interleaved: true, transparency: false, header: 0 };
        let err = import("deep.raw", &bytes, &l).unwrap_err();
        assert!(matches!(err, IoError::Unsupported(_)), "depth={depth} channels={channels}: {err}");
    }
}

#[test]
fn channel_planes_that_do_not_fit_free_memory_are_refused_before_they_are_built() {
    // Without enough free memory, both branches that build planes beside the file's bytes
    // (Multichannel at 2 and 3 channels, and the 13 alpha planes of 16 channels) refuse the open,
    // as a flat image does.
    let cases = [(4096, 4096, 2, false), (4096, 4096, 3, true), (2048, 2048, 16, true)];
    for (width, height, channels, interleaved) in cases {
        let bytes = vec![7u8; width as usize * height as usize * channels as usize];
        let l = layout(width, height, channels, interleaved, channels == 3);
        let err = import_with_memory("big.raw", &bytes, &l, Some(1 << 20)).unwrap_err();
        assert!(matches!(&err, IoError::Unsupported(m) if m.contains("not enough memory")), "{channels} channels: {err}");
    }
}

#[test]
fn sixteen_channels_count_the_rgb_layer_and_packed_copy_beside_the_alpha_planes() {
    // 13 planes of 2048 × 2048 take 52 MiB, the packed RGB copy 12 MiB and the layer's tiles 16 MiB,
    // and all three are live while the planes are built. Free memory 1 MiB short of the three and
    // the reserve is refused, and leaving out either the copy or the tiles would admit it.
    let planes = 13u64 * (2048 * 2048);
    let packed = 3u64 * (2048 * 2048);
    let tiles = 4u64 * (2048 * 2048);
    let free = planes + packed + tiles + crate::memory::RESERVE - (1 << 20);
    let bytes = vec![7u8; 2048 * 2048 * 16];
    let l = layout(2048, 2048, 16, true, false);
    let err = import_with_memory("big16.raw", &bytes, &l, Some(free)).unwrap_err();
    assert!(matches!(&err, IoError::Unsupported(m) if m.contains("not enough memory")), "{err}");
}

#[test]
fn header_offset_and_hostile_sizes_are_handled_without_panic() {
    let mut with_header = b"HDR!".to_vec();
    with_header.extend_from_slice(&[200, 30, 30]);
    let mut l = layout(1, 1, 3, true, false);
    l.header = 4;
    let doc = import("hdr.raw", &with_header, &l).unwrap().document;
    assert_eq!(px_u8(&doc.layers[0].surface().unwrap().pixel(0, 0)), [200, 30, 30, 255]);

    // Truncated and overflowing layouts fail cleanly.
    assert!(matches!(import("short.raw", &[0; 11], &layout(2, 2, 3, true, false)), Err(IoError::Read(_))));
    assert!(matches!(import("huge.raw", &[0; 16], &layout(300_000, 300_000, 16, true, false)), Err(IoError::Read(_))));
}
