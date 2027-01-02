//! Multiple instances of an effect (Photoshop CC's several strokes / shadows / overlays) and
//! multi-subpath shape components survive a PSD round trip and render the same.

use photocraft_color::{BlendMode, Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::vector::{Path, PathOp, ShapeLayer, Subpath};
use photocraft_doc::*;
use photocraft_geom::{Rect, Size};
use photocraft_io::{ExportOptions, export, import};

fn stroke(size: f32, position: StrokePosition, paint: FxPaint, opacity: f32) -> Effect {
    Effect::Stroke(StrokeFx { common: FxCommon::new(BlendMode::Normal, opacity), size, position, paint, overprint: false, fill: Default::default() })
}

fn roundtrip(doc: &Document) -> Document {
    let r = export(doc, "x.psd", &ExportOptions::default()).expect("export");
    import("x.psd", &r.bytes).expect("import").document
}

fn max_diff(a: &Document, b: &Document) -> f32 {
    let (x, y) = (photocraft_compose::flatten(a).into_px(), photocraft_compose::flatten(b).into_px());
    assert_eq!(x.len(), y.len());
    x.iter().zip(&y).flat_map(|(p, q)| (0..4).map(move |c| (p[c] * p[3] - q[c] * q[3]).abs())).fold(0.0, f32::max)
}

#[test]
fn several_strokes_and_shadows_roundtrip() {
    let mut d = Document::with_background("t", Size::new(64, 48), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut l = Layer::raster("blob", PixelFormat::RGBA8);
    l.surface_mut().unwrap().fill_rect(Rect::new(20, 14, 44, 34), &[0.8, 0.2, 0.1, 1.0]);
    let g = Gradient { stops: vec![(0.0, Color::rgb(0.0, 0.0, 1.0)), (1.0, Color::rgb(1.0, 1.0, 0.0))], angle: 30.0, ..Gradient::default() };
    l.effects.items = vec![
        stroke(2.0, StrokePosition::Outside, FxPaint::Color(Color::rgb(1.0, 1.0, 1.0)), 1.0),
        stroke(5.0, StrokePosition::Outside, FxPaint::Gradient(g), 0.8),
        stroke(3.0, StrokePosition::Inside, FxPaint::Color(Color::rgb(0.0, 0.5, 0.0)), 1.0),
        stroke(4.0, StrokePosition::Center, FxPaint::Color(Color::rgb(0.0, 0.0, 0.0)), 0.5),
        Effect::default_drop_shadow(),
        Effect::DropShadow(Shadow { distance: 9.0, angle: 45.0, use_global_light: false, ..shadow_of(Effect::default_drop_shadow()) }),
    ];
    d.layers.push(l);
    let back = roundtrip(&d);
    let fx = &back.layers[1].effects.items;
    let strokes: Vec<&StrokeFx> = fx.iter().filter_map(|e| if let Effect::Stroke(s) = e { Some(s) } else { None }).collect();
    assert_eq!(strokes.len(), 4);
    assert_eq!(
        strokes.iter().map(|s| (s.size, s.position)).collect::<Vec<_>>(),
        vec![(2.0, StrokePosition::Outside), (5.0, StrokePosition::Outside), (3.0, StrokePosition::Inside), (4.0, StrokePosition::Center)]
    );
    assert!(matches!(strokes[1].paint, FxPaint::Gradient(_)));
    assert!((strokes[3].common.opacity - 0.5).abs() < 1e-3);
    assert_eq!(fx.iter().filter(|e| matches!(e, Effect::DropShadow(_))).count(), 2);
    let m = max_diff(&d, &back);
    assert!(m <= 1.0 / 255.0 + 1e-5, "render changed by {m}");
}

fn shadow_of(e: Effect) -> Shadow {
    match e {
        Effect::DropShadow(s) => s,
        _ => unreachable!("a drop shadow"),
    }
}

#[test]
fn joined_shape_components_roundtrip() {
    let mut d = Document::with_background("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let outer = Subpath::polygon(&[(5.0, 5.0), (35.0, 5.0), (35.0, 35.0), (5.0, 35.0)]);
    let hole = Subpath::polygon(&[(12.0, 12.0), (12.0, 28.0), (28.0, 28.0), (28.0, 12.0)]).with_op(PathOp::Join);
    let path = Path::new(vec![outer, hole]);
    let mut sh =
        ShapeLayer { path, fill: Some(Fill::Solid(Color::rgb(0.2, 0.4, 0.9))), stroke: None, live: None, cache: None, psd_raw: None, ..ShapeLayer::default() };
    sh.cache = Some(photocraft_vector::render_shape(&sh, PixelFormat::RGBA8, d.bounds()));
    let mut l = Layer::new("ring", LayerContent::Shape(sh));
    l.effects.items = vec![stroke(2.0, StrokePosition::Outside, FxPaint::Color(Color::rgb(1.0, 0.0, 0.0)), 1.0)];
    d.layers.push(l);
    // The hole is stroked too (the outline is the joined component).
    let px = |doc: &Document, x: i32, y: i32| photocraft_compose::render(doc, Rect::from_xywh(x, y, 1, 1)).px[0];
    assert!(px(&d, 20, 20)[1] > 0.9, "hole shows the background");
    assert!(px(&d, 20, 13)[0] > 0.9 && px(&d, 20, 13)[1] < 0.1, "stroke inside the hole: {:?}", px(&d, 20, 13));
    let back = roundtrip(&d);
    let LayerContent::Shape(sh) = &back.layers[1].content else { panic!("shape layer") };
    assert_eq!(sh.path.subpaths.iter().map(|s| s.op).collect::<Vec<_>>(), vec![PathOp::Combine, PathOp::Join]);
    let m = max_diff(&d, &back);
    assert!(m <= 1.0 / 255.0 + 1e-5, "render changed by {m}");
}

/// A legacy `lrFX` drop shadow, as Photoshop writes beside `lfx2` (version 0, one `dsdw` record).
fn legacy_drop_shadow() -> Vec<u8> {
    let mut d = vec![0, 0, 0, 1];
    d.extend_from_slice(b"8BIMdsdw");
    let mut rec = Vec::new();
    rec.extend_from_slice(&2u32.to_be_bytes());
    rec.extend_from_slice(&(7u32 << 16).to_be_bytes());
    rec.extend_from_slice(&0u32.to_be_bytes());
    rec.extend_from_slice(&(90u32 << 16).to_be_bytes());
    rec.extend_from_slice(&(4u32 << 16).to_be_bytes());
    rec.extend_from_slice(&[0, 0, 0xff, 0xff, 0, 0, 0, 0, 0, 0]);
    rec.extend_from_slice(b"8BIMmul ");
    rec.extend_from_slice(&[1, 1, 128]);
    rec.extend_from_slice(&[0; 10]);
    d.extend_from_slice(&(rec.len() as u32).to_be_bytes());
    d.extend(rec);
    d
}

/// #23841: a layer read with `lfx2` and a legacy `lrFX` (as Photoshop saves its effects) keeps the
/// `lrFX` while its effects are unchanged; once its style is cleared, the saved file reads back
/// with no effects, not with the old `lrFX` ones.
#[test]
fn a_cleared_style_does_not_come_back_from_the_legacy_effects_block() {
    let mut d = Document::with_background("t", Size::new(64, 48), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut l = Layer::raster("art", PixelFormat::RGBA8);
    l.surface_mut().unwrap().fill_rect(Rect::new(20, 14, 44, 34), &[0.8, 0.2, 0.1, 1.0]);
    l.effects.items = vec![Effect::default_drop_shadow(), stroke(3.0, StrokePosition::Outside, FxPaint::Color(Color::rgb(0.0, 0.0, 0.0)), 1.0)];
    d.layers.push(l);
    // As a Photoshop file reads: effects from `lfx2` (kept as read), the legacy block beside them.
    let mut read = roundtrip(&d);
    assert!(read.layers[1].effects.psd_raw.is_some(), "the layer keeps the lfx2 it was read with");
    read.layers[1].psd_blocks.push((*b"lrFX", std::sync::Arc::new(legacy_drop_shadow())));
    let read = read;
    let legacy = |doc: &Document| doc.layers[1].psd_blocks.iter().any(|(k, _)| k == b"lrFX");
    assert_eq!(read.layers[1].effects.items.len(), 2);
    assert!(legacy(&roundtrip(&read)), "an unchanged style keeps its legacy block");

    let mut cleared = read.clone();
    cleared.layers[1].effects = Effects { enabled: true, ..Default::default() };
    let back = roundtrip(&cleared);
    assert_eq!(back.layers[1].effects.items, Vec::<Effect>::new(), "no effects after Clear Layer Style");
    assert!(!legacy(&back), "the stale legacy block is not written back");
}

/// CodeRabbit on #23858: a legacy `lrFX` that can't be decoded gave the layer no effects, so an
/// unchanged save keeps its payload with only required four-byte layer-block alignment padding.
#[test]
fn an_undecodable_legacy_effects_block_survives_an_unchanged_save() {
    let mut d = Document::with_background("t", Size::new(32, 24), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut l = Layer::raster("art", PixelFormat::RGBA8);
    l.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 20, 16), &[0.2, 0.4, 0.8, 1.0]);
    let garbage = vec![0, 0, 0, 1, b'X', b'Y'];
    l.psd_blocks.push((*b"lrFX", std::sync::Arc::new(garbage.clone())));
    d.layers.push(l);
    let back = roundtrip(&d);
    let kept = back.layers[1].psd_blocks.iter().find(|(k, _)| k == b"lrFX").map(|(_, b)| b.to_vec());
    let expected = [garbage.as_slice(), &[0, 0]].concat();
    assert_eq!(kept, Some(expected.clone()), "only the required four-byte layer-block alignment is added");
    let back = roundtrip(&back);
    let kept_again = back.layers[1].psd_blocks.iter().find(|(k, _)| k == b"lrFX").map(|(_, b)| b.to_vec());
    assert_eq!(kept_again, Some(expected), "alignment padding does not accumulate on later saves");
    assert!(back.layers[1].effects.items.is_empty());
}

/// CodeRabbit on #23858: the importer reads no effects from a group's `lrFX` (a group's are in
/// `lfxs`), so an unchanged save keeps it.
#[test]
fn a_groups_legacy_effects_block_survives_an_unchanged_save() {
    let mut d = Document::with_background("t", Size::new(32, 24), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut child = Layer::raster("art", PixelFormat::RGBA8);
    child.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 20, 16), &[0.2, 0.4, 0.8, 1.0]);
    let mut g = Layer::group("set", vec![child]);
    g.psd_blocks.push((*b"lrFX", std::sync::Arc::new(legacy_drop_shadow())));
    d.layers.push(g);
    let back = roundtrip(&d);
    let group = back.layers.iter().find(|l| l.is_group()).expect("the group");
    assert!(group.psd_blocks.iter().any(|(k, b)| k == b"lrFX" && b.starts_with(&legacy_drop_shadow())), "the group's lrFX is written back");
    assert!(group.effects.items.is_empty());
}

/// #36297: a truncated group style is preserved only until the user supplies an effect.
#[test]
fn a_new_stroke_replaces_an_unreadable_group_style() {
    let mut doc = Document::new("Group", Size::new(32, 24), ColorMode::Rgb, SampleType::U8);
    let mut group = Layer::group("Set", vec![Layer::raster("Art", doc.pixel_format())]);
    // A version word with no following descriptor.
    let truncated = std::sync::Arc::new(0_u32.to_be_bytes().to_vec());
    group.effects.psd_raw = Some(truncated.clone());
    doc.layers.push(group);

    let mut opened = roundtrip(&doc);
    let group = opened.layers.iter_mut().find(|l| l.is_group()).unwrap();
    assert!(group.effects.items.is_empty());
    assert_eq!(group.effects.psd_raw.as_ref(), Some(&truncated));
    group.effects.items.push(stroke(3.0, StrokePosition::Outside, FxPaint::Color(Color::BLACK), 1.0));
    let edited = roundtrip(&opened);
    let group = edited.layers.iter().find(|l| l.is_group()).unwrap();
    assert!(matches!(group.effects.items.as_slice(), [Effect::Stroke(s)] if s.size == 3.0));
}

/// CodeRabbit on #23858: beside an `lfx2` that can't be decoded (written back as it was), the
/// `lrFX` stays too on an unchanged save.
#[test]
fn a_legacy_effects_block_beside_an_undecodable_lfx2_survives_an_unchanged_save() {
    let mut d = Document::with_background("t", Size::new(32, 24), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut l = Layer::raster("art", PixelFormat::RGBA8);
    l.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 20, 16), &[0.2, 0.4, 0.8, 1.0]);
    l.effects.psd_raw = Some(std::sync::Arc::new(vec![0, 0]));
    l.psd_blocks.push((*b"lrFX", std::sync::Arc::new(legacy_drop_shadow())));
    d.layers.push(l);
    let mut back = roundtrip(&d);
    assert!(back.layers[1].psd_blocks.iter().any(|(k, b)| k == b"lrFX" && b.starts_with(&legacy_drop_shadow())), "the lrFX is written back");
    assert!(back.layers[1].effects.items.is_empty());
    assert!(back.layers[1].effects.psd_raw.is_some());

    back.layers[1].effects.items.push(stroke(3.0, StrokePosition::Outside, FxPaint::Color(Color::BLACK), 1.0));
    let edited = roundtrip(&back);
    assert!(matches!(edited.layers[1].effects.items.as_slice(), [Effect::Stroke(s)] if s.size == 3.0));
    assert!(!edited.layers[1].psd_blocks.iter().any(|(k, _)| k == b"lrFX"), "the new style supersedes the legacy block");
}
