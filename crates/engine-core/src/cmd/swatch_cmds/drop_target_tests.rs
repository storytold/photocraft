//! #32157: a swatch dropped on the canvas colours the layer under the pointer, and one dropped on a layer's row that
//! layer (`swatches.apply`). The results and History names are those measured in the reference application.

use super::*;
use photocraft_color::{Color, ColorMode};
use photocraft_doc::{Fill, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;

/// A 160 × 120 document with a white Background.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    s
}

fn made(reply: &Value) -> LayerId {
    LayerId(reply["layer"].as_u64().unwrap())
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn layer(s: &Session, id: LayerId) -> &Layer {
    s.active().unwrap().doc.layer(id).unwrap()
}

fn order(s: &Session) -> Vec<LayerId> {
    s.active().unwrap().doc.layers.iter().map(|l| l.id).collect()
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// A pixel layer with content only in its lower left corner, 20 × 20 at (0, 90).
fn corner(s: &mut Session) -> LayerId {
    let id = made(&s.execute("layer.new.layer", json!({})).unwrap());
    s.edit("paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 90, 20, 20), &[0.0, 0.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

/// Drops the swatch "RGB Red" with `target` (`at` or `layer`): one History state called `history`, the layer it
/// made or changed active, red the foreground colour.
fn drop_red(s: &mut Session, target: Value, history: &str) -> LayerId {
    let steps = past(s);
    let mut params = json!({"swatch": "RGB Red"});
    params.as_object_mut().unwrap().extend(target.as_object().unwrap().clone());
    let reply = s.execute("swatches.apply", params).unwrap();
    let id = made(&reply);
    let history_after = &s.active().unwrap().history;
    assert_eq!((history_after.past_len(), history_after.undo_label()), (steps + 1, Some(history)), "{target}");
    assert_eq!(active(s), id, "{target}: the layer becomes active");
    assert_eq!(s.tools.foreground, [1.0, 0.0, 0.0, 1.0], "{target}: the foreground");
    assert_eq!(reply["hex"], "#ff0000");
    id
}

fn solid(l: &Layer) -> Option<Color> {
    match &l.content {
        LayerContent::Fill(Fill::Solid(c)) => Some(*c),
        _ => None,
    }
}

#[test]
fn each_drop_target_gives_the_measured_result_and_one_history_state() {
    // Pixel layer (while a type layer is active), a fully locked one, and the Background.
    for (at, locked) in [([5, 100], false), ([5, 100], true), ([100, 100], false)] {
        let mut s = session();
        let background = active(&s);
        let pixels = corner(&mut s);
        if locked {
            s.execute("layer.lockLayers", json!({"all": true})).unwrap();
        }
        let top = made(&s.execute("type.create", json!({"text": "Top", "x": 12, "y": 30})).unwrap());
        assert_eq!(active(&s), top);
        let before = order(&s);
        let fill = drop_red(&mut s, json!({"at": at}), "New Color Fill Layer");
        let on_background = at[0] == 100;
        assert_eq!(order(&s), if on_background { [background, fill, pixels, top] } else { [background, pixels, fill, top] });
        let made = layer(&s, fill);
        assert_eq!((made.name.as_str(), made.clipped), ("Color Fill 1", !on_background && !locked), "{at:?}, locked {locked}");
        assert_eq!(solid(made).map(|c| c.to_rgb()), Some([1.0, 0.0, 0.0]));
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(order(&s), before, "undo takes the fill layer away");
    }

    // A Solid Color fill layer (at half opacity), a shape and a type layer take the colour, and nothing is added.
    let mut s = session();
    let fill = made(&s.execute("layer.newFillLayer.solidColor", json!({"color": "#0000ff"})).unwrap());
    s.execute("layer.fill.solidColor.set", json!({"layer": fill.0, "color": "#0000ff80"})).unwrap();
    let shape = made(&s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#00ff00"})).unwrap());
    let text = made(&s.execute("type.create", json!({"text": "MMM", "x": 80, "y": 50, "size": 30})).unwrap());
    let layers = order(&s);

    assert_eq!(drop_red(&mut s, json!({"at": [30, 30]}), "Set Shape Layer Fill"), shape);
    let LayerContent::Shape(filled) = &layer(&s, shape).content else { panic!("a shape layer") };
    assert_eq!(filled.fill.as_ref().and_then(|f| if let Fill::Solid(c) = f { Some(c.to_rgb()) } else { None }), Some([1.0, 0.0, 0.0]));
    let cache = filled.cache.as_ref().unwrap();
    assert_eq!(cache.rgba(30, 30), [1.0, 0.0, 0.0, 1.0], "drawn in the new colour");

    s.execute("layer.select", json!({"layer": text.0})).unwrap();
    assert_eq!(drop_red(&mut s, json!({"at": [150, 110]}), "Modify Color Fill Layer"), fill);
    let recoloured = solid(layer(&s, fill)).unwrap();
    assert_eq!((recoloured.to_rgb(), (recoloured.alpha * 255.0).round()), ([1.0, 0.0, 0.0], 128.0), "the fill keeps its opacity");

    // The type layer by its row, as the Layers panel drops it.
    s.execute("layer.select", json!({"layer": shape.0})).unwrap();
    assert_eq!(drop_red(&mut s, json!({"layer": text.0}), "Set Character Style"), text);
    let LayerContent::Text(t) = &layer(&s, text).content else { panic!("a type layer") };
    assert!(t.char_runs().iter().all(|run| run.style.color.to_rgba8()[..3] == [255, 0, 0]), "the whole layer is red");
    assert_eq!(order(&s), layers, "no layer is added");
}

#[test]
fn the_command_takes_a_layer_as_the_row_drop_does() {
    let mut s = session();
    let shape = made(&s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#00ff00"})).unwrap());
    let pixels = corner(&mut s);
    assert_eq!(active(&s), pixels);
    assert_eq!(drop_red(&mut s, json!({"layer": shape.0}), "Set Shape Layer Fill"), shape);
    // A pixel layer by its row: the same new fill layer as on the canvas.
    let fill = drop_red(&mut s, json!({"layer": pixels.0}), "New Color Fill Layer");
    assert!(layer(&s, fill).clipped);
}

/// A Gray swatch keeps its level in a Grayscale document instead of a round trip through RGB.
#[test]
fn a_gray_swatch_keeps_its_level_in_a_grayscale_fill() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "mode": "grayscale", "background": "white"})).unwrap();
    s.execute("swatches.add", json!({"name": "Ink", "color": {"model": "gray", "values": [30]}})).unwrap();
    let fill = made(&s.execute("swatches.apply", json!({"swatch": "Ink", "at": [5, 5]})).unwrap());
    let color = solid(layer(&s, fill)).unwrap();
    assert_eq!(color.mode, ColorMode::Grayscale);
    assert!((color.c[0] - 0.7).abs() < 1e-6, "{:?}", color.c);
}

/// The type drop's History state targets the type layer, as the other drops' states target theirs: Undo makes the
/// layer active before the drop active again, Redo the type layer.
#[test]
fn undo_and_redo_of_a_type_drop_restore_its_active_layer() {
    let mut s = session();
    let text = made(&s.execute("type.create", json!({"text": "MMM", "x": 80, "y": 50, "size": 30})).unwrap());
    let pixels = corner(&mut s);
    assert_eq!(active(&s), pixels);
    drop_red(&mut s, json!({"layer": text.0}), "Set Character Style");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(active(&s), pixels, "undo");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(active(&s), text, "redo");
}

#[test]
fn a_cmyk_swatch_keeps_its_inks_in_the_fill_and_the_foreground() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "mode": "cmyk", "background": "white"})).unwrap();
    s.execute("swatches.add", json!({"name": "Ink", "color": {"model": "cmyk", "values": [10, 20, 30, 40]}})).unwrap();
    let fill = made(&s.execute("swatches.apply", json!({"swatch": "Ink", "at": [5, 5]})).unwrap());
    let color = solid(layer(&s, fill)).unwrap();
    assert_eq!(color.mode, ColorMode::Cmyk);
    for (got, want) in color.c.iter().zip([0.1, 0.2, 0.3, 0.4]) {
        assert!((got - want).abs() < 1e-6, "{:?}", color.c);
    }
    assert!(s.tools.picked_role_cmyk(0).is_some_and(|k| k.iter().zip([0.1, 0.2, 0.3, 0.4]).all(|(a, b)| (a - b).abs() < 1e-6)));
}

#[test]
fn a_drop_outside_the_canvas_or_on_an_unmeasured_target_changes_nothing() {
    let mut s = session();
    let background = active(&s);
    let locked_shape = made(&s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#00ff00"})).unwrap());
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    let adjustment = made(&s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap());
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    s.execute("swatches.add", json!({"name": "Blue", "color": "#0000ff"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#00ff00"})).unwrap();
    let unchanged = |s: &mut Session, params: Value| {
        let before = s.active().unwrap().doc.clone();
        let steps = past(s);
        let journaled = s.journal.len();
        let reply = s.execute("swatches.apply", params.clone()).unwrap();
        assert_eq!(reply["layer"], Value::Null, "{params}");
        assert!(reply["reason"].as_str().is_some_and(|why| !why.is_empty()), "{params}: the reply says why");
        assert_eq!(s.journal.len(), journaled, "{params}: an action records no step that would colour a layer on replay");
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before), "{params}");
        assert_eq!((past(s), active(s)), (steps, background), "{params}");
        assert_eq!(s.tools.foreground, [0.0, 1.0, 0.0, 1.0], "{params}: the foreground stays");
    };
    unchanged(&mut s, json!({"swatch": "RGB Red", "at": [160, 10]}));
    unchanged(&mut s, json!({"swatch": "RGB Red", "at": [-1, 10]}));
    // The adjustment covers everything: not measured.
    unchanged(&mut s, json!({"swatch": "RGB Red", "at": [30, 30]}));
    unchanged(&mut s, json!({"swatch": "RGB Red", "layer": adjustment.0}));
    unchanged(&mut s, json!({"swatch": "RGB Red", "layer": locked_shape.0}));
    // A drop with a selection was not measured either.
    s.execute("layer.delete", json!({"layer": adjustment.0})).unwrap();
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 5, "height": 5})).unwrap();
    unchanged(&mut s, json!({"swatch": "Blue", "at": [100, 100]}));
    // Nor were Quick Mask or a targeted mask.
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    // Quick Mask has its own colour pair, so the foreground is checked against the one it shows.
    let (steps, foreground, journaled) = (past(&s), s.tools.foreground, s.journal.len());
    let reply = s.execute("swatches.apply", json!({"swatch": "Blue", "at": [100, 100]})).unwrap();
    assert_eq!((reply["layer"].clone(), past(&s), s.tools.foreground, s.journal.len()), (Value::Null, steps, foreground, journaled), "Quick Mask");
    assert!(reply["reason"].is_string(), "Quick Mask: the reply says why");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert!(s.active().unwrap().doc.selection.is_none(), "Quick Mask held no selection");
    // One colour channel targeted.
    s.active_mut().unwrap().channel_view.target = crate::channel_cmds::ChannelTarget::Color(0);
    unchanged(&mut s, json!({"swatch": "Blue", "at": [100, 100]}));
    s.active_mut().unwrap().channel_view.target = crate::channel_cmds::ChannelTarget::Composite;
    // A pixel layer in a group with Lock All: the new fill layer would go into the locked group.
    let inner = corner(&mut s);
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = active(&s);
    assert_ne!(group, inner, "the group is active");
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(doc.effective_locks(inner).all && !doc.layer(inner).unwrap().locks.all, "locked by its group alone");
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    unchanged(&mut s, json!({"swatch": "Blue", "layer": inner.0}));
    // A group with Lock Image Pixels only, and a pixel layer with only its own Lock Position.
    s.execute("layer.select", json!({"layer": group.0})).unwrap();
    s.execute("layer.lockLayers", json!({"all": false})).unwrap();
    s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    unchanged(&mut s, json!({"swatch": "Blue", "layer": inner.0}));
    let own = corner(&mut s);
    s.execute("layer.lockLayers", json!({"position": true})).unwrap();
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    unchanged(&mut s, json!({"swatch": "Blue", "layer": own.0}));
    // No layer active and none named.
    s.execute("select.deselectLayers", json!({})).unwrap();
    let reply = s.execute("swatches.apply", json!({"swatch": "Blue"})).unwrap();
    assert!(reply["layer"].is_null() && reply["reason"].is_string(), "{reply}");
}

/// A drop leaves a floating selection floating: a drop with a selection changes nothing.
#[test]
fn a_drop_leaves_a_floating_selection_floating() {
    let mut s = session();
    corner(&mut s);
    s.execute("select.rect", json!({"x": 0, "y": 90, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": 30, "dy": 0})).unwrap();
    let steps = past(&s);
    assert_eq!(s.execute("swatches.apply", json!({"swatch": "RGB Red", "at": [5, 100]})).unwrap()["layer"], Value::Null);
    assert!(s.execute("swatches.apply", json!({"swatch": "RGB Red", "at": [1]})).is_err());
    let st = s.active().unwrap();
    assert!(st.floating.is_some(), "the piece still floats");
    assert_eq!(st.history.past_len(), steps);
}

/// A recorded row drop replays: the layer by name, or the active layer when the step leaves it out.
#[test]
fn a_layer_by_name_or_the_active_layer_takes_the_drop() {
    let mut s = session();
    let shape = made(&s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#00ff00", "name": "Box"})).unwrap());
    let pixels = corner(&mut s);
    assert_eq!(drop_red(&mut s, json!({"layer": "Box"}), "Set Shape Layer Fill"), shape);
    s.execute("layer.select", json!({"layer": pixels.0})).unwrap();
    let fill = drop_red(&mut s, json!({}), "New Color Fill Layer");
    assert!(layer(&s, fill).clipped, "above the active pixel layer, clipped to it");
}

/// A row drop on the active shape records its layer, so the step replays on that shape and does not make a fill layer
/// when a pixel layer is active.
#[test]
fn a_recorded_row_drop_replays_on_its_shape() {
    let mut s = session();
    let shape = made(&s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#00ff00", "name": "Box"})).unwrap());
    s.execute("actions.record", json!({"name": "Drop"})).unwrap();
    s.execute("swatches.apply", json!({"swatch": "RGB Red", "layer": shape.0})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    assert_eq!(s.execute("actions.get", json!({"action": "Drop"})).unwrap()["steps"], json!([["swatches.apply", {"swatch": "RGB Red", "layer": "Box"}]]));
    s.execute("edit.undo", json!({})).unwrap();
    corner(&mut s);
    let layers = order(&s).len();
    let reply = s.execute("actions.play", json!({"action": "Drop"})).unwrap();
    assert!(reply.get("failed").is_none(), "{reply}");
    assert_eq!((order(&s).len(), active(&s)), (layers, shape), "the shape took the drop; no fill layer was made");
}

/// In Multichannel the composite becomes the target of every ink; a drop there is not a channel drop.
#[test]
fn a_drop_in_multichannel_colours_the_layer() {
    let mut s = session();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.active().unwrap().channel_view.all_inks, "every ink is targeted");
    let background = active(&s);
    let reply = s.execute("swatches.apply", json!({"swatch": "RGB Red", "layer": background.0})).unwrap();
    assert!(reply["layer"].is_u64(), "{reply}");
}

#[test]
fn bad_params_are_errors_not_panics() {
    let mut s = session();
    for params in [
        json!({"swatch": "RGB Red", "at": [1, 1], "layer": 1}),
        json!({"swatch": "RGB Red", "at": [1]}),
        json!({"swatch": "RGB Red", "at": [1.5, 2]}),
        json!({"swatch": "RGB Red", "at": [1e20, 2]}),
        json!({"swatch": "RGB Red", "at": "here"}),
        json!({"swatch": "RGB Red", "layer": "top"}),
        json!({"swatch": "RGB Red", "layer": 999_999}),
        json!({"swatch": "No Such Swatch", "at": [1, 1]}),
        json!({"index": 1_000_000, "at": [1, 1]}),
        json!({"index": -1, "at": [1, 1]}),
        json!({"at": [1, 1]}),
    ] {
        assert!(s.execute("swatches.apply", params.clone()).is_err(), "{params}");
    }
    assert!(crate::session().execute("swatches.apply", json!({"swatch": "RGB Red", "at": [1, 1]})).is_err(), "no document");
}

/// The drop's History state targets the layer it leaves active, whichever kind of drop it is: Undo then Redo does not
/// bring back the layers that were selected with it.
#[test]
fn redo_of_a_shape_drop_keeps_only_the_shape_selected() {
    let mut s = session();
    let pixels = corner(&mut s);
    let shape = made(&s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#00ff00"})).unwrap());
    s.execute("layer.select", json!({"layer": pixels.0})).unwrap();
    s.execute("layer.select", json!({"layer": shape.0, "mode": "add"})).unwrap();
    assert_eq!(active(&s), shape);
    assert_eq!(s.active().unwrap().selected_layers().len(), 2, "both layers are selected");
    drop_red(&mut s, json!({"layer": shape.0}), "Set Shape Layer Fill");
    assert_eq!(s.active().unwrap().selected_layers(), [shape]);
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!((active(&s), s.active().unwrap().selected_layers()), (shape, &[shape][..]));
}

/// A drop of the colour a Solid Color fill layer or a shape already has is no edit: no History state. It still makes
/// the layer active and sets the foreground colour, so it is journaled as an action step (it replays, as the test
/// below shows).
#[test]
fn a_drop_of_the_colour_a_layer_has_adds_no_history_state() {
    let mut s = session();
    let fill = made(&s.execute("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap());
    let shape = made(&s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap());
    for target in [fill, shape] {
        s.execute("layer.select", json!({"layer": active(&s).0})).unwrap();
        let (steps, journaled) = (past(&s), s.journal.len());
        let reply = s.execute("swatches.apply", json!({"swatch": "RGB Red", "layer": target.0})).unwrap();
        assert_eq!(made(&reply), target);
        assert_eq!((past(&s), active(&s)), (steps, target), "no state; the layer is active");
        assert_eq!(s.journal.len(), journaled + 1, "the step is journaled");
        assert_eq!(s.tools.foreground, [1.0, 0.0, 0.0, 1.0]);
    }
}

/// A new fill layer in a Bitmap document is refused before the authorization hook is asked about it.
#[test]
fn a_new_fill_in_a_bitmap_document_is_refused_before_the_hook_is_asked() {
    static ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut s = session();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Bitmap);
    // The dispatcher asks about `swatches.apply` itself; the edit's own command is what the drop asks about.
    s.authorize = Some(|id, _| {
        if id == "layer.newFillLayer.solidColor" {
            ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        Ok(())
    });
    let steps = past(&s);
    assert!(s.execute("swatches.apply", json!({"swatch": "RGB Red", "at": [5, 5]})).is_err());
    assert_eq!((ASKED.load(std::sync::atomic::Ordering::SeqCst), past(&s)), (0, steps));
}

/// `group` is a name: another kind of value is an error, not an omitted group.
#[test]
fn a_group_that_is_not_a_name_is_an_error() {
    let mut s = session();
    let steps = past(&s);
    for group in [json!(42), json!(true), json!(["Default"]), json!("")] {
        assert!(s.execute("swatches.apply", json!({"swatch": "RGB Red", "group": group, "at": [5, 5]})).is_err(), "{group}");
    }
    assert_eq!(past(&s), steps);
    assert!(s.execute("swatches.apply", json!({"swatch": "RGB Red", "group": null, "at": [5, 5]})).is_ok(), "null is an omitted group");
}

/// A layer inside a clipped group shows only where the group's base has alpha: a drop where it does not colour the
/// layer that shows there.
#[test]
fn a_layer_in_a_clipped_group_is_hit_only_where_its_base_shows() {
    let mut s = session();
    let background = active(&s);
    let base = corner(&mut s);
    let shape = made(&s.execute("shape.create", json!({"kind": "rect", "rect": [5, 80, 30, 30], "fill": "#00ff00"})).unwrap());
    s.execute("layer.groupLayers", json!({"layer": shape.0, "name": "G"})).unwrap();
    let group = active(&s);
    assert_ne!(group, shape);
    s.edit("clip", |doc, _| {
        doc.layer_mut(group).unwrap().clipped = true;
        Ok(())
    })
    .unwrap();
    assert_eq!(order(&s), [background, base, group]);
    // Where the base has pixels, the shape shows.
    assert_eq!(drop_red(&mut s, json!({"at": [10, 100]}), "Set Shape Layer Fill"), shape);
    // Where it has none, the group shows nothing, and the Background is what is seen.
    let fill = drop_red(&mut s, json!({"at": [30, 85]}), "New Color Fill Layer");
    assert!(solid(layer(&s, fill)).is_some());
    assert_ne!(fill, shape);
}

/// A drop of the colour its layer already has edits nothing, but sets the foreground colour and the active layer, so a
/// recorded action keeps that step: replayed with another foreground, it sets the colour again.
#[test]
fn a_same_colour_drop_is_recorded_and_replays() {
    let mut s = session();
    let shape = made(&s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000", "name": "Box"})).unwrap());
    let pixels = corner(&mut s);
    s.execute("tools.setColors", json!({"foreground": "#0000ff"})).unwrap();
    s.execute("actions.record", json!({"name": "Same"})).unwrap();
    let (steps, journaled) = (past(&s), s.journal.len());
    s.execute("swatches.apply", json!({"swatch": "RGB Red", "layer": shape.0})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    assert_eq!(past(&s), steps, "no History state");
    assert_eq!(s.journal.len(), journaled + 1, "the step is journaled");
    assert_eq!(s.execute("actions.get", json!({"action": "Same"})).unwrap()["steps"], json!([["swatches.apply", {"swatch": "RGB Red", "layer": "Box"}]]));
    s.execute("tools.setColors", json!({"foreground": "#0000ff"})).unwrap();
    s.execute("layer.select", json!({"layer": pixels.0})).unwrap();
    let reply = s.execute("actions.play", json!({"action": "Same"})).unwrap();
    assert!(reply.get("failed").is_none(), "{reply}");
    assert_eq!((active(&s), s.tools.foreground), (shape, [1.0, 0.0, 0.0, 1.0]));
}

/// A layer in a group clipped to an adjustment layer shows where the adjustment takes effect, so the drop colours it:
/// the adjustment has no alpha of its own to hide it.
#[test]
fn a_layer_in_a_group_clipped_to_an_adjustment_is_hit() {
    let mut s = session();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let shape = made(&s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#00ff00"})).unwrap());
    s.execute("layer.groupLayers", json!({"layer": shape.0, "name": "G"})).unwrap();
    let group = active(&s);
    assert_ne!(group, shape);
    s.edit("clip", |doc, _| {
        doc.layer_mut(group).unwrap().clipped = true;
        Ok(())
    })
    .unwrap();
    assert_eq!(drop_red(&mut s, json!({"at": [30, 30]}), "Set Shape Layer Fill"), shape);
}
