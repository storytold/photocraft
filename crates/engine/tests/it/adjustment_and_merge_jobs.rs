//! The adjustments of Image › Adjustments, Flatten Image, Merge Visible and Stamp Visible run as background jobs with
//! the inline result.

use photocraft_doc::Document;
use photocraft_engine::Session;
use photocraft_engine::jobs::Started;
use photocraft_raster::Surface;
use serde_json::{Value, json};

/// Everything the commands change: the layers' names, pixels and masks, which one is active, the saved channels and
/// the history.
fn shown(s: &Session) -> impl PartialEq + std::fmt::Debug + use<> {
    let st = s.active().unwrap();
    let doc: &Document = &st.doc;
    let read = |s: &Surface| s.read_region(doc.bounds());
    let layers: Vec<_> = doc
        .walk()
        .into_iter()
        .map(|(_, _, l)| (l.name.clone(), l.surface().map(read), l.mask.as_ref().map(|m| read(&m.surface)), Some(l.id) == st.active_layer))
        .collect();
    let channels: Vec<_> = doc.channels.iter().map(|c| read(&c.surface)).collect();
    (layers, channels, st.history.past_len(), st.history.undo_label().map(str::to_string))
}

/// A gradient layer with a mask over a white Background, and a saved channel.
fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 90, "height": 60, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("fixture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, y) in (0..60).flat_map(|y| (0..90).map(move |x| (x, y))) {
            surface.write_pixel(x, y, &[x as f32 / 89.0, y as f32 / 59.0, 0.3, 0.8]);
        }
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 5, "width": 40, "height": 30})).unwrap();
    s.execute("select.saveSelection", json!({})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s
}

#[test]
fn adjustments_and_merges_run_as_jobs_with_the_inline_result() {
    let levels = "image.adjustments.levels";
    // A method no document has: the reply warns, also when it comes from the job.
    let unknown = json!({"stops": [[0, "#000000"], [1, "#ff0000"]], "method": "no such method"});
    for (cmd, params) in [
        (levels, json!({"gamma": 1.6, "target": "pixels"})),
        (levels, json!({"outWhite": 120, "target": "mask"})),
        (levels, json!({"gamma": 1.6, "target": {"color": 1}})),
        (levels, json!({"outWhite": 120, "target": {"channel": 0}})),
        ("image.adjustments.gradientMap", json!({"source": unknown, "target": "pixels"})),
        ("layer.flattenImage", json!({})),
        ("layer.mergeVisible", json!({})),
        ("layer.stampVisible", json!({})),
    ] {
        let (mut inline, mut s) = (session(), session());
        let before = shown(&s);
        let expected = inline.execute(cmd, params.clone()).unwrap();
        assert!(shown(&inline) != before, "{cmd} {params} changes the document");
        let Started::Job(job) = s.start(cmd, params.clone()).unwrap() else { panic!("{cmd} {params} ran inline") };
        assert!(shown(&s) == before, "{cmd} {params}: unchanged until the job lands");
        let reply = s.wait_job(job).unwrap();
        assert!(shown(&s) == shown(&inline), "{cmd} {params}: the inline result");
        // Layer ids are unique across sessions, so the replies of a new layer differ.
        let comparable = |v: &Value| if v.get("layer").is_some() { Value::Null } else { v.clone() };
        assert_eq!(comparable(&reply), comparable(&expected), "{cmd} {params}");
    }
}
