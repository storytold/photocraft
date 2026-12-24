//! #17538: in an Indexed Color document the Info panel's RGB readout has an Idx row with the
//! Color Table index of the pixel under the pointer, blank off the canvas like R / G / B; other
//! document modes have no Idx row.

use serde_json::json;

use super::readings;
use crate::PhotocraftApp;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];

/// A white 16 x 4 document with red, green and blue bars over x 0..4, 4..8 and 8..12 (white
/// from x 12), still in RGB.
fn bars() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 4, "background": "white"})).unwrap();
    app.session
        .edit("bars", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for (at, c) in [RED, GREEN, BLUE].into_iter().enumerate() {
                let x = at as i32 * 4;
                surf.fill_rect(photocraft_geom::Rect::new(x, 0, x + 4, 4), &c.map(|v| f32::from(v) / 255.0).into_iter().chain([1.0]).collect::<Vec<_>>());
            }
            Ok(())
        })
        .unwrap();
    app
}

fn to_indexed(app: &mut PhotocraftApp) {
    app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
}

/// The Color Table's entry for `c`, looked up in the document's table.
fn entry(app: &PhotocraftApp, c: [u8; 3]) -> u8 {
    let table = app.session.active().unwrap().doc.color_table.clone().unwrap();
    u8::try_from(table.colors.iter().position(|e| *e == c).expect("an entry of that colour")).unwrap()
}

fn idx_at(app: &mut PhotocraftApp, at: Option<[f64; 2]>) -> Option<Option<u8>> {
    app.hover_doc = at;
    readings(app, &[]).index
}

#[test]
fn an_indexed_document_shows_the_palette_index_under_the_pointer() {
    let mut app = bars();
    to_indexed(&mut app);
    for (x, c) in [(1.5, RED), (5.5, GREEN), (9.5, BLUE), (14.5, WHITE)] {
        assert_eq!(idx_at(&mut app, Some([x, 1.5])), Some(Some(entry(&app, c))), "the {c:?} pixel at x {x}");
    }
    // Off the canvas the row stays with a dash, like R / G / B.
    assert_eq!(idx_at(&mut app, None), Some(None));
    assert_eq!(readings(&mut app, &[]).color, None, "R / G / B are blank there too");
}

#[test]
fn two_entries_of_one_colour_keep_their_own_index() {
    let mut app = bars();
    to_indexed(&mut app);
    // Give the later of two bars' entries the earlier one's colour: by colour alone the later
    // bar would read the earlier index.
    let mut bars = [(1.5, entry(&app, RED)), (5.5, entry(&app, GREEN)), (9.5, entry(&app, BLUE))];
    bars.sort_by_key(|&(_, i)| i);
    let [(_, first), _, (later_x, later)] = bars;
    let colour = app.session.active().unwrap().doc.color_table.as_ref().unwrap().colors[usize::from(first)];
    let hex = format!("#{:02x}{:02x}{:02x}", colour[0], colour[1], colour[2]);
    app.run("image.mode.colorTable", json!({"entries": {later.to_string(): hex}})).unwrap();
    assert_eq!(idx_at(&mut app, Some([later_x, 1.5])), Some(Some(later)));
}

#[test]
fn other_document_modes_have_no_idx_row() {
    let mut app = bars();
    assert_eq!(idx_at(&mut app, Some([1.5, 1.5])), None, "RGB");
    app.run("image.mode.grayscale", json!({})).unwrap();
    assert_eq!(idx_at(&mut app, Some([1.5, 1.5])), None, "Grayscale");
    assert_eq!(idx_at(&mut app, None), None, "nor off the canvas");
}
