use super::*;
use photocraft_doc::Effect;
use serde_json::json;

fn session(global: bool) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "transparent"})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(40, 40, 60, 60)), "#ff0000");
    s.edit("Shadow", |doc, _| {
        let Effect::DropShadow(mut shadow) = Effect::default_drop_shadow() else { panic!("not a drop shadow") };
        shadow.angle = 30.0;
        shadow.use_global_light = global;
        shadow.distance = 10.0;
        shadow.size = 0.0;
        doc.layers[0].effects.items.push(Effect::DropShadow(shadow));
        Ok(())
    })
    .unwrap();
    s
}

fn shadow(s: &crate::Session) -> &photocraft_doc::Shadow {
    let Effect::DropShadow(shadow) = &s.active().unwrap().doc.layers[0].effects.items[0] else { panic!("missing drop shadow") };
    shadow
}

#[test]
fn the_local_shadow_turns_with_the_canvas_and_undo_restores_it() {
    for (command, angle) in [
        ("image.imageRotation.180", -150.0),
        ("image.imageRotation.90cw", -60.0),
        ("image.imageRotation.90ccw", 120.0),
        ("image.imageRotation.flipCanvasHorizontal", 150.0),
        ("image.imageRotation.flipCanvasVertical", -30.0),
    ] {
        let mut s = session(false);
        let before = shadow(&s).clone();
        let light = s.active().unwrap().doc.global_light;
        s.execute(command, json!({})).unwrap();
        let mut expected = before.clone();
        expected.angle = angle;
        assert_eq!(shadow(&s), &expected);
        assert_eq!(s.active().unwrap().doc.global_light, light);
        assert!(s.undo());
        assert_eq!(shadow(&s), &before);
    }
}

#[test]
fn rotating_a_local_shadow_moves_the_rendered_pixels() {
    let mut s = session(false);
    let alpha = |s: &crate::Session, x: usize, y: usize| photocraft_compose::flatten(&s.active().unwrap().doc).px[y * 100 + x][3];
    assert!(alpha(&s, 35, 55) > alpha(&s, 49, 35));
    s.execute("image.imageRotation.90cw", json!({})).unwrap();
    assert!(alpha(&s, 49, 35) > alpha(&s, 35, 55));
}

#[test]
fn global_and_arbitrary_angles_stay_fixed() {
    let mut s = session(true);
    s.execute("image.imageRotation.90cw", json!({})).unwrap();
    assert_eq!(shadow(&s).angle, 30.0);
    let mut s = session(false);
    s.execute("image.rotation.arbitrary", json!({"angle": 90, "direction": "cw"})).unwrap();
    assert_eq!(shadow(&s).angle, 30.0);
}
