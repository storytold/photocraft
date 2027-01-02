//! #28338: a smart object is drawn with Preferences › General › Image Interpolation, not with a method a transform names,
//! and only when it is drawn anew. Behaviour measured in the reference application on this document.

use photocraft_doc::{Document, LayerContent, LayerId, SmartObject};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;
use crate::prefs::Interpolation as Pref;

/// 400 × 300 px with a 200 × 150 px pixel layer at (100, 75): grey 128, a black line every 10 px.
fn lined() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Lines", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let grey = 128.0 / 255.0;
        surface.fill_rect(Rect::new(100, 75, 300, 225), &[grey, grey, grey, 1.0]);
        (100..300).step_by(10).for_each(|x| surface.fill_rect(Rect::new(x, 75, x + 1, 225), &[0.0, 0.0, 0.0, 1.0]));
        (75..225).step_by(10).for_each(|y| surface.fill_rect(Rect::new(100, y, 300, y + 1), &[0.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    s
}

/// [`lined`] with its layer converted to a smart object.
fn smart_lined() -> Session {
    let mut s = lined();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s
}

fn prefer(s: &mut Session, method: Pref) {
    s.edit_prefs(|p| p.general.image_interpolation = method);
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn smart_in(doc: &Document, id: LayerId) -> &SmartObject {
    match &doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm,
        other => panic!("not a smart object: {}", other.kind_name()),
    }
}

fn pixels(s: &Session) -> Surface {
    s.active().unwrap().doc.layer(active(s)).unwrap().surface().unwrap().clone()
}

/// Only the source's own colours, opaque or absent: no pixel is a mix.
fn hard(surface: &Surface) -> bool {
    let b = surface.content_bounds();
    assert!(!b.is_empty());
    (b.y0..b.y1).all(|y| {
        (b.x0..b.x1).all(|x| {
            let p = surface.pixel(x, y);
            p[3] == 0.0 || (p[3] == 1.0 && (p[0] == 0.0 || (p[0] * 255.0 - 128.0).abs() < 0.01))
        })
    })
}

fn rotate(s: &mut Session, degrees: i32) {
    s.execute("edit.transform", json!({"rotate": degrees})).unwrap();
}

/// A smart object rotated with the smooth preference, which is then Nearest Neighbor.
fn smooth_then_nearest() -> (Session, Surface) {
    let mut s = smart_lined();
    prefer(&mut s, Pref::BicubicAutomatic);
    rotate(&mut s, 30);
    prefer(&mut s, Pref::Nearest);
    let drawn = pixels(&s);
    assert!(!hard(&drawn));
    (s, drawn)
}

#[test]
fn the_preference_decides_whatever_method_the_transform_names() {
    let distort = json!({"rect": [100, 75, 300, 225], "quad": [[90, 60], [320, 80], [290, 240], [110, 220]]});
    // Each preference and each kind of step once with a smooth and once with a hard method on the other side.
    for (step, preference, other, is_hard) in [
        (json!({"rotate": 30}), Pref::Nearest, "bilinear", true),
        (json!({"rotate": 30}), Pref::Bilinear, "nearest", false),
        (json!({"rotate": 30}), Pref::BicubicAutomatic, "bilinear", false),
        (json!({"scaleX": 173, "scaleY": 173}), Pref::Nearest, "bicubic", true),
        (json!({"scaleX": 173, "scaleY": 173}), Pref::BicubicAutomatic, "nearest", false),
        (distort.clone(), Pref::Nearest, "bicubic", true),
        (distort, Pref::Bilinear, "nearest", false),
    ] {
        let mut s = smart_lined();
        prefer(&mut s, preference);
        let mut draw = |method: Option<&str>| {
            let mut params: Value = step.clone();
            if let Some(method) = method {
                params["interpolation"] = json!(method);
            }
            s.execute("edit.transform", params).unwrap();
            assert_eq!(smart_in(&s.active().unwrap().doc, active(&s)).interpolation, None, "no method becomes the object's own");
            let drawn = pixels(&s);
            assert!(s.undo());
            drawn
        };
        let unnamed = draw(None);
        assert_eq!(hard(&unnamed), is_hard, "{step} with {preference:?}");
        assert!(draw(Some(other)) == unnamed, "{step} with {preference:?}: {other} has no effect");
    }
}

#[test]
fn a_pixel_layer_in_the_same_transform_follows_the_named_method() {
    let mut s = lined();
    let pixel = active(&s);
    s.execute("layer.duplicate", json!({})).unwrap();
    let smart = active(&s);
    assert_ne!(pixel, smart);
    s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": smart.0})).unwrap();
    let smart = active(&s);
    prefer(&mut s, Pref::BicubicAutomatic);
    s.execute("edit.transform", json!({"layers": [pixel.0, smart.0], "rotate": 30, "interpolation": "nearest"})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(hard(doc.layer(pixel).unwrap().surface().unwrap()), "the pixel layer is drawn with the pick");
    assert!(!hard(doc.layer(smart).unwrap().surface().unwrap()), "the smart object with the preference");
}

#[test]
fn a_changed_preference_alone_leaves_the_pixels() {
    let (mut s, drawn) = smooth_then_nearest();
    s.execute("layer.setProps", json!({"opacity": 0.5})).unwrap();
    assert!(pixels(&s) == drawn, "opacity");

    // Reopened, so what it was drawn with comes from the file; a redraw in place then repeats it.
    let id = active(&s);
    let saved = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    let mut reopened = photocraft_format::load_from_bytes(&saved).unwrap();
    assert!(crate::smart_cmds::refresh(&mut reopened, id).unwrap());
    assert!(*reopened.layer(id).unwrap().surface().unwrap() == drawn, "saved, reopened and redrawn in place");

    s.execute("layer.duplicate", json!({})).unwrap();
    assert!(pixels(&s) == drawn, "the copy");
    // A filter redraws the stack from the source and leaves the base picture.
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2.0})).unwrap();
    let doc = &s.active().unwrap().doc;
    let base = crate::smart_cmds::render_below_filter(doc, smart_in(doc, active(&s)), 0).unwrap().unwrap();
    assert!(base == drawn, "the picture under a new smart filter");
    s.undo();
    s.execute("layer.rasterize.layer", json!({})).unwrap();
    assert!(pixels(&s) == drawn, "rasterized");
}

#[test]
fn drawing_the_object_anew_takes_the_new_preference() {
    let (mut s, _) = smooth_then_nearest();
    rotate(&mut s, -30);
    rotate(&mut s, 30);
    assert!(hard(&pixels(&s)), "transformed again");

    let (mut s, _) = smooth_then_nearest();
    s.execute("layer.smartObjects.editContents", json!({})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let parent = s.documents().iter().find(|d| d.doc.walk().iter().any(|(_, _, l)| matches!(l.content, LayerContent::Smart(_)))).unwrap();
    let (_, _, layer) = parent.doc.walk().into_iter().find(|(_, _, l)| matches!(l.content, LayerContent::Smart(_))).unwrap();
    assert!(hard(layer.surface().unwrap()), "its contents saved");
}

#[test]
fn a_move_redraws_only_after_a_preference_change_and_never_from_the_move_tool() {
    let (mut s, drawn) = smooth_then_nearest();
    for nest in [true, false] {
        s.execute("layer.translate", json!({"dx": 10, "dy": 0, "nest": nest})).unwrap();
        s.execute("layer.translate", json!({"dx": -10, "dy": 0, "nest": nest})).unwrap();
        assert!(pixels(&s) == drawn, "a Move tool move (nest {nest}) keeps the pixels");
    }
    s.execute("layer.translate", json!({"dx": 10, "dy": 0})).unwrap();
    let moved = pixels(&s);
    assert!(hard(&moved), "a move by command takes the new preference");
    s.undo();
    assert!(pixels(&s) == drawn, "one step");

    // A group carries its smart objects.
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = active(&s);
    s.execute("layer.translate", json!({"dx": 10, "dy": 0})).unwrap();
    let doc = &s.active().unwrap().doc;
    let child = &doc.layer(group).unwrap().children().unwrap()[0];
    assert!(*child.surface().unwrap() == moved, "inside a group");
}

#[test]
fn a_method_of_the_objects_own_wins_over_the_preference() {
    let (mut s, _) = smooth_then_nearest();
    s.execute("layer.smartObjects.setInterpolation", json!({"interpolation": "bilinear"})).unwrap();
    let own = pixels(&s);
    assert!(!hard(&own));
    s.execute("layer.translate", json!({"dx": 10, "dy": 0})).unwrap();
    s.execute("layer.translate", json!({"dx": -10, "dy": 0})).unwrap();
    assert!(pixels(&s) == own, "moved");
    rotate(&mut s, 15);
    assert!(!hard(&pixels(&s)), "transformed");
    let sm = smart_in(&s.active().unwrap().doc, active(&s));
    assert_eq!(sm.interpolation, Some(photocraft_geom::Interpolation::Bilinear), "and stays the object's own");
}

/// Contents that can't be read: the moved pixels stay, and the move is not refused.
#[test]
fn a_move_keeps_the_pixels_of_an_object_that_cannot_be_redrawn() {
    let (mut s, drawn) = smooth_then_nearest();
    s.edit("Lose the contents", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        sm.source = photocraft_doc::SmartSource::Linked { path: "missing-28338.png".into() };
        Ok(())
    })
    .unwrap();
    s.execute("layer.translate", json!({"dx": 10, "dy": 0})).unwrap();
    assert_eq!(pixels(&s).content_bounds(), drawn.content_bounds().translate(10, 0));
    assert!(!hard(&pixels(&s)));
}
