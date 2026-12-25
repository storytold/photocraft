use super::{Rect, json};
use crate::layer_multi_cmds::set_selection;

fn check(intervals: &[(i32, i32)], expected: &[i32]) {
    for vertical in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 400, "height": 400})).unwrap();
        let mut ids = Vec::new();
        for &(lo, hi) in intervals {
            s.execute("layer.new.layer", json!({})).unwrap();
            let id = s.active().unwrap().active_layer.unwrap();
            let bounds = if vertical { Rect::new(0, lo, 4, hi) } else { Rect::new(lo, 0, hi, 4) };
            s.edit("paint", |doc, _| {
                doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(bounds, &[1.0; 4]);
                Ok(())
            })
            .unwrap();
            ids.push(id);
        }
        set_selection(&mut s, ids.clone(), ids.last().copied(), None).unwrap();
        let cmd = if vertical { "layer.distribute.vertically" } else { "layer.distribute.horizontally" };
        s.execute(cmd, json!({})).unwrap();
        let doc = &s.active().unwrap().doc;
        let starts: Vec<_> = ids
            .iter()
            .map(|&id| {
                let r = doc.layer(id).unwrap().surface().unwrap().content_bounds();
                if vertical { r.y0 } else { r.x0 }
            })
            .collect();
        assert_eq!(starts, expected, "{cmd} {intervals:?}");
    }
}

#[test]
fn spacing_anchors_the_first_and_last_leading_edges_even_for_negative_gaps() {
    check(&[(0, 300), (50, 70), (350, 370)], &[0, 315, 350]);
    check(&[(0, 390), (50, 70), (350, 370)], &[0, 360, 350]);
}

#[test]
fn spacing_keeps_stack_order_for_equal_leading_edges() {
    check(&[(20, 40), (100, 140), (100, 120), (300, 320)], &[20, 107, 213, 300]);
}
