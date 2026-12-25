//! #31289: with a selection Offset still moves the whole canvas, and the selection only decides which pixels change.

use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use crate::Session;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 40, y1: 20 };

/// A document whose active layer has another colour in each pixel: its red tells the column, its green the row.
fn session(background: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "background": "white"})).unwrap();
    if !background {
        s.execute("layer.new.layer", json!({})).unwrap();
    }
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, y) in pixels() {
            surface.write_pixel(x, y, &[x as f32 * 6.0 / 255.0, y as f32 * 12.0 / 255.0, 0.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn pixels() -> impl Iterator<Item = (i32, i32)> {
    (CANVAS.y0..CANVAS.y1).flat_map(|y| (CANVAS.x0..CANVAS.x1).map(move |x| (x, y)))
}

fn layer(s: &Session) -> &Surface {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap()
}

/// Selects by coverage: 1 is selected, 0 is not.
fn select(s: &mut Session, coverage: impl Fn(i32, i32) -> f32) {
    s.execute("select.all", json!({})).unwrap();
    s.edit("selection", |doc, _| {
        let selection = doc.selection.as_mut().unwrap();
        for (x, y) in pixels() {
            selection.write_pixel(x, y, &[coverage(x, y)]);
        }
        Ok(())
    })
    .unwrap();
}

fn offset(s: &mut Session, areas: &str) {
    s.execute("filter.other.offset", json!({"horizontal": 5, "vertical": 2, "undefinedAreas": areas})).unwrap();
}

#[test]
fn a_selection_shows_the_offset_of_the_whole_canvas() {
    // A rectangle, a triangle, and a rectangle with soft sides.
    let shapes: [fn(i32, i32) -> f32; 3] = [
        |x, y| f32::from((10..30).contains(&x) && (5..15).contains(&y)),
        |x, y| f32::from(y >= 4 && x >= 8 && x - 8 < 2 * (y - 4)),
        |x, y| if (5..15).contains(&y) { ((x - 8) as f32 / 8.0).min((32 - x) as f32 / 8.0).clamp(0.0, 1.0) } else { 0.0 },
    ];
    for background in [false, true] {
        for areas in ["wrap", "repeat", "transparent"] {
            let mut whole = session(background);
            let before = layer(&whole).clone();
            offset(&mut whole, areas);
            for (shape, coverage) in shapes.iter().enumerate() {
                let mut s = session(background);
                select(&mut s, coverage);
                offset(&mut s, areas);
                let (after, whole) = (layer(&s), layer(&whole));
                for (x, y) in pixels() {
                    let (got, old, moved) = (after.pixel(x, y), before.pixel(x, y), whole.pixel(x, y));
                    let what = format!("background {background}, {areas}, shape {shape}, ({x}, {y})");
                    let part = coverage(x, y);
                    if part == 0.0 {
                        assert_eq!(got, old, "{what} is not selected");
                    } else if part == 1.0 {
                        assert_eq!(got, moved, "{what}");
                    } else if moved[3] == 1.0 {
                        // Soft sides mix as before.
                        let mixed = |c: usize| old[c] + (moved[c] - old[c]) * part;
                        assert!((0..4).all(|c| (got[c] - mixed(c)).abs() < 0.01), "{what}: {got:?}");
                    }
                }
            }
        }
    }
}

/// The measured case: (10, 5) takes (5, 3), which is not selected.
#[test]
fn a_selected_pixel_takes_one_from_outside_the_selection() {
    for areas in ["wrap", "repeat", "transparent"] {
        let mut s = session(false);
        let source = layer(&s).pixel(5, 3);
        s.execute("select.rect", json!({"x": 10, "y": 5, "width": 20, "height": 10})).unwrap();
        offset(&mut s, areas);
        assert_eq!(layer(&s).pixel(10, 5), source, "{areas}");
    }
}

/// Without its source a smart object is filtered from the pixels it shows.
#[test]
fn a_smart_object_without_its_source_does_the_same() {
    use photocraft_doc::{LayerContent, SmartObject, SmartSource};
    fn smart(s: &mut Session, change: impl FnOnce(&mut SmartObject)) {
        s.edit("smart object", |doc, active| {
            let LayerContent::Smart(smart) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
            change(smart);
            Ok(())
        })
        .unwrap();
    }
    let mut s = session(false);
    let source = layer(&s).pixel(5, 3);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    smart(&mut s, |object| object.source = SmartSource::Linked { path: String::new() });
    s.execute("select.rect", json!({"x": 10, "y": 5, "width": 20, "height": 10})).unwrap();
    offset(&mut s, "wrap");
    smart(&mut s, |object| assert_eq!(object.cache.as_ref().unwrap().pixel(10, 5), source));
}
