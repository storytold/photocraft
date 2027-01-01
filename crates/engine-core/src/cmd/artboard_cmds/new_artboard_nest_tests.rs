//! New Artboard's OK (`nestLayers`, #25788) moves the visible, not fully locked top-level layers
//! the board meets into it, empty pixel layers at its bottom, and the Background as "Layer 0".

use super::*;
use photocraft_geom::Rect;

/// 800 x 600 with the white Background, a pixel layer "Red" at 100,100 to 300,250 and a pixel
/// layer "Blue" at 500,300 to 700,500 above it (the active layer).
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    add(&mut s, "Red", [1.0, 0.0, 0.0, 1.0], Rect::new(100, 100, 300, 250));
    add(&mut s, "Blue", [0.0, 0.0, 1.0, 1.0], Rect::new(500, 300, 700, 500));
    s
}

/// Adds a top-level pixel layer `name` filled with `rgba` over `r`, made the active layer.
fn add(s: &mut Session, name: &str, rgba: [f32; 4], r: Rect) -> LayerId {
    s.edit(name, |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster(name, fmt);
        l.surface_mut().unwrap().fill_rect(r, &photocraft_raster::from_rgba(&fmt, rgba));
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

/// Adds a top-level layer made by `make` from the document's pixel format, leaving the active layer as it is.
fn add_layer(s: &mut Session, make: impl FnOnce(PixelFormat) -> Layer) -> LayerId {
    s.edit("Add", |doc, _| {
        let l = make(doc.pixel_format());
        Ok(doc.insert_above(None, l))
    })
    .unwrap()
}

fn filled(name: &str, fmt: PixelFormat, r: Rect) -> Layer {
    let mut l = Layer::raster(name, fmt);
    l.surface_mut().unwrap().fill_rect(r, &photocraft_raster::from_rgba(&fmt, [0.0, 1.0, 0.0, 1.0]));
    l
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// Names bottom to top.
fn names(layers: &[Layer]) -> Vec<&str> {
    layers.iter().map(|l| l.name.as_str()).collect()
}

fn board<'a>(s: &'a Session, r: &Value) -> &'a Layer {
    doc(s).layer(LayerId(r["layer"].as_u64().unwrap())).unwrap()
}

fn kids<'a>(s: &'a Session, r: &Value) -> Vec<&'a str> {
    names(board(s, r).children().unwrap())
}

fn new_board(s: &mut Session, name: &str, rect: [i32; 4]) -> Value {
    s.execute("layer.new.artboard", json!({"name": name, "rect": rect, "nestLayers": true})).unwrap()
}

#[test]
fn the_test_document_nests_blue_and_layer_0_and_red_stays_outside() {
    let mut s = session();
    let before = s.active().unwrap().history.entries().len();
    let r = new_board(&mut s, "My Board", [250, 264, 300, 72]);
    // Blue only touches the board's corner (500-700 x 300-500 against 250-550 x 264-336): enough.
    assert_eq!(kids(&s, &r), ["Layer 0", "Blue"]);
    assert_eq!(names(&doc(&s).layers), ["Red", "My Board"]);
    assert!(doc(&s).background().is_none());
    // Nested layers keep their pixels where they were.
    let blue = board(&s, &r).children().unwrap().last().unwrap();
    assert_eq!(blue.surface().unwrap().rgba(600, 400), [0.0, 0.0, 1.0, 1.0]);
    let entries = s.active().unwrap().history.entries();
    assert_eq!(entries.len(), before + 1, "one history step");
    assert_eq!(entries.last().map(String::as_str), Some("New Artboard"));
}

#[test]
fn a_small_board_over_the_background_alone_takes_only_layer_0() {
    let mut s = session();
    let r = new_board(&mut s, "Small", [398, 298, 4, 4]);
    assert_eq!(kids(&s, &r), ["Layer 0"]);
    assert_eq!(names(&doc(&s).layers), ["Red", "Blue", "Small"]);
}

#[test]
fn a_board_over_the_whole_canvas_takes_everything_in_order() {
    let mut s = session();
    let r = new_board(&mut s, "All", [0, 0, 800, 600]);
    assert_eq!(kids(&s, &r), ["Layer 0", "Red", "Blue"]);
    assert_eq!(names(&doc(&s).layers), ["All"]);
}

#[test]
fn a_board_off_the_canvas_meets_nothing_and_the_background_stays() {
    let mut s = session();
    let r = new_board(&mut s, "Away", [900, 0, 100, 100]);
    assert!(kids(&s, &r).is_empty());
    assert!(doc(&s).background().is_some());
    assert!(doc(&s).layers.iter().any(|l| l.name == "Red") && doc(&s).layers.iter().any(|l| l.name == "Blue"));
}

#[test]
fn a_one_colour_background_becomes_a_solid_fill_of_that_colour() {
    for rgba in [[1.0, 1.0, 1.0, 1.0], [128.0 / 255.0, 64.0 / 255.0, 32.0 / 255.0, 1.0]] {
        let mut s = session();
        s.edit("Paint", |doc, _| {
            let fmt = doc.pixel_format();
            let canvas = doc.bounds();
            doc.background_mut().unwrap().surface_mut().unwrap().fill_rect(canvas, &photocraft_raster::from_rgba(&fmt, rgba));
            Ok(())
        })
        .unwrap();
        let seen = doc(&s).background().unwrap().surface().unwrap().rgba(10, 10);
        let r = new_board(&mut s, "B", [0, 0, 800, 600]);
        let layer_0 = board(&s, &r).children().unwrap().first().unwrap();
        assert_eq!(layer_0.name, "Layer 0");
        let LayerContent::Fill(Fill::Solid(c)) = &layer_0.content else { panic!("Layer 0 is not a Solid Color fill: {}", layer_0.content.kind_name()) };
        let got = c.to_rgb();
        assert!(got.iter().zip(&seen[..3]).all(|(a, b)| (a - b).abs() < 1e-4), "{got:?} against {seen:?}");
        assert!(!layer_0.locks.position && !layer_0.locks.transparency);
    }
}

/// A Background that is one colour over the canvas but keeps other pixels outside it (a crop with
/// Delete Cropped Pixels off) stays a pixel layer, so those pixels are still there.
#[test]
fn a_background_with_pixels_kept_outside_the_canvas_stays_a_pixel_layer() {
    let mut s = session();
    s.edit("Paint", |doc, _| {
        let fmt = doc.pixel_format();
        doc.background_mut().unwrap().surface_mut().unwrap().fill_rect(Rect::new(820, 10, 840, 30), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]));
        Ok(())
    })
    .unwrap();
    let r = new_board(&mut s, "B", [0, 0, 800, 600]);
    let layer_0 = board(&s, &r).children().unwrap().first().unwrap();
    assert_eq!(layer_0.name, "Layer 0");
    let px = layer_0.surface().expect("a pixel layer");
    assert_eq!(px.rgba(830, 20), [0.0, 0.0, 1.0, 1.0]);
}

/// The same through the commands: a crop that keeps the cropped pixels shows only white, and the
/// Background made again by both locks still holds the coloured pixels the crop hid.
#[test]
fn a_cropped_background_keeps_the_pixels_the_crop_hid() {
    let mut s = session();
    s.edit("Paint", |doc, _| {
        let fmt = doc.pixel_format();
        doc.background_mut()
            .unwrap()
            .surface_mut()
            .unwrap()
            .fill_rect(Rect::new(600, 400, 700, 500), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]));
        Ok(())
    })
    .unwrap();
    s.execute("image.crop", json!({"x": 0, "y": 0, "width": 400, "height": 300, "deleteCroppedPixels": false})).unwrap();
    let bottom = doc(&s).layers[0].id;
    s.execute("layer.select", json!({"layer": bottom.0})).unwrap();
    s.execute("layer.lockLayers", json!({"transparency": true, "position": true})).unwrap();
    assert_eq!(doc(&s).background().map(|l| l.id), Some(bottom), "the bottom raster is the Background again");
    let r = new_board(&mut s, "B", [0, 0, 400, 300]);
    let layer_0 = board(&s, &r).children().unwrap().first().unwrap();
    assert_eq!(layer_0.name, "Layer 0");
    let px = layer_0.surface().expect("a pixel layer, not a fill that drops the hidden pixels");
    assert_eq!(px.rgba(650, 450), [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn a_background_with_varied_pixels_becomes_a_pixel_layer_with_its_pixels() {
    let mut s = session();
    s.edit("Paint", |doc, _| {
        let fmt = doc.pixel_format();
        doc.background_mut().unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 20, 20), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    let r = new_board(&mut s, "B", [0, 0, 800, 600]);
    let layer_0 = board(&s, &r).children().unwrap().first().unwrap();
    assert_eq!(layer_0.name, "Layer 0");
    let px = layer_0.surface().expect("a pixel layer");
    assert_eq!(px.rgba(15, 15), [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(px.rgba(400, 300), [1.0, 1.0, 1.0, 1.0]);
}

#[test]
fn hidden_and_fully_locked_layers_stay_outside_position_and_pixel_locked_go_in() {
    let mut s = session();
    let inside = Rect::new(300, 300, 400, 400);
    add_layer(&mut s, |fmt| {
        let mut l = filled("Hidden", fmt, inside);
        l.visible = false;
        l
    });
    add_layer(&mut s, |fmt| {
        let mut l = filled("Locked", fmt, inside);
        l.locks.all = true;
        l
    });
    add_layer(&mut s, |fmt| {
        let mut l = filled("Position", fmt, inside);
        l.locks.position = true;
        l
    });
    add_layer(&mut s, |fmt| {
        let mut l = filled("Pixels", fmt, inside);
        l.locks.pixels = true;
        l
    });
    let r = new_board(&mut s, "B", [250, 250, 200, 200]);
    let inner = kids(&s, &r);
    assert!(inner.contains(&"Position") && inner.contains(&"Pixels"), "{inner:?}");
    let top = names(&doc(&s).layers);
    assert!(top.contains(&"Hidden") && top.contains(&"Locked"), "{top:?}");
    assert!(!inner.contains(&"Hidden") && !inner.contains(&"Locked"), "{inner:?}");
}

#[test]
fn a_group_goes_in_whole_and_empty_layers_go_to_the_bottom() {
    let mut s = session();
    add_layer(&mut s, |fmt| Layer::group("G", vec![filled("In", fmt, Rect::new(300, 300, 320, 320)), filled("Out", fmt, Rect::new(10, 500, 20, 510))]));
    // Above everything, not active, and drawn nowhere: it still goes in, at the board's bottom.
    add_layer(&mut s, |fmt| Layer::raster("Empty", fmt));
    let r = new_board(&mut s, "B", [250, 250, 200, 200]);
    let inner = kids(&s, &r);
    assert_eq!(inner.first(), Some(&"Empty"), "{inner:?}");
    let group = board(&s, &r).children().unwrap().iter().find(|l| l.name == "G").expect("the group is in the board");
    assert_eq!(names(group.children().unwrap()), ["In", "Out"]);
    let out = &group.children().unwrap()[1];
    assert_eq!(out.surface().unwrap().rgba(15, 505), [0.0, 1.0, 0.0, 1.0], "no offset");
}

#[test]
fn one_undo_restores_the_original_tree() {
    let mut s = session();
    let ids: Vec<LayerId> = doc(&s).layers.iter().map(|l| l.id).collect();
    new_board(&mut s, "My Board", [250, 264, 300, 72]);
    s.undo();
    let d = doc(&s);
    assert_eq!(names(&d.layers), ["Background", "Red", "Blue"]);
    assert_eq!(d.layers.iter().map(|l| l.id).collect::<Vec<_>>(), ids);
    let bg = d.background().expect("the Background is back");
    assert!(bg.locks.position && bg.locks.transparency);
    assert!(d.artboards().is_empty());
}

#[test]
fn without_the_param_the_board_stays_empty_as_before() {
    let mut s = session();
    let r = s.execute("layer.new.artboard", json!({"name": "My Board", "rect": [250, 264, 300, 72]})).unwrap();
    assert!(kids(&s, &r).is_empty());
    assert!(doc(&s).background().is_some());
}

#[test]
fn a_non_boolean_nest_layers_is_an_error_and_changes_nothing() {
    let mut s = session();
    let n = s.active().unwrap().history.entries().len();
    assert!(s.execute("layer.new.artboard", json!({"rect": [0, 0, 10, 10], "nestLayers": "yes"})).is_err());
    assert_eq!(s.active().unwrap().history.entries().len(), n);
    assert!(doc(&s).artboards().is_empty());
}

/// A pixel layer whose default pixel is opaque (an opened flat image made a layer) shows that
/// pixel over the whole canvas while storing no tiles for it: it counts as covering the canvas,
/// not as empty and not by its painted area alone.
#[test]
fn a_layer_with_an_opaque_default_pixel_covers_the_canvas() {
    let with_opaque = |paint: Option<Rect>| {
        let mut s = session();
        add_layer(&mut s, |fmt| {
            let mut surface = photocraft_raster::Surface::with_default(fmt, &[1.0, 1.0, 1.0, 1.0]);
            if let Some(r) = paint {
                surface.fill_rect(r, &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 0.0, 1.0]));
            }
            Layer::new("Opaque", LayerContent::Raster(surface))
        });
        s
    };
    // Painted in one corner only, the board elsewhere: its white still lies under the board.
    let mut s = with_opaque(Some(Rect::new(0, 0, 10, 10)));
    let r = new_board(&mut s, "B", [398, 298, 4, 4]);
    assert!(kids(&s, &r).contains(&"Opaque"), "{:?}", kids(&s, &r));
    // Untouched, and the board off the canvas: it does not meet the board, so it stays.
    let mut s = with_opaque(None);
    let r = new_board(&mut s, "Away", [900, 0, 100, 100]);
    assert!(kids(&s, &r).is_empty(), "{:?}", kids(&s, &r));
    assert!(names(&doc(&s).layers).contains(&"Opaque"));
}

/// A group goes in for such a layer inside it as well: the group is measured by its children.
#[test]
fn a_group_holding_a_layer_with_an_opaque_default_pixel_goes_in() {
    let mut s = session();
    add_layer(&mut s, |fmt| {
        let opaque = Layer::new("Opaque", LayerContent::Raster(photocraft_raster::Surface::with_default(fmt, &[1.0, 1.0, 1.0, 1.0])));
        Layer::group("Set", vec![opaque])
    });
    let r = new_board(&mut s, "B", [398, 298, 4, 4]);
    assert!(kids(&s, &r).contains(&"Set"), "{:?}", kids(&s, &r));
}

/// With `takeBackground` too, only the Background goes in as "Layer 0": once nesting has moved
/// it in, a hidden layer with the Background's locks left at the bottom is not taken for it.
#[test]
fn take_background_after_nesting_leaves_the_next_locked_layer_alone() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let hidden = add_layer(&mut s, |fmt| {
        let mut l = filled("Hidden", fmt, Rect::new(300, 300, 400, 400));
        l.visible = false;
        l.locks.transparency = true;
        l.locks.position = true;
        l
    });
    // The board goes right above the active layer, so with "Top" active the hidden layer is the
    // bottom of the stack once the Background has gone in.
    add(&mut s, "Top", [1.0, 0.0, 0.0, 1.0], Rect::new(100, 100, 300, 250));
    let r = s.execute("layer.new.artboard", json!({"name": "B", "rect": [0, 0, 800, 600], "nestLayers": true, "takeBackground": true})).unwrap();
    assert_eq!(kids(&s, &r), ["Layer 0", "Top"]);
    let d = doc(&s);
    assert_eq!(d.path_of(hidden).map(|p| p.len()), Some(1), "still at the top level");
    let l = d.layer(hidden).unwrap();
    assert_eq!(l.name, "Hidden");
    assert!(l.locks.transparency && l.locks.position);
}

/// A layer locked against auto-nesting stays where it is, as for the Move tool.
#[test]
fn a_layer_locked_against_auto_nesting_stays_outside() {
    let mut s = session();
    add_layer(&mut s, |fmt| {
        let mut l = filled("Kept", fmt, Rect::new(300, 300, 400, 400));
        l.locks.artboard = true;
        l
    });
    let r = new_board(&mut s, "B", [0, 0, 800, 600]);
    let inner = kids(&s, &r);
    assert!(!inner.contains(&"Kept") && inner.contains(&"Red"), "{inner:?}");
    assert!(names(&doc(&s).layers).contains(&"Kept"));
}

/// A group already at the nesting limit can't go one level deeper: it stays outside and the
/// board is still made, with the other layers in it.
#[test]
fn a_group_at_the_nesting_limit_stays_outside_and_the_board_is_made() {
    let mut s = session();
    add_layer(&mut s, |fmt| {
        let mut chain = filled("Leaf", fmt, Rect::new(300, 300, 400, 400));
        for _ in 0..photocraft_doc::MAX_GROUP_DEPTH {
            chain = Layer::group("Deep", vec![chain]);
        }
        chain
    });
    let r = new_board(&mut s, "B", [0, 0, 800, 600]);
    assert_eq!(kids(&s, &r), ["Layer 0", "Red", "Blue"]);
    assert!(names(&doc(&s).layers).contains(&"Deep"), "the deep group stays at the top level");
    assert!(doc(&s).max_group_depth() <= photocraft_doc::MAX_GROUP_DEPTH);
}
