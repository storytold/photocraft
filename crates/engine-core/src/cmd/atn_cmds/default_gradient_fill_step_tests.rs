//! #24779: a Gradient Fill layer made with the default gradient (Foreground to Transparent) or
//! with toolbox colours records the colours it used, as the reference application does, so the
//! step saves, loads back and plays the same fill whatever the toolbox colours are then.

use super::*;

fn active_fill(s: &Session) -> photocraft_doc::Fill {
    let st = s.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        photocraft_doc::LayerContent::Fill(f) => f.clone(),
        c => panic!("not a fill layer: {}", c.kind_name()),
    }
}

/// The colour and opacity stops of the active Gradient Fill; no opacity stops is the same as
/// fully opaque ones.
type Stops = (Vec<(f32, photocraft_color::Color)>, Vec<(f32, f32)>);

fn active_stops(s: &Session) -> Stops {
    let photocraft_doc::Fill::Gradient { stops, opacity_stops, .. } = active_fill(s) else { panic!("not a gradient") };
    (stops, if opacity_stops.is_empty() { vec![(0.0, 1.0), (1.0, 1.0)] } else { opacity_stops })
}

/// Records `params` with one set of toolbox colours: the session and the stops it made.
fn record(params: &Value) -> (Session, Stops) {
    record_with(json!({"foreground": "#cc3311", "background": "#1188ee"}), params)
}

/// Records `params` with the toolbox colours `colors` (`tools.setColors`).
fn record_with(colors: Value, params: &Value) -> (Session, Stops) {
    let mut s = crate::session();
    s.execute("tools.setColors", colors).unwrap();
    s.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
    s.execute("actions.record", json!({"name": "A"})).unwrap();
    s.execute("layer.newFillLayer.gradient", params.clone()).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let made = active_stops(&s);
    (s, made)
}

/// Plays action `A` on a new document with other toolbox colours: the stops it made.
fn play(s: &mut Session) -> Stops {
    s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    s.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
    let played = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    active_stops(s)
}

#[test]
fn default_gradient_fill_steps_save_load_and_play_their_recorded_colours() {
    for params in [
        json!({}),
        Value::Null,
        json!({"angle": 45}),
        json!({"from": "#2050a0"}),
        json!({"to": "#00ff00"}),
        json!({"stops": null, "to": "#00ff00"}),
        json!({"stops": null, "transparency": [[0, 100], [1, 40]]}),
    ] {
        let (mut s, made) = record(&params);
        let saved = s.execute("actions.save", json!({"action": "A"})).unwrap();
        assert_eq!(saved["skipped"], json!([]), "{params}: {saved}");

        // Loaded back into another session, it plays the recorded fill.
        let mut t = crate::session();
        let loaded = t.execute("actions.load", json!({"data": saved["data"]})).unwrap();
        assert_eq!(loaded["unsupported"], json!([]), "{params}: {loaded}");
        assert_eq!(play(&mut t), made, "{params}");
    }
}

/// The colours the command used are recorded at its precision, not rounded to 8 bits: given
/// ones read as the command reads them, and fractional or translucent toolbox colours.
#[test]
fn gradient_fill_colours_play_at_the_precision_they_were_used() {
    let toolbox = json!({"foreground": "#cc3311", "background": "#1188ee"});
    for (colors, params) in [
        (toolbox.clone(), json!({"from": [0.5, 0.5, 0.5], "to": "#ffffff"})),
        (toolbox.clone(), json!({"from": [0.5, 0.25, 0.75]})),
        (toolbox.clone(), json!({"from": [1, 0, 0, 1, 42], "to": "#ffffff"})),
        (toolbox.clone(), json!({"from": [1, null, 0], "to": "#ffffff"})),
        (toolbox.clone(), json!({"from": [2, 0, 0], "to": "#ffffff"})),
        (toolbox, json!({"from": [2.1, 0, 0]})),
        (json!({"foreground": [0.5, 0.25, 0.75], "background": [0.1, 0.2, 0.3]}), json!({})),
        (json!({"foreground": [0.5, 0.25, 0.75], "background": [0.1, 0.2, 0.3]}), json!({"transparency": [[0, 100], [1, 40]]})),
        (json!({"foreground": [1, 0, 0, 0.5]}), json!({})),
    ] {
        let (mut s, made) = record_with(colors.clone(), &params);
        assert_eq!(play(&mut s), made, "{colors} {params}");
    }
}

/// An opaque fractional colour saves rounded to 8 bits; a translucent one, which a stop of the
/// event cannot hold, is refused rather than saved as another colour.
#[test]
fn gradient_fill_colours_save_rounded_and_translucent_ones_are_refused() {
    let (mut s, _) = record_with(json!({"foreground": [0.5, 0.25, 0.75]}), &json!({}));
    let saved = s.execute("actions.save", json!({"action": "A"})).unwrap();
    assert_eq!(saved["skipped"], json!([]), "{saved}");
    // Every opaque hex spelling the command reads saves too.
    for from in ["#112233ff", "112233"] {
        let (mut s, _) = record(&json!({"from": from}));
        let saved = s.execute("actions.save", json!({"action": "A"})).unwrap();
        assert_eq!(saved["skipped"], json!([]), "{from}: {saved}");
    }
    let (mut s, _) = record_with(json!({"foreground": [1, 0, 0, 0.5]}), &json!({}));
    assert!(s.execute("actions.save", json!({"action": "A"})).is_err());
}
