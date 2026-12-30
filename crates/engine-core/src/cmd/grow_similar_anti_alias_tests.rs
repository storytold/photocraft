use photocraft_geom::Rect;
use serde_json::json;

#[test]
fn grow_and_similar_can_match_the_wand_fringe_without_crossing_transparency() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8, "background": "transparent"})).unwrap();
    for (rect, colour) in [(Rect::new(2, 1, 6, 6), "#ff0000"), (Rect::new(6, 1, 9, 6), "#eb0f0f"), (Rect::new(11, 1, 14, 6), "#ff0000")] {
        crate::tests::fill_active(&mut s, Some(rect), colour);
    }
    let mask = |s: &crate::Session| super::current_mask(&s.active().unwrap().doc).1;
    for (cmd, contiguous) in [("select.grow", true), ("select.similar", false)] {
        s.execute("select.magicWand", json!({"x": 3, "y": 2, "tolerance": 10, "contiguous": contiguous, "antiAlias": true})).unwrap();
        let wand = mask(&s);
        assert!(wand[2 * 16 + 6] > 0.0 && wand[2 * 16 + 6] < 1.0);
        let mut run = |params| {
            s.execute("select.rect", json!({"x": 3, "y": 2, "width": 2, "height": 2})).unwrap();
            s.execute(cmd, params).unwrap();
            mask(&s)
        };
        let hard = run(json!({"tolerance": 10}));
        assert!(hard.iter().all(|&v| v == 0.0 || v == 1.0));
        assert_eq!(run(json!({"tolerance": 10, "antiAlias": false})), hard);
        assert_eq!(run(json!({"tolerance": 10, "antiAlias": true})), wand, "{cmd}");
    }
}
