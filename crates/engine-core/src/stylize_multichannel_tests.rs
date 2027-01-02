//! Find Edges and Solarize work on light, while the Multichannel composite stores ink (#30266).

use super::box_blur_multichannel_tests::{channels, converted, doc, steps_of};
use photocraft_geom::Rect;
use serde_json::json;

const EDGES: &str = "filter.stylize.findEdges";
const SOLARIZE: &str = "filter.stylize.solarize";

#[test]
fn a_grayscale_conversion_filters_one_ink_as_tone_and_preserves_alpha() {
    for id in [EDGES, SOLARIZE] {
        for alpha in [false, true] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 32, "height":24, "background":"white"})).unwrap();
            s.execute("image.mode.grayscale", json!({})).unwrap();
            if alpha {
                s.execute("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
                s.execute("channel.target", json!({"channel":"composite"})).unwrap();
            }
            s.execute("image.mode.multichannel", json!({})).unwrap();
            assert!(s.active().unwrap().channel_view.all_inks);
            let before = channels(&s);
            assert_eq!(before.len(), 1 + usize::from(alpha));
            s.execute(id, json!({})).unwrap();
            let after = channels(&s);
            assert!(after[0].iter().all(|&v| v == if id == SOLARIZE { 1.0 } else { 0.0 }), "{id} with alpha={alpha}");
            assert_eq!(after[1..], before[1..]);
            s.undo();
            assert_eq!(channels(&s), before);
        }
    }
}

#[test]
fn a_tiny_selection_reads_the_next_tile_without_filling_the_canvas() {
    let mut s = converted(8);
    let edge = photocraft_geom::TILE_SIZE;
    s.edit("Sparse edge", |doc, _| {
        doc.size = photocraft_geom::Size::new((edge * 8) as u32, (edge * 8) as u32);
        for ch in &mut doc.channels[..3] {
            ch.surface = photocraft_raster::Surface::new(ch.surface.format());
            ch.surface.fill_rect(Rect::new(edge, 0, edge + 1, 20), &[1.0]);
        }
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": edge-1, "y": 8, "width":1, "height":1})).unwrap();
    s.execute(EDGES, json!({})).unwrap();
    for ch in &doc(&s).channels[..3] {
        assert_eq!(ch.surface.pixel(edge - 1, 8)[0], 1.0);
        assert_eq!(ch.surface.pixel(edge, 8)[0], 1.0);
        assert_eq!(ch.surface.pixel(edge - 1, 9)[0], 0.0);
        assert!(ch.surface.tile_count() <= 2);
    }
}

#[test]
fn the_composite_filters_tone_on_every_ink_in_one_step() {
    for (id, label) in [(EDGES, "Find Edges"), (SOLARIZE, "Solarize")] {
        let mut s = converted(8);
        s.edit("Black and white step", |doc, _| {
            for ink in &mut doc.channels[..3] {
                ink.surface.fill_rect(Rect::new(0, 0, 16, 24), &[1.0]);
                ink.surface.fill_rect(Rect::new(16, 0, 32, 24), &[0.0]);
            }
            Ok(())
        })
        .unwrap();
        let (before, count) = (channels(&s), steps_of(&s));
        assert!(s.is_enabled(id), "{id}: {:?}", s.disabled_reason(id));
        s.start(id, json!({})).unwrap();
        let after = channels(&s);
        for plate in &after[..3] {
            for row in plate.as_chunks::<32>().0 {
                for (x, &ink) in row.iter().enumerate() {
                    let black = id == SOLARIZE || x == 15 || x == 16;
                    assert_eq!(ink, if black { 1.0 } else { 0.0 }, "{id} at {x}");
                }
            }
        }
        assert_eq!(after[3], before[3]);
        assert!(doc(&s).is_multichannel_inks_only());
        assert_eq!((steps_of(&s), s.active().unwrap().history.undo_label()), (count + 1, Some(label)));
        assert!(s.active().unwrap().channel_view.all_inks);
        s.undo();
        assert_eq!(channels(&s), before);
        assert!(s.active().unwrap().channel_view.all_inks);
    }
}

#[test]
fn higher_depth_composites_still_need_an_explicit_channel() {
    for depth in [16, 32] {
        for id in [EDGES, SOLARIZE] {
            let mut s = converted(depth);
            let before = channels(&s);
            let count = steps_of(&s);
            assert!(!s.is_enabled(id), "{depth}-bit {id}");
            assert!(s.execute(id, json!({})).is_err());
            assert_eq!(steps_of(&s), count);
            assert_eq!(channels(&s), before);
            s.execute(id, json!({"target": {"channel": 0}})).unwrap();
            assert_eq!(channels(&s)[1..], before[1..]);
        }
    }
}

#[test]
fn naming_one_ink_still_filters_just_its_stored_samples() {
    for id in [EDGES, SOLARIZE] {
        let mut named = converted(8);
        let before = channels(&named);
        named.execute(id, json!({"target": {"channel": 0}})).unwrap();
        let mut picked = converted(8);
        picked.execute("channel.target", json!({"channel": 0})).unwrap();
        picked.execute(id, json!({})).unwrap();
        let after = channels(&named);
        assert_ne!(after[0], before[0]);
        assert_eq!(after[1..], before[1..]);
        assert_eq!(after, channels(&picked));
    }
}
