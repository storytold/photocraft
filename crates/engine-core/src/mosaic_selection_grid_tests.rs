//! #31132: Mosaic anchors its cells at the document origin even with a selection: a selection
//! limits which pixels the filter writes (its mask) and averages (its bounding rectangle), not
//! where the cells start. A cell cut by the selection's bounds averages only the part inside
//! them, so colours outside the bounds never leak into it.

use std::sync::Arc;

use photocraft_doc::LayerId;
use serde_json::json;

use crate::Session;

const MOSAIC: &str = "filter.pixelate.mosaic";

/// A 120 x 40 document with one pixel layer: grey (128) left of x 64, orange (255,128,0) from x 64.
/// The document's cell grid for cell size 12 starts at x 0, so cell x 60..71 straddles both colours
/// and its mean is (213, 128, 43).
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 40, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    let paint = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        let surface = doc.layer_mut(paint).unwrap().surface_mut().unwrap();
        surface.fill_rect(photocraft_geom::Rect::new(0, 0, 64, 40), &[0.5, 0.5, 0.5, 1.0]);
        surface.fill_rect(photocraft_geom::Rect::new(64, 0, 120, 40), &[1.0, 0.5, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    (s, paint)
}

fn pixel(s: &Session, layer: LayerId, x: i32, y: i32) -> [u8; 4] {
    let st = s.active().unwrap();
    let l = st.doc.layer(layer).unwrap();
    let mut row = vec![[0u8; 4]; 1];
    l.surface().unwrap().read_rgba8_into(photocraft_geom::Rect::new(x, y, x + 1, y + 1), &mut row);
    row[0]
}

fn doc(s: &Session) -> Arc<photocraft_doc::Document> {
    s.active().unwrap().doc.clone()
}

fn run(s: &mut Session, params: serde_json::Value) {
    s.execute(MOSAIC, params).unwrap();
}

const MEAN: [u8; 4] = [213, 128, 43, 255];
const GREY: [u8; 4] = [128, 128, 128, 255];
const ORANGE: [u8; 4] = [255, 128, 0, 255];

/// Select x 58..=76 and y 0..=19 for the measured Mosaic case.
fn issue_selection(s: &mut Session, paint: LayerId) {
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("select.rect", json!({"x": 58, "y": 0, "width": 19, "height": 20})).unwrap();
}

#[test]
fn the_selected_cells_use_the_document_grid_and_only_selected_pixels_change() {
    let (mut s, paint) = session();
    let before = doc(&s);
    issue_selection(&mut s, paint);
    run(&mut s, json!({"cellSize": 12}));

    // The document cell at x 60..=71, y 0..=11 has mean (213, 128, 43).
    for y in 0..12 {
        for x in 60..72 {
            assert_eq!(pixel(&s, paint, x, y), MEAN, "({x},{y}) in the mixed-colour cell");
        }
    }
    // The selected columns x 58..=59 lie in the grey cell x 48..=59, and x 72..=76 lie in the
    // orange cell x 72..=83. Both cells are uniform, so those columns keep their colours.
    for y in 0..12 {
        assert_eq!(pixel(&s, paint, 58, y), GREY, "x 58 inside the selection, a grey cell");
        assert_eq!(pixel(&s, paint, 59, y), GREY, "x 59 inside the selection, a grey cell");
        assert_eq!(pixel(&s, paint, 72, y), ORANGE, "x 72 inside the selection, an orange cell");
        assert_eq!(pixel(&s, paint, 76, y), ORANGE, "x 76 inside the selection, an orange cell");
    }
    // Rows at y >= 20 are outside the selection and keep their colour, also where a cell straddles
    // the boundary (x 60..63 stays grey, x 64..71 stays orange there).
    let after = doc(&s);
    let (b, a) = (before.layer(paint).unwrap(), after.layer(paint).unwrap());
    let (bs, as_) = (b.surface().unwrap(), a.surface().unwrap());
    let mut row_b = vec![[0u8; 4]; 120];
    let mut row_a = vec![[0u8; 4]; 120];
    for y in 0..40 {
        bs.read_rgba8_into(photocraft_geom::Rect::new(0, y, 120, y + 1), &mut row_b);
        as_.read_rgba8_into(photocraft_geom::Rect::new(0, y, 120, y + 1), &mut row_a);
        for x in 0..120 {
            let selected = (58..77).contains(&x) && y < 20;
            if !selected {
                assert_eq!(row_a[x as usize], row_b[x as usize], "({x},{y}) outside the selection is unchanged");
            }
        }
    }
}

#[test]
fn the_direct_run_and_the_smart_filter_route_give_the_same_pixels() {
    let (mut s, paint) = session();
    issue_selection(&mut s, paint);
    run(&mut s, json!({"cellSize": 12}));
    let direct: Vec<[u8; 4]> = (0..40).flat_map(|y| (0..120).map(move |x| (x, y))).map(|(x, y)| pixel(&s, paint, x, y)).collect();

    for cache_only in [false, true] {
        let (mut s, paint) = session();
        issue_selection(&mut s, paint);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let smart_layer = s.active().unwrap().active_layer.unwrap();
        if cache_only {
            s.edit("Make linked source unavailable", |doc, _| {
                let photocraft_doc::LayerContent::Smart(sm) = &mut doc.layer_mut(smart_layer).unwrap().content else {
                    panic!("expected a Smart Object");
                };
                sm.source = photocraft_doc::SmartSource::Linked { path: String::new() };
                Ok(())
            })
            .unwrap();
        }
        run(&mut s, json!({"cellSize": 12}));
        let smart: Vec<[u8; 4]> = (0..40).flat_map(|y| (0..120).map(move |x| (x, y))).map(|(x, y)| pixel(&s, smart_layer, x, y)).collect();
        assert_eq!(direct, smart, "the direct run and the smart filter route agree on every pixel (cache only: {cache_only})");
        assert_eq!(smart[2 * 120 + 65], MEAN, "the straddling cell takes the canvas-cell mean");
    }
}

#[test]
fn a_cell_cut_by_the_selection_averages_only_its_selected_pixels() {
    // x 60..=63, y 0..=11 is the grey part of the mixed cell x 60..=71: the unselected orange
    // columns x 64..=71 must not leak into its average, on the direct and the cache-only route.
    let select = |s: &mut Session, paint: LayerId| {
        s.execute("layer.select", json!({"layer": paint.0})).unwrap();
        s.execute("select.rect", json!({"x": 60, "y": 0, "width": 4, "height": 12})).unwrap();
    };
    let (mut s, paint) = session();
    select(&mut s, paint);
    run(&mut s, json!({"cellSize": 12}));
    let direct: Vec<[u8; 4]> = (0..40).flat_map(|y| (0..120).map(move |x| (x, y))).map(|(x, y)| pixel(&s, paint, x, y)).collect();
    for y in 0..12 {
        for x in 60..64 {
            assert_eq!(pixel(&s, paint, x, y), GREY, "({x},{y}) selected grey stays grey");
        }
        assert_eq!(pixel(&s, paint, 64, y), ORANGE, "({},{y}) unselected stays orange", 64);
    }

    let (mut s, paint) = session();
    select(&mut s, paint);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart_layer = s.active().unwrap().active_layer.unwrap();
    s.edit("Make linked source unavailable", |doc, _| {
        let photocraft_doc::LayerContent::Smart(sm) = &mut doc.layer_mut(smart_layer).unwrap().content else {
            panic!("expected a Smart Object");
        };
        sm.source = photocraft_doc::SmartSource::Linked { path: String::new() };
        Ok(())
    })
    .unwrap();
    run(&mut s, json!({"cellSize": 12}));
    let cached: Vec<[u8; 4]> = (0..40).flat_map(|y| (0..120).map(move |x| (x, y))).map(|(x, y)| pixel(&s, smart_layer, x, y)).collect();
    assert_eq!(direct, cached, "the cache-only route averages the selected part of a cut cell too");
}

#[test]
fn neighbouring_selections_meeting_on_a_cell_border_equal_one_run_on_both() {
    // The selections x 6..=59 and x 60..=94 meet at the cell border x 60 and together cover
    // exactly x 6..=94.
    let (mut s, paint) = session();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("select.rect", json!({"x": 6, "y": 0, "width": 54, "height": 40})).unwrap();
    run(&mut s, json!({"cellSize": 12}));
    s.execute("select.rect", json!({"x": 60, "y": 0, "width": 35, "height": 40})).unwrap();
    run(&mut s, json!({"cellSize": 12}));
    let two: Vec<[u8; 4]> = (0..40).flat_map(|y| (0..120).map(move |x| (x, y))).map(|(x, y)| pixel(&s, paint, x, y)).collect();

    let (mut s, paint) = session();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("select.rect", json!({"x": 6, "y": 0, "width": 89, "height": 40})).unwrap();
    run(&mut s, json!({"cellSize": 12}));
    let one: Vec<[u8; 4]> = (0..40).flat_map(|y| (0..120).map(move |x| (x, y))).map(|(x, y)| pixel(&s, paint, x, y)).collect();
    assert_eq!(two, one, "two runs on neighbouring selections equal one run on their union");
    assert_eq!(two[2 * 120 + 65], MEAN, "the cell x 60..=71 spans both colours");
}

#[test]
fn no_selection_behaves_as_before() {
    let (mut s, paint) = session();
    run(&mut s, json!({"cellSize": 12}));
    let no_sel: Vec<[u8; 4]> = (0..40).flat_map(|y| (0..120).map(move |x| (x, y))).map(|(x, y)| pixel(&s, paint, x, y)).collect();
    assert_eq!(no_sel[2 * 120 + 65], MEAN, "the document grid cell straddles the boundary");

    let (mut s, paint) = session();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 120, "height": 40})).unwrap();
    run(&mut s, json!({"cellSize": 12}));
    let whole: Vec<[u8; 4]> = (0..40).flat_map(|y| (0..120).map(move |x| (x, y))).map(|(x, y)| pixel(&s, paint, x, y)).collect();
    assert_eq!(no_sel, whole, "a selection of the whole canvas gives the same mosaic");
}
