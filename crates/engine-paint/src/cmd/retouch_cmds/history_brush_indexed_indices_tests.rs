//! #17840: a History Brush source of an Indexed document stays usable after Image › Mode turns the
//! document into RGB and into Indexed Color again, and paints the source pixel's palette index in
//! the current colour table.

use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{ColorIndices, ColorTable, Document, Layer, Size};
use serde_json::json;

use crate::Session;

const GREY: [u8; 3] = [153, 153, 153];
const GREEN: [u8; 3] = [51, 153, 51];
const BLUE: [u8; 3] = [0, 0, 255];

fn rgb8(s: &Session, x: i32, y: i32) -> [u8; 3] {
    let p = s.active().unwrap().doc.layers[0].surface().unwrap().rgba(x, y);
    [0, 1, 2].map(|c| (p[c].clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn unit(c: [u8; 3]) -> Color {
    Color::rgb(f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0)
}

/// An 80 x 80 Indexed document (open state): grey (index 0) left, green (index 1) in the middle,
/// blue (index 2) right. It is then filled red, turned into RGB and into Indexed Color with `convert`.
fn converted_session(convert: serde_json::Value) -> Session {
    converted_session_of(source_document(&[GREY, GREEN, BLUE]), convert)
}

/// The source document: the left third in the first table entry, the middle in the second, the
/// right in the third.
fn source_document(table: &[[u8; 3]; 3]) -> Document {
    let mut doc = Document::with_background("idx", Size::new(80, 80), ColorMode::Indexed, SampleType::U8, unit(table[0]));
    doc.color_table = Some(ColorTable { colors: table.to_vec(), transparent: None });
    {
        let surf = doc.layers[0].surface_mut().unwrap();
        for (from, color) in [(27, table[1]), (54, table[2])] {
            let px = photocraft_raster::from_rgba(&surf.format(), [unit(color).c[0], unit(color).c[1], unit(color).c[2], 1.0]);
            (0..80).for_each(|y| (from..80).for_each(|x| surf.write_pixel(x, y, &px)));
        }
    }
    doc
}

fn converted_session_of(doc: Document, convert: serde_json::Value) -> Session {
    let mut s = crate::session();
    s.add_document(doc, None);
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("image.mode.rgb", json!({})).unwrap();
    s.execute("image.mode.indexedColor", convert).unwrap();
    s
}

fn click(s: &mut Session, x: i32) -> crate::Result<serde_json::Value> {
    s.execute("paint.historyBrush", json!({"points": [[x, 40]], "size": 10, "hardness": 100, "opacity": 100, "snapshot": 0}))
}

#[test]
fn source_index_takes_its_colour_in_the_current_table() {
    let mut s = converted_session(json!({"palette": "uniform", "colors": 8, "dither": "none"}));
    let table = s.active().unwrap().doc.color_table.clone().unwrap();
    assert!(table.colors.len() > 2, "the new table has entries for the source's indices");
    click(&mut s, 10).unwrap();
    click(&mut s, 40).unwrap();
    assert_eq!(rgb8(&s, 10, 40), table.colors[0], "grey was index 0");
    assert_eq!(rgb8(&s, 40, 40), table.colors[1], "green was index 1");
    assert_ne!(rgb8(&s, 40, 40), GREEN, "the source colour is not copied");
}

#[test]
fn index_past_the_end_of_the_current_table_shows_black() {
    let mut s = converted_session(json!({"palette": "exact", "forced": "none", "transparency": false}));
    let table = s.active().unwrap().doc.color_table.clone().unwrap();
    assert_eq!(table.colors.len(), 1, "the red image has one colour");
    click(&mut s, 70).unwrap();
    assert_eq!(rgb8(&s, 70, 40), [0, 0, 0], "index 2 is past the end of the table");
}

#[test]
fn recorded_indices_tell_apart_entries_of_one_colour() {
    // Entries 0 and 1 are the same grey, so the colour alone can't say which index a pixel has:
    // only the recorded indices do.
    let mut doc = source_document(&[GREY, GREY, BLUE]);
    let layer = doc.layers[0].id;
    let bounds = doc.bounds();
    let indices: Vec<u8> = (0..80 * 80)
        .map(|i| {
            if i % 80 < 27 {
                0
            } else if i % 80 < 54 {
                1
            } else {
                2
            }
        })
        .collect();
    doc.color_indices = ColorIndices::new(layer, doc.layers[0].surface().unwrap(), bounds, &indices);
    assert!(doc.color_indices.is_some());
    let mut s = converted_session_of(doc, json!({"palette": "uniform", "colors": 8, "dither": "none"}));
    let table = s.active().unwrap().doc.color_table.clone().unwrap();
    assert_ne!(table.colors[0], table.colors[1], "the new table tells the two entries apart");
    click(&mut s, 10).unwrap();
    click(&mut s, 40).unwrap();
    assert_eq!(rgb8(&s, 10, 40), table.colors[0]);
    assert_eq!(rgb8(&s, 40, 40), table.colors[1], "the recorded index 1 wins over the nearest entry, 0");
}

#[test]
fn a_layer_without_colour_channels_gives_no_source() {
    let mut doc = Document::with_background("idx", Size::new(8, 8), ColorMode::Indexed, SampleType::U8, unit(GREY));
    doc.color_table = Some(ColorTable { colors: vec![GREY], transparent: None });
    for format in [PixelFormat::GRAY8, PixelFormat::new(ColorMode::Grayscale, SampleType::U8, true)] {
        let layer = Layer::raster("odd", format);
        assert!(crate::history_source::indexed_with_current_table(&doc, &layer, doc.color_table.as_ref().unwrap(), None).is_none());
    }
}

/// #22247: a painted pixel keeps the source's index, so a later Color Table shows that entry's
/// colour even when the index was past the end of the table when it was painted.
#[test]
fn painted_pixels_keep_the_source_index_for_a_later_color_table() {
    let mut s = converted_session(json!({"palette": "exact", "forced": "none", "transparency": false}));
    click(&mut s, 40).unwrap();
    click(&mut s, 70).unwrap();
    let painted = rgb8(&s, 70, 40);
    let grow = json!({"colors": ["#ff0000", "#00ff00", "#0000ff"]});
    s.execute("image.mode.colorTable", grow.clone()).unwrap();
    assert_eq!(rgb8(&s, 70, 40), BLUE, "the source's index 2, not the nearest entry of the black it showed");
    assert_eq!(rgb8(&s, 40, 40), [0, 255, 0], "index 1");
    assert_eq!(rgb8(&s, 10, 40), [255, 0, 0], "an unpainted pixel keeps its own index");
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_ne!(rgb8(&s, 70, 40), painted, "the second stroke is undone");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(rgb8(&s, 70, 40), painted);
    s.execute("image.mode.colorTable", grow).unwrap();
    assert_eq!(rgb8(&s, 70, 40), BLUE, "redo brings the indices back");
}

#[test]
fn offset_selection_records_same_colour_source_index_inside_damage() {
    let mut pre = source_document(&[GREY, GREY, BLUE]);
    let layer = pre.layers[0].id;
    let bounds = pre.bounds();
    let original = vec![0; (bounds.width() * bounds.height()) as usize];
    pre.color_indices = ColorIndices::new(layer, pre.layers[0].surface().unwrap(), bounds, &original);
    let mut selection = photocraft_raster::Surface::new(PixelFormat::GRAY8);
    let selected = vec![255; 10 * 20];
    selection.write_interleaved(photocraft_geom::Rect::new(45, 30, 55, 50), &selected);
    pre.selection = Some(selection);

    let mut after = pre.clone();
    let source = pre.layers[0].surface().unwrap().clone();
    let mut source_indices = photocraft_raster::Surface::new(PixelFormat::GRAY8);
    source_indices.write_interleaved(bounds, &vec![1; (bounds.width() * bounds.height()) as usize]);
    let coverage = Some((photocraft_geom::Rect::new(40, 25, 60, 55), vec![1.0; 20 * 30], 1.0, f32::MIN_POSITIVE));

    super::record_painted_indices(&pre, &mut after, layer, &source, Some(&source_indices), coverage, photocraft_geom::Rect::new(40, 25, 60, 55));

    let recorded = after.color_indices.as_ref().unwrap().indices.to_interleaved(bounds);
    assert_eq!(recorded[40 * 80 + 50], 1, "offset selection paints the source's duplicate-colour index");
    assert_eq!(recorded[40 * 80 + 42], 0, "the same-color pixel outside the offset selection keeps its index");
}

#[test]
fn reusable_index_bounds_skip_contained_zero_tiles_and_reject_sparse_outliers() {
    use photocraft_geom::{Rect, TileCoord};

    let bounds = TileCoord::new(0, 0).rect();
    let edge = Rect::new(bounds.x1, 0, bounds.x1 + 1, 1);
    let mut contained = photocraft_raster::Surface::new(PixelFormat::GRAY8);
    let origin = Rect::new(0, 0, 1, 1);
    contained.write_interleaved(origin, &[1]);
    contained.write_interleaved(origin, &[0]);
    assert_eq!(contained.tile_count(), 1, "the all-zero tile remains allocated");
    assert!(super::indices_within(&contained, bounds));

    contained.write_interleaved(edge, &[0]);
    assert!(super::indices_within(&contained, bounds), "allocated default pixels outside the layer are harmless");
    contained.write_interleaved(edge, &[1]);
    assert!(!super::indices_within(&contained, bounds), "a non-default index outside the layer invalidates reuse");
}

#[test]
fn a_small_stroke_reuses_the_untouched_index_tile() {
    use photocraft_geom::{Rect, TileCoord};
    use photocraft_raster::Surface;
    use std::sync::Arc;

    let far = TileCoord::new(2, 0).rect();
    let damage = Rect::new(3, 3, 5, 5);
    let mut pre = Document::with_background("indices", Size::new(far.x1 as u32, 16), ColorMode::Indexed, SampleType::U8, unit(GREY));
    pre.color_table = Some(ColorTable { colors: vec![GREY, GREY], transparent: None });
    let id = pre.layers[0].id;
    let pixels = pre.layers[0].surface().unwrap();
    let mut prior = Surface::new(PixelFormat::GRAY8);
    prior.write_interleaved(damage, &[0; 4]);
    prior.write_interleaved(Rect::new(far.x0, 3, far.x0 + 1, 4), &[1]);
    pre.color_indices = Some(ColorIndices { layer: id, pixels: pixels.clone(), indices: prior });
    let source = pre.layers[0].surface().unwrap();
    let mut source_indices = Surface::new(PixelFormat::GRAY8);
    source_indices.write_interleaved(damage, &[1; 4]);
    let mut after = pre.clone();
    super::record_painted_indices(&pre, &mut after, id, source, Some(&source_indices), Some((damage, vec![1.0; 4], 1.0, 0.5)), damage);

    let before_map = &pre.color_indices.as_ref().unwrap().indices;
    let after_map = &after.color_indices.as_ref().unwrap().indices;
    let far_coord = TileCoord::containing(far.x0, 0);
    let before_far = before_map.tiles().find(|(coord, _)| **coord == far_coord).unwrap().1;
    let after_far = after_map.tiles().find(|(coord, _)| **coord == far_coord).unwrap().1;
    assert!(Arc::ptr_eq(before_far, after_far), "a tile outside the stroke retains its indices without allocation or copying");
    assert_eq!(after_map.to_interleaved(damage), vec![1; 4]);
}

#[test]
fn the_first_recording_keeps_nearest_indices_outside_the_stroke() {
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;

    let pre = source_document(&[GREY, GREEN, BLUE]);
    let id = pre.layers[0].id;
    let source = pre.layers[0].surface().unwrap();
    let damage = Rect::new(4, 4, 6, 6);
    let mut source_indices = Surface::new(PixelFormat::GRAY8);
    source_indices.write_interleaved(damage, &[2; 4]);
    let mut after = pre.clone();
    super::record_painted_indices(&pre, &mut after, id, source, Some(&source_indices), Some((damage, vec![1.0; 4], 1.0, 0.5)), damage);

    let map = &after.color_indices.as_ref().unwrap().indices;
    assert_eq!(map.to_interleaved(damage), vec![2; 4]);
    assert_eq!(map.to_interleaved(Rect::new(30, 4, 31, 5)), vec![1]);
    assert_eq!(map.to_interleaved(Rect::new(60, 4, 61, 5)), vec![2]);
}

/// No opaque pixel is put on the transparent entry, which a later Color Table would clear: neither
/// by the first recording's lookup nor by an index the source had.
#[test]
fn history_brush_keeps_opaque_pixels_off_the_transparent_entry() {
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;

    // The layer's green is nearest the transparent entry, and the source's blue has its index.
    let mut pre = source_document(&[GREY, GREEN, BLUE]);
    let matte = ColorTable { colors: vec![GREY, BLUE, GREEN], transparent: Some(2) };
    let layer = pre.layers[0].clone();
    let (source, past_end, _) = crate::history_source::indexed_with_current_table(&pre, &layer, &matte, None).unwrap();
    assert!(!past_end);
    let blue = source.rgba(60, 4);
    assert_eq!([0, 1, 2].map(|c| (blue[c] * 255.0).round() as u8), BLUE, "index 2 is transparent now: the nearest opaque entry");

    pre.color_table = Some(matte);
    let damage = Rect::new(4, 4, 6, 6);
    let mut source_indices = Surface::new(PixelFormat::GRAY8);
    source_indices.write_interleaved(damage, &[0; 4]);
    let mut after = pre.clone();
    let painted = pre.layers[0].surface().unwrap();
    super::record_painted_indices(&pre, &mut after, layer.id, painted, Some(&source_indices), Some((damage, vec![1.0; 4], 1.0, 0.5)), damage);

    let map = &after.color_indices.as_ref().unwrap().indices;
    assert_ne!(map.to_interleaved(Rect::new(30, 4, 31, 5)), vec![2], "the green pixel is opaque");
}
