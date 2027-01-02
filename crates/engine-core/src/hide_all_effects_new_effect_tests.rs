//! #30525: after Hide All Effects, a first effect added by command to any layer stays hidden
//! until Show All Effects (or one Undo of Hide All Effects), while individual effect switches keep
//! their own on/off states.

use crate::Session;
use photocraft_color::PixelFormat;
use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

fn paint_square(s: &mut Session, rect: Rect) -> LayerId {
    let layer = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("square", |doc, _| {
        let fmt = doc.pixel_format();
        doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(rect, &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    layer
}

fn session_with_square() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    let layer = paint_square(&mut s, Rect::new(20, 20, 40, 40));
    (s, layer)
}

fn rgb_at(s: &Session, x: i32, y: i32) -> [u8; 3] {
    let surface = photocraft_compose::flatten_to_surface(&s.active().unwrap().doc, PixelFormat::RGBA8, None);
    let px = surface.pixel(x, y);
    [(px[0] * 255.0).round() as u8, (px[1] * 255.0).round() as u8, (px[2] * 255.0).round() as u8]
}

#[test]
fn first_effect_added_after_hide_all_effects_stays_hidden_until_show_all_effects() {
    let (mut s, layer) = session_with_square();
    s.execute("layer.layerStyle.hideAllEffects", json!({})).unwrap();
    assert!(s.active().unwrap().doc.effects_hidden);

    // First effect added by command to a layer that had none stays hidden.
    s.execute("layer.layerStyle.stroke", json!({"layer": layer.0, "size": 4, "position": "outside", "color": "#0000ff"})).unwrap();
    assert!(!s.active().unwrap().doc.layer(layer).unwrap().effects.enabled);
    assert_eq!(rgb_at(&s, 18, 30), [255, 255, 255]);

    // Show All Effects draws it.
    s.execute("layer.layerStyle.showAllEffects", json!({})).unwrap();
    assert!(!s.active().unwrap().doc.effects_hidden);
    assert!(s.active().unwrap().doc.layer(layer).unwrap().effects.enabled);
    assert_eq!(rgb_at(&s, 18, 30), [0, 0, 255]);
}

#[test]
fn replace_adding_first_effect_while_hidden_and_undo_of_hide_all_effects() {
    let (mut s, layer) = session_with_square();
    let other = paint_square(&mut s, Rect::new(45, 20, 55, 30));
    s.execute("layer.layerStyle.stroke", json!({"layer": other.0, "size": 4, "position": "outside", "color": "#ff0000"})).unwrap();
    assert_eq!(rgb_at(&s, 43, 25), [255, 0, 0]);

    // Hide All Effects, and check one undo brings effects back.
    s.execute("layer.layerStyle.hideAllEffects", json!({})).unwrap();
    assert_eq!(rgb_at(&s, 43, 25), [255, 255, 255]);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(rgb_at(&s, 43, 25), [255, 0, 0]);
    assert!(!s.active().unwrap().doc.effects_hidden);

    // Re-hide and add first effects via replace, as the Layer Style dialog does (no `effectsVisible`): the
    // layer's own switch stays as it was, so the style shows.
    s.execute("layer.layerStyle.hideAllEffects", json!({})).unwrap();
    s.execute(
        "layer.layerStyle.replace",
        json!({
            "layer": layer.0,
            "effects": [
                {"kind": "stroke", "params": {"enabled": true, "size": 4, "position": "outside", "color": "#0000ff"}},
                {"kind": "innerShadow", "params": {"enabled": false, "distance": 3, "size": 3}},
            ],
        }),
    )
    .unwrap();
    assert_eq!(rgb_at(&s, 18, 30), [0, 0, 255]);

    // Show All Effects keeps each effect's own switch intact.
    s.execute("layer.layerStyle.showAllEffects", json!({})).unwrap();
    assert_eq!(rgb_at(&s, 18, 30), [0, 0, 255]);
    let items = &s.active().unwrap().doc.layer(layer).unwrap().effects.items;
    assert!(items.iter().any(|e| e.label() == "Stroke" && e.enabled()));
    assert!(items.iter().any(|e| e.label() == "Inner Shadow" && !e.enabled()));

    // Clearing effects while hidden and later adding a first effect after Show All Effects renders it.
    s.execute("layer.layerStyle.hideAllEffects", json!({})).unwrap();
    s.execute("layer.layerStyle.replace", json!({"layer": other.0, "effects": []})).unwrap();
    s.execute("layer.layerStyle.showAllEffects", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(other).unwrap().effects.enabled);
    s.execute("layer.layerStyle.stroke", json!({"layer": other.0, "size": 4, "position": "outside", "color": "#ff0000"})).unwrap();
    assert_eq!(rgb_at(&s, 43, 25), [255, 0, 0]);
}

#[test]
fn first_effect_keeps_a_switch_the_user_turned_off_while_effects_are_not_hidden() {
    let (mut s, layer) = session_with_square();
    let stroke = json!({"layer": layer.0, "size": 4, "position": "outside", "color": "#0000ff"});
    s.execute("layer.layerStyle.stroke", stroke.clone()).unwrap();
    s.execute("layer.setEffectsVisible", json!({"layer": layer.0, "visible": false})).unwrap();
    s.execute("layer.layerStyle.clear", json!({"layer": layer.0, "effect": 0})).unwrap();
    assert!(!s.active().unwrap().doc.effects_hidden);
    assert!(!s.active().unwrap().doc.layer(layer).unwrap().effects.enabled);

    // A first effect added by command or by replace leaves the user's switch off.
    s.execute("layer.layerStyle.stroke", stroke.clone()).unwrap();
    assert!(!s.active().unwrap().doc.layer(layer).unwrap().effects.enabled);
    s.execute("layer.layerStyle.replace", json!({"layer": layer.0, "effects": []})).unwrap();
    assert!(!s.active().unwrap().doc.layer(layer).unwrap().effects.enabled);
    s.execute("layer.layerStyle.replace", json!({"layer": layer.0, "effects": [{"kind": "stroke", "params": stroke}]})).unwrap();
    assert!(!s.active().unwrap().doc.layer(layer).unwrap().effects.enabled);
    assert_eq!(rgb_at(&s, 18, 30), [255, 255, 255]);
}
