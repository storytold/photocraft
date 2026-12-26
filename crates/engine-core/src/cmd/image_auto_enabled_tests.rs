use super::*;

const AUTO: [&str; 3] = ["image.autoTone", "image.autoContrast", "image.autoColor"];

fn check_refusal(s: &mut Session) {
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    for command in AUTO {
        assert!(!s.is_enabled(command), "{command}");
        assert!(s.execute(command, json!({})).is_err());
        assert_eq!(s.active().unwrap().doc, before);
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}

#[test]
fn unavailable_layer_states_refuse_all_three_commands() {
    let mut bitmap = crate::session();
    bitmap.execute("file.new", json!({"width": 16, "height": 16, "mode": "bitmap", "depth": 1})).unwrap();
    check_refusal(&mut bitmap);
    for (command, params) in [
        ("layer.setProps", json!({"visible": false})),
        ("layer.lockLayers", json!({"pixels": true})),
        ("layer.lockLayers", json!({"all": true})),
        ("layer.select", json!({"layer": "Background", "mode": "add"})),
    ] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        crate::tests::fill_active(&mut s, None, "#734241");
        s.execute(command, params).unwrap();
        check_refusal(&mut s);
    }
}

#[test]
fn background_and_transparency_locked_pixels_stay_available() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    assert!(AUTO.iter().all(|id| s.is_enabled(id)));
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(AUTO.iter().all(|id| s.is_enabled(id)));
    s.execute("layer.lockLayers", json!({"transparency": true})).unwrap();
    assert!(AUTO.iter().all(|id| s.is_enabled(id)));
}
