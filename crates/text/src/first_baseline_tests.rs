//! #27108: where the first line of box text sits when its font has no 'd', against positions
//! measured in the reference application. The bundled face stands in for such fonts.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, TextRun, TextShape};
use skrifa::MetadataProvider;

use crate::TextEngine;

/// The bundled face with only its 'H' mapped, stating `cap` as its capital height (in ems).
pub(crate) fn face_without_d(cap: f32) -> Vec<u8> {
    let mut bytes = crate::fonts::INTER_REGULAR.to_vec();
    let font = skrifa::FontRef::new(&bytes).unwrap();
    let h = font.charmap().map('H').unwrap().to_u32();
    let units = font.metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default()).units_per_em;
    let table = |tag: &[u8; 4]| {
        let count = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
        let record = (0..count).map(|i| 12 + i * 16).find(|&r| &bytes[r..r + 4] == tag).unwrap();
        u32::from_be_bytes(bytes[record + 8..record + 12].try_into().unwrap()) as usize
    };
    let (cmap, os2) = (table(b"cmap"), table(b"OS/2"));
    // One Windows full-Unicode subtable (format 12) with one group: 'H'.
    let mut map: Vec<u8> = [0u16, 1, 3, 10].iter().flat_map(|v| v.to_be_bytes()).collect();
    map.extend(12u32.to_be_bytes());
    map.extend([12u16, 0].iter().flat_map(|v| v.to_be_bytes()));
    map.extend([28, 0, 1, u32::from('H'), u32::from('H'), h].iter().flat_map(|v| v.to_be_bytes()));
    bytes[cmap..cmap + map.len()].copy_from_slice(&map);
    bytes[os2 + 88..os2 + 90].copy_from_slice(&((cap * f32::from(units)).round() as i16).to_be_bytes());
    bytes
}

/// How far below its top a box puts the first baseline of an 'H' per (family, size in px).
fn first_baseline(runs: &[(&str, f32)]) -> f32 {
    let mut e = TextEngine::new();
    for (family, cap) in [("Cap 0.7", 0.7), ("Cap 0.6", 0.6), ("Cap 0.667", 0.667), ("No cap", 0.0)] {
        let font = face_without_d(cap);
        assert!(skrifa::FontRef::new(&font).unwrap().charmap().map('d').is_none());
        e.register_font_data_as(font, family);
    }
    let top = 20.0;
    let layer = TextLayer {
        text: "H".repeat(runs.len()),
        runs: runs
            .iter()
            .map(|&(family, size_pt)| TextRun { len: 1, style: CharStyle { font_family: family.into(), size_pt, ..Default::default() } })
            .collect(),
        shape: TextShape::Box { x: 0.0, y: top, width: 4000.0, height: 3000.0 },
        ..Default::default()
    };
    e.layout(&layer, 72.0).lines[0].baseline - top
}

#[track_caller]
fn measured(runs: &[(&str, f32)], expected: f32) {
    let got = first_baseline(runs);
    assert!((got - expected).abs() < 0.1, "{got}, measured {expected}");
}

#[test]
fn a_font_without_a_d_starts_where_the_reference_puts_it() {
    measured(&[("Cap 0.7", 1000.0)], 850.0);
    measured(&[("Cap 0.6", 100.0)], 80.0);
    // The first baseline stored in the file of #10999, as read by Bobderto (#11035).
    measured(&[("Cap 0.667", 150.0)], 125.02);
    // The font states no capital height.
    measured(&[("No cap", 1000.0)], 880.0);
}

#[test]
fn the_tallest_run_places_a_line_of_fonts_with_and_without_a_d() {
    let (inter, without) = (first_baseline(&[("Inter", 400.0)]), first_baseline(&[("Cap 0.7", 400.0)]));
    // The bundled face has a 'd', 1490 of its 2048 units high.
    measured(&[("Inter", 400.0)], 291.02);
    assert!(without > inter + 1.0, "{without} {inter}");
    assert_eq!(first_baseline(&[("Inter", 400.0), ("Cap 0.7", 400.0)]), without);
    assert_eq!(first_baseline(&[("Cap 0.7", 200.0), ("Inter", 400.0)]), inter);
}
