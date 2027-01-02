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
        let result = s.execute(cmd, json!({"tolerance":0,"antiAlias":true})).unwrap();
        let mask = super::current_mask(&s.active().unwrap().doc).1;
        assert_eq!(mask[0], 1.0);
        assert_eq!(mask[1], 0.0);
        // The caller is told the smoothing it asked for was not applied.
        assert_eq!(result["warnings"].as_array().map(Vec::len), Some(1), "{cmd}: {result}");
        assert!(result["warnings"][0].as_str().unwrap().contains("antiAlias"), "{cmd}: {result}");
        // Not asking for it gives no warning.
        s.execute("select.rect", rect.clone()).unwrap();
        let plain = s.execute(cmd, json!({"tolerance":0,"antiAlias":false})).unwrap();
        assert!(plain.get("warnings").is_none(), "{cmd}: {plain}");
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
    strip_rgba(depth, &colours.iter().map(|&[r, g, b]| [r, g, b, 1.0]).collect::<Vec<_>>())
}

fn strip_rgba(depth: u32, colours: &[[f32; 4]]) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 5, "height": 1, "depth": depth, "background": "transparent"})).unwrap();
    s.edit("test strip", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, colour) in colours.iter().enumerate() {
            surface.fill_rect(Rect::new(x as i32, 0, x as i32 + 1, 1), colour);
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

/// The mask after selecting the first `width` pixels of a strip and running `cmd` with smoothing.
fn grown(s: &mut crate::Session, cmd: &str, width: i32, tolerance: u8) -> Vec<f32> {
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": width, "height": 1})).unwrap();
    s.execute(cmd, json!({"tolerance": tolerance, "antiAlias": true})).unwrap();
    super::current_mask(&s.active().unwrap().doc).1
}

#[test]
fn a_fully_transparent_seed_gives_no_fringe_onto_an_opaque_pixel() {
    let black = |a: f32| [0.0, 0.0, 0.0, a];
    let mut s = strip_rgba(8, &[black(0.0), black(8.0 / 255.0), black(1.0)]);
    for cmd in ["select.grow", "select.similar"] {
        let mask = grown(&mut s, cmd, 1, 10);
        assert_eq!(mask[2], 0.0, "{cmd}");
    }
}

#[test]
fn another_seed_colour_never_removes_pixels_a_single_colour_selected() {
    let (red, half_red, blue) = ([1.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 0.5], [0.0, 0.0, 1.0, 1.0]);
    let mut s = strip_rgba(8, &[red, half_red, half_red, [0.0; 4], blue]);
    for cmd in ["select.grow", "select.similar"] {
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 1, "height": 1})).unwrap();
        s.execute(cmd, json!({"tolerance": 0, "antiAlias": true})).unwrap();
        let single = super::current_mask(&s.active().unwrap().doc).1;
        assert_eq!(&single[..3], &[1.0; 3], "{cmd}");
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 1, "height": 1})).unwrap();
        s.execute("select.rect", json!({"x": 4, "y": 0, "width": 1, "height": 1, "mode": "add"})).unwrap();
        s.execute(cmd, json!({"tolerance": 0, "antiAlias": true})).unwrap();
        let both = super::current_mask(&s.active().unwrap().doc).1;
        assert_eq!(&both[..3], &[1.0; 3], "{cmd}");
        assert_eq!(both[4], 1.0, "{cmd}");
        assert_eq!(both[3], 0.0, "{cmd}");
    }
}

#[test]
fn another_seed_colour_keeps_the_wand_precision_on_deep_layers() {
    let blue = [0.0, 0.0, 1.0];
    for (depth, red, neighbour) in [(16, [0.4, 0.0, 0.0], [0.4015, 0.0, 0.0]), (32, [1.2, 0.0, 0.0], [1.5, 0.0, 0.0])] {
        let mut s = strip(depth, &[red, neighbour, [0.0; 3], [0.0; 3], blue]);
        for (cmd, all_layers) in [("select.grow", false), ("select.similar", false), ("select.grow", true), ("select.similar", true)] {
            let params = json!({"tolerance": 0, "antiAlias": true, "sampleAllLayers": all_layers});
            s.execute("select.rect", json!({"x": 0, "y": 0, "width": 1, "height": 1})).unwrap();
            s.execute(cmd, params.clone()).unwrap();
            let single = super::current_mask(&s.active().unwrap().doc).1;
            assert_eq!(single[1], 1.0, "{cmd} at {depth} bits, all layers {all_layers}");
            s.execute("select.rect", json!({"x": 0, "y": 0, "width": 1, "height": 1})).unwrap();
            s.execute("select.rect", json!({"x": 4, "y": 0, "width": 1, "height": 1, "mode": "add"})).unwrap();
            s.execute(cmd, params).unwrap();
            let both = super::current_mask(&s.active().unwrap().doc).1;
            assert_eq!(both[1], 1.0, "{cmd} at {depth} bits, all layers {all_layers}");
            assert_eq!(both[4], 1.0, "{cmd} at {depth} bits, all layers {all_layers}");
        }
    }
}

#[test]
fn a_group_with_a_shown_gray_mask_still_reports_the_unapplied_smoothing() {
    let mut s = strip(8, &[[0.0; 3], [0.5; 3]]);
    let rect = json!({"x":0,"y":0,"width":1,"height":1});
    s.execute("layer.groupLayers", json!({})).unwrap();
    assert!(super::group_active(&s));
    s.execute("select.rect", rect.clone()).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s.execute("view.layerMask", json!({"mode":"gray"})).unwrap();
    assert!(super::shown_gray(&s).is_some());
    s.execute("select.rect", rect).unwrap();
    let result = s.execute("select.grow", json!({"tolerance":0,"antiAlias":true})).unwrap();
    assert_eq!(result["warnings"].as_array().map(Vec::len), Some(1), "{result}");
}

#[test]
fn one_seed_colour_at_two_opacities_stays_the_reference() {
    let gray = |v: f32, a: f32| [v / 255.0, v / 255.0, v / 255.0, a];
    let mut s = strip_rgba(8, &[gray(100.0, 128.0 / 255.0), gray(100.0, 1.0), gray(110.0, 1.0), gray(120.0, 1.0)]);
    for (cmd, contiguous) in [("select.grow", true), ("select.similar", false)] {
        s.execute("select.magicWand", json!({"x": 0, "y": 0, "tolerance": 10, "contiguous": contiguous, "antiAlias": true})).unwrap();
        let expected = super::current_mask(&s.active().unwrap().doc).1[3];
        assert!(expected > 0.0 && expected < 1.0, "{cmd}");
        assert_eq!(grown(&mut s, cmd, 2, 10)[3], expected, "{cmd}");
    }
}

#[test]
fn grow_and_similar_can_match_the_wand_fringe_without_crossing_transparency() {
    for tolerance in [10, 32] {
        wand_fringe_at(tolerance);
    }
}

fn wand_fringe_at(tolerance: u8) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8, "background": "transparent"})).unwrap();
    for (rect, colour) in [(Rect::new(2, 1, 6, 6), "#ff0000"), (Rect::new(6, 1, 9, 6), "#eb0f0f"), (Rect::new(11, 1, 14, 6), "#ff0000")] {
        crate::tests::fill_active(&mut s, Some(rect), colour);
    }
    let mask = |s: &crate::Session| super::current_mask(&s.active().unwrap().doc).1;
    for (cmd, contiguous) in [("select.grow", true), ("select.similar", false)] {
        s.execute("select.magicWand", json!({"x": 3, "y": 2, "tolerance": tolerance, "contiguous": contiguous, "antiAlias": true})).unwrap();
        let wand = mask(&s);
        assert!(wand[2 * 16 + 6] > 0.0 && wand[2 * 16 + 6] < 1.0, "{cmd} at {tolerance}");
        let mut run = |params| {
            s.execute("select.rect", json!({"x": 3, "y": 2, "width": 2, "height": 2})).unwrap();
            s.execute(cmd, params).unwrap();
            mask(&s)
        };
        let hard = run(json!({"tolerance": tolerance}));
        assert!(hard.iter().all(|&v| v == 0.0 || v == 1.0));
        assert_eq!(run(json!({"tolerance": tolerance, "antiAlias": false})), hard);
        assert_eq!(run(json!({"tolerance": tolerance, "antiAlias": true})), wand, "{cmd} at {tolerance}");
    }
}
