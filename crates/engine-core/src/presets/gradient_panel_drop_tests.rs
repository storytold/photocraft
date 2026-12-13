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
fn unclipped_raster_drops_go_above_the_existing_clipping_run() {
    use photocraft_doc::Layer;
    use photocraft_geom::Rect;

    for (on_background, locked) in [(true, false), (false, true), (false, false)] {
        let mut s = session();
        let background = s.active().unwrap().active_layer.unwrap();
        let (target, first, second, upper) = s
            .edit("raster base and clipped siblings", |doc, _| {
                let raster = |name, x| {
                    let mut layer = Layer::raster(name, doc.pixel_format());
                    layer.surface_mut().unwrap().fill_rect(Rect::from_xywh(x, 10, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
                    layer
                };
                let mut base = raster("Raster base", 10);
                base.locks.all = locked;
                let target = if on_background { background } else { base.id };
                let mut first = raster("First clipped raster", 35);
                first.clipped = true;
                let mut second = raster("Second clipped raster", 65);
                second.clipped = true;
                let upper = Layer::raster("Unrelated raster", doc.pixel_format());
                let ids = (target, first.id, second.id, upper.id);
                if !on_background {
                    doc.layers.push(base);
                }
                doc.layers.extend([first, second, upper]);
                Ok(ids)
            })
            .unwrap();
        let before = s.active().unwrap().doc.clone();
        let fill = apply_at(&mut s, 15, 15);
        history(&s, "New Gradient Fill Layer");
        let doc = &s.active().unwrap().doc;
        let ids = doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>();
        let expected = if on_background {
            vec![background, first, second, fill, upper]
        } else if locked {
            vec![background, target, first, second, fill, upper]
        } else {
            vec![background, target, fill, first, second, upper]
        };
        assert_eq!(ids, expected);
        assert_eq!(doc.layer(fill).unwrap().clipped, !on_background && !locked);
        assert!(doc.layer(first).unwrap().clipped && doc.layer(second).unwrap().clipped);
        s.execute("edit.undo", json!({})).unwrap();
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before));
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
fn a_drop_over_an_adjustment_keeps_active_layer_insertion() {
    use photocraft_doc::{Adjustment, Layer, LayerMask};
    use photocraft_geom::Rect;

    let mut s = session();
    let background = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let anchor = s.active().unwrap().active_layer.unwrap();
    let shape = s.execute("shape.create", json!({"kind": "rect", "rect": [20, 20, 50, 45], "fill": "#ff0000"})).unwrap();
    let shape = LayerId(shape["layer"].as_u64().unwrap());
    let adjustment = s
        .edit("adjustment over a shape", |doc, active| {
            let mut layer = Layer::new("Invert", LayerContent::Adjustment(Adjustment::Invert));
            let mut mask = LayerMask::hide_all();
            mask.surface.fill_rect(Rect::new(20, 20, 45, 65), &[1.0]);
            layer.mask = Some(mask);
            let id = layer.id;
            doc.layers.push(layer);
            *active = Some(anchor);
            Ok(id)
        })
        .unwrap();
    let before = s.active().unwrap().doc.clone();

    assert_eq!(apply_at(&mut s, 60, 40), shape, "the uncovered part of the shape is edited in place");
    history(&s, "Set Shape Layer Fill");
    s.execute("edit.undo", json!({})).unwrap();

    let fill = apply_at(&mut s, 30, 40);
    history(&s, "New Gradient Fill Layer");
    let after = s.active().unwrap();
    assert_eq!(after.active_layer, Some(fill));
    assert_eq!(after.doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>(), [background, anchor, fill, shape, adjustment]);
    assert_eq!(after.doc.layer(shape).unwrap().content, before.layer(shape).unwrap().content);
    assert_eq!(after.doc.layer(adjustment), before.layer(adjustment));
    let inserted = after.doc.layer(fill).unwrap();
    assert!(!inserted.clipped && matches!(inserted.content, LayerContent::Fill(Fill::Gradient { .. })));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before));
    assert_eq!(s.active().unwrap().active_layer, Some(anchor));
}

#[test]
fn drops_convert_solid_and_pattern_fills_in_place() {
    use photocraft_doc::{Color, Layer, Pattern};
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;

    for from_pattern in [false, true] {
        let mut s = session();
        let background = s.active().unwrap().active_layer.unwrap();
        let name = if from_pattern { "Pat" } else { "Solid" };
        let (target, upper) = s
            .edit("fill with a transparent raster above it", |doc, _| {
                let fill = if from_pattern {
                    let mut tile = Surface::new(doc.pixel_format());
                    tile.fill_rect(Rect::new(0, 0, 2, 2), &[0.0, 1.0, 0.0, 1.0]);
                    let pattern = Pattern::new("Opaque pattern", tile, 2, 2);
                    let fill = Fill::Pattern { name: pattern.name.clone(), id: pattern.id.clone(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) };
                    doc.patterns.push(pattern);
                    fill
                } else {
                    Fill::Solid(Color::rgb(1.0, 0.0, 0.0))
                };
                let target = Layer::new(name, LayerContent::Fill(fill));
                let upper = Layer::new("Empty top", LayerContent::Raster(Surface::new(doc.pixel_format())));
                let ids = (target.id, upper.id);
                doc.layers.extend([target, upper]);
                let mut selection = Surface::new(photocraft_color::PixelFormat::GRAY8);
                selection.fill_rect(Rect::new(0, 0, 20, 20), &[1.0]);
                doc.selection = Some(selection);
                Ok(ids)
            })
            .unwrap();
        let before = s.active().unwrap();
        let doc = before.doc.clone();
        let steps = before.history.past_len();
        assert_eq!(apply_at(&mut s, 110, 70), target);
        history(&s, "Change gradient preset");
        let after = s.active().unwrap();
        assert_eq!(after.history.past_len(), steps + 1);
        assert_eq!(after.active_layer, Some(background));
        assert_eq!(after.doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>(), [background, target, upper]);
        assert_eq!(after.doc.selection, doc.selection);
        let layer = after.doc.layer(target).unwrap();
        assert_eq!(layer.name, name);
        assert!(!layer.clipped);
        let LayerContent::Fill(Fill::Gradient { stops, .. }) = &layer.content else { panic!("the same layer became a Gradient Fill") };
        assert_eq!(stops.iter().map(|(_, color)| color.to_rgb()).collect::<Vec<_>>(), [[0.0; 3], [1.0; 3]]);
        s.execute("edit.undo", json!({})).unwrap();
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc));
        assert_eq!(s.active().unwrap().active_layer, Some(background));
    }
}

#[test]
fn a_drop_passes_through_transparent_solids_and_phased_pattern_gaps() {
    use photocraft_doc::{Color, Layer, Pattern};
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;

    for from_pattern in [false, true] {
        let mut s = session();
        let background = s.active().unwrap().active_layer.unwrap();
        let (under, cover) = s
            .edit("place a transparent fill over a solid", |doc, _| {
                let under = Layer::new("Opaque solid", LayerContent::Fill(Fill::Solid(Color::WHITE)));
                let fill = if from_pattern {
                    let mut tile = Surface::new(doc.pixel_format());
                    tile.fill_rect(Rect::new(0, 0, 4, 4), &[0.0, 1.0, 0.0, 1.0]);
                    let pattern = Pattern::new("Half transparent", tile, 8, 4);
                    let fill = Fill::Pattern { name: pattern.name.clone(), id: pattern.id.clone(), scale: 1.0, angle: 0.0, link: false, phase: (4.0, 0.0) };
                    doc.patterns.push(pattern);
                    fill
                } else {
                    Fill::Solid(Color::rgba(1.0, 0.0, 0.0, 0.0))
                };
                let cover = Layer::new("Cover", LayerContent::Fill(fill));
                let ids = (under.id, cover.id);
                doc.layers.extend([under, cover]);
                Ok(ids)
            })
            .unwrap();
        let before = s.active().unwrap().doc.clone();
        assert_eq!(apply_at(&mut s, 9, 15), under, "drop through the transparent point");
        history(&s, "Change gradient preset");
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>(), [background, under, cover]);
        assert_eq!(doc.layer(cover).unwrap().content, before.layer(cover).unwrap().content);
        s.execute("edit.undo", json!({})).unwrap();
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before));
        if from_pattern {
            assert_eq!(apply_at(&mut s, 13, 15), cover, "convert the opaque part of the same phased pattern");
            history(&s, "Change gradient preset");
            s.execute("edit.undo", json!({})).unwrap();
            assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before));
        }
    }
}

#[test]
fn a_drop_skips_zero_fill_normal_rasters_without_a_visible_effect() {
    use photocraft_doc::{BlendMode, Color, FxCommon, Layer};
    use photocraft_geom::Rect;

    for (blend, overlay, hits_raster) in
        [(BlendMode::Normal, None, false), (BlendMode::Normal, Some(0.0), false), (BlendMode::Normal, Some(1.0), true), (BlendMode::HardMix, None, true)]
    {
        let mut s = session();
        let background = s.active().unwrap().active_layer.unwrap();
        let (under, raster) = s
            .edit("put a zero-Fill raster over a solid", |doc, _| {
                let under = Layer::new("Opaque solid", LayerContent::Fill(Fill::Solid(Color::WHITE)));
                let mut raster = Layer::raster("Zero Fill", doc.pixel_format());
                raster.surface_mut().unwrap().fill_rect(Rect::new(10, 10, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
                raster.blend = blend;
                raster.fill_opacity = 0.0;
                if let Some(opacity) = overlay {
                    raster.effects.enabled = true;
                    raster.effects.items.push(Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, opacity), color: Color::BLACK });
                }
                let ids = (under.id, raster.id);
                doc.layers.extend([under, raster]);
                Ok(ids)
            })
            .unwrap();
        let before = s.active().unwrap().doc.clone();
        let fill = apply_at(&mut s, 15, 15);
        let doc = &s.active().unwrap().doc;
        let ids = doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>();
        if hits_raster {
            assert_eq!(ids, [background, under, raster, fill]);
            assert!(doc.layer(fill).unwrap().clipped);
            history(&s, "New Gradient Fill Layer");
        } else {
            assert_eq!(fill, under);
            assert_eq!(ids, [background, under, raster]);
            history(&s, "Change gradient preset");
        }
        s.execute("edit.undo", json!({})).unwrap();
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before));
    }
}

#[test]
fn a_drop_between_glyphs_adds_a_smooth_gradient_overlay_and_the_next_drop_replaces_it() {
    use photocraft_doc::Color;

    let mut s = session();
    let other = Effect::ColorOverlay {
        common: photocraft_doc::FxCommon::new(photocraft_doc::BlendMode::Normal, 0.5),
        color: photocraft_doc::Color::rgb(1.0, 1.0, 0.0),
    };
    let text = s
        .edit("two glyphs with a gap", |doc, _| {
            use photocraft_doc::{Layer, TextLayer};
            use photocraft_geom::Rect;
            use photocraft_raster::Surface;

            let mut cache = Surface::new(doc.pixel_format());
            for x in [10, 20] {
                cache.fill_rect(Rect::new(x, 10, x + 4, 20), &[0.0, 0.0, 0.0, 1.0]);
            }
            let mut layer = Layer::new("Type", LayerContent::Text(TextLayer { cache: Some(cache), ..Default::default() }));
            layer.effects.items.push(other.clone());
            let id = layer.id;
            doc.layers.push(layer);
            Ok(id)
        })
        .unwrap();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    assert_eq!(apply_at(&mut s, 17, 15), text);
    history(&s, "Gradient Overlay");
    let after_first = s.active().unwrap().doc.clone();
    let layer = after_first.layer(text).unwrap();
    let [kept, Effect::GradientOverlay { common, gradient, dither, interpolation: Some(source) }] = layer.effects.items.as_slice() else {
        panic!("one Gradient Overlay with its editable source alongside the existing effect")
    };
    assert_eq!(kept, &other);
    assert!(layer.effects.enabled && common.enabled && !*dither);
    assert_eq!((common.blend, common.opacity), (photocraft_doc::BlendMode::Normal, 1.0));
    assert_eq!((gradient.angle, gradient.scale, gradient.style, gradient.offset), (90.0, 1.0, GradientStyle::Linear, (0.0, 0.0)));
    assert!(gradient.align && !gradient.reverse);
    assert_eq!(source.method, "smooth");
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);

    let trailing_effect = Effect::ColorOverlay {
        common: photocraft_doc::FxCommon::new(photocraft_doc::BlendMode::Multiply, 0.75),
        color: photocraft_doc::Color::rgb(0.0, 1.0, 1.0),
    };
    s.edit("place another effect after the first drop", |doc, _| {
        doc.layer_mut(text).unwrap().effects.items.push(trailing_effect.clone());
        Ok(())
    })
    .unwrap();
    let before_second = s.active().unwrap().doc.clone();
    let result = s.execute("gradient.presets.apply", json!({"at": [17, 15], "stops": ["#0000ff", "#ff00ff"]})).unwrap();
    assert_eq!(result["layer"], text.0);
    history(&s, "Gradient Overlay");
    let after_second = s.active().unwrap();
    assert_eq!(after_second.history.past_len(), steps + 3);
    assert_eq!(after_second.doc.layers.len(), before.layers.len());
    let layer = after_second.doc.layer(text).unwrap();
    let [kept, Effect::GradientOverlay { gradient: newest, interpolation: Some(source), .. }, trailing] = layer.effects.items.as_slice() else {
        panic!("the existing Gradient Overlay was replaced between the other two effects")
    };
    assert_eq!(kept, &other);
    assert_eq!(trailing, &trailing_effect);
    assert_eq!(source.method, "smooth");
    assert_eq!(source.stops, [(0.0, Color::rgb(0.0, 0.0, 1.0)), (1.0, Color::rgb(1.0, 0.0, 1.0))]);
    // Smooth baking round-trips through Oklab. Check the render stops at RGB8 precision.
    let (start, blue) = newest.stops.first().unwrap();
    let (end, magenta) = newest.stops.last().unwrap();
    assert_eq!((*start, blue.to_rgba8()), (0.0, [0, 0, 255, 255]));
    assert_eq!((*end, magenta.to_rgba8()), (1.0, [255, 0, 255, 255]));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before_second));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &after_first));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before));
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
