use super::*;

#[test]
fn positive_slot_angle_turns_the_clone_clockwise() {
    let mut s = crate::session();
    s.execute("cloneSource.set", json!({"source": [20, 30], "rotation": 90})).unwrap();
    let (map, _) = resolve(&s, &json!({}), (50.0, 60.0), "paint.cloneStamp").unwrap();

    // Below the click reads right of the source. Left of the click reads below it.
    assert_eq!(map.map(50.0, 70.0), (30.0, 30.0));
    assert_eq!(map.map(40.0, 60.0), (20.0, 40.0));
}

#[test]
fn negative_paint_angle_overrides_the_slot_and_turns_counterclockwise() {
    let mut s = crate::session();
    s.execute("cloneSource.set", json!({"source": [20, 30], "rotation": 90})).unwrap();
    for cmd in ["paint.cloneStamp", "paint.healingBrush"] {
        let (map, _) = resolve(&s, &json!({"rotation": -30}), (50.0, 60.0), cmd).unwrap();
        // A mark ten pixels below the source lands below and five pixels right of the click.
        let (x, y) = map.map(55.0, 60.0 + 5.0 * 3.0_f64.sqrt());
        assert!((x - 20.0).abs() < 1e-8 && (y - 40.0).abs() < 1e-8, "{cmd}: ({x}, {y})");
    }
}
