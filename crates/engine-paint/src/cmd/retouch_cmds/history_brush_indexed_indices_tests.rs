//! #17840: a History Brush source of an Indexed document stays usable after Image › Mode turns the
//! document into RGB and into Indexed Color again, and paints the source pixel's palette index in
//! the current colour table.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{ColorTable, Document, Size};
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
    let mut s = crate::session();
    let mut doc = Document::with_background("idx", Size::new(80, 80), ColorMode::Indexed, SampleType::U8, unit(GREY));
    doc.color_table = Some(ColorTable { colors: vec![GREY, GREEN, BLUE], transparent: None });
    {
        let surf = doc.layers[0].surface_mut().unwrap();
        for (from, color) in [(27, GREEN), (54, BLUE)] {
            let px = photocraft_raster::from_rgba(&surf.format(), [unit(color).c[0], unit(color).c[1], unit(color).c[2], 1.0]);
            (0..80).for_each(|y| (from..80).for_each(|x| surf.write_pixel(x, y, &px)));
        }
    }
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
    let mut s = converted_session(json!({"palette": "exact", "forced": "none"}));
    let table = s.active().unwrap().doc.color_table.clone().unwrap();
    assert_eq!(table.colors.len(), 1, "the red image has one colour");
    click(&mut s, 70).unwrap();
    assert_eq!(rgb8(&s, 70, 40), [0, 0, 0], "index 2 is past the end of the table");
}
