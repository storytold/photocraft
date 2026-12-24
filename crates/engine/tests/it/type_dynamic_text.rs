//! The Dynamic Text commands: `type.dynamicText.block`, `.off` and `.set`.

use photocraft_doc::text::{DynamicLayout, DynamicText, TextShape};
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use serde_json::{Value, json};

use photocraft_engine::Session;

const TEXT: &str = "Dynamic text fits\ninto any box\nnow";

fn text(s: &Session) -> &TextLayer {
    let d = s.active().unwrap();
    match &d.doc.layer(d.active_layer.unwrap()).unwrap().content {
        LayerContent::Text(t) => t,
        _ => panic!("the active layer is type"),
    }
}

/// A document with one selected type layer, in a 300 × 120 box or as point text.
fn session(boxed: bool) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 500, "height": 500})).unwrap();
    let mut p = json!({"text": TEXT, "x": 40, "y": 60, "size": 24});
    if boxed {
        p["box"] = json!([40, 60, 300, 120]);
    }
    s.execute("type.create", p).unwrap();
    s
}

fn lines(t: &TextLayer) -> Vec<(String, f32)> {
    let l = photocraft_text::shared().lock().unwrap().layout(t, 72.0);
    l.lines.iter().map(|i| (t.text[i.range.clone()].to_string(), i.x1 - i.x0)).collect()
}

fn box_size(t: &TextLayer) -> [f32; 2] {
    let TextShape::Box { width, height, .. } = t.shape else { panic!("box text: {:?}", t.shape) };
    [width, height]
}

fn undo_steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn block_fits_the_lines_and_keeps_text_sizes_and_box() {
    let mut s = session(true);
    let before = text(&s).clone();
    let steps = undo_steps(&s);
    assert_eq!(s.execute("type.dynamicText.block", json!({})).unwrap(), json!({"dynamicText": "block", "wordSpacing": 100.0, "lineSpacing": 25.0}));
    let t = text(&s);
    assert_eq!((&t.text, &t.runs, &t.shape), (&before.text, &before.runs, &before.shape));
    let widths = lines(t);
    assert!(widths.len() == 3 && widths.iter().all(|(_, w)| (w - widths[0].1).abs() < 0.5), "{widths:?}");
    assert_ne!(t.cache, before.cache, "the layer is drawn again");
    // Choosing it again adds nothing to undo.
    s.execute("type.dynamicText.block", json!({})).unwrap();
    assert_eq!(undo_steps(&s), steps + 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(text(&s).dynamic, None);
}

#[test]
fn point_text_becomes_a_box_that_holds_every_line() {
    let mut s = session(false);
    s.execute("type.dynamicText.block", json!({})).unwrap();
    let t = text(&s);
    let [width, _] = box_size(t);
    let l = lines(t);
    assert_eq!(l.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(), TEXT.split('\n').collect::<Vec<_>>());
    assert!(l.iter().all(|(_, w)| *w <= width + 0.5 && (w - l[0].1).abs() < 0.5), "{l:?} in {width}");
}

/// The layer's saved type record keeps the layout too, and a layer without one takes it from
/// there: switching off has to clear both, or the next edit switches it back on.
#[test]
fn off_stays_off_after_the_next_edit() {
    let mut s = session(true);
    let plain = lines(text(&s));
    s.execute("type.dynamicText.block", json!({})).unwrap();
    assert_eq!(s.execute("type.dynamicText.off", json!({})).unwrap(), json!({"dynamicText": "off"}));
    assert_eq!((text(&s).dynamic, lines(text(&s))), (None, plain));
    s.execute("type.setStyle", json!({"size": 20})).unwrap();
    assert_eq!(text(&s).dynamic, None);
}

#[test]
fn spacing_sizes_the_box_to_the_block() {
    let mut s = session(true);
    s.execute("type.dynamicText.block", json!({})).unwrap();
    let breaks = |t: &TextLayer| lines(t).into_iter().map(|(s, _)| s).collect::<Vec<_>>();
    let words = breaks(text(&s));
    let mut height = |p: Value| {
        assert_eq!(s.execute("type.dynamicText.set", p).unwrap()["boxResized"], json!(true));
        let t = text(&s);
        assert_eq!(breaks(t), words);
        assert!(lines(t).iter().all(|(_, w)| (w - 300.0).abs() < 0.5), "the lines span the box again: {:?}", lines(t));
        let [width, height] = box_size(t);
        assert_eq!(width, 300.0);
        height
    };
    let tight = height(json!({"lineSpacing": 0}));
    let loose = height(json!({"lineSpacing": 100}));
    let wide = height(json!({"wordSpacing": 300}));
    assert!(tight < loose && wide < loose, "{tight} {loose} {wide}");
    let d = text(&s).dynamic.unwrap();
    assert_eq!((d.word_spacing, d.line_spacing), (3.0, 1.0));
    for bad in [json!({}), json!({"lineSpacing": -1}), json!({"lineSpacing": 201}), json!({"wordSpacing": 301}), json!({"wordSpacing": "x"})] {
        assert!(s.execute("type.dynamicText.set", bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(text(&s).dynamic, Some(d));
}

#[test]
fn point_text_gets_its_own_line_breaks_back() {
    let mut s = session(true);
    // A box this narrow and tall breaks the paragraphs into more lines.
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("type.edit", json!({"layer": id.0, "box": [40, 60, 120, 400]})).unwrap();
    s.execute("type.dynamicText.block", json!({})).unwrap();
    assert!(lines(text(&s)).len() > 3);
    s.execute("type.convertToPointText", json!({})).unwrap();
    let t = text(&s);
    assert_eq!((t.text.as_str(), &t.shape, t.dynamic), (TEXT, &TextShape::Point, None));
    s.execute("type.setStyle", json!({"size": 20})).unwrap();
    assert_eq!(text(&s).dynamic, None);
}

#[test]
fn commands_are_greyed_where_there_is_nothing_to_lay_out() {
    let on = |s: &Session| ["block", "off", "set"].map(|c| s.is_enabled(&format!("type.dynamicText.{c}")));
    assert_eq!(on(&Session::new()), [false; 3]);
    let mut s = session(true);
    assert_eq!(on(&s), [true, false, false]);
    s.execute("type.dynamicText.block", json!({})).unwrap();
    assert_eq!(on(&s), [true; 3]);
    let first = s.active().unwrap().active_layer.unwrap();
    s.execute("type.create", json!({"text": "Two", "x": 10, "y": 30})).unwrap();
    let second = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layers": [first.0, second.0]})).unwrap();
    assert_eq!(on(&s), [false; 3], "two type layers");
    s.execute("layer.select", json!({"layers": [first.0]})).unwrap();
    let locked = s.edit("lock", |doc, _| {
        doc.layer_mut(first).unwrap().locks.all = true;
        Ok(())
    });
    locked.unwrap();
    assert_eq!(on(&s), [false; 3], "a locked layer");
    assert!(s.execute("type.dynamicText.off", json!({"layer": first.0})).is_err());
}

/// An imported layout that is not drawn yet has no spacing to set.
#[test]
fn an_undrawn_layout_can_only_be_switched_off_or_replaced() {
    let mut s = session(false);
    let id = s.active().unwrap().active_layer.unwrap();
    let import = s.edit("import", |doc, _| {
        if let LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content {
            t.dynamic = Some(DynamicText::new(DynamicLayout::Arch));
        }
        Ok(())
    });
    import.unwrap();
    assert!(s.is_enabled("type.dynamicText.off") && !s.is_enabled("type.dynamicText.set"));
    assert!(s.execute("type.dynamicText.set", json!({"lineSpacing": 10})).is_err());
    s.execute("type.dynamicText.block", json!({})).unwrap();
    assert_eq!(text(&s).dynamic.unwrap().layout, DynamicLayout::Block);
}

/// A call that names its layer is about that layer, whatever else is selected.
#[test]
fn a_named_layer_is_converted_out_of_a_larger_selection() {
    let mut s = session(true);
    let first = s.active().unwrap().active_layer.unwrap();
    s.execute("type.create", json!({"text": "Two", "x": 10, "y": 30})).unwrap();
    let second = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layers": [first.0, second.0]})).unwrap();
    let kind = |s: &Session, id| match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.dynamic.is_some(),
        _ => false,
    };
    let asks = |s: &Session, id: LayerId| s.is_enabled_with("type.dynamicText.set", &json!({"layer": id.0}));
    s.execute("type.dynamicText.block", json!({"layer": second.0})).unwrap();
    assert_eq!((asks(&s, first), asks(&s, second)), (false, true));
    s.execute("type.dynamicText.off", json!({"layer": second.0})).unwrap();
    for (command, on) in [("block", true), ("off", false)] {
        s.execute(&format!("type.dynamicText.{command}"), json!({"layer": first.0})).unwrap();
        assert_eq!((kind(&s, first), kind(&s, second)), (on, false));
    }
}

fn import(s: &mut Session, layout: DynamicLayout) {
    let id = s.active().unwrap().active_layer.unwrap();
    let r = s.edit("import", |doc, _| {
        if let LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content {
            t.dynamic = Some(DynamicText::new(layout));
        }
        Ok(())
    });
    r.unwrap();
}

/// A file can say Block for type without a box.
#[test]
fn block_on_point_text_from_a_file_gets_a_box() {
    let mut s = session(false);
    import(&mut s, DynamicLayout::Block);
    s.execute("type.dynamicText.block", json!({})).unwrap();
    assert!(box_size(text(&s))[0] > 0.0);
}

/// A spacing request that cannot run is refused with the params, before a floating selection could drop for it.
#[test]
fn a_bad_spacing_request_is_refused_before_anything_runs() {
    let mut s = session(true);
    s.execute("type.dynamicText.block", json!({})).unwrap();
    for params in [json!({}), json!({"wordSpacing": 301}), json!({"lineSpacing": "wide"})] {
        assert!(s.precheck("type.dynamicText.set", &params).is_err(), "{params}");
    }
    s.precheck("type.dynamicText.set", &json!({"wordSpacing": 100})).unwrap();
}

/// Giving point text the box its layout needs does not reset the spacing the file stored.
#[test]
fn block_on_point_text_keeps_its_spacing() {
    let mut s = session(false);
    let id = s.active().unwrap().active_layer.unwrap();
    let kept = DynamicText { word_spacing: 1.5, line_spacing: 0.5, ..DynamicText::new(DynamicLayout::Block) };
    s.edit("import", |doc, _| {
        if let LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content {
            t.dynamic = Some(kept);
        }
        Ok(())
    })
    .unwrap();
    s.execute("type.dynamicText.block", json!({})).unwrap();
    assert_eq!(text(&s).dynamic, Some(kept));
    assert!(box_size(text(&s))[0] > 0.0);
}

/// Arch is drawn as ordinary box type, so its soft wraps become line breaks as they do there.
#[test]
fn point_text_keeps_the_shown_lines_of_a_layout_that_is_not_drawn() {
    let mut s = session(true);
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("type.edit", json!({"layer": id.0, "box": [40, 60, 120, 400]})).unwrap();
    import(&mut s, DynamicLayout::Arch);
    let shown = lines(text(&s)).len();
    s.execute("type.convertToPointText", json!({})).unwrap();
    assert!(shown > 3);
    assert_eq!((lines(text(&s)).len(), text(&s).dynamic), (shown, None));
}

/// One line has no gap to change, so its box stays as it is.
#[test]
fn spacing_says_when_the_box_kept_its_size() {
    let mut s = session(true);
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("type.edit", json!({"layer": id.0, "text": "A"})).unwrap();
    s.execute("type.dynamicText.block", json!({})).unwrap();
    s.execute("type.dynamicText.set", json!({"lineSpacing": 0})).unwrap();
    let before = box_size(text(&s));
    let r = s.execute("type.dynamicText.set", json!({"lineSpacing": 100})).unwrap();
    assert_eq!((&r["boxResized"], &r["lineSpacing"]), (&json!(false), &json!(100.0)));
    assert_eq!(box_size(text(&s)), before);
}
