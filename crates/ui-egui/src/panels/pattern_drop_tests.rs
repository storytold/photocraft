//! #31572: a pattern dropped on the canvas goes to the topmost layer with content under the drop point, not to the active
//! one. The results and History names are those measured in the reference application.

use photocraft_doc::{BlendMode, Effect, Fill, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    app
}

fn made(reply: Value) -> LayerId {
    LayerId(reply["layer"].as_u64().unwrap())
}

/// A pixel layer with content only in its lower left corner.
fn corner(app: &mut PhotocraftApp) -> LayerId {
    app.run("layer.new.layer", json!({})).unwrap();
    let id = active(app);
    app.session
        .edit("paint", |doc, _| {
            doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 90, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    id
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn layer(app: &PhotocraftApp, id: LayerId) -> &Layer {
    app.session.active().unwrap().doc.layer(id).unwrap()
}

fn order(app: &PhotocraftApp) -> Vec<LayerId> {
    app.session.active().unwrap().doc.layers.iter().map(|l| l.id).collect()
}

/// Drops the pattern `name` at `at`, as one History step called `history`.
fn drop_pattern(app: &mut PhotocraftApp, name: &str, at: [i32; 2], history: &str) -> LayerId {
    let steps = app.session.active().unwrap().history.past_len();
    let id = made(app.run("pattern.presets.apply", json!({"pattern": name, "at": at})).unwrap());
    let after = &app.session.active().unwrap().history;
    assert_eq!((after.past_len(), after.undo_label()), (steps + 1, Some(history)));
    id
}

fn pattern_name(fill: Option<&Fill>) -> Option<&str> {
    match fill {
        Some(Fill::Pattern { name, .. }) => Some(name),
        _ => None,
    }
}

#[test]
fn a_drop_on_pixels_adds_a_fill_layer_directly_above_the_layer_it_hits() {
    for (at, locked) in [([5, 100], false), ([5, 100], true), ([100, 100], false)] {
        let mut app = app();
        let background = active(&app);
        let pixels = corner(&mut app);
        if locked {
            app.run("layer.lockLayers", json!({"all": true})).unwrap();
        }
        let top = made(app.run("type.create", json!({"text": "Top", "x": 12, "y": 30})).unwrap());
        assert_eq!(active(&app), top);
        let fill = drop_pattern(&mut app, "Dots", at, "New Pattern Fill Layer");
        let on_background = at[0] == 100;
        assert_eq!(order(&app), if on_background { [background, fill, pixels, top] } else { [background, pixels, fill, top] });
        let made = layer(&app, fill);
        assert_eq!(made.clipped, !on_background && !locked, "{at:?}, locked {locked}");
        let LayerContent::Fill(content) = &made.content else { panic!("a fill layer") };
        assert_eq!(pattern_name(Some(content)), Some("Dots"));
        assert_eq!(active(&app), fill);
    }
}

#[test]
fn a_drop_on_a_shape_a_pattern_fill_or_type_changes_that_layer() {
    let mut app = app();
    let shape = made(app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap());
    let text = made(app.run("type.create", json!({"text": "MMM", "x": 80, "y": 50, "size": 30})).unwrap());
    let pixels = corner(&mut app);
    let layers = order(&app);

    let shape_of = |app: &PhotocraftApp| {
        let LayerContent::Shape(shape) = &layer(app, shape).content else { panic!("a shape layer") };
        shape.clone()
    };
    let path = shape_of(&app).path;
    assert_eq!(drop_pattern(&mut app, "Dots", [30, 30], "Set Shape Layer Fill"), shape);
    assert_eq!(pattern_name(shape_of(&app).fill.as_ref()), Some("Dots"));
    assert_eq!(shape_of(&app).path, path);
    // Drawn with the pattern's pixels, which the document holds now.
    let cache = shape_of(&app).cache.unwrap();
    let mut colors: Vec<_> = (15..45).map(|x| cache.rgba(x, 30).map(f32::to_bits)).collect();
    colors.dedup();
    assert!(colors.len() > 1, "one colour only");

    assert_eq!(drop_pattern(&mut app, "Dots", [90, 40], "Pattern Overlay"), text);
    drop_pattern(&mut app, "Grid", [90, 40], "Pattern Overlay");
    let [Effect::PatternOverlay { common, name, scale, angle, link, phase, .. }] = layer(&app, text).effects.items.as_slice() else {
        panic!("one Pattern Overlay: {:?}", layer(&app, text).effects.items)
    };
    assert_eq!((common.blend, common.opacity, name.as_str()), (BlendMode::Normal, 1.0, "Grid"));
    assert_eq!((*scale, *angle, *link, *phase), (1.0, 0.0, true, (0.0, 0.0)));
    assert_eq!((order(&app), active(&app)), (layers, pixels), "no layer is added, and the active one stays");

    let fill = made(app.run("layer.newFillLayer.pattern", json!({"pattern": "Checkerboard", "scale": 50})).unwrap());
    app.run("layer.select", json!({"layer": pixels.0})).unwrap();
    assert_eq!(drop_pattern(&mut app, "Bricks", [130, 110], "Modify Pattern Fill Layer"), fill);
    let LayerContent::Fill(Fill::Pattern { name, scale, .. }) = &layer(&app, fill).content else { panic!("a pattern fill") };
    assert_eq!((name.as_str(), *scale), ("Bricks", 0.5));
}

#[test]
fn outside_the_canvas_nothing_changes_and_the_unmeasured_targets_keep_the_active_layer() {
    let mut app = app();
    let background = active(&app);
    let before = app.session.active().unwrap().doc.clone();
    assert_eq!(app.run("pattern.presets.apply", json!({"pattern": "Dots", "at": [160, 10]})).unwrap()["layer"], Value::Null);
    assert!(std::sync::Arc::ptr_eq(&app.session.active().unwrap().doc, &before));
    assert!(app.run("pattern.presets.apply", json!({"pattern": "Dots", "at": [1]})).is_err());

    // A locked shape: as without a drop point, a new fill layer above the active layer.
    let shape = made(app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap());
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    let fill = drop_pattern(&mut app, "Dots", [30, 30], "New Pattern Fill Layer");
    assert_eq!(order(&app), [background, fill, shape]);
    assert!(!layer(&app, fill).clipped);
}

/// A drop that changes nothing leaves a floating selection floating, as does a point that is refused.
#[test]
fn a_drop_that_does_nothing_leaves_a_floating_selection_alone() {
    let mut app = app();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("select.float", json!({"dx": 15, "dy": 0})).unwrap();
    let steps = app.session.active().unwrap().history.past_len();
    let before = app.session.active().unwrap().doc.clone();
    for (at, refused) in [(json!([160, 10]), false), (json!([1]), true)] {
        assert_eq!(app.run("pattern.presets.apply", json!({"pattern": "Dots", "at": at})).is_err(), refused, "{at}");
        let state = app.session.active().unwrap();
        assert!(state.floating.is_some(), "{at}: the piece was dropped");
        assert_eq!(state.history.past_len(), steps, "{at}");
        assert!(std::sync::Arc::ptr_eq(&state.doc, &before), "{at}");
    }
    app.run("pattern.presets.apply", json!({"pattern": "Dots", "at": [100, 100]})).unwrap();
    assert!(app.session.active().unwrap().floating.is_none(), "a drop that adds a layer places the piece first");
}

/// A session that may only apply presets, and not run the commands that make the same edits, changes nothing by a drop.
#[test]
fn a_drop_makes_no_edit_whose_own_command_is_denied() {
    fn presets_only(id: &str, _: &Value) -> photocraft_engine::Result<()> {
        if id == "pattern.presets.apply" { Ok(()) } else { Err(photocraft_engine::EngineError::Other(format!("`{id}` is denied"))) }
    }
    let mut app = app();
    app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap();
    app.run("type.create", json!({"text": "MMM", "x": 80, "y": 50, "size": 30})).unwrap();
    app.session.authorize = Some(presets_only);
    let denied = |app: &mut PhotocraftApp, at: [i32; 2], command: &str| {
        let before = app.session.active().unwrap().doc.clone();
        let error = app.session.execute("pattern.presets.apply", json!({"pattern": "Dots", "at": at})).unwrap_err().to_string();
        assert!(error.contains(command) && photocraft_engine::commands::find(command).is_some(), "{at:?}: {error}");
        assert!(std::sync::Arc::ptr_eq(&app.session.active().unwrap().doc, &before), "{at:?}");
    };
    denied(&mut app, [5, 100], "layer.newFillLayer.pattern");
    denied(&mut app, [30, 30], "shape.edit");
    denied(&mut app, [90, 40], "layer.layerStyle.patternOverlay");
    app.session.authorize = None;
    app.run("layer.newFillLayer.pattern", json!({"pattern": "Checkerboard"})).unwrap();
    app.session.authorize = Some(presets_only);
    denied(&mut app, [130, 110], "layer.fill.pattern.set");
}

/// A drop the session's authorization refuses leaves a moved floating selection floating, whatever layer it was to edit.
#[test]
fn a_denied_drop_leaves_a_floating_selection_floating() {
    fn presets_only(id: &str, _: &Value) -> photocraft_engine::Result<()> {
        if id == "pattern.presets.apply" { Ok(()) } else { Err(photocraft_engine::EngineError::Other(format!("`{id}` is denied"))) }
    }
    let mut app = app();
    let background = active(&app);
    app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap();
    app.run("type.create", json!({"text": "MMM", "x": 80, "y": 50, "size": 30})).unwrap();
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 20, "height": 10})).unwrap();
    app.run("select.float", json!({"dx": 15, "dy": 0})).unwrap();
    app.session.authorize = Some(presets_only);
    let steps = app.session.active().unwrap().history.past_len();
    let before = app.session.active().unwrap().doc.clone();
    for at in [[130, 5], [30, 30], [90, 40]] {
        assert!(app.session.execute("pattern.presets.apply", json!({"pattern": "Dots", "at": at})).is_err(), "{at:?}");
        let state = app.session.active().unwrap();
        assert!(state.floating.is_some(), "{at:?}: the piece was placed");
        assert_eq!(state.history.past_len(), steps, "{at:?}");
        assert!(std::sync::Arc::ptr_eq(&state.doc, &before), "{at:?}");
    }
}

/// A shape under a pixel layer whose only pixels are the 20 x 20 square at `(x, 10)`, selected and floated by `dx`: the
/// ids of the shape and the pixel layer.
fn floating_piece_over_a_shape(app: &mut PhotocraftApp, x: i32, dx: i32) -> (LayerId, LayerId) {
    let shape = made(app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap());
    app.run("layer.new.layer", json!({})).unwrap();
    let pixels = active(app);
    app.session
        .edit("paint", |doc, _| {
            doc.layer_mut(pixels).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(x, 10, 20, 20), &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("select.rect", json!({"x": x, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("select.float", json!({"dx": dx, "dy": 0})).unwrap();
    (shape, pixels)
}

/// The edit a drop makes is the one on the layer it finds with the piece placed: a refusal that follows from the piece
/// covering a shape comes before the piece is placed, and one that would follow from the layer under the piece does not
/// come at all where the piece leaves it.
#[test]
fn the_authorization_of_a_drop_follows_the_layer_found_with_the_floating_piece_placed() {
    fn shape_edits_only(id: &str, _: &Value) -> photocraft_engine::Result<()> {
        if matches!(id, "pattern.presets.apply" | "shape.edit") { Ok(()) } else { Err(photocraft_engine::EngineError::Other(format!("`{id}` is denied"))) }
    }
    // The piece comes over the shape: the drop then makes a fill layer, which is refused, with the piece still floating.
    let mut covered = app();
    floating_piece_over_a_shape(&mut covered, 100, -80);
    covered.session.authorize = Some(shape_edits_only);
    let steps = covered.session.active().unwrap().history.past_len();
    let before = covered.session.active().unwrap().doc.clone();
    assert!(covered.session.execute("pattern.presets.apply", json!({"pattern": "Dots", "at": [30, 20]})).is_err());
    let state = covered.session.active().unwrap();
    assert!(state.floating.is_some(), "the piece was placed");
    assert_eq!(state.history.past_len(), steps);
    assert!(std::sync::Arc::ptr_eq(&state.doc, &before));

    // The piece leaves the shape uncovered: the drop fills the shape, which is allowed.
    let mut uncovered = app();
    let (shape, _) = floating_piece_over_a_shape(&mut uncovered, 20, 100);
    uncovered.session.authorize = Some(shape_edits_only);
    let reply = uncovered.session.execute("pattern.presets.apply", json!({"pattern": "Dots", "at": [30, 20]})).unwrap();
    assert_eq!(made(reply), shape);
    let LayerContent::Shape(filled) = &layer(&uncovered, shape).content else { panic!("not a shape") };
    assert!(pattern_name(filled.fill.as_ref()).is_some());
}

/// A shape with Fill 0 % draws nothing, so the drop goes to what shows there.
#[test]
fn a_drop_passes_through_a_shape_that_does_not_show() {
    let mut app = app();
    let background = active(&app);
    let shape = made(app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap());
    app.session
        .edit("fill opacity", |doc, _| {
            doc.layer_mut(shape).unwrap().fill_opacity = 0.0;
            Ok(())
        })
        .unwrap();
    let fill = drop_pattern(&mut app, "Dots", [30, 30], "New Pattern Fill Layer");
    assert_eq!(order(&app), [background, fill, shape]);
}
