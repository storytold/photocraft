//! #31571: a click on a pattern in the Patterns panel applies it to the active layer, in one history step.

use photocraft_doc::{BlendMode, Document, Effect, Fill, LayerContent, LayerId, Pattern};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

fn session(params: Value) -> Session {
    let mut s = crate::session();
    let mut new = json!({"width": 64, "height": 48, "background": "white"});
    new.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    s.execute("file.new", new).unwrap();
    s
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

/// The number of history steps and the name of the last one.
fn history(s: &Session) -> (usize, Option<String>) {
    let history = &s.active().unwrap().history;
    (history.past_len(), history.undo_label().map(str::to_string))
}

/// Clicks `pattern` and expects one step named `step`; the changed layer.
fn click(s: &mut Session, pattern: &str, step: &str) -> LayerId {
    let before = history(s).0;
    let reply = s.execute("pattern.presets.select", json!({"pattern": pattern})).unwrap();
    assert_eq!(history(s), (before + 1, Some(step.to_string())));
    LayerId(reply["layer"].as_u64().unwrap())
}

/// A click that only selects the pattern.
fn only_selects(s: &mut Session, what: &str) {
    let (before, steps) = (s.active().unwrap().doc.clone(), history(s));
    s.execute("pattern.presets.select", json!({"pattern": "Dots"})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc), "{what}: the document is unchanged");
    assert_eq!(history(s), steps, "{what}");
    assert_eq!(super::current(s).unwrap().display_name(), "Dots", "{what}: the pattern is selected");
}

/// A click adds a fill layer with `pattern` directly above the active layer, clipped to it, and makes it active.
fn adds_a_fill(s: &mut Session, what: &str) {
    let below = active(s);
    let fill = click(s, "Bricks", "New Pattern Fill Layer");
    assert_eq!(active(s), fill, "{what}: the new layer is active");
    let order: Vec<LayerId> = doc(s).layers.iter().map(|l| l.id).collect();
    let at = |id: LayerId| order.iter().position(|l| *l == id).unwrap();
    assert_eq!(at(fill), at(below) + 1, "{what}: directly above");
    let layer = doc(s).layer(fill).unwrap();
    assert!(layer.clipped && layer.name.starts_with("Pattern Fill"), "{what}: {}", layer.name);
    let LayerContent::Fill(Fill::Pattern { name, scale, angle, link, phase, .. }) = &layer.content else { panic!("{what}: no pattern fill") };
    assert_eq!((name.as_str(), *scale, *angle, *link, *phase), ("Bricks", 1.0, 0.0, true, (0.0, 0.0)), "{what}");
}

fn new_layer(s: &mut Session) {
    s.execute("layer.new.layer", json!({})).unwrap();
}

#[test]
fn a_pixel_layer_group_smart_object_or_adjustment_layer_gets_a_clipped_fill_layer() {
    type Prepare = fn(&mut Session);
    let cases: [(&str, Prepare); 6] = [
        ("pixel layer", |_| ()),
        ("hidden layer", |s| {
            let id = active(s);
            s.execute("layer.setProps", json!({"layer": id.0, "visible": false})).unwrap();
        }),
        ("transparency locked", |s| drop(s.execute("layer.lockLayers", json!({"transparency": true})).unwrap())),
        ("smart object", |s| {
            s.edit("paint", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }),
        ("group", |s| drop(s.execute("layer.new.group", json!({})).unwrap())),
        ("adjustment layer", |s| drop(s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap())),
    ];
    for (what, prepare) in cases {
        let mut s = session(json!({}));
        new_layer(&mut s);
        prepare(&mut s);
        adds_a_fill(&mut s, what);
    }
}

#[test]
fn the_same_in_other_modes_and_depths() {
    for (mode, depth) in [("rgb", 16), ("rgb", 32), ("cmyk", 8), ("grayscale", 8), ("lab", 8)] {
        let mut s = session(json!({"mode": mode, "depth": depth}));
        new_layer(&mut s);
        adds_a_fill(&mut s, &format!("{mode} {depth}"));
    }
}

#[test]
fn a_selection_becomes_the_mask_of_the_new_layer() {
    let mut s = session(json!({}));
    new_layer(&mut s);
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 8, "height": 8})).unwrap();
    let fill = click(&mut s, "Bricks", "New Pattern Fill Layer");
    let mask = doc(&s).layer(fill).unwrap().mask.as_ref().expect("a mask");
    assert!(mask.surface.pixel(12, 12)[0] > mask.surface.pixel(30, 30)[0], "it shows the selected part");
}

#[test]
fn a_pattern_fill_layer_takes_the_pattern() {
    let mut s = session(json!({}));
    new_layer(&mut s);
    let fill = click(&mut s, "Bricks", "New Pattern Fill Layer");
    let layers = doc(&s).layers.len();
    assert_eq!(click(&mut s, "Dots", "Modify Pattern Fill Layer"), fill);
    assert_eq!(doc(&s).layers.len(), layers);
    assert!(matches!(&doc(&s).layer(fill).unwrap().content, LayerContent::Fill(Fill::Pattern { name, .. }) if name == "Dots"));
}

#[test]
fn a_shape_is_filled_and_keeps_its_bounds() {
    let mut s = session(json!({}));
    s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 20, 12]})).unwrap();
    let shape = active(&s);
    let bounds = |s: &Session| match &doc(s).layer(shape).unwrap().content {
        LayerContent::Shape(shape) => shape.path.curve_bounds(),
        _ => panic!("not a shape"),
    };
    let before = bounds(&s);
    assert_eq!(click(&mut s, "Bricks", "Set Shape Layer Fill"), shape);
    assert_eq!(bounds(&s), before);
    let LayerContent::Shape(filled) = &doc(&s).layer(shape).unwrap().content else { panic!("not a shape") };
    assert!(matches!(&filled.fill, Some(Fill::Pattern { name, .. }) if name == "Bricks"));
}

#[test]
fn a_type_layer_gets_a_pattern_overlay() {
    let mut s = session(json!({}));
    s.execute("type.create", json!({"x": 5, "y": 30, "text": "Hi", "size": 20})).unwrap();
    let text = active(&s);
    assert_eq!(click(&mut s, "Bricks", "Pattern Overlay"), text);
    let effects = &doc(&s).layer(text).unwrap().effects;
    assert!(effects.enabled);
    let [Effect::PatternOverlay { common, name, scale, angle, link, phase, .. }] = &effects.items[..] else { panic!("{:?}", effects.items) };
    assert_eq!((common.blend, common.opacity), (BlendMode::Normal, 1.0));
    assert_eq!((name.as_str(), *scale, *angle, *link, *phase), ("Bricks", 1.0, 0.0, true, (0.0, 0.0)));
}

#[test]
fn elsewhere_a_click_only_selects_the_pattern() {
    let mut s = session(json!({}));
    only_selects(&mut s, "the Background");
    new_layer(&mut s);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    only_selects(&mut s, "a fully locked layer");
    // Not measured, so as before.
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap();
    only_selects(&mut s, "a Solid Color fill layer");
    s.execute("type.create", json!({"x": 5, "y": 30, "text": "Hi", "size": 20})).unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    only_selects(&mut s, "a locked type layer");
}

#[test]
fn a_tools_picker_changes_no_layer() {
    let mut s = session(json!({}));
    new_layer(&mut s);
    let (before, steps) = (s.active().unwrap().doc.clone(), history(&s));
    s.execute("pattern.presets.select", json!({"pattern": "Dots", "applyToLayer": false})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(history(&s), steps);
    assert_eq!(super::current(&s).unwrap().display_name(), "Dots");
}

/// The click answers to the authorization hook like the command that makes the same edit, before anything changes.
#[test]
fn a_denied_click_changes_nothing_and_leaves_a_floating_selection_floating() {
    fn select_only(id: &str, _: &Value) -> crate::Result<()> {
        if id == "pattern.presets.select" { Ok(()) } else { Err(crate::EngineError::Other(format!("`{id}` is denied"))) }
    }
    let mut s = session(json!({}));
    new_layer(&mut s);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("pattern.presets.select", json!({"pattern": "Dots", "applyToLayer": false})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 10})).unwrap();
    let (before, steps) = (s.active().unwrap().doc.clone(), history(&s));
    s.authorize = Some(select_only);
    let error = s.execute("pattern.presets.select", json!({"pattern": "Bricks"})).unwrap_err().to_string();
    assert!(error.contains("layer.newFillLayer.pattern"), "{error}");
    assert!(s.active().unwrap().floating.is_some(), "the piece still floats");
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(history(&s), steps);
    assert_eq!(super::current(&s).unwrap().display_name(), "Dots", "the pattern selected before");
}

/// A pattern too large for the compositor paints nothing, so a click with it is refused as a drop is.
#[test]
fn a_pattern_too_large_to_paint_is_refused() {
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    let mut s = session(json!({}));
    new_layer(&mut s);
    let mut big = s.patterns.items[0].clone();
    (big.id, big.name, big.width, big.height) = ("too-big".into(), "Too Big".into(), 5000, 5000);
    big.surface = photocraft_raster::Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.patterns.items.push(big);
    let (before, steps) = (s.active().unwrap().doc.clone(), history(&s));
    let error = s.execute("pattern.presets.select", json!({"pattern": "too-big"})).unwrap_err().to_string();
    assert!(error.contains("would paint nothing"), "{error}");
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(history(&s), steps);
}

/// Only choosing a pattern is no edit: a moved piece keeps floating.
#[test]
fn choosing_a_pattern_leaves_a_floating_selection_floating() {
    for (what, params) in [("a tool's picker", json!({"pattern": "Dots", "applyToLayer": false})), ("the Background", json!({"pattern": "Dots"}))] {
        let mut s = session(json!({}));
        if what != "the Background" {
            new_layer(&mut s);
            s.edit("paint", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
        }
        s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
        s.execute("select.float", json!({"dx": 10})).unwrap();
        let steps = history(&s);
        s.execute("pattern.presets.select", params).unwrap();
        assert!(s.active().unwrap().floating.is_some(), "{what}");
        assert_eq!(history(&s), steps, "{what}");
    }
}

/// The library pattern `name`.
fn library(s: &Session, name: &str) -> Pattern {
    s.patterns.items.iter().find(|pattern| pattern.name == name).unwrap().clone()
}

/// The pattern the Pattern Fill layer `id` paints.
fn painted(s: &Session, id: LayerId) -> Pattern {
    let LayerContent::Fill(Fill::Pattern { id, .. }) = &doc(s).layer(id).unwrap().content else { panic!("no pattern fill") };
    doc(s).patterns.iter().find(|pattern| pattern.id == *id).unwrap().clone()
}

/// The panel sends the library's id. A pattern of the document that has it as its name, or as its id, is another one.
#[test]
fn the_library_pattern_clicked_wins_over_the_documents() {
    for same_id in [false, true] {
        let mut s = session(json!({}));
        new_layer(&mut s);
        let (bricks, dots) = (library(&s, "Bricks"), library(&s, "Dots"));
        let other = if same_id { Pattern { id: bricks.id.clone(), ..dots } } else { Pattern { id: "own".into(), name: bricks.id.clone(), ..dots } };
        s.edit("Pattern", |doc, _| {
            doc.patterns.push(other.clone());
            Ok(())
        })
        .unwrap();
        let fill = click(&mut s, &bricks.id, "New Pattern Fill Layer");
        assert!(painted(&s, fill).surface == bricks.surface, "same id: {same_id}");
        assert!(doc(&s).patterns.contains(&other), "the document keeps its own");
        assert_eq!(super::current(&s).unwrap().id, bricks.id);
    }
}

/// A locked Pattern Fill layer that cannot take the pattern leaves the one selected before.
#[test]
fn a_failed_change_keeps_the_selected_pattern() {
    let mut s = session(json!({}));
    s.execute("layer.newFillLayer.pattern", json!({"pattern": "Dots"})).unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    s.execute("pattern.presets.select", json!({"pattern": "Dots", "applyToLayer": false})).unwrap();
    let (bricks, dots) = (library(&s, "Bricks"), library(&s, "Dots"));
    // Both ids the pattern could be copied in under are taken.
    let copy = Pattern::new(format!("{}\u{0}copy", bricks.name), bricks.surface.clone(), bricks.width, bricks.height).id;
    s.edit("Patterns", |doc, _| {
        doc.patterns.extend([bricks.id.clone(), copy].map(|id| Pattern { id, ..dots.clone() }));
        Ok(())
    })
    .unwrap();
    let steps = history(&s);
    s.execute("pattern.presets.select", json!({"pattern": bricks.id})).unwrap_err();
    assert_eq!(history(&s), steps);
    assert_eq!(super::current(&s).unwrap().display_name(), "Dots");
}

/// The pattern the fallback would give a locked or unmeasured Pattern Fill layer passes every check, and only the edit
/// itself fails (a cancelled context stands for an unreadable scratch tile): the selected pattern stays, as the layer's.
#[test]
fn a_fallback_edit_that_fails_keeps_the_selected_pattern() {
    let mut s = session(json!({}));
    s.execute("layer.newFillLayer.pattern", json!({"pattern": "Dots"})).unwrap();
    let fill = active(&s);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    s.execute("pattern.presets.select", json!({"pattern": "Dots", "applyToLayer": false})).unwrap();
    let (before, steps) = (s.active().unwrap().doc.clone(), history(&s));
    let cancelled = crate::jobs::JobCtx::new();
    cancelled.cancel();
    s.set_inline_job_ctx(Some(cancelled));
    let refused = s.execute("pattern.presets.select", json!({"pattern": "Bricks"}));
    s.set_inline_job_ctx(None);
    assert!(matches!(refused, Err(crate::EngineError::Cancelled)), "the edit is what fails: {refused:?}");
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(history(&s), steps);
    assert_eq!(super::current(&s).unwrap().display_name(), "Dots");
    // Tried again, it takes the pattern and selects it.
    s.execute("pattern.presets.select", json!({"pattern": "Bricks"})).unwrap();
    assert_eq!(painted(&s, fill).name, "Bricks");
    assert_eq!(super::current(&s).unwrap().display_name(), "Bricks");
}

#[test]
fn a_wrong_pattern_or_flag_is_refused() {
    let mut s = session(json!({}));
    new_layer(&mut s);
    let steps = history(&s);
    let wrong_flags = [json!("false"), json!(null), json!(0), json!(1)].map(|flag| json!({"pattern": "Bricks", "applyToLayer": flag}));
    for params in [json!({}), json!({"pattern": " "}), json!({"pattern": 7}), json!({"pattern": null})].into_iter().chain(wrong_flags) {
        assert!(s.execute("pattern.presets.select", params.clone()).is_err(), "{params}");
    }
    assert_eq!(history(&s), steps);
}

/// A click a pixel-locked Pattern Fill layer refuses, or a request that is wrong, stops before a moved floating mask is
/// placed: the piece floats on and no History step is added.
#[test]
fn a_refused_change_of_a_fill_layer_leaves_a_floating_mask_floating() {
    let mut s = session(json!({}));
    s.execute("layer.newFillLayer.pattern", json!({"pattern": "Dots"})).unwrap();
    s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    s.execute("pattern.presets.select", json!({"pattern": "Dots", "applyToLayer": false})).unwrap();
    let (bricks, dots) = (library(&s, "Bricks"), library(&s, "Dots"));
    let copy = Pattern::new(format!("{}\u{0}copy", bricks.name), bricks.surface.clone(), bricks.width, bricks.height).id;
    s.edit("Patterns", |doc, _| {
        doc.patterns.extend([bricks.id.clone(), copy].map(|id| Pattern { id, ..dots.clone() }));
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 10, "target": "mask"})).unwrap();
    assert!(s.active().unwrap().floating.is_some());
    let steps = history(&s);
    let wrong = [
        json!({"pattern": bricks.id}),
        json!({"pattern": "No Such Pattern"}),
        json!({"pattern": " "}),
        json!({"pattern": 7}),
        json!({}),
        json!({"pattern": "Dots", "applyToLayer": "false"}),
        json!({"pattern": "Dots", "applyToLayer": null}),
    ];
    for params in wrong {
        assert!(s.execute("pattern.presets.select", params.clone()).is_err(), "{params}");
        assert!(s.active().unwrap().floating.is_some(), "the piece still floats: {params}");
        assert_eq!(history(&s), steps, "{params}");
        assert_eq!(super::current(&s).unwrap().display_name(), "Dots", "{params}");
    }
}

/// A pattern dropped on a type layer that has no effects yet follows Expand New Effects as a click does.
#[test]
fn a_dropped_first_effect_opens_or_closes_its_list_as_the_option_says() {
    for expand in [true, false] {
        let mut s = session(json!({}));
        s.prefs.edit(|prefs| {
            prefs.dialogs.insert("ui.layersPanelOptions".into(), json!({"expandNewEffects": expand}));
        });
        s.execute("type.create", json!({"x": 5, "y": 30, "text": "Hi", "size": 20})).unwrap();
        let text = active(&s);
        let (x, y) = (0..64)
            .flat_map(|x| (0..48).map(move |y| (x, y)))
            .find(|(x, y)| crate::presets::gradients::drop_target(doc(&s), *x, *y) == Some(text))
            .expect("a point of the type layer");
        let reply = s.execute("pattern.presets.apply", json!({"pattern": "Bricks", "at": [x, y]})).unwrap();
        assert_eq!(reply["layer"], json!(text.0));
        assert!(!doc(&s).layer(text).unwrap().effects.items.is_empty());
        assert_eq!(s.active().unwrap().fx_collapsed.contains(&text), !expand);
    }
}

/// The effects list of a layer that gets its first effect follows Expand New Effects.
#[test]
fn a_first_effect_opens_or_closes_its_list_as_the_option_says() {
    for expand in [true, false] {
        let mut s = session(json!({}));
        s.prefs.edit(|prefs| {
            prefs.dialogs.insert("ui.layersPanelOptions".into(), json!({"expandNewEffects": expand}));
        });
        s.execute("type.create", json!({"x": 5, "y": 30, "text": "Hi", "size": 20})).unwrap();
        let text = click(&mut s, "Bricks", "Pattern Overlay");
        assert_eq!(s.active().unwrap().fx_collapsed.contains(&text), !expand);
    }
}
