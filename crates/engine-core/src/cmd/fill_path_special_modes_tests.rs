//! #29232: Fill Path applies Behind, Clear and Dissolve, as Edit › Fill does, and refuses a mode that does not exist.

use photocraft_doc::{Document, Layer};
use photocraft_raster::from_rgba;
use serde_json::{Value, json};

use crate::Session;

const INK: [f32; 4] = [200.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0];

/// A 60 x 40 document whose layer has three columns: opaque red, half transparent blue and nothing. The path "Box" leaves
/// 4 px free on every side.
fn session(background: bool, setup: impl FnOnce(&mut Session)) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": if background { "white" } else { "transparent" }})).unwrap();
    setup(&mut s);
    if !background {
        s.edit("setup", |doc, active| {
            let bounds = doc.bounds();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            let mut data = Vec::new();
            for _ in bounds.y0..bounds.y1 {
                for x in bounds.x0..bounds.x1 {
                    data.extend(from_rgba(&fmt, [[1.0, 0.0, 0.0, 1.0], [0.0, 128.0 / 255.0, 1.0, 128.0 / 255.0], [0.0; 4]][x as usize / 20]));
                }
            }
            surf.write_region(bounds, &data);
            Ok(())
        })
        .unwrap();
    }
    let knots = json!([[4.0, 4.0], [56.0, 4.0], [56.0, 36.0], [4.0, 36.0]]);
    s.execute("path.set", json!({"name": "Box", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    s
}

fn fill(s: &mut Session, mode: Value, opacity: f64) -> crate::Result<Value> {
    s.execute("path.fill", json!({"name": "Box", "color": "#c81e1e", "mode": mode, "opacity": opacity}))
}

fn layer(s: &Session) -> &Layer {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn at(s: &Session, x: i32, y: i32) -> [f32; 4] {
    layer(s).surface().unwrap().rgba(x, y)
}

fn near(got: [f32; 4], want: [f32; 4]) -> bool {
    got[3] == 0.0 && want[3] == 0.0 || got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1.01 / 255.0)
}

fn doc(s: &Session) -> (Document, usize) {
    let st = s.active().unwrap();
    ((*st.doc).clone(), st.history.past_len())
}

#[test]
fn behind_and_clear_give_the_measured_pixels() {
    let mixed = [100.0 / 255.0, 79.0 / 255.0, 143.0 / 255.0, 1.0];
    for (mode, want) in [("behind", [[1.0, 0.0, 0.0, 1.0], mixed, INK]), ("clear", [[0.0; 4]; 3])] {
        let mut s = session(false, |_| {});
        let outside = [10, 30, 50].map(|x| at(&s, x, 1));
        fill(&mut s, json!(mode), 100.0).unwrap();
        for (x, want) in [10, 30, 50].into_iter().zip(want) {
            assert!(near(at(&s, x, 20), want), "{mode} at {x}: {:?}", at(&s, x, 20));
        }
        assert_eq!([10, 30, 50].map(|x| at(&s, x, 1)), outside, "{mode}: outside the path");
    }
}

#[test]
fn a_background_layer_takes_behind_as_normal_and_clear_takes_its_alpha() {
    let [normal, behind, clear] = ["normal", "behind", "clear"].map(|mode| {
        let mut s = session(true, |_| {});
        fill(&mut s, json!(mode), 60.0).unwrap();
        let once = at(&s, 30, 20);
        fill(&mut s, json!(mode), 100.0).unwrap();
        (once, at(&s, 30, 20), at(&s, 1, 1))
    });
    assert_eq!(behind, normal);
    assert!(near(normal.1, INK));
    assert_eq!((clear.1[3], clear.2), (0.0, [1.0; 4]));
}

#[test]
fn dissolve_at_half_leaves_whole_pixels() {
    let mut s = session(false, |_| {});
    fill(&mut s, json!("dissolve"), 50.0).unwrap();
    let alphas: Vec<f32> = (41..55).flat_map(|x| (5..35).map(move |y| (x, y))).map(|(x, y)| at(&s, x, y)[3]).collect();
    let painted = alphas.iter().filter(|a| **a == 1.0).count();
    assert!(alphas.iter().all(|a| *a == 0.0 || *a == 1.0));
    assert!((alphas.len() * 2 / 5..alphas.len() * 3 / 5).contains(&painted), "{painted} of {}", alphas.len());
}

/// Indexed Color and Bitmap have no transparency to paint, and their Dissolve keeps to the colours of the document.
#[test]
fn documents_of_few_colours_take_what_edit_fill_gives_them() {
    let indexed = |s: &mut Session| {
        s.execute("image.mode.indexedColor", json!({"palette": "web", "forced": "none", "dither": "none", "transparency": false})).map(|_| ()).unwrap();
    };
    let bitmap = |s: &mut Session| {
        s.execute("image.mode.grayscale", json!({})).unwrap();
        s.execute("image.mode.bitmap", json!({"method": "threshold"})).map(|_| ()).unwrap();
    };
    for (name, setup) in [("indexed", &indexed as &dyn Fn(&mut Session)), ("bitmap", &bitmap)] {
        let mut s = session(true, setup);
        let before = doc(&s);
        for mode in ["behind", "clear"] {
            assert!(fill(&mut s, json!(mode), 100.0).is_err(), "{name}: {mode}");
        }
        assert!(doc(&s) == before, "{name}: nothing changed");
        fill(&mut s, json!("dissolve"), 50.0).unwrap();
        let mut seen: Vec<[f32; 4]> = (5..55).flat_map(|x| (5..35).map(move |y| (x, y))).map(|(x, y)| at(&s, x, y)).collect();
        seen.sort_by(|a, b| a.partial_cmp(b).unwrap());
        seen.dedup();
        assert_eq!(seen.len(), 2, "{name}: {seen:?}");
    }
}

/// As Edit › Fill, in a Grayscale document the grey it takes for a swatch and for Behind in a CMYK one the inks picked for
/// it. Dissolve converts the colour there, in both commands.
#[test]
fn behind_and_dissolve_take_the_colour_as_edit_fill_does() {
    let filled = |mode: &str, fill_mode: &str, params: &Value| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 60, "height": 40, "mode": mode, "background": "transparent"})).unwrap();
        s.execute("tools.setColors", json!({"foreground": "#0000ff", "foregroundCmyk": [0.9, 0.7, 0.1, 0.05]})).unwrap();
        let knots = json!([[4.0, 4.0], [56.0, 4.0], [56.0, 36.0], [4.0, 36.0]]);
        s.execute("path.set", json!({"name": "Box", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
        let mut params = params.clone();
        params["name"] = json!("Box");
        params["mode"] = json!(fill_mode);
        s.execute("path.fill", params).unwrap();
        let grey = crate::color_cmds::swatch_in_doc(&s, [0.0, 0.0, 1.0, 1.0])[0];
        (layer(&s).surface().unwrap().pixel(30, 20), grey)
    };
    // The foreground, and the same colour given by its value.
    for params in [json!({}), json!({"color": "#0000ff"})] {
        let (plain, _) = filled("grayscale", "normal", &params);
        for fill_mode in ["behind", "dissolve"] {
            let (px, grey) = filled("grayscale", fill_mode, &params);
            assert!((px[0] - grey).abs() < 0.01 && px[1] == 1.0, "{fill_mode} {params}: {px:?}, not {grey}");
            assert!((plain[0] - grey).abs() > 0.05, "Normal keeps its own grey: {plain:?}");
        }
        let (px, _) = filled("cmyk", "behind", &params);
        assert!(px.iter().zip([0.9, 0.7, 0.1, 0.05, 1.0]).all(|(v, want)| (v - want).abs() < 0.01), "{params}: {px:?}");
    }
}

#[test]
fn a_mode_that_does_not_exist_or_cannot_run_changes_nothing() {
    let mut s = session(false, |_| {});
    let before = doc(&s);
    for mode in [json!("behnid"), json!("passThrough"), json!(3)] {
        assert!(fill(&mut s, mode.clone(), 100.0).is_err(), "{mode}");
    }
    assert!(doc(&s) == before);
    s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    let before = doc(&s);
    for mode in ["behind", "clear"] {
        assert!(fill(&mut s, json!(mode), 100.0).is_err(), "{mode} with Lock Transparent Pixels");
    }
    assert!(doc(&s) == before);
    fill(&mut s, json!("multiply"), 100.0).unwrap();
    assert_eq!(at(&s, 50, 20)[3], 0.0, "the other modes keep the lock as before");
}

/// The panel sends the mask or the channel that is targeted there. The layer must not lose its transparency for it.
#[test]
fn behind_and_clear_leave_the_layer_alone_while_a_mask_or_a_channel_is_the_target() {
    for target in ["mask", "channel"] {
        let mut s = session(false, |_| {});
        if target == "mask" {
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            s.execute("channel.target.layerMask", json!({})).unwrap();
        } else {
            s.execute("channel.new", json!({})).unwrap();
        }
        assert!(crate::channel_cmds::inject_target(&s, "path.fill", json!({})).get("target").is_some(), "{target}");
        let before = doc(&s);
        for mode in ["behind", "clear"] {
            assert!(fill(&mut s, json!(mode), 100.0).is_err(), "{mode} with a {target}");
        }
        assert!(doc(&s) == before, "{target}");
    }
}

#[test]
fn a_refused_mode_leaves_a_floating_selection_floating() {
    let mut s = session(false, |_| {});
    s.execute("select.rect", json!({"x": 6, "y": 6, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"dx": 20, "dy": 5})).unwrap();
    let before = doc(&s);
    assert!(fill(&mut s, json!("behnid"), 100.0).is_err());
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some() && doc(&s) == before);
    fill(&mut s, json!("normal"), 100.0).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none(), "a fill that runs drops it first");
}
