//! #27052: a click, the hover target and the right-click list skip a layer where its clipping base,
//! its vector mask or the mask of a group around it hides it. A Move marquee goes by the layers'
//! bounds, hidden parts included. Both measured in the reference application.

use super::*;
use photocraft_doc::VectorMask;

fn id(v: &Value) -> LayerId {
    LayerId(v["layer"].as_u64().unwrap())
}

/// A new layer `name`, on top, filled over the given rectangle.
fn square(s: &mut Session, name: &str, [x, y, w, h]: [i32; 4]) -> LayerId {
    let l = id(&s.execute("layer.new.layer", json!({"name": name})).unwrap());
    s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
    s.execute("edit.fill", json!({"color": "#00aa44"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    l
}

fn change(s: &mut Session, f: impl FnOnce(&mut Document)) {
    s.edit("test", |doc, _| {
        f(doc);
        Ok(())
    })
    .unwrap();
}

/// 40×40 with, bottom to top: Background, Under (all of it), Base (0..10), Clip (all of it) clipped to Base.
fn clipped() -> (Session, LayerId, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let under = square(&mut s, "Under", [0, 0, 40, 40]);
    let base = square(&mut s, "Base", [0, 0, 10, 10]);
    let clip = square(&mut s, "Clip", [0, 0, 40, 40]);
    change(&mut s, |doc| doc.layer_mut(clip).unwrap().clipped = true);
    (s, under, base, clip)
}

/// What a click at (x, y) picks. The hover outline's target and the right-click list must agree.
fn pick(s: &mut Session, x: i32, y: i32) -> LayerId {
    let click = id(&s.execute("layer.pickAt", json!({"x": x, "y": y, "select": false, "moveAutoSelect": true})).unwrap());
    let list = s.execute("layer.pickAt", json!({"x": x, "y": y, "list": true})).unwrap();
    assert_eq!(id(&list["layers"][0]), click, "the list starts with the clicked layer");
    assert_eq!(move_auto_select_target(&s.active().unwrap().doc, x, y, false), Some(click), "the outline is on the clicked layer");
    click
}

fn marquee(s: &mut Session, [x, y, w, h]: [i32; 4]) -> Vec<LayerId> {
    let hits = s.execute("layer.selectInRect", json!({"x": x, "y": y, "width": w, "height": h, "moveAutoSelect": true})).unwrap();
    hits["layers"].as_array().unwrap().iter().filter_map(Value::as_u64).map(LayerId).collect()
}

/// A vector mask that shows only the left half of the document.
fn left_half() -> VectorMask {
    VectorMask::new(photocraft_vector::shapes::rect(0.0, 0.0, 20.0, 40.0))
}

#[test]
fn a_clipped_layer_is_picked_only_where_its_base_has_pixels() {
    let (mut s, under, base, clip) = clipped();
    assert_eq!(pick(&mut s, 5, 5), clip);
    assert_eq!(pick(&mut s, 30, 30), under);
    // The base's opacity doesn't matter, its masks and its eye do.
    change(&mut s, |doc| doc.layer_mut(base).unwrap().opacity = 0.0);
    assert_eq!(pick(&mut s, 5, 5), clip);
    change(&mut s, |doc| doc.layer_mut(base).unwrap().mask = Some(photocraft_doc::LayerMask::hide_all()));
    assert_eq!(pick(&mut s, 5, 5), under);
    change(&mut s, |doc| {
        let base = doc.layer_mut(base).unwrap();
        (base.mask, base.visible) = (None, false);
    });
    assert_eq!(pick(&mut s, 5, 5), under);
}

#[test]
fn a_group_or_an_adjustment_can_be_the_clipping_base() {
    let (mut s, under, base, clip) = clipped();
    change(&mut s, |doc| {
        let child = doc.remove(base).unwrap();
        let k = doc.layers.iter().position(|l| l.id == clip).unwrap();
        doc.layers.insert(k, Layer::group("Base group", vec![child]));
    });
    assert_eq!(pick(&mut s, 5, 5), clip);
    assert_eq!(pick(&mut s, 30, 30), under);
    // An adjustment has no pixels of its own: it covers whatever its mask lets through.
    change(&mut s, |doc| {
        let k = doc.layers.iter().position(|l| l.id == clip).unwrap();
        doc.layers[k - 1] = Layer::new("Invert", LayerContent::Adjustment(photocraft_doc::Adjustment::Invert));
        doc.layers[k - 1].vector_mask = Some(left_half());
    });
    assert_eq!(pick(&mut s, 5, 30), clip);
    assert_eq!(pick(&mut s, 30, 30), under);
}

#[test]
fn a_layer_in_a_clipped_group_is_picked_only_where_the_base_has_pixels() {
    let (mut s, under, _, clip) = clipped();
    change(&mut s, |doc| {
        let mut child = doc.remove(clip).unwrap();
        child.clipped = false;
        let mut group = Layer::group("Clipped group", vec![child]);
        group.clipped = true;
        doc.layers.push(group);
    });
    assert_eq!(pick(&mut s, 5, 5), clip);
    assert_eq!(pick(&mut s, 30, 30), under);
}

#[test]
fn masks_of_the_layer_and_of_the_groups_around_it_hide_it_from_a_click() {
    // `None`: the vector mask is on the layer itself, else on the group that many levels out.
    for level in [None, Some(0), Some(1)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
        let under = square(&mut s, "Under", [0, 0, 40, 40]);
        let top = square(&mut s, "Top", [0, 0, 40, 40]);
        let groups = ["Inner", "Outer"].map(|name| id(&s.execute("layer.new.groupFromLayers", json!({"name": name})).unwrap()));
        let masked = level.map_or(top, |n: usize| groups[n]);
        change(&mut s, |doc| doc.layer_mut(masked).unwrap().vector_mask = Some(left_half()));
        assert_eq!(pick(&mut s, 5, 30), top, "{level:?}");
        assert_eq!(pick(&mut s, 30, 30), under, "{level:?}");
        // A marquee goes by the bounds, so it takes the layer in by its hidden part.
        assert!(marquee(&mut s, [28, 28, 4, 4]).contains(&top), "{level:?}");
        change(&mut s, |doc| {
            let l = doc.layer_mut(masked).unwrap();
            l.vector_mask = None;
            l.mask = Some(photocraft_doc::LayerMask::hide_all());
        });
        assert_eq!(pick(&mut s, 5, 30), under, "{level:?}");
        // At reduced density the hidden part shows faintly.
        change(&mut s, |doc| doc.layer_mut(masked).unwrap().mask.as_mut().unwrap().density = 0.5);
        assert_eq!(pick(&mut s, 5, 30), top, "{level:?}");
    }
}

#[test]
fn a_feathered_group_mask_is_picked_on_its_soft_edge() {
    let (mut s, under, _, clip) = clipped();
    change(&mut s, |doc| {
        let mut child = doc.remove(clip).unwrap();
        child.clipped = false;
        let mut group = Layer::group("Soft", vec![child]);
        let mut mask = photocraft_doc::LayerMask::hide_all();
        mask.surface.fill_rect(Rect::new(0, 0, 20, 40), &[1.0]);
        mask.feather = 2.0;
        group.mask = Some(mask);
        doc.layers.push(group);
    });
    assert_eq!(pick(&mut s, 21, 20), clip, "just past the mask's edge the blur still shows the layer");
    assert_eq!(pick(&mut s, 39, 20), under);
}

#[test]
fn a_marquee_takes_a_clipped_layer_by_its_hidden_part() {
    let (mut s, under, base, clip) = clipped();
    assert_eq!(marquee(&mut s, [28, 28, 4, 4]), vec![clip, under]);
    assert_eq!(marquee(&mut s, [2, 2, 4, 4]), vec![clip, base, under]);
}

#[test]
fn a_type_base_counts_between_its_letters() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 100})).unwrap();
    let under = square(&mut s, "Under", [0, 0, 300, 100]);
    let text = id(&s.execute("type.create", json!({"x": 20, "y": 80, "text": "I        I", "size": 60})).unwrap());
    let clip = square(&mut s, "Clip", [0, 0, 300, 100]);
    change(&mut s, |doc| doc.layer_mut(clip).unwrap().clipped = true);
    let doc = s.active().unwrap().doc.clone();
    let b = photocraft_compose::layer_bounds(doc.layer(text).unwrap(), doc.bounds());
    let (x, y) = ((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2);
    assert!(!layers_at(&doc, x, y).contains(&clip), "no glyph there to show the clipped layer");
    assert_eq!(pick(&mut s, x, y), clip);
    assert_eq!(pick(&mut s, b.x1 + 10, y), under);
}

/// The compositor clips a layer to what a board's own layers draw, not to the board's background.
#[test]
fn a_board_as_the_clipping_base_counts_where_its_layers_draw() {
    let (mut s, _, base, clip) = clipped();
    change(&mut s, |doc| {
        let child = doc.remove(base).unwrap();
        let mut board = Layer::group("Board", vec![child]);
        if let LayerContent::Group(g) = &mut board.content {
            g.artboard = Some(photocraft_doc::Artboard::new(Rect::new(0, 0, 40, 40)));
        }
        let k = doc.layers.iter().position(|l| l.id == clip).unwrap();
        doc.layers.insert(k, board);
    });
    assert_eq!(pick(&mut s, 5, 5), clip);
    let doc = s.active().unwrap().doc.clone();
    assert!(!layers_at(&doc, 30, 30).contains(&clip), "the board's layers draw nothing there, only its background");
}

/// A board may lie beside the canvas's bounds, and its fill layers draw there too.
#[test]
fn a_fill_is_a_clipping_base_on_a_board_beside_the_canvas_bounds() {
    let (mut s, _, _, clip) = clipped();
    change(&mut s, |doc| {
        let mut photo = doc.remove(clip).unwrap();
        photo.surface_mut().unwrap().fill_rect(Rect::new(60, 0, 100, 40), &[1.0; 4]);
        let blue = photocraft_doc::Fill::Solid(photocraft_color::Color::rgba(0.0, 0.0, 1.0, 1.0));
        let mut board = Layer::group("Board", vec![Layer::new("Fill", LayerContent::Fill(blue)), photo]);
        if let LayerContent::Group(g) = &mut board.content {
            g.artboard = Some(photocraft_doc::Artboard::new(Rect::new(60, 0, 100, 40)));
        }
        doc.layers.push(board);
    });
    assert!(!s.active().unwrap().doc.bounds().contains(80, 20));
    assert_eq!(pick(&mut s, 80, 20), clip);
}
