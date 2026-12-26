//! #28099: Free Transform and Warp of a selection on the Background move the selected pixels over the
//! background colour and leave the layer the Background.

use super::*;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// A 100 x 80 Background, its left half black, with x 10..60, y 20..60 selected and a red background colour.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80, "depth": depth, "background": "white"})).unwrap();
    s.edit("paint", |doc, _| {
        let surf = doc.background_mut().unwrap().surface_mut().unwrap();
        let black = photocraft_raster::from_rgba(&surf.format(), [0.0, 0.0, 0.0, 1.0]);
        surf.fill_rect(Rect::new(0, 0, 50, 80), &black);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 20, "width": 50, "height": 40})).unwrap();
    s.tools.background = RED;
    s
}

fn at(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let surf = s.active().unwrap().doc.layers[0].surface().unwrap();
    photocraft_raster::to_rgba(&surf.format(), &surf.pixel(x, y))
}

fn drop_alpha(s: &mut Session) {
    s.edit("drop alpha", |doc, _| {
        let surf = doc.background_mut().unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        *surf = surf.convert(PixelFormat::new(fmt.mode, fmt.sample, false));
        Ok(())
    })
    .unwrap();
}

/// Moves the selected pixels 20 px right, by each command.
fn edits() -> [(&'static str, Value); 2] {
    let rect = [10.0, 20.0, 60.0, 60.0];
    let mut mesh = photocraft_geom::warp::BezierMesh::identity(rect, 1, 1);
    mesh.points.iter_mut().for_each(|p| p[0] += 20.0);
    let warp = photocraft_geom::warp::Warp::custom(mesh, rect);
    [("edit.transform", json!({"matrix": [1, 0, 0, 1, 20, 0]})), ("edit.transform.warp", json!({"rect": rect, "warp": warp}))]
}

#[test]
fn a_selected_part_moves_over_the_background_colour_and_the_background_stays() {
    for depth in [8, 16, 32] {
        for (cmd, p) in edits() {
            let mut s = session(depth);
            let before = s.active().unwrap().doc.clone();
            s.execute(cmd, p).unwrap();
            let doc = &s.active().unwrap().doc;
            let bg = doc.background().unwrap_or_else(|| panic!("{cmd} {depth}: no Background left"));
            assert_eq!((&bg.name, bg.locks), (&before.layers[0].name, before.layers[0].locks), "{cmd} {depth}");
            assert_eq!(at(&s, 15, 40), RED, "{cmd} {depth}: the area left behind");
            assert_eq!(at(&s, 5, 40), [0.0, 0.0, 0.0, 1.0], "{cmd} {depth}: an unselected pixel");
            assert_eq!(at(&s, 60, 40), [0.0, 0.0, 0.0, 1.0], "{cmd} {depth}: the moved black part");
            assert_eq!(at(&s, 75, 40), [1.0; 4], "{cmd} {depth}: the moved white part");
            s.undo();
            assert!(s.active().unwrap().doc == before, "{cmd} {depth}: undo");
        }
    }
}

/// Black is the default pixel of a surface without alpha: it is no "content" there, but it moves and leaves a hole.
#[test]
fn black_pixels_of_a_background_without_alpha_move_too() {
    for (cmd, p) in edits() {
        let mut s = session(8);
        drop_alpha(&mut s);
        s.execute(cmd, p).unwrap();
        assert!(s.active().unwrap().doc.background().is_some(), "{cmd}");
        assert_eq!(at(&s, 15, 40), RED, "{cmd}: the area the black pixels left");
        assert_eq!(at(&s, 60, 40), [0.0, 0.0, 0.0, 1.0], "{cmd}: the moved black part");
    }
}

/// Those black pixels are priced too: a stretch of them past the memory budget is refused. The selection's own
/// outline (two bytes a pixel, the pixels take four) fits, so only the pixels' price can refuse it.
#[test]
fn black_pixels_of_a_background_without_alpha_are_priced() {
    let mut s = session(8);
    drop_alpha(&mut s);
    s.execute("select.rect", json!({"x": 10, "y": 20, "width": 10, "height": 10})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let stretch = json!({"rect": [10, 20, 20, 30], "matrix": [7e4, 0, 0, 1, -7e5, 0], "interpolation": "nearest"});
    let err = s.execute("edit.transform", stretch).unwrap_err().to_string();
    assert!(err.contains("too large to transform: the transformed layer"), "{err}");
    assert!(s.active().unwrap().doc == before, "the document is untouched");
}

#[test]
fn a_feathered_selection_leaves_the_background_opaque() {
    for (cmd, p) in edits() {
        let mut s = session(8);
        s.execute("select.modify.feather", json!({"radius": 4})).unwrap();
        s.execute(cmd, p).unwrap();
        assert!(s.active().unwrap().doc.background().is_some(), "{cmd}");
        for x in 0..100 {
            assert!(at(&s, x, 40)[3] > 0.99, "{cmd}: transparent at x {x}");
        }
    }
}
