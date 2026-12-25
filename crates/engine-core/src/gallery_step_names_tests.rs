//! #30460, #31528, #32088, #32198, #30203: on a layer's own pixels the step of Iris Blur, Path Blur, Spin Blur and
//! Tilt-Shift is named Blur Gallery and that of the Filter Gallery always Filter Gallery. Elsewhere the step has the name
//! of the filter.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

/// A document whose active pixel layer holds a red square.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(5, 5, 30, 25), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

/// Runs `command`, which adds one step, and returns the name of the step.
#[track_caller]
fn step(s: &mut Session, command: &str, params: &Value) -> String {
    let past = s.active().unwrap().history.past_len();
    s.execute(command, params.clone()).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1, "{command}: one step");
    history.undo_label().unwrap().to_string()
}

/// The Filter Gallery with these effects, a hidden one marked with `-`.
fn gallery(effects: &[&str]) -> Value {
    let effect = |name: &&str| json!({"filter": name.trim_start_matches('-'), "visible": !name.starts_with('-')});
    json!({ "effects": effects.iter().map(effect).collect::<Vec<_>>() })
}

#[test]
fn on_a_layers_own_pixels_the_gallery_names_the_step() {
    for (command, params, name) in [
        ("filter.blurGallery.irisBlur", json!({}), "Blur Gallery"),
        ("filter.blurGallery.pathBlur", json!({}), "Blur Gallery"),
        ("filter.blurGallery.spinBlur", json!({}), "Blur Gallery"),
        ("filter.blurGallery.tiltShift", json!({}), "Blur Gallery"),
        ("filter.filterGallery", gallery(&["craquelure"]), "Filter Gallery"),
        ("filter.filterGallery", gallery(&["craquelure", "-texturizer"]), "Filter Gallery"),
        ("filter.filterGallery", gallery(&["craquelure", "texturizer"]), "Filter Gallery"),
    ] {
        let mut s = session();
        assert_eq!(step(&mut s, command, &params), name, "{command} {params}");
        assert_eq!(step(&mut s, "filter.lastFilter", &json!({})), name, "{command} {params} once more");
    }
}

/// A place other than the layer's own pixels, what makes it the target, and the parameters that say so.
type Place = (&'static str, fn(&mut Session), Value);

#[test]
fn elsewhere_the_step_keeps_the_name_of_the_filter() {
    let places: [Place; 4] = [
        (
            "a smart object",
            |s| {
                s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            },
            json!({}),
        ),
        (
            "an alpha channel",
            |s| {
                s.execute("channel.new", json!({"fill": "white"})).unwrap();
            },
            json!({}),
        ),
        (
            "a layer mask",
            |s| {
                s.execute("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 10})).unwrap();
                s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
            },
            json!({"target": "mask"}),
        ),
        (
            "the Quick Mask",
            |s| {
                s.execute("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 10})).unwrap();
                s.execute("select.editInQuickMaskMode", json!({})).unwrap();
            },
            json!({}),
        ),
    ];
    for (place, prepare, params) in places {
        for (command, name) in [
            ("filter.blurGallery.irisBlur", "Iris Blur"),
            ("filter.blurGallery.pathBlur", "Path Blur"),
            ("filter.blurGallery.spinBlur", "Spin Blur"),
            ("filter.blurGallery.tiltShift", "Tilt-Shift"),
        ] {
            let mut s = session();
            prepare(&mut s);
            assert_eq!(step(&mut s, command, &params), name, "on {place}");
        }
    }
    assert_eq!(step(&mut session(), "filter.gallery.accentedEdges", &json!({})), "Accented Edges");
}
