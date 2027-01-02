//! #28820: six Sketch filters draw a new random pattern on every run, as in the reference application. The checks serve
//! the Texture filters too (`texture_random_pattern_tests`).

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;

use super::*;

const GALLERY: &str = "filter.filterGallery";
const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 64, y1: 48 };

/// A layer with a gray ramp, flat colours and a black and a white part, half of it translucent.
fn session(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": CANVAS.x1, "height": CANVAS.y1, "mode": mode})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let colors = surface.channels() - 1;
        for (x, y) in (0..CANVAS.y1).flat_map(|y| (0..CANVAS.x1).map(move |x| (x, y))) {
            let tone = |c: usize| match y / 16 {
                0 => x as f32 / 63.0,
                1 => [0.8, 0.3, 0.5][(c + x as usize / 16) % 3],
                _ => (x / 32) as f32,
            };
            let mut pixel: Vec<f32> = (0..colors).map(tone).collect();
            pixel.push(if x % 2 == 0 { 1.0 } else { 0.6 });
            surface.write_pixel(x, y, &pixel);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(CANVAS)
}

/// Runs `id` with `params` and undoes it, so that every run starts from the same pixels: the reply and the pixels.
fn drawn(s: &mut Session, id: &str, params: Value) -> (Value, Vec<f32>) {
    let reply = s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let out = pixels(s);
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(pixels(s), out, "{id} {params}: redo brings the pattern back");
    s.execute("edit.undo", json!({})).unwrap();
    (reply, out)
}

fn with(params: &Value, key: &str, value: Value) -> Value {
    let mut params = params.clone();
    params[key] = value;
    params
}

fn stack(filter: GalleryFilter, params: Value) -> Value {
    json!({"effects": [{"filter": filter.key(), "params": params}]})
}

/// Every run without a seed or with seed 0 draws a new pattern, and the seed it reports repeats it: with the filter's own
/// command and in a stack. The layer keeps its transparency.
pub(super) fn check_new_patterns(filter: GalleryFilter, params: &Value) {
    let id = filter.command_id();
    for mode in ["rgb", "gray"] {
        let (mut s, mut again) = (session(mode), session(mode));
        let alpha = |pixels: &[f32], s: &Session| -> Vec<f32> {
            let st = s.active().unwrap();
            let n = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().channels();
            pixels.iter().skip(n - 1).step_by(n).copied().collect()
        };
        let before = alpha(&pixels(&s), &s);
        let zero = with(params, "seed", json!(0));
        let runs = [(id, params.clone()), (id, zero.clone()), (GALLERY, stack(filter, params.clone())), (GALLERY, stack(filter, zero))];
        let mut patterns: Vec<Vec<f32>> = Vec::new();
        for (command, params) in runs {
            for (command, params) in [(command, params), ("filter.lastFilter", json!({}))] {
                let (reply, pattern) = drawn(&mut s, command, params.clone());
                assert!(!patterns.contains(&pattern), "{mode} {id}: {command} {params} draws a new pattern");
                assert_eq!(alpha(&pattern, &s), before, "{mode} {id}: transparency");
                let seed = reply["filter"]["effects"][0]["seed"].clone();
                assert!(seed.as_u64().is_some_and(|seed| seed != 0), "{mode} {id}: {reply}");
                patterns.push(pattern);
                let used = with(params_of(&s, id), "seed", seed);
                assert_eq!(&drawn(&mut again, id, used.clone()).1, patterns.last().unwrap(), "{mode} {id} {used}");
                assert_eq!(&drawn(&mut again, GALLERY, stack(filter, used.clone())).1, patterns.last().unwrap(), "{mode} {id} {used} in a stack");
            }
        }
    }
}

/// The settings of the last run in the journal, without its seed.
fn params_of<'a>(s: &'a Session, id: &str) -> &'a Value {
    let (command, params) = s.journal.iter().rfind(|(command, _)| command == id || command == GALLERY).unwrap();
    if command == GALLERY { &params["effects"][0]["params"] } else { params }
}

/// Runs without a seed give the same pixels each time.
pub(super) fn check_repeatable(filter: GalleryFilter, params: &Value) {
    let mut s = session("rgb");
    let first = drawn(&mut s, filter.command_id(), params.clone()).1;
    assert_eq!(drawn(&mut s, filter.command_id(), params.clone()).1, first, "{} {params}", filter.key());
    assert_eq!(drawn(&mut s, GALLERY, stack(filter, params.clone())).1, first, "{} {params} in a stack", filter.key());
}

const RANDOM: [GalleryFilter; 6] = [
    GalleryFilter::ChalkCharcoal,
    GalleryFilter::GraphicPen,
    GalleryFilter::NotePaper,
    GalleryFilter::Reticulation,
    GalleryFilter::TornEdges,
    GalleryFilter::WaterPaper,
];

#[test]
fn six_sketch_filters_draw_a_new_pattern_on_every_run() {
    for filter in RANDOM {
        check_new_patterns(filter, &json!({}));
    }
}

#[test]
fn the_other_sketch_filters_stay_repeatable() {
    let others: Vec<GalleryFilter> = GalleryFilter::ALL.iter().copied().filter(|f| f.category() == "Sketch" && !RANDOM.contains(f)).collect();
    assert_eq!(others.len(), 8);
    for filter in others {
        check_repeatable(filter, &json!({}));
    }
}

/// A script that names a pattern gets that one or an error, never a random one.
#[test]
fn a_seed_that_is_none_is_refused() {
    let mut s = session("rgb");
    let id = GalleryFilter::NotePaper.command_id();
    for seed in [json!("7"), json!(true), json!(-1), json!(0.5), json!(4_294_967_296_u64)] {
        let params = json!({"seed": seed});
        for (command, params) in [(id, params.clone()), (GALLERY, stack(GalleryFilter::NotePaper, params))] {
            let error = s.execute(command, params.clone()).expect_err(&format!("{command} {params}")).to_string();
            assert!(error.contains("seed"), "{command} {params}: {error}");
        }
    }
    let largest = json!({"seed": u32::MAX});
    assert_eq!(drawn(&mut s, id, largest.clone()).1, drawn(&mut s, id, largest).1);
}

/// Every effect of a stack has a seed of its own.
#[test]
fn a_smart_filter_keeps_the_patterns_it_was_drawn_with() {
    let mut s = session("rgb");
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let effects = json!([{"filter": "notePaper"}, {"filter": "chrome", "params": {}}, {"filter": "notePaper", "params": {"graininess": 20}}]);
    s.execute(GALLERY, json!({"effects": effects})).unwrap();
    let pattern = pixels(&s);
    let stored = |s: &Session| {
        let st = s.active().unwrap();
        let LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
        smart.smart_filters[0].params["effects"].clone()
    };
    let kept = stored(&s);
    let (first, second) = (kept[0]["seed"].as_u64().unwrap(), kept[2]["params"]["seed"].as_u64().unwrap());
    assert!(first != 0 && second != 0 && first != second, "{kept}");
    assert!(kept[1]["params"].get("seed").is_none(), "{kept}");
    // Hidden and shown again: both render the object anew.
    for visible in [false, true] {
        s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": visible})).unwrap();
    }
    assert_eq!(pixels(&s), pattern);
}

/// Smart filters from before have no seed. They render the pattern of seed 0, the only one there was.
#[test]
fn an_older_smart_filter_without_a_seed_keeps_its_pattern() {
    let mut s = session("rgb");
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(GALLERY, stack(GalleryFilter::GraphicPen, json!({}))).unwrap();
    let mut render = |params: Value| {
        let params = stack(GalleryFilter::GraphicPen, params);
        s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": params, "replace": true})).unwrap();
        pixels(&s)
    };
    let older = render(json!({}));
    assert_ne!(render(json!({"seed": 5})), older);
    assert_eq!(render(json!({"seed": 0})), older);
    assert_eq!(render(json!({})), older);
}
