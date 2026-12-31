use photocraft_geom::Rect;
use serde_json::json;

fn strip(depth: u32, colours: &[[f32; 3]]) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 5, "height": 1, "depth": depth, "background": "transparent"})).unwrap();
    s.edit("test strip", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, &[r, g, b]) in colours.iter().enumerate() {
            surface.fill_rect(Rect::new(x as i32, 0, x as i32 + 1, 1), &[r, g, b, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn compare_edge(s: &mut crate::Session, tolerance: u8, edge: usize, transparent_seed: bool) {
    let mask = |s: &crate::Session| super::current_mask(&s.active().unwrap().doc).1[edge];
    for (cmd, contiguous) in [("select.grow", true), ("select.similar", false)] {
        s.execute("select.magicWand", json!({"x": 0, "y": 0, "tolerance": tolerance, "contiguous": contiguous, "antiAlias": true})).unwrap();
        let expected = mask(s);
        assert!(expected > 0.0 && expected < 1.0);
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 1, "height": 1})).unwrap();
        if transparent_seed {
            s.execute("select.rect", json!({"x": 4, "y": 0, "width": 1, "height": 1, "mode": "add"})).unwrap();
        }
        s.execute(cmd, json!({"tolerance": tolerance, "antiAlias": true})).unwrap();
        assert_eq!(mask(s), expected, "{cmd}");
    }
}

#[test]
fn hdr_fringe_uses_the_wand_range() {
    compare_edge(&mut strip(32, &[[1.2; 3], [0.8; 3]]), 0, 1, false);
}

#[test]
fn a_distant_transparent_seed_does_not_move_the_visible_fringe() {
    compare_edge(&mut strip(8, &[[100.0 / 255.0; 3], [110.0 / 255.0; 3], [120.0 / 255.0; 3]]), 10, 2, true);
}

#[test]
fn a_red_target_excludes_green_and_blue_from_the_fringe() {
    let mut s = strip(8, &[[100.0 / 255.0; 3], [110.0 / 255.0, 1.0, 1.0]]);
    s.active_mut().unwrap().channel_view.target = crate::channel_cmds::ChannelTarget::Color(0);
    compare_edge(&mut s, 0, 1, false);
}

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
