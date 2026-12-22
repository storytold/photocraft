//! #26482: Save for Web's colour reductions Black - White, Grayscale and Custom, as `file.export.saveForWebLegacy` takes
//! them by name (`"palette"`), so the automation interface can choose what the dialog's list offers.

use super::*;
use crate::Session;
use photocraft_doc::{Layer, Size};
use photocraft_geom::Rect;

const COMMAND: &str = "file.export.saveForWebLegacy";

/// Opaque columns of colour and grey, one pixel wide.
const COLOURS: [[f32; 3]; 8] =
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0, 0.0], [0.25, 0.25, 0.25], [0.6, 0.6, 0.6], [1.0, 1.0, 1.0], [0.0, 0.0, 0.0]];

fn session() -> Session {
    let mut s = crate::session();
    let mut doc = photocraft_doc::Document::new("colours", Size::new(8, 2), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let fmt = doc.pixel_format();
    let mut layer = Layer::raster("Pixels", fmt);
    let surface = layer.surface_mut().unwrap();
    for (x, [r, g, b]) in (0i32..).zip(COLOURS) {
        surface.fill_rect(Rect::new(x, 0, x + 1, 2), &photocraft_raster::from_rgba(&fmt, [r, g, b, 1.0]));
    }
    doc.layers.push(layer);
    s.add_document(doc, None);
    s
}

/// The colour table of a GIF estimate with `extra` on top of 16 colours, no dither and no transparency.
fn table(s: &mut Session, extra: Value) -> Result<Vec<[u8; 3]>> {
    let mut p = json!({"format": "gif", "colors": 16, "dither": "none", "transparency": false});
    for (key, value) in extra.as_object().unwrap() {
        p[key] = value.clone();
    }
    let r = s.execute(COMMAND, p)?;
    let byte = |hex: &str, at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap();
    Ok(r["colorTable"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().trim_start_matches('#')).map(|h| [byte(h, 0), byte(h, 2), byte(h, 4)]).collect())
}

#[test]
fn black_white_is_a_table_of_black_and_white() {
    let mut table = table(&mut session(), json!({"palette": "blackWhite"})).unwrap();
    table.sort_unstable();
    assert_eq!(table, [[0, 0, 0], [255, 255, 255]]);
}

#[test]
fn grayscale_is_a_table_of_greys_only() {
    let table = table(&mut session(), json!({"palette": "grayscale"})).unwrap();
    assert!(table.iter().all(|[r, g, b]| r == g && g == b), "greys only: {table:?}");
    assert!((3..=16).contains(&table.len()), "greys between black and white, within Colors: {table:?}");
}

#[test]
fn custom_is_the_given_table_and_needs_one() {
    let mut s = session();
    let given = json!(["#ff0000", "#00ff00", "#0000ff", "#ffffff"]);
    let table = table(&mut s, json!({"palette": "custom", "colorTable": given})).unwrap();
    assert_eq!(table, [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]]);
    let refused = self::table(&mut s, json!({"palette": "custom"})).unwrap_err().to_string();
    assert!(refused.contains("colorTable"), "{refused}");
}

#[test]
fn the_new_tables_keep_their_names_when_remembered() {
    for name in ["blackWhite", "grayscale"] {
        let st = WebSettings::from_params(&json!({"format": "gif", "palette": name}), COMMAND).unwrap();
        assert_eq!(st.to_params()["palette"], name, "presets and the remembered settings name the table");
    }
}
