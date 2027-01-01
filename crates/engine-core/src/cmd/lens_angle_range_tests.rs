use super::*;

#[test]
fn lens_correction_accepts_a_full_turn_and_keeps_equivalent_rotations_equal() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 36, "height": 24})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(3, 4, 24, 15)), "#cc6633");
    let mut turn = |angle: f64| {
        s.execute(LENS, json!({"angle": angle})).unwrap();
        let st = s.active().unwrap();
        let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone();
        assert!(s.undo());
        pixels
    };
    let tilted = turn(-11.31);
    assert_ne!(tilted, turn(0.0));
    assert_eq!(turn(348.69), tilted);
    assert_eq!(turn(-360.0), turn(360.0));
    for angle in [-360.01, 360.01] {
        assert!(s.execute(LENS, json!({"angle": angle})).is_err());
    }
}
