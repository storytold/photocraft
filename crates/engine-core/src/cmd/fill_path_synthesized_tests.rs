//! #29213: Fill Path's Content-Aware fills the part of the selection inside the path from the selection's
//! surroundings, as one "Fill Path" state. It needs a selection. The fill is the one Edit › Fill makes
//! (`content_sampling::content_aware`), so the tests compare with that, not with the reference's pixels: on this
//! half-transparent test document it continues the blue and the empty area where the reference paints opaque red.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::jobs::Started;

/// The issue's test document. 400 x 300, transparent: opaque red at 0,0-200,150, blue (0,128,255) at 50 % at
/// 200,0-400,150, the lower half empty. The Work Path has two rectangles, 100,50-300,250 and 320,20-380,80.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    s.edit("pixels", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let format = surface.format();
        surface.fill_rect(Rect::new(0, 0, 200, 150), &photocraft_raster::from_rgba(&format, [1.0, 0.0, 0.0, 1.0]));
        surface.fill_rect(Rect::new(200, 0, 400, 150), &photocraft_raster::from_rgba(&format, [0.0, 128.0 / 255.0, 1.0, 0.5]));
        Ok(())
    })
    .unwrap();
    let rect = |x0: i32, y0: i32, x1: i32, y1: i32| json!({"closed": true, "knots": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]});
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [rect(100, 50, 300, 250), rect(320, 20, 380, 80)]}})).unwrap();
    s
}

/// Selects x0,y0-x1,y1.
fn select(s: &mut Session, [x0, y0, x1, y1]: [i32; 4]) {
    s.execute("select.rect", json!({"x": x0, "y": y0, "width": x1 - x0, "height": y1 - y0})).unwrap();
}

/// The measured selection, which lies inside the first rectangle.
const SELECTION: [i32; 4] = [120, 60, 280, 240];

fn pixel(s: &Session, x: i32, y: i32) -> [u8; 4] {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y).map(|v| (v * 255.0).round() as u8)
}

fn image(s: &Session) -> Vec<[u8; 4]> {
    (0..300).flat_map(|y| (0..400).map(move |x| (x, y))).map(|(x, y)| pixel(s, x, y)).collect()
}

fn in_path(x: i32, y: i32) -> bool {
    ((100..300).contains(&x) && (50..250).contains(&y)) || ((320..380).contains(&x) && (20..80).contains(&y))
}

fn steps(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries().to_vec()
}

fn fill(extra: Value) -> Value {
    let mut p = json!({"contents": "contentAware", "antiAlias": false});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    p
}

/// What the shared Content-Aware fill of Edit › Fill (`content_sampling::content_aware`) makes for `selection` on the
/// active layer as it is now: the straight RGBA per pixel that `path.fill` has to paint.
fn made(s: &Session, [x0, y0, x1, y1]: [i32; 4], color_adaptation: bool) -> Vec<[f32; 4]> {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let options = crate::content_sampling::content_aware_options(color_adaptation, 1);
    let source = crate::content_sampling::content_aware(surface, st.doc.selection.as_ref().unwrap(), st.doc.bounds(), &options).unwrap();
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| source.at(x, y)).collect()
}

/// `src` (straight RGBA, 0..1) painted in Normal mode at 100 % over `dst`, as levels 0..255.
fn over(src: [f32; 4], dst: [u8; 4]) -> [f32; 4] {
    let d = dst.map(|v| f32::from(v) / 255.0);
    let alpha = src[3] + d[3] * (1.0 - src[3]);
    let channel = |c: usize| if alpha > 0.0 { (src[c] * src[3] + d[c] * d[3] * (1.0 - src[3])) / alpha } else { 0.0 };
    [channel(0), channel(1), channel(2), alpha].map(|v| v * 255.0)
}

/// Checks the fill of `selection`: inside both it and the path every pixel is the `made` one painted over what was
/// there (within a level of rounding), and everything else is untouched.
fn assert_filled(s: &Session, before: &[[u8; 4]], selection: [i32; 4], made: &[[f32; 4]]) {
    let [x0, y0, x1, y1] = selection;
    let after = image(s);
    let mut changed = 0;
    for y in 0..300 {
        for x in 0..400 {
            let i = (y * 400 + x) as usize;
            if (x0..x1).contains(&x) && (y0..y1).contains(&y) && in_path(x, y) {
                let want = over(made[((y - y0) * (x1 - x0) + (x - x0)) as usize], before[i]);
                // The colour of a pixel that stays transparent does not show.
                let channels = if want[3] < 0.5 { 3..4 } else { 0..4 };
                for c in channels {
                    assert!((f32::from(after[i][c]) - want[c]).abs() <= 1.0, "at {x},{y}: {:?}, not {want:?}", after[i]);
                }
                changed += usize::from(after[i] != before[i]);
            } else {
                assert_eq!(after[i], before[i], "at {x},{y}");
            }
        }
    }
    assert!(changed > 1000, "the fill changed the selected part: {changed} pixels");
}

#[test]
fn the_selected_part_of_the_path_is_filled_from_the_surroundings() {
    let mut s = session();
    select(&mut s, SELECTION);
    let (before, history) = (image(&s), steps(&s));
    let made = made(&s, SELECTION, true);
    let reply = s.execute("path.fill", fill(json!({}))).unwrap();
    assert!(reply.is_null(), "{reply}");
    assert_filled(&s, &before, SELECTION, &made);
    assert_eq!(pixel(&s, 150, 100), [255, 0, 0, 255], "the selected red stays red and opaque, as measured");
    let now = steps(&s);
    assert_eq!(now.len(), history.len() + 1, "one history state");
    assert_eq!(now.last().map(String::as_str), Some("Fill Path"));
}

/// Not measured; as Edit › Fill, limited to the path: the selection is what is made up, the path limits what is
/// painted.
#[test]
fn a_selection_that_reaches_outside_the_path_fills_only_inside_it() {
    let mut s = session();
    let selection = [60, 30, 280, 240];
    select(&mut s, selection);
    let (before, made) = (image(&s), made(&s, selection, false));
    s.execute("path.fill", fill(json!({"colorAdaptation": false}))).unwrap();
    assert_filled(&s, &before, selection, &made);
}

#[test]
fn it_is_refused_without_a_selection() {
    let mut s = session();
    let (before, history) = (image(&s), steps(&s));
    for contents in ["contentAware", "ContentAware"] {
        let error = s.execute("path.fill", json!({"contents": contents})).unwrap_err().to_string();
        assert!(error.contains("Content-Aware fill needs a selection"), "{error}");
    }
    assert_eq!(image(&s), before);
    assert_eq!(steps(&s), history);
}

#[test]
fn it_is_refused_in_indexed_bitmap_and_multichannel_documents_also_with_a_selection() {
    let cases: [(&[&str], &str); 3] = [
        (&["image.mode.indexedColor"], "Indexed Color"),
        (&["image.mode.grayscale", "image.mode.bitmap"], "Bitmap"),
        (&["layer.flattenImage", "image.mode.multichannel"], "Multichannel"),
    ];
    for (convert, model) in cases {
        let mut s = session();
        for command in convert {
            s.execute(command, json!({})).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        select(&mut s, SELECTION);
        let history = steps(&s);
        let error = s.execute("path.fill", fill(json!({}))).unwrap_err().to_string();
        assert!(error.contains("Content-Aware is not available in"), "{model}: {error}");
        assert!(error.contains(model), "{model}: {error}");
        assert_eq!(steps(&s), history, "{model}");
    }
}

#[test]
fn bad_values_and_a_locked_layer_are_refused_before_anything_is_made() {
    for (extra, why) in [(json!({"colorAdaptation": 1}), "`colorAdaptation` must be true or false"), (json!({"name": "no such path"}), "no such path")] {
        let mut s = session();
        select(&mut s, SELECTION);
        let before = image(&s);
        let error = s.execute("path.fill", fill(extra.clone())).unwrap_err().to_string();
        assert!(error.contains(why), "{extra}: {error}");
        assert_eq!(image(&s), before, "{extra}");
    }
    let mut s = session();
    select(&mut s, SELECTION);
    s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    let error = s.start("path.fill", fill(json!({}))).map(|_| ()).unwrap_err().to_string();
    assert!(error.contains("is locked"), "{error}");
}

/// Started as the app starts commands, the fill is a background job, as in Edit › Fill.
#[test]
fn started_in_the_background_it_is_a_job_that_adds_one_fill_path_state() {
    let mut s = session();
    select(&mut s, SELECTION);
    let (before, history, made) = (image(&s), steps(&s), made(&s, SELECTION, true));
    let Started::Job(job) = s.start("path.fill", fill(json!({}))).unwrap() else {
        panic!("Content-Aware in path.fill runs as a background job");
    };
    s.wait_job(job).unwrap();
    assert_filled(&s, &before, SELECTION, &made);
    let now = steps(&s);
    assert_eq!(now.len(), history.len() + 1, "one history state");
    assert_eq!(now.last().map(String::as_str), Some("Fill Path"));
    // A colour is not a job.
    assert!(matches!(s.start("path.fill", json!({"contents": "black"})).unwrap(), Started::Done(_)));
}

/// Unchanged behaviour (passes without the change): a plain colour covers only the part inside both the path and
/// the selection.
#[test]
fn a_colour_fills_the_part_inside_the_path_and_the_selection_as_before() {
    let mut s = session();
    select(&mut s, SELECTION);
    let before = image(&s);
    s.execute("path.fill", json!({"color": "#33cc66", "antiAlias": false})).unwrap();
    let after = image(&s);
    for y in 0..300 {
        for x in 0..400 {
            let i = (y * 400 + x) as usize;
            let selected = (120..280).contains(&x) && (60..240).contains(&y);
            let want = if selected && in_path(x, y) { [51, 204, 102, 255] } else { before[i] };
            assert_eq!(after[i], want, "at {x},{y}");
        }
    }
}
