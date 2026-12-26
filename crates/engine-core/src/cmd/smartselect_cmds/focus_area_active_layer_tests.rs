//! Focus Area looks at the active layer's own pixels, hidden or not, instead of the whole picture (#27012).

use super::*;

const W: i32 = 600;
const H: i32 = 400;
/// The sharp checkerboard on the flat Background.
const SQUARE: Rect = Rect::new(200, 100, 400, 300);

/// The issue's document: a smooth, nearly flat light grey Background with a 10 px checkerboard on [`SQUARE`].
fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H})).unwrap();
    s.edit("paint", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        let n = surf.channels();
        let mut data = Vec::with_capacity((W * H) as usize * n);
        for (y, x) in (0..H).flat_map(|y| (0..W).map(move |x| (y, x))) {
            let v = if SQUARE.contains(x, y) {
                if (x / 10 + y / 10) % 2 == 0 { 20.0 / 255.0 } else { 235.0 / 255.0 }
            } else {
                0.8 + 0.01 * (x as f32 / 30.0).sin() * (y as f32 / 25.0).cos()
            };
            data.extend_from_slice(&[v, v, v, 1.0][..n]);
        }
        surf.write_region(Rect::new(0, 0, W, H), &data);
        Ok(())
    })
    .unwrap();
    s
}

/// The canvas pixels selected at least half.
fn bounds(s: &Session) -> Option<Rect> {
    let sel = s.active().unwrap().doc.selection.as_ref()?;
    let mut found: Option<Rect> = None;
    for (y, x) in (0..H).flat_map(|y| (0..W).map(move |x| (y, x))).filter(|&(y, x)| sel.sample_channel(x, y, 0) >= 0.5) {
        let p = Rect::new(x, y, x + 1, y + 1);
        found = Some(found.map_or(p, |r| r.union(&p)));
    }
    found
}

/// Whether the selection is the checkerboard, give or take the soft edge Focus Area cuts around it.
fn is_square(found: Option<Rect>) -> bool {
    let near = |a: i32, b: i32| (a - b).abs() <= 12;
    found.is_some_and(|r| near(r.x0, SQUARE.x0) && near(r.y0, SQUARE.y0) && near(r.x1, SQUARE.x1) && near(r.y1, SQUARE.y1))
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn a_text_layer_gives_only_the_area_of_its_text() {
    let mut s = document();
    s.execute("type.create", json!({"x": 61, "y": 40, "text": "Hi", "size": 12})).unwrap();
    let text = s.active().and_then(|d| d.doc.layer(d.active_layer?)?.surface().map(|t| t.content_bounds())).unwrap();
    s.execute("select.focusArea", json!({})).unwrap();
    let found = bounds(&s).expect("the text is found");
    assert!(found.contains((text.x0 + text.x1) / 2, (text.y0 + text.y1) / 2), "the text at {text:?} is selected: {found:?}");
    assert!(found.x1 < SQUARE.x0 && found.y1 < SQUARE.y0, "nothing around the square: {found:?}");
}

#[test]
fn an_empty_layer_changes_neither_the_selection_nor_the_history() {
    let mut s = document();
    s.execute("layer.new.layer", json!({})).unwrap();
    let before = steps(&s);
    s.execute("select.focusArea", json!({})).unwrap();
    assert_eq!((bounds(&s), steps(&s)), (None, before));
}

#[test]
fn a_hidden_active_layer_is_read_from_its_own_pixels() {
    for hide_background in [false, true] {
        let mut s = document();
        let background = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.duplicate", json!({"layer": background.0})).unwrap();
        s.execute("layer.setProps", json!({"visible": false})).unwrap();
        if hide_background {
            s.execute("layer.setProps", json!({"layer": background.0, "visible": false})).unwrap();
        }
        assert_ne!(s.active().unwrap().active_layer, Some(background));
        s.execute("select.focusArea", json!({})).unwrap();
        assert!(is_square(bounds(&s)), "Background hidden: {hide_background}: {:?}", bounds(&s));
    }
}

#[test]
fn a_group_adds_a_focus_area_step_and_selects_nothing() {
    for params in [json!({}), json!({"sampleAllLayers": false})] {
        let mut s = document();
        s.execute("layer.new.group", json!({})).unwrap();
        let before = steps(&s);
        s.execute("select.focusArea", params.clone()).unwrap();
        assert_eq!((bounds(&s), steps(&s)), (None, before + 1), "{params}");
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Focus Area"), "{params}");
    }
}

#[test]
fn sample_all_layers_still_reads_the_whole_picture() {
    for active in ["layer.new.layer", "layer.new.group"] {
        let mut s = document();
        s.execute(active, json!({})).unwrap();
        s.execute("select.focusArea", json!({"sampleAllLayers": true})).unwrap();
        assert!(is_square(bounds(&s)), "{active}: {:?}", bounds(&s));
    }
}

/// Not measured, so as before: these read the whole picture unless told otherwise.
#[test]
fn unmeasured_targets_still_read_the_whole_picture() {
    let selection = json!({"x": 0, "y": 0, "width": 20, "height": 20});
    let cases: [(&str, &[(&str, Value)]); 5] = [
        ("adjustment layer", &[("layer.newAdjustmentLayer.levels", json!({}))]),
        ("artboard", &[("layer.new.artboard", json!({"rect": [0, 0, 40, 40]})), ("layer.setProps", json!({"visible": false}))]),
        ("layer mask", &[("layer.new.layer", json!({})), ("layer.layerMask.revealAll", json!({})), ("channel.target", json!({"channel": "mask"}))]),
        ("group with a selection", &[("layer.new.group", json!({})), ("select.rect", selection.clone())]),
        ("empty layer with a selection", &[("layer.new.layer", json!({})), ("select.rect", selection)]),
    ];
    for (case, setup) in cases {
        let mut s = document();
        for (command, params) in setup {
            s.execute(command, params.clone()).unwrap();
        }
        s.execute("select.focusArea", json!({})).unwrap();
        assert!(is_square(bounds(&s)), "{case}: {:?}", bounds(&s));
    }
}
