//! A Pattern fill layer made with a selection keeps its tiles through a PSD save and reopen,
//! and the file gets its phase measured from the document origin, as the reference application
//! writes and reads it (#19990). The layer itself measures a linked pattern's phase from the
//! corner of its hide-all mask.

use craft_psd::PsdFile;
use craft_psd::descriptor::{Descriptor, Value, VersionedDescriptor};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_compose::Buffer;
use photocraft_doc::{Document, Fill, Layer, LayerContent, LayerMask, Pattern, VectorMask};
use photocraft_geom::{Rect, Size};
use photocraft_io::*;
use photocraft_raster::Surface;

const TILE: i32 = 20;
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

/// A 20 × 20 tile: red, green, blue and black quadrants (top-left, top-right, bottom-left,
/// bottom-right) and one white pixel at its (0, 0), so the composite shows where tiles start.
fn quadrants() -> Pattern {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(Rect::new(0, 0, 10, 10), &RED);
    s.fill_rect(Rect::new(10, 0, 20, 10), &[0.0, 1.0, 0.0, 1.0]);
    s.fill_rect(Rect::new(0, 10, 10, 20), &BLUE);
    s.fill_rect(Rect::new(10, 10, 20, 20), &[0.0, 0.0, 0.0, 1.0]);
    s.fill_rect(Rect::new(0, 0, 1, 1), &WHITE);
    Pattern {
        id: "5a1d7e0c-0000-4000-8000-000000019990".into(),
        name: "Quadrants".into(),
        width: TILE as u32,
        height: TILE as u32,
        source_mode: None,
        source_table: None,
        surface: s,
    }
}

/// A 300 × 200 transparent RGB document with one Pattern fill layer: the area `revealed` shows
/// through a hide-all mask (a fill layer made with that selection), or the whole canvas when
/// `None`; `phase` is the one the layer stores.
fn document(revealed: Option<Rect>, link: bool, phase: (f32, f32)) -> Document {
    let mut d = Document::new("phase", Size::new(300, 200), ColorMode::Rgb, SampleType::U8);
    let tile = quadrants();
    let fill = Fill::Pattern { name: tile.name.clone(), scale: 1.0, id: tile.id.clone(), angle: 0.0, link, phase };
    d.patterns.push(tile);
    let mut l = Layer::new("Pattern Fill 1", LayerContent::Fill(fill));
    if let Some(r) = revealed {
        let mut m = LayerMask::hide_all();
        m.surface.fill_rect(r, &[1.0]);
        l.mask = Some(m);
    }
    d.layers.push(l);
    d
}

/// Saves `d` as a PSD and opens it again.
fn reopen(d: &Document) -> Document {
    let r = export(d, "x.psd", &ExportOptions::default()).expect("export");
    import("x.psd", &r.bytes).expect("import").document
}

/// The fill layer of a reopened document.
fn fill_layer(d: &Document) -> &Layer {
    d.layers.iter().find(|l| l.name == "Pattern Fill 1").expect("the fill layer")
}

/// The phase the file stores for the fill layer: its `PtFl` block, which the reopened layer keeps.
fn written_phase(back: &Document) -> (f32, f32) {
    let l = fill_layer(back);
    let (key, data) = l.psd_blocks.iter().find(|(k, _)| k == b"PtFl").expect("a PtFl block");
    match blocks::parse_fill(key, data) {
        Some(Fill::Pattern { phase, .. }) => phase,
        other => panic!("the PtFl block reads as {other:?}"),
    }
}

/// The composite of `d` drawn from its layers, not from the pixels a file stored for its fill
/// layers.
fn drawn(d: &Document) -> Buffer {
    let mut d = d.clone();
    for l in &mut d.layers {
        l.fill_cache = None;
    }
    photocraft_compose::flatten(&d)
}

fn at(b: &Buffer, x: i32, y: i32) -> [f32; 4] {
    let i = (y - b.rect.y0) as usize * b.rect.width() as usize + (x - b.rect.x0) as usize;
    b.px[i]
}

fn near(p: [f32; 4], q: [f32; 4]) -> bool {
    p.iter().zip(&q).all(|(u, v)| (u - v).abs() < 0.02)
}

/// A fill layer a save must keep: the area its hide-all mask reveals (`None`: no mask), Link with
/// Layer, and the phase the layer stores.
struct Case {
    name: &'static str,
    revealed: Option<Rect>,
    link: bool,
    phase: (f32, f32),
}

/// Made with a selection (tiled from the selection's corner, as `layer.newFillLayer.pattern`
/// does on main, and from the document origin, as #19958 stores it), a mask moved after the
/// layer was made, no selection, and Link with Layer off.
const CASES: [Case; 5] = [
    Case { name: "selection at (7,3)", revealed: Some(Rect::new(7, 3, 300, 200)), link: true, phase: (0.0, 0.0) },
    Case { name: "selection at (150,0), tiled from the origin", revealed: Some(Rect::new(150, 0, 300, 200)), link: true, phase: (-150.0, 0.0) },
    Case { name: "mask moved to (157,9)", revealed: Some(Rect::new(157, 9, 300, 200)), link: true, phase: (-150.0, 0.0) },
    Case { name: "no selection, phase (5,5)", revealed: None, link: true, phase: (5.0, 5.0) },
    Case { name: "selection at (150,0), Link with Layer off", revealed: Some(Rect::new(150, 0, 300, 200)), link: false, phase: (5.0, 5.0) },
];

#[test]
fn the_saved_phase_is_measured_from_the_document_origin() {
    for Case { name: case, revealed, link, phase } in CASES {
        let d = document(revealed, link, phase);
        let before = drawn(&d);
        let (wx, wy) = written_phase(&reopen(&d));
        // Read from the document origin, the written phase is where a tile starts: the first
        // such corner inside the revealed area shows the tile's white pixel, with red after it.
        let area = revealed.unwrap_or(Rect::new(0, 0, 300, 200));
        let x = area.x0 + (wx.round() as i32 - area.x0).rem_euclid(TILE);
        let y = area.y0 + (wy.round() as i32 - area.y0).rem_euclid(TILE);
        assert!(near(at(&before, x, y), WHITE), "{case}: written phase ({wx},{wy}), but no tile starts at ({x},{y}): {:?}", at(&before, x, y));
        assert!(near(at(&before, x + 1, y), RED), "{case}: written phase ({wx},{wy}), but ({x},{y}) is no tile corner");
    }
}

#[test]
fn a_fill_made_with_a_selection_tiles_the_same_pixels_after_a_psd_round_trip() {
    for Case { name: case, revealed, link, phase } in CASES {
        let d = document(revealed, link, phase);
        let before = drawn(&d);
        let back = reopen(&d);
        assert!(matches!(fill_layer(&back).content, LayerContent::Fill(Fill::Pattern { .. })), "{case}: reopened as a pattern fill");
        let after = drawn(&back);
        assert_eq!(before.rect, after.rect, "{case}");
        let worst = before.px.iter().zip(&after.px).flat_map(|(p, q)| p.iter().zip(q).map(|(u, v)| (u - v).abs())).fold(0.0, f32::max);
        assert!(worst < 0.02, "{case}: the reopened fill differs by {worst}");
    }
    // The measured case: made with the selection at (150,0) and tiled from the document origin,
    // (160,10) is in the tile's blue quadrant, before and after the save.
    let d = document(Some(Rect::new(150, 0, 300, 200)), true, (-150.0, 0.0));
    assert!(near(at(&drawn(&d), 160, 10), BLUE), "before saving");
    assert!(near(at(&drawn(&reopen(&d)), 160, 10), BLUE), "after reopening");
}

/// The phase a pattern fill layer keeps.
fn layer_phase(l: &Layer) -> (f32, f32) {
    match &l.content {
        LayerContent::Fill(Fill::Pattern { phase, .. }) => *phase,
        other => panic!("not a pattern fill: {other:?}"),
    }
}

/// A vector mask whose corner lies left of the selection: a PSD stores its edge at x = 100 as an
/// 8.24 fixed-point fraction of the 300 px width, which reopens at 99.999994. Saving and opening
/// still measure the phase from the same corner, so the layer keeps its phase.
#[test]
fn a_vector_mask_beside_the_selection_keeps_the_phase_through_a_psd_round_trip() {
    let mut d = document(Some(Rect::new(150, 0, 300, 200)), true, (0.0, 0.0));
    for l in d.layers.iter_mut().filter(|l| l.name == "Pattern Fill 1") {
        l.vector_mask = Some(VectorMask::new(photocraft_vector::shapes::rect(100.0, 0.0, 190.0, 200.0)));
    }
    let before = layer_phase(fill_layer(&d));
    let after = layer_phase(fill_layer(&reopen(&d)));
    assert!((before.0 - after.0).abs() < 0.01 && (before.1 - after.1).abs() < 0.01, "phase {before:?} reopened as {after:?}");
}

/// The `PtFl` block data of the first layer record that has one.
fn ptfl(file: &PsdFile) -> Option<Vec<u8>> {
    file.layers().iter().find_map(|l| l.block(b"PtFl")).map(|b| b.data.clone())
}

/// A file another writer saved: a fill made with the selection at (150,0), its phase (0.1, 0)
/// from the document origin (no exact binary fraction) and a descriptor entry our writer does
/// not know. Opened and saved again without an edit, the file keeps that block as it was.
#[test]
fn an_unedited_fractional_phase_keeps_its_block_through_a_psd_round_trip() {
    let d = document(Some(Rect::new(150, 0, 300, 200)), true, (-150.0, 0.0));
    let mut file = PsdFile::from_bytes(&export(&d, "x.psd", &ExportOptions::default()).expect("export").bytes).expect("parse");
    let block = file.layers_mut().iter_mut().flat_map(|l| l.blocks.iter_mut()).find(|b| b.key == *b"PtFl").expect("a PtFl block");
    let (mut v, _) = VersionedDescriptor::parse_prefix(&block.data).expect("the PtFl descriptor");
    let phase = Descriptor::new("Pnt ").with("Hrzn", Value::Double(0.1)).with("Vrtc", Value::Double(0.0));
    v.descriptor.items.retain(|(k, _)| !k.is("phase"));
    v.descriptor = v.descriptor.with("phase", Value::Descriptor(phase)).with("zzzz", Value::Double(1.5));
    let mut data = v.to_bytes();
    data.resize(data.len().next_multiple_of(4), 0);
    block.data = data.clone();
    let opened = import("x.psd", &file.to_bytes().expect("write")).expect("import").document;
    let saved = PsdFile::from_bytes(&export(&opened, "x.psd", &ExportOptions::default()).expect("export").bytes).expect("parse");
    assert_eq!(ptfl(&saved), Some(data), "the unedited PtFl block is saved back as read");
}

#[test]
fn psd_16bit_pattern_fill_applies_32768_scale_and_fxrp_offset() {
    use craft_psd::patterns::{PsdPattern, write_pattern_block};
    // 2x2 16-bit RGB pattern in Photoshop's 0..=32768 sample scale, rows (white, blue) and
    // (blue, white), so the rounded row of the anchor shows.
    let be = |samples: &[u16]| -> Vec<u8> { samples.iter().flat_map(|v| v.to_be_bytes()).collect() };
    let psd_pat = PsdPattern {
        mode: 3,
        width: 2,
        height: 2,
        name: "16bit RB".into(),
        id: "5a1d7e0c-0000-4000-8000-000000034745".into(),
        palette: None,
        depth: 16,
        channels: vec![be(&[32768, 0, 0, 32768]), be(&[32768, 0, 0, 32768]), be(&[32768, 32768, 32768, 32768])],
        alpha: None,
    };
    let patt = write_pattern_block(&[psd_pat]).unwrap();

    let mut d = Document::new("fxrp16", Size::new(32, 16), ColorMode::Rgb, SampleType::U16);
    let fill =
        Fill::Pattern { name: "16bit RB".into(), scale: 1.0, id: "5a1d7e0c-0000-4000-8000-000000034745".into(), angle: 0.0, link: true, phase: (0.0, 0.0) };
    let mut layer = Layer::new("Pattern Fill 1", LayerContent::Fill(fill));
    // Non-integer fxrp rounds to whole pixels: (11.4, 2.6) -> (11, 3).
    layer.effects.reference = Some((11.4, 2.6));
    d.layers.push(layer);

    let mut file = PsdFile::from_bytes(&export(&d, "x.psb", &ExportOptions { force_psb: true, ..Default::default() }).unwrap().bytes).unwrap();
    file.global_blocks.retain(|b| !matches!(&b.key, b"Patt" | b"Pat2" | b"Pat3"));
    file.global_blocks.push(craft_psd::TaggedBlock::new(*b"Pat2", patt));
    // Drop cached pixels on the fill layer so composition renders from the 16-bit pattern + fxrp.
    for l in file.layers_mut() {
        if l.name() == "Pattern Fill 1" {
            l.rect = craft_psd::Rect::default();
            l.channels.clear();
        }
    }

    let opened = import("x.psb", &file.to_bytes().unwrap()).unwrap().document;
    let l = fill_layer(&opened);
    assert_eq!(l.effects.reference, Some((11.4, 2.6)));
    let rendered = drawn(&opened);
    // At x = 11 (rounded fxrp.x = 11): white pixel at full strength (1.0, not ~0.5).
    assert!(near(at(&rendered, 11, 3), WHITE), "x=11 white: {:?}", at(&rendered, 11, 3));
    assert!(near(at(&rendered, 12, 3), BLUE), "x=12 blue: {:?}", at(&rendered, 12, 3));
    // Rounded up to y = 3 (truncating would start the tile at y = 2): row 0 at y = 3, row 1 at y = 2 and 4.
    assert!(near(at(&rendered, 11, 2), BLUE), "y=2 is the tile's second row: {:?}", at(&rendered, 11, 2));
    assert!(near(at(&rendered, 12, 4), WHITE), "y=4 second row, x=12 white: {:?}", at(&rendered, 12, 4));
}

#[test]
fn non_finite_fxrp_keeps_fill_frame_phase_shift_behavior() {
    let area = Some(Rect::new(7, 3, 300, 200));
    let expected = drawn(&document(area, true, (0.0, 0.0)));
    let mut d = document(area, true, (0.0, 0.0));
    d.layers[0].effects.reference = Some((f64::NAN, 0.0));
    assert_eq!(written_phase(&reopen(&d)), (7.0, 3.0));
    assert_eq!(drawn(&reopen(&d)).px, expected.px);
}
