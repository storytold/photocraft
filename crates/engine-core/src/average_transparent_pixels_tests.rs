//! #30041: Average counts an empty pixel (alpha 0, nothing stored) as white, inside the layer's rectangle and outside
//! it, and leaves it empty. A transparent pixel that stores a colour still counts with that colour, and alpha never
//! weights the mean.

use serde_json::json;

use crate::Session;

const W: usize = 20;
const H: usize = 10;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "background": "transparent"})).unwrap();
    s
}

fn edit(s: &mut Session, f: impl FnOnce(&mut photocraft_raster::Surface)) {
    s.edit("pixels", |doc, active| {
        f(doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap());
        Ok(())
    })
    .unwrap();
}

fn pixels(s: &Session) -> Vec<f32> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(d.doc.bounds())
}

fn at(p: &[f32], x: usize, y: usize) -> [f32; 4] {
    let i = (y * W + x) * 4;
    [p[i], p[i + 1], p[i + 2], p[i + 3]]
}

fn bytes(p: [f32; 4]) -> [i32; 3] {
    [p[0], p[1], p[2]].map(|v| (v * 255.).round() as i32)
}

fn near(got: [i32; 3], want: [i32; 3], what: &str) {
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1), "{what}: got {got:?}, want {want:?}");
}

/// Opaque red at x 0 to 4, green at alpha 128 at x 5 to 9, nothing from x 10.
fn test_layer() -> Session {
    let mut s = session();
    edit(&mut s, |surface| {
        surface.fill_rect(photocraft_geom::Rect::new(0, 0, 5, H as i32), &[1., 0., 0., 1.]);
        surface.fill_rect(photocraft_geom::Rect::new(5, 0, 10, H as i32), &[0., 1., 0., 128. / 255.]);
    });
    s
}

fn average(s: &mut Session) {
    s.execute("filter.blur.average", json!({})).unwrap();
}

/// The colour of the layer's content after Average, and that alpha and the empty pixels were left as they were.
fn run_case(selection: Option<serde_json::Value>, want: [i32; 3], what: &str) {
    let mut s = test_layer();
    if let Some(rect) = selection {
        s.execute("select.rect", rect).unwrap();
    }
    let before = pixels(&s);
    average(&mut s);
    let after = pixels(&s);
    for (x, y) in [(0, 0), (4, 9)] {
        near(bytes(at(&after, x, y)), want, what);
    }
    for x in 0..W {
        assert_eq!(at(&after, x, 3)[3], at(&before, x, 3)[3], "{what}: alpha at {x}");
    }
    for x in 10..W {
        assert_eq!(at(&after, x, 3), at(&before, x, 3), "{what}: the empty pixel at {x} stays as it was");
    }
}

#[test]
fn the_reference_colours_of_the_test_layer() {
    run_case(None, [191, 191, 128], "no selection");
    run_case(Some(json!({"x": 0, "y": 0, "width": W, "height": H})), [191, 191, 128], "everything selected");
    run_case(Some(json!({"x": 0, "y": 0, "width": 10, "height": H})), [128, 128, 0], "content only");
}

#[test]
fn a_selection_of_the_green_and_the_empty_part_averages_both() {
    let mut s = test_layer();
    s.execute("select.rect", json!({"x": 5, "y": 0, "width": 10, "height": H})).unwrap();
    let before = pixels(&s);
    average(&mut s);
    let after = pixels(&s);
    near(bytes(at(&after, 7, 4)), [128, 255, 128], "green and empty");
    assert_eq!(at(&after, 2, 4), at(&before, 2, 4), "outside the selection");
}

#[test]
fn cleared_pixels_count_as_white() {
    let mut s = session();
    edit(&mut s, |surface| {
        surface.fill_rect(photocraft_geom::Rect::new(0, 0, 10, H as i32), &[0., 0., 1., 1.]);
        surface.fill_rect(photocraft_geom::Rect::new(10, 0, 20, H as i32), &[0., 0., 0., 0.]);
    });
    average(&mut s);
    near(bytes(at(&pixels(&s), 3, 3)), [128, 128, 255], "left half blue, right half cleared");
}

#[test]
fn a_hole_inside_the_content_counts_as_white_not_black() {
    let mut s = session();
    edit(&mut s, |surface| {
        surface.fill_rect(photocraft_geom::Rect::new(0, 0, 20, 10), &[0., 0., 0., 1.]);
        surface.fill_rect(photocraft_geom::Rect::new(5, 2, 15, 8), &[0., 0., 0., 0.]);
    });
    average(&mut s);
    // 60 of 200 pixels are the hole: white.
    near(bytes(at(&pixels(&s), 1, 1)), [77, 77, 77], "black layer with a hole");
}

/// A transparent pixel that stores a colour (an opened PNG) counts with it: see docs/average-filter.md.
#[test]
fn a_transparent_pixel_that_stores_a_colour_counts_with_that_colour() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "background": "transparent"})).unwrap();
    edit(&mut s, |surface| {
        surface.write_pixel(0, 0, &[1., 0., 0., 1.]);
        surface.write_pixel(1, 0, &[0., 0., 1., 0.]);
    });
    average(&mut s);
    let d = s.active().unwrap();
    let after = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(d.doc.bounds());
    near(bytes([after[0], after[1], after[2], 1.]), [128, 0, 128], "left");
    assert_eq!((after[3], after[7]), (1., 0.));
}

#[test]
fn an_opaque_layer_is_averaged_as_before() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 10, "background": "white"})).unwrap();
    edit(&mut s, |surface| surface.fill_rect(photocraft_geom::Rect::new(0, 0, 10, 10), &[0., 0., 0., 1.]));
    average(&mut s);
    let d = s.active().unwrap();
    let after = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(d.doc.bounds());
    assert!(after.chunks(after.len() / 200).all(|p| p[..3].iter().all(|v| (v * 255. - 128.).abs() <= 1.)), "half black, half white");
}
