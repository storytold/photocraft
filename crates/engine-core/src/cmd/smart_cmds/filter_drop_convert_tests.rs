//! Smart filters dropped on a layer that is not a smart object (#12991): a pixel, type, shape or fill layer is
//! converted to a smart object and takes the filters, in one undo step; a layer Convert to Smart Object does not
//! take (an adjustment layer, a group) or cannot convert (an empty layer) refuses the drop and nothing changes, as
//! does a type layer whose Text Replacement variable the conversion would break.

use super::*;

const OFFSET: &str = "filter.other.offset";

/// Adds a layer of one kind and returns it.
type MakeLayer = fn(&mut Session) -> LayerId;

/// A document with the smart object "Smart A" carrying one Offset smart filter. Returns the session and A.
fn filtered_smart() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s, Rect::new(10, 4, 22, 18), [0.8, 0.2, 0.1, 1.0]);
    let a = LayerId(s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.execute(OFFSET, json!({"horizontal": 5, "undefinedAreas": "transparent"})).unwrap();
    (s, a)
}

fn paint(s: &mut Session, rect: Rect, color: [f32; 4]) {
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("setup", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(rect, &color);
        Ok(())
    })
    .unwrap();
}

fn new_layer(s: &mut Session, command: &str, params: Value) -> LayerId {
    s.execute(command, params).unwrap();
    s.active().unwrap().active_layer.unwrap()
}

fn painted_layer(s: &mut Session) -> LayerId {
    let id = new_layer(s, "layer.new.layer", json!({}));
    paint(s, Rect::new(2, 8, 12, 20), [0.1, 0.3, 0.9, 1.0]);
    id
}

fn filters(s: &Session, id: LayerId) -> Vec<String> {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.smart_filters.iter().map(|f| f.command.clone()).collect(),
        _ => Vec::new(),
    }
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn flat(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

#[test]
fn smart_filters_dropped_on_a_layer_convert_it_in_one_step() {
    let kinds: [(&str, MakeLayer); 4] = [
        ("pixel", painted_layer),
        ("type", |s| new_layer(s, "type.create", json!({"x": 2, "y": 20, "text": "Hi", "size": 16}))),
        ("shape", |s| new_layer(s, "shape.create", json!({"kind": "rect", "rect": [4, 4, 12, 12], "fill": "#3366cc"}))),
        ("fill", |s| new_layer(s, "layer.newFillLayer.solidColor", json!({"color": "#336633"}))),
    ];
    for (kind, make) in kinds {
        for copy in [true, false] {
            let case = format!("{kind}, copy {copy}");
            let (mut s, a) = filtered_smart();
            let target = make(&mut s);
            assert!(takes_smart_filters(&s.active().unwrap().doc, target), "{case}: the panel offers the drop");
            let (before, steps_before) = (flat(&s), steps(&s));
            let r = s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": target.0, "copy": copy})).unwrap();
            let smart = LayerId(r["to"].as_u64().unwrap());
            assert_eq!(r["converted"], json!(true), "{case}");
            let st = s.active().unwrap();
            assert!(st.doc.layer(target).is_none(), "{case}: the layer became the smart object");
            assert!(matches!(st.doc.layer(smart).unwrap().content, LayerContent::Smart(_)), "{case}");
            assert_eq!(st.active_layer, Some(smart), "{case}: the converted layer stays active");
            assert_eq!(st.selected_layers(), [smart], "{case}: and selected");
            assert_eq!(filters(&s, smart), [OFFSET], "{case}: the filter landed");
            assert_eq!(filters(&s, a), if copy { vec![OFFSET.to_string()] } else { Vec::new() }, "{case}: Smart A");
            assert_ne!(flat(&s), before, "{case}: the filter applies");
            assert_eq!(steps(&s), steps_before + 1, "{case}: one undo step");
            s.undo();
            let st = s.active().unwrap();
            assert!(st.doc.layer(target).is_some_and(|l| !matches!(l.content, LayerContent::Smart(_))), "{case}: undo restores the layer");
            assert_eq!(filters(&s, a), [OFFSET], "{case}: undo restores Smart A");
            assert_eq!(flat(&s), before, "{case}: undo restores the look");
        }
    }
}

#[test]
fn smart_filters_are_refused_by_a_layer_that_does_not_convert() {
    let kinds: [(&str, MakeLayer); 3] = [
        ("empty pixel layer", |s| new_layer(s, "layer.new.layer", json!({}))),
        ("adjustment layer", |s| new_layer(s, "layer.newAdjustmentLayer.invert", json!({}))),
        ("group", |s| new_layer(s, "layer.new.group", json!({}))),
    ];
    for (kind, make) in kinds {
        let (mut s, a) = filtered_smart();
        let target = make(&mut s);
        let (before, steps_before) = (flat(&s), steps(&s));
        assert!(s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": target.0, "copy": true})).is_err(), "{kind}: refused");
        let st = s.active().unwrap();
        assert!(st.doc.layer(target).is_some_and(|l| !matches!(l.content, LayerContent::Smart(_))), "{kind}: not converted");
        assert_eq!(filters(&s, a), [OFFSET], "{kind}");
        assert_eq!(steps(&s), steps_before, "{kind}: no undo step");
        assert_eq!(flat(&s), before, "{kind}");
    }
    // The panel offers no drop on an adjustment layer or a group; an empty layer is offered and refused, as
    // Convert to Smart Object refuses it.
    let (mut s, _) = filtered_smart();
    let adjustment = new_layer(&mut s, "layer.newAdjustmentLayer.invert", json!({}));
    let group = new_layer(&mut s, "layer.new.group", json!({}));
    let doc = &s.active().unwrap().doc;
    assert!(!takes_smart_filters(doc, adjustment) && !takes_smart_filters(doc, group));
}

/// The converted layer takes the dropped-on layer's place in a multi-layer selection, whether it was the active
/// layer or another selected layer was.
#[test]
fn a_converted_layer_keeps_its_place_in_the_layer_selection() {
    for target_active in [true, false] {
        let case = format!("target active {target_active}");
        let (mut s, a) = filtered_smart();
        let target = painted_layer(&mut s);
        let active = if target_active { target } else { a };
        crate::layer_multi_cmds::reselect(&mut s, vec![a, target], Some(active));
        let r = s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": target.0, "copy": true})).unwrap();
        let smart = LayerId(r["to"].as_u64().unwrap());
        let st = s.active().unwrap();
        let mut selected = st.selected_layers().to_vec();
        selected.sort_unstable();
        let mut expected = vec![a, smart];
        expected.sort_unstable();
        assert_eq!(selected, expected, "{case}: both stay selected");
        assert_eq!(st.active_layer, Some(if target_active { smart } else { a }), "{case}: the active layer follows");
    }
}

/// A Fabric mockup filter dropped on the pixel layer that is its own base would depend on itself once the layer is
/// converted: the drop is refused instead of keeping a reference to the replaced layer and losing the shading.
#[test]
fn a_mockup_filter_dropped_on_its_own_base_is_refused() {
    let (mut s, a) = filtered_smart();
    let base = painted_layer(&mut s);
    s.edit("setup", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(a).unwrap().content else { panic!("Smart A is a smart object") };
        let params = &mut sm.smart_filters[0].params;
        params["__mockupSurface"] = json!(true);
        params["__mockupBaseLayer"] = json!(base.0);
        Ok(())
    })
    .unwrap();
    let steps_before = steps(&s);
    let err = s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": base.0, "copy": true})).unwrap_err();
    assert!(err.to_string().contains("cyclic"), "refused as a cycle: {err}");
    let st = s.active().unwrap();
    assert!(st.doc.layer(base).is_some_and(|l| !matches!(l.content, LayerContent::Smart(_))), "not converted");
    assert_eq!(steps(&s), steps_before, "no undo step");
}

/// A refused drop leaves a floating selection floating: the piece is not placed and no Move step is added. The same
/// holds for each refusal that reads the document only, and a drop that is accepted drops the piece first.
#[test]
fn a_refused_drop_leaves_a_floating_piece_floating() {
    let (mut s, a) = filtered_smart();
    let bound = new_layer(&mut s, "type.create", json!({"x": 2, "y": 20, "text": "Old", "size": 16}));
    s.execute("image.variables.define", json!({"defs": [{"name": "headline", "layer": bound.0, "type": "textReplacement"}]})).unwrap();
    let base = painted_layer(&mut s);
    s.edit("setup", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(a).unwrap().content else { panic!("Smart A is a smart object") };
        let params = &mut sm.smart_filters[0].params;
        params["__mockupSurface"] = json!(true);
        params["__mockupBaseLayer"] = json!(base.0);
        Ok(())
    })
    .unwrap();
    let empty = new_layer(&mut s, "layer.new.layer", json!({}));
    let plain = painted_layer(&mut s);
    s.execute("select.rect", json!({"x": 2, "y": 8, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"dx": 3, "dy": 0})).unwrap();
    let steps_before = steps(&s);

    for (what, params) in [
        ("a type layer with a Text Replacement variable", json!({"from": a.0, "to": bound.0, "copy": true})),
        ("a mockup filter on its own base", json!({"from": a.0, "to": base.0, "copy": true})),
        ("the source as the target", json!({"from": a.0, "to": a.0})),
        ("a filter out of range", json!({"from": a.0, "to": plain.0, "filter": 9})),
        ("a missing target", json!({"from": a.0, "to": 9999})),
        ("an empty layer, which the conversion refuses", json!({"from": a.0, "to": empty.0})),
    ] {
        s.execute("layer.smartFilter.transfer", params).unwrap_err();
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some(), "{what}: the piece still floats");
        assert_eq!(steps(&s), steps_before, "{what}: no Move step");
    }

    s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": plain.0, "copy": true})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none(), "an accepted drop places the piece first");
}

/// The edit's re-render can refuse a drop that the checks accept: moving the filters of a linked smart object whose
/// file is missing leaves it with nothing to render. With a piece floating, that is found before the piece drops, so
/// the piece still floats and no Move step is added.
#[test]
fn a_drop_refused_by_the_re_render_leaves_a_floating_piece_floating() {
    let (mut s, a) = filtered_smart();
    let target = painted_layer(&mut s);
    s.edit("setup", |doc, _| {
        smart_mut(doc, a)?.source = SmartSource::Linked { path: "no-such-linked-file.png".into() };
        Ok(())
    })
    .unwrap();
    let before = filters(&s, a);
    s.execute("select.rect", json!({"x": 2, "y": 8, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"dx": 3, "dy": 0})).unwrap();
    let steps_before = steps(&s);

    s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": target.0})).unwrap_err();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
    assert_eq!(steps(&s), steps_before, "no Move step");
    assert_eq!(filters(&s, a), before, "no filter moved");
    assert!(s.active().unwrap().doc.layer(target).is_some_and(|l| !matches!(l.content, LayerContent::Smart(_))), "not converted");
}

/// A mockup cycle through two layers is refused before a floating piece drops, as the one through the target alone is:
/// Smart A's mockup filter reads smart object B, and B's reads the target, so the filter on the target would read itself.
#[test]
fn a_longer_mockup_cycle_leaves_a_floating_piece_floating() {
    let (mut s, a) = filtered_smart();
    let target = painted_layer(&mut s);
    let b = new_layer(&mut s, "layer.new.layer", json!({}));
    paint(&mut s, Rect::new(4, 4, 14, 14), [0.2, 0.7, 0.3, 1.0]);
    let b = LayerId(s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap_or(b.0));
    s.edit("setup", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(a).unwrap().content else { panic!("Smart A is a smart object") };
        let mut filter = sm.smart_filters[0].clone();
        filter.params["__mockupSurface"] = json!(true);
        filter.params["__mockupBaseLayer"] = json!(b.0);
        sm.smart_filters[0] = filter.clone();
        filter.params["__mockupBaseLayer"] = json!(target.0);
        let LayerContent::Smart(sm) = &mut doc.layer_mut(b).unwrap().content else { panic!("B is a smart object") };
        sm.smart_filters.push(filter);
        Ok(())
    })
    .unwrap();
    painted_layer(&mut s);
    s.execute("select.rect", json!({"x": 2, "y": 8, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"dx": 3, "dy": 0})).unwrap();
    let steps_before = steps(&s);

    let err = s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": target.0, "copy": true})).unwrap_err();
    assert!(err.to_string().contains("cyclic"), "refused as a cycle: {err}");
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
    assert_eq!(steps(&s), steps_before, "no Move step");
    assert!(s.active().unwrap().doc.layer(target).is_some_and(|l| !matches!(l.content, LayerContent::Smart(_))), "not converted");
}

/// Data sets replace the text of a type layer only: a drop that converted a bound one would leave its variable doing
/// nothing while Apply Data Set reports success. A type layer with another kind of variable still converts.
#[test]
fn a_type_layer_with_a_text_variable_is_refused() {
    let (mut s, a) = filtered_smart();
    let target = new_layer(&mut s, "type.create", json!({"x": 2, "y": 20, "text": "Old", "size": 16}));
    let define = |s: &mut Session, kind: &str| {
        s.execute("image.variables.define", json!({"defs": [{"name": "headline", "layer": target.0, "type": kind}]})).unwrap();
    };
    let drop = json!({"from": a.0, "to": target.0, "copy": true});

    define(&mut s, "textReplacement");
    let steps_before = steps(&s);
    let err = s.execute("layer.smartFilter.transfer", drop.clone()).unwrap_err();
    assert!(err.to_string().contains("headline"), "the refusal names the variable: {err}");
    assert!(matches!(s.active().unwrap().doc.layer(target).unwrap().content, LayerContent::Text(_)), "not converted");
    assert_eq!(steps(&s), steps_before, "no undo step");

    define(&mut s, "visibility");
    let r = s.execute("layer.smartFilter.transfer", drop).unwrap();
    assert_eq!(r["converted"], json!(true));
    assert_eq!(s.active().unwrap().doc.variables.defs[0].layer.0, r["to"].as_u64().unwrap(), "the variable follows");
}

/// The conversion deletes a Pixel Replacement variable of a pixel, shape or fill layer and its data set values: a drop
/// that would make it is refused, whether the filters are copied or moved, and the definitions and values stay as they
/// were. A pixel layer with a Visibility variable still converts, and the variable follows.
#[test]
fn a_pixel_layer_with_a_pixel_variable_is_refused() {
    let kinds: [(&str, MakeLayer); 3] = [
        ("pixel", painted_layer),
        ("shape", |s| new_layer(s, "shape.create", json!({"kind": "rect", "rect": [4, 4, 12, 12], "fill": "#3366cc"}))),
        ("fill", |s| new_layer(s, "layer.newFillLayer.solidColor", json!({"color": "#336633"}))),
    ];
    for (kind, make) in kinds {
        for copy in [true, false] {
            let case = format!("{kind}, copy {copy}");
            let (mut s, a) = filtered_smart();
            let target = make(&mut s);
            s.execute(
                "image.variables.define",
                json!({
                    "defs": [{"name": "badge", "layer": target.0, "type": "pixelReplacement"}],
                    "dataSets": [{"name": "one", "values": [{"variable": "badge", "kind": "pixels", "value": "badge.png"}]}],
                }),
            )
            .unwrap();
            let variables = s.active().unwrap().doc.variables.clone();
            let steps_before = steps(&s);
            let err = s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": target.0, "copy": copy})).unwrap_err();
            assert!(err.to_string().contains("badge"), "{case}: the refusal names the variable: {err}");
            let st = s.active().unwrap();
            assert!(!matches!(st.doc.layer(target).unwrap().content, LayerContent::Smart(_)), "{case}: not converted");
            assert_eq!(st.doc.variables, variables, "{case}: definitions and values are intact");
            assert_eq!(filters(&s, a), [OFFSET], "{case}: Smart A keeps its filter");
            assert_eq!(steps(&s), steps_before, "{case}: no undo step");
        }
    }

    let (mut s, a) = filtered_smart();
    let target = painted_layer(&mut s);
    s.execute("image.variables.define", json!({"defs": [{"name": "badge", "layer": target.0, "type": "visibility"}]})).unwrap();
    let r = s.execute("layer.smartFilter.transfer", json!({"from": a.0, "to": target.0, "copy": true})).unwrap();
    assert_eq!(s.active().unwrap().doc.variables.defs[0].layer.0, r["to"].as_u64().unwrap(), "the Visibility variable follows");
}
