//! #29608: Edit › Cut and Clear need a selection on the layer's own pixels; without one they emptied the whole layer.
//! A targeted mask or channel, and Clear in Quick Mask, keep working without a selection (not measured).

use serde_json::{Value, json};

use crate::Session;

/// A white Background, with a red pixel layer above it if `layer`. Nothing is selected or copied.
fn session(layer: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    if layer {
        s.execute("layer.new.layer", json!({})).unwrap();
        crate::tests::fill_active(&mut s, None, "#c81e28");
    }
    s
}

#[test]
fn cut_and_clear_on_pixels_without_a_selection_are_greyed_and_change_nothing() {
    for command in ["edit.cut", "edit.clear"] {
        // The Background, a pixel layer, and one with Lock All.
        for (layer, locked) in [(false, false), (true, false), (true, true)] {
            let case = format!("{command}, layer {layer}, locked {locked}");
            let mut s = session(layer);
            if locked {
                s.execute("layer.lockLayers", json!({"all": true})).unwrap();
            }
            let (before, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
            assert!(!s.is_enabled(command), "{case}");
            assert!(s.execute(command, json!({})).is_err(), "{case}");
            assert!(s.active().unwrap().doc == before, "{case}: the document stays");
            assert_eq!(s.active().unwrap().history.past_len(), steps, "{case}: no step");
            assert!(s.clipboard.is_none(), "{case}: nothing is copied");
            assert!(s.is_enabled("edit.copy"), "{case}: Copy takes the whole layer");
            s.execute("select.all", json!({})).unwrap();
            assert!(s.is_enabled(command), "{case}: a selection enables it");
        }
    }
}

#[test]
fn a_targeted_mask_or_channel_and_the_whole_layer_need_no_selection() {
    // Setup command and its parameters, the parameters of Cut and Clear, and the layer's pixel after them: the red one,
    // without its red, or nothing.
    let red = [200.0 / 255.0, 30.0 / 255.0, 40.0 / 255.0, 1.0];
    let cases: [(&str, Value, Value, [f32; 4]); 5] = [
        ("layer.layerMask.revealAll", json!({}), json!({"target": "mask"}), red),
        ("channel.target", json!({"channel": "red"}), json!({}), [0.0, red[1], red[2], 1.0]),
        ("channel.new", json!({"fill": "white"}), json!({}), red),
        ("channel.new", json!({"fill": "white"}), json!({"target": {"color": 0}}), [0.0, red[1], red[2], 1.0]),
        ("channel.target", json!({"channel": "composite"}), json!({"wholeLayer": true}), [0.0; 4]),
    ];
    for (setup, setup_params, params, want) in cases {
        for command in ["edit.cut", "edit.clear"] {
            let case = format!("{setup}, {command} {params}");
            let mut s = session(true);
            s.tools.background = [0.0, 0.0, 0.0, 1.0];
            s.execute(setup, setup_params.clone()).unwrap();
            assert!(s.is_enabled_with(command, &params), "{case}");
            let before = s.active().unwrap().doc.clone();
            s.execute(command, params.clone()).unwrap_or_else(|e| panic!("{case}: {e}"));
            let st = s.active().unwrap();
            assert!(st.doc != before, "{case}: the target changes");
            let got = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(8, 8);
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01), "{case}: {got:?}");
        }
    }
}
