use photocraft_geom::Rect;
use serde_json::json;

#[test]
fn a_visible_gray_mask_keeps_hard_edges_instead_of_sampling_hidden_rgb() {
    let mut s = strip(8, &[[0.0; 3], [0.5; 3]]);
    let rect = json!({"x":0,"y":0,"width":1,"height":1});
    s.execute("select.rect", rect.clone()).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s.execute("view.layerMask", json!({"mode":"gray"})).unwrap();
    assert!(super::shown_gray(&s).is_some());
    for cmd in ["select.grow", "select.similar"] {
        s.execute("select.rect", rect.clone()).unwrap();
        s.execute(cmd, json!({"tolerance":0,"antiAlias":true})).unwrap();
        let mask = super::current_mask(&s.active().unwrap().doc).1;
        assert_eq!(mask[0], 1.0);
        assert_eq!(mask[1], 0.0);
    }
}

fn compare_masks(s: &mut crate::Session, tolerance: u8) {
    let mask = |s: &crate::Session| super::current_mask(&s.active().unwrap().doc).1;
    for (cmd, contiguous) in [("select.grow", true), ("select.similar", false)] {
        s.execute("select.magicWand", json!({"x": 0, "y": 0, "tolerance": tolerance, "contiguous": contiguous, "antiAlias": true})).unwrap();
        let expected = mask(s);
        assert!(expected.iter().any(|&v| v > 0.0 && v < 1.0));
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 1, "height": 1})).unwrap();
        s.execute(cmd, json!({"tolerance": tolerance, "antiAlias": true})).unwrap();
        assert_eq!(mask(s), expected, "{cmd}");
    }
}

#[test]
fn hidden_channels_do_not_block_the_edge_from_reaching_the_next_column() {
    let mut s = strip(8, &[[0.4; 3], [0.4, 1.0, 1.0], [0.4, 1.0, 1.0], [0.5, 1.0, 1.0]]);
    s.execute("channel.target", json!({"channel":"red"})).unwrap();
    compare_masks(&mut s, 0);
}

#[test]
fn the_native_fringe_uses_the_document_channels_target_and_exclusive_bound() {
    use photocraft_doc::{ColorMode, Document, Layer, SampleType};
    use photocraft_geom::Size;
    for (mode, a, b, target) in
        [(ColorMode::Lab, [0.0, 0.5, 0.5, 1.0, 0.0], [0.5, 0.5, 0.5, 1.0, 0.0], 0), (ColorMode::Cmyk, [0.0, 0.0, 0.0, 0.0, 1.0], [0.6, 0.0, 0.0, 0.3, 1.0], 3)]
    {
        let mut doc = Document::new("Edge", Size::new(2, 1), mode, SampleType::U8);
        let mut layer = Layer::raster("Inks", doc.pixel_format());
        let surface = layer.surface_mut().unwrap();
        let channels = surface.channels();
        surface.write_pixel(0, 0, &a[..channels]);
        surface.write_pixel(1, 0, &b[..channels]);
        doc.layers.push(layer);
        let mut s = crate::session();
        s.add_document(doc, None);
        compare_masks(&mut s, 0);
        s.execute("channel.target", json!({"colors":[target]})).unwrap();
        compare_masks(&mut s, 10);
    }
}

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
