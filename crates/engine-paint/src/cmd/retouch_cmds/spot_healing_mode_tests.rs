//! Spot Healing mode semantics on an original, generated RGB test image.

use super::*;

fn fixture() -> Session {
    // The canvas leaves room for Proximity Match to find a distinct patch beyond the stroke.
    // The horizontal and vertical ramps give that patch a different tone in either direction.
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 80, "height": 80, "depth": 32})).unwrap();
    session
        .edit("Set up blemish", |doc, active| {
            let bounds = doc.bounds();
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let format = surface.format();
            let mut data = Vec::new();
            for y in bounds.y0..bounds.y1 {
                for x in bounds.x0..bounds.x1 {
                    let rgb = if (x - 39).abs() <= 2 && (y - 39).abs() <= 2 {
                        [0.2, 0.3, 0.1, 1.0]
                    } else {
                        [0.19 + x as f32 * 0.009, 0.2 + y as f32 * 0.007, 0.15 + (x + y) as f32 * 0.004, 1.0]
                    };
                    data.extend(photocraft_raster::from_rgba(&format, rgb));
                }
            }
            surface.write_region(bounds, &data);
            Ok(())
        })
        .unwrap();
    session
}

fn stroke(mode: Option<Value>) -> Value {
    let mut params = json!({"points": [[39.5, 39.5]], "size": 11, "hardness": 100, "type": "proximityMatch"});
    if let Some(mode) = mode {
        params["mode"] = mode;
    }
    params
}

fn surface(session: &Session) -> &Surface {
    let state = session.active().unwrap();
    state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap()
}

#[test]
fn spot_healing_blends_the_patch_with_the_original_pixels() {
    let original = fixture();
    let center = |s: &Session| surface(s).rgba(39, 39);
    let before = center(&original);
    let paint = |mode: Option<&str>| {
        let mut session = fixture();
        session.execute("paint.spotHealing", stroke(mode.map(|mode| json!(mode)))).unwrap();
        assert_eq!(surface(&session).rgba(2, 2), surface(&original).rgba(2, 2), "pixel outside the stroke");
        center(&session)
    };
    let normal = paint(Some("normal"));
    assert_eq!(paint(None), normal);
    assert!(normal[0] > before[0]);
    let replace = paint(Some("replace"));
    assert!(
        replace.iter().zip(normal).any(|(channel, healed)| (channel - healed).abs() > 0.02),
        "Replace keeps the source patch's tone: {replace:?} vs {normal:?}"
    );
    for (name, blend) in [
        ("multiply", BlendMode::Multiply),
        ("screen", BlendMode::Screen),
        ("darken", BlendMode::Darken),
        ("lighten", BlendMode::Lighten),
        ("color", BlendMode::Color),
        ("luminosity", BlendMode::Luminosity),
    ] {
        let expected = photocraft_color::blend::composite(blend, before, normal, 1.0);
        let actual = paint(Some(name));
        assert!(actual.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-5), "{name}: {actual:?} vs {expected:?}");
    }
}

#[test]
fn spot_healing_rejects_unsupported_modes_before_editing() {
    let mut session = fixture();
    let bounds = session.active().unwrap().doc.bounds();
    let before = surface(&session).read_region(bounds);
    let steps = session.active().unwrap().history.past_len();
    for mode in [json!("overlay"), json!(42), Value::Null] {
        assert!(matches!(session.execute("paint.spotHealing", stroke(Some(mode))), Err(EngineError::BadParams { .. })));
    }
    assert_eq!(surface(&session).read_region(bounds), before);
    assert_eq!(session.active().unwrap().history.past_len(), steps);
}

#[test]
fn spot_healing_refuses_bad_mode_without_dropping_the_piece() {
    let mut session = fixture();
    session.execute("select.rect", json!({"x": 34, "y": 34, "width": 12, "height": 12})).unwrap();
    session.execute("select.float", json!({"dx": 2, "dy": 1})).unwrap();
    let state = session.active().unwrap();
    let piece = state.floating.as_ref().expect("fixture has a floating selection").clone();
    let bounds = state.doc.bounds();
    let before = surface(&session).read_region(bounds);
    let steps = state.history.past_len();
    for mode in [json!("overlay"), json!(42)] {
        assert!(matches!(session.execute("paint.spotHealing", stroke(Some(mode))), Err(EngineError::BadParams { .. })));
        let state = session.active().unwrap();
        let still = state.floating.as_ref().expect("a refused stroke must not drop the selection");
        assert_eq!(still.offset, piece.offset);
        assert!(std::sync::Arc::ptr_eq(&still.parts, &piece.parts));
        assert_eq!(state.history.past_len(), steps);
        assert_eq!(surface(&session).read_region(bounds), before);
    }
    session.execute("paint.spotHealing", stroke(Some(json!("normal")))).unwrap();
    assert!(session.active().unwrap().floating.is_none(), "an admitted stroke still drops the piece");
}
