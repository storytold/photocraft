//! #32287: Tree draws a whole tree inside the selection, or inside a narrow canvas.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

fn session(width: u32, height: u32, selection: Option<Value>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    if let Some(selection) = selection {
        s.execute("select.rect", selection).unwrap();
    }
    s
}

/// Draws a tree and returns where it is.
fn tree(s: &mut Session, params: Value) -> Rect {
    s.execute("filter.render.tree", params).unwrap();
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds()
}

fn rect(area: Rect) -> Value {
    json!({"x": area.x0, "y": area.y0, "width": area.width(), "height": area.height()})
}

#[test]
fn the_tree_fills_the_measured_share_of_its_area() {
    let selected = |canvas: (u32, u32), area: Rect| (canvas, Some(area), area);
    for ((width, height), selection, area) in [
        ((400, 300), None, Rect::new(0, 0, 400, 300)),
        selected((400, 300), Rect::new(100, 50, 300, 200)),
        ((100, 300), None, Rect::new(0, 0, 100, 300)),
        ((2000, 1500), None, Rect::new(0, 0, 2000, 1500)),
        selected((400, 300), Rect::from_xywh(100, 100, 40, 31)),
        selected((400, 300), Rect::new(0, 0, 40, 40)),
    ] {
        let mut s = session(width, height, selection.map(rect));
        let before = s.active().unwrap().doc.selection.clone();
        let b = tree(&mut s, json!({}));
        // It does not touch the edges, where it would be cut off.
        assert!(area.contains_rect(&b) && b.x0 > area.x0 && b.y0 > area.y0 && b.x1 < area.x1 && b.y1 < area.y1, "{area:?}: {b:?}");
        let short = area.width().min(area.height()) as f32;
        let side = b.width().max(b.height()) as f32;
        assert!((side - 0.89 * short).abs() <= 0.03 * short + 3.0, "{area:?}: {b:?}");
        assert!((area.y1 - b.y1) as u32 * 10 <= area.height(), "{area:?}: {b:?} stands near the bottom");
        assert!((b.x0 + b.x1 - area.x0 - area.x1).unsigned_abs() * 10 <= area.width() * 2, "{area:?}: {b:?} is in the middle");
        assert!(s.active().unwrap().doc.selection == before, "the selection stays");
    }
}

/// Some types have a crown wider than the tree is high, or branches that hang below its foot.
#[test]
fn no_type_of_tree_is_cut_off() {
    let area = Rect::from_xywh(40, 20, 100, 100);
    for kind in 1..=34 {
        for seed in [0, 5] {
            let b = tree(&mut session(200, 150, Some(rect(area))), json!({"baseTreeType": kind, "seed": seed}));
            assert!(b.x0 > area.x0 && b.y0 > area.y0 && b.x1 < area.x1 && b.y1 < area.y1, "type {kind}: {b:?}");
        }
    }
}

#[test]
fn nothing_is_drawn_outside_an_ellipse() {
    let area = Rect::new(100, 50, 300, 200);
    let mut ellipse = rect(area);
    ellipse["ellipse"] = json!(true);
    let mut s = session(400, 300, Some(ellipse));
    let b = tree(&mut s, json!({"leavesAmount": 100, "size": 1.2}));
    assert!(area.contains_rect(&b), "{b:?}");
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let selection = st.doc.selection.as_ref().unwrap();
    for (x, y) in (area.y0..area.y1).flat_map(|y| (area.x0..area.x1).map(move |x| (x, y))) {
        assert!(selection.pixel(x, y)[0] > 0.0 || layer.pixel(x, y)[3] == 0.0, "({x}, {y})");
    }
}

#[test]
fn place_and_size_are_shares_of_the_selection() {
    let area = Rect::new(100, 50, 300, 250);
    let at = |params: Value| tree(&mut session(400, 300, Some(rect(area))), params);
    let whole = at(json!({}));
    let half = at(json!({"size": 0.4, "x": 0.25, "y": 0.5}));
    assert!((half.width().max(half.height()) * 2).abs_diff(whole.width().max(whole.height())) <= 6, "{half:?} is half of {whole:?}");
    assert!((half.x0 + half.x1 - 2 * 150).abs() <= 4, "{half:?} is in the middle of the left half");
    assert!((half.y1 - 150).abs() <= 3, "{half:?} stands in the middle of the height");
}
