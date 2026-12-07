use photocraft_doc::{Effect, Fill, GradientStyle, LayerContent, LayerId};
use serde_json::json;

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    s
}

fn apply(s: &mut Session, target: LayerId) -> LayerId {
    let r = s.execute("gradient.presets.apply", json!({"preset": "Black, White", "layer": target.0})).unwrap();
    LayerId(r["layer"].as_u64().unwrap())
}

fn apply_at(s: &mut Session, x: i32, y: i32) -> LayerId {
    let r = s.execute("gradient.presets.apply", json!({"preset": "Black, White", "at": [x, y]})).unwrap();
    LayerId(r["layer"].as_u64().unwrap())
}

fn history(s: &Session, label: &str) {
    assert_eq!(s.active().unwrap().history.undo_label(), Some(label));
}

#[test]
fn drops_insert_above_the_hit_raster_with_the_measured_clipping() {
    for (background_area, locked) in [(false, false), (false, true), (true, false)] {
        let mut s = session();
        let background = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let pixels = s.active().unwrap().active_layer.unwrap();
        s.edit("raster fixture", |doc, _| {
            let surface = doc.layer_mut(pixels).unwrap().surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::from_xywh(0, 90, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        if locked {
            s.execute("layer.lockLayers", json!({"all": true})).unwrap();
        }
        s.execute("type.create", json!({"text": "Top", "x": 12, "y": 30})).unwrap();
        let top = s.active().unwrap().active_layer.unwrap();
        let x = if background_area { 100 } else { 5 };
        let fill = apply_at(&mut s, x, 100);
        history(&s, "New Gradient Fill Layer");
        let doc = &s.active().unwrap().doc;
        let ids = doc.layers.iter().map(|l| l.id).collect::<Vec<_>>();
        assert_eq!(ids, if background_area { vec![background, fill, pixels, top] } else { vec![background, pixels, fill, top] });
        let dropped = doc.layer(fill).unwrap();
        assert_eq!(dropped.clipped, !background_area && !locked);
        assert!(matches!(dropped.content, LayerContent::Fill(Fill::Gradient { .. })));
        if !background_area && !locked {
            let second = apply_at(&mut s, 100, 100);
            let ids = s.active().unwrap().doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>();
            assert_eq!(ids, [background, second, pixels, fill, top]);
            s.execute("edit.undo", json!({})).unwrap();
            assert!(s.active().unwrap().doc.layer(second).is_none());
        }
        s.execute("edit.undo", json!({})).unwrap();
        assert!(s.active().unwrap().doc.layer(fill).is_none());
        assert_eq!(s.active().unwrap().active_layer, Some(top));
    }
}

#[test]
fn drops_edit_shape_and_gradient_fill_in_place() {
    let mut s = session();
    let shape = s.execute("shape.presets.place", json!({"preset": "Heart", "rect": [20, 20, 50, 45], "fill": "#ff0000"})).unwrap();
    let shape = LayerId(shape["layer"].as_u64().unwrap());
    let shape_content = |s: &Session| {
        let LayerContent::Shape(shape) = &s.active().unwrap().doc.layer(shape).unwrap().content else { panic!("expected shape") };
        shape.clone()
    };
    let before = shape_content(&s);
    assert_eq!(apply(&mut s, shape), shape);
    history(&s, "Set Shape Layer Fill");
    let after = shape_content(&s);
    assert_eq!(after.path, before.path);
    assert!(matches!(after.fill, Some(Fill::Gradient { .. })));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(shape_content(&s).fill, before.fill);

    s.execute("gradient.presets.new", json!({"name": "Existing fill", "stops": [[0, "#ff0000"], [1, "#00ff00"]]})).unwrap();
    let fill = s.execute("gradient.presets.apply", json!({"preset": "Existing fill", "angle": 20, "style": "radial"})).unwrap();
    let fill = LayerId(fill["layer"].as_u64().unwrap());
    let colors = |s: &Session| {
        let LayerContent::Fill(Fill::Gradient { stops, angle, style, .. }) = &s.active().unwrap().doc.layer(fill).unwrap().content else {
            panic!("expected gradient fill")
        };
        assert_eq!((*angle, *style), (20.0, GradientStyle::Radial));
        stops.iter().map(|(_, c)| c.to_rgb()).collect::<Vec<_>>()
    };
    let before = colors(&s);
    assert_eq!(apply_at(&mut s, 130, 90), fill);
    assert_eq!(colors(&s), [[0.0; 3], [1.0; 3]]);
    history(&s, "Change gradient preset");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(colors(&s), before);
}

#[test]
fn a_drop_between_glyphs_adds_one_smooth_gradient_overlay() {
    let mut s = session();
    let text = s
        .edit("two glyphs with a gap", |doc, _| {
            use photocraft_doc::{Layer, TextLayer};
            use photocraft_geom::Rect;
            use photocraft_raster::Surface;

            let mut cache = Surface::new(doc.pixel_format());
            for x in [10, 20] {
                cache.fill_rect(Rect::new(x, 10, x + 4, 20), &[0.0, 0.0, 0.0, 1.0]);
            }
            let layer = Layer::new("Type", LayerContent::Text(TextLayer { cache: Some(cache), ..Default::default() }));
            let id = layer.id;
            doc.layers.push(layer);
            Ok(id)
        })
        .unwrap();
    assert_eq!(apply_at(&mut s, 17, 15), text);
    history(&s, "Gradient Overlay");
    let layer = s.active().unwrap().doc.layer(text).unwrap();
    let [Effect::GradientOverlay { common, gradient, dither, interpolation: Some(source) }] = layer.effects.items.as_slice() else {
        panic!("a single Gradient Overlay with its editable source")
    };
    assert!(layer.effects.enabled && common.enabled && !*dither);
    assert_eq!((common.blend, common.opacity), (photocraft_doc::BlendMode::Normal, 1.0));
    assert_eq!((gradient.angle, gradient.scale, gradient.style, gradient.offset), (90.0, 1.0, GradientStyle::Linear, (0.0, 0.0)));
    assert!(gradient.align && !gradient.reverse);
    assert_eq!(source.method, "smooth");
    s.execute("gradient.presets.apply", json!({"layer": text.0, "stops": ["#ff0000", "#0000ff"]})).unwrap();
    let layer = s.active().unwrap().doc.layer(text).unwrap();
    assert_eq!(layer.effects.items.len(), 2);
    let Effect::GradientOverlay { gradient: newest, .. } = &layer.effects.items[0] else { panic!("new Gradient Overlay") };
    assert_eq!(newest.stops.first().unwrap().1.to_rgb(), [1.0, 0.0, 0.0]);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(text).unwrap().effects.items.len(), 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(text).unwrap().effects.items.is_empty());
}

#[test]
fn a_drop_cannot_edit_a_fully_locked_fill_or_text_layer() {
    let mut s = session();
    let targets = [
        ("gradient.presets.apply", json!({"preset": "Black, White"}), "the drop target fill is locked"),
        ("type.create", json!({"text": "Top", "x": 12, "y": 30}), "the drop target text layer is locked"),
    ];
    for (command, arguments, reason) in targets {
        let id = LayerId(s.execute(command, arguments).unwrap()["layer"].as_u64().unwrap());
        assert_eq!(s.active().unwrap().active_layer, Some(id));
        s.execute("layer.lockLayers", json!({"all": true})).unwrap();
        let before = s.active().unwrap();
        assert!(before.doc.effective_locks(id).all);
        let doc = before.doc.clone();
        let history = before.history.past_len();

        let error = s.execute("gradient.presets.apply", json!({"preset": "Black, White", "layer": id.0})).unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
        let after = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&doc, &after.doc));
        assert_eq!(after.history.past_len(), history);
        assert_eq!(after.active_layer, Some(id));
    }
}

#[test]
fn a_coordinate_drop_skips_transparent_fills_and_leaves_pasteboard_unchanged() {
    let mut s = session();
    let background = s.active().unwrap().active_layer.unwrap();
    let cover = s
        .edit("transparent gradient", |doc, _| {
            use photocraft_doc::{Color, Layer};
            let mut fill = Fill::gradient(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], 0.0, 1.0, GradientStyle::Linear, false);
            if let Fill::Gradient { opacity_stops, .. } = &mut fill {
                *opacity_stops = vec![(0.0, 0.0), (1.0, 0.0)];
            }
            let layer = Layer::new("Transparent", LayerContent::Fill(fill));
            let id = layer.id;
            doc.layers.push(layer);
            Ok(id)
        })
        .unwrap();
    let before = s.active().unwrap().history.past_len();
    let outside = s.execute("gradient.presets.apply", json!({"at": [-1, 5]})).unwrap();
    assert!(outside["layer"].is_null());
    assert_eq!(s.active().unwrap().history.past_len(), before);
    let drop = s
        .execute("gradient.presets.apply", json!({"at": [5, 5], "name": "Inline", "stops": ["#ff0000", "#0000ff"], "transparency": [[0, 15], [1, 85]]}))
        .unwrap();
    let applied = LayerId(drop["layer"].as_u64().unwrap());
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>(), [background, applied, cover]);
    assert!(!doc.layer(applied).unwrap().clipped);
    history(&s, "New Gradient Fill Layer");
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(applied).is_none());
}

#[test]
fn a_coordinate_drop_skips_a_visible_child_while_its_ancestor_mask_hides_it() {
    use photocraft_doc::{Color, Layer, LayerMask};
    use std::sync::Arc;

    let mut s = session();
    let background = s.active().unwrap().active_layer.unwrap();
    let (group, child) = s
        .edit("group with a masked gradient", |doc, _| {
            let gradient = Fill::gradient(vec![(0.0, Color::rgb(1.0, 0.0, 0.0)), (1.0, Color::rgb(0.0, 0.0, 1.0))], 0.0, 1.0, GradientStyle::Linear, false);
            let child = Layer::new("Gradient", LayerContent::Fill(gradient));
            let child_id = child.id;
            let mut group = Layer::group("Masked group", vec![child]);
            group.mask = Some(LayerMask::hide_all());
            let group_id = group.id;
            doc.layers.push(group);
            Ok((group_id, child_id))
        })
        .unwrap();
    let first_color = |s: &Session| {
        let layer = s.active().unwrap().doc.layer(child).unwrap();
        let LayerContent::Fill(Fill::Gradient { stops, .. }) = &layer.content else { panic!("expected the child gradient") };
        stops[0].1.to_rgb()
    };
    let original_color = first_color(&s);
    let masked_doc = s.active().unwrap().doc.clone();

    let inserted = apply_at(&mut s, 20, 20);
    assert_ne!(inserted, child);
    history(&s, "New Gradient Fill Layer");
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>(), [background, inserted, group]);
    assert_eq!(first_color(&s), original_color);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(Arc::ptr_eq(&s.active().unwrap().doc, &masked_doc));
    assert_eq!(s.active().unwrap().active_layer, Some(background));

    s.edit("disable the group mask", |doc, _| {
        doc.layer_mut(group).unwrap().mask.as_mut().unwrap().enabled = false;
        Ok(())
    })
    .unwrap();
    let unmasked_doc = s.active().unwrap().doc.clone();
    assert_eq!(apply_at(&mut s, 20, 20), child);
    history(&s, "Change gradient preset");
    assert_eq!(first_color(&s), [0.0; 3]);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(Arc::ptr_eq(&s.active().unwrap().doc, &unmasked_doc));
    assert_eq!(s.active().unwrap().active_layer, Some(background));
}
