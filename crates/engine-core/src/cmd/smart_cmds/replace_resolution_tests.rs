//! #31770: Replace Contents honours the new file's resolution, as placing the file does.

use super::*;

const REPLACE: &str = "layer.smartObjects.replaceContents";
const CENTRE: [f64; 2] = [200.0, 150.0];

fn document(w: u32, h: u32, ppi: f64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "resolution": ppi, "depth": 8})).unwrap();
    s
}

/// A PNG of `w` x `h` px that stores `ppi`.
fn file_at(w: u32, h: u32, ppi: f64) -> Vec<u8> {
    let bytes = photocraft_io::export(&document(w, h, ppi).active().unwrap().doc, "png", &Default::default()).unwrap().bytes;
    let back = photocraft_io::import("f.png", &bytes).unwrap().document;
    assert_eq!((back.size.width, back.size.height, f64::from(back.resolution_dpi)), (w, h, ppi));
    bytes
}

/// A 400 x 300 px document at 72 ppi with a smart object of a 100 x 60 px file at `ppi`, placed in its centre.
fn session(ppi: f64) -> (Session, LayerId) {
    let mut s = document(400, 300, 72.0);
    crate::file_cmds::place_bytes(&mut s, "old.png", file_at(100, 60, ppi), None, &json!({"smartObject": true})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    (s, id)
}

/// The lengths of the contents' top and left edges in the document, the direction of the top edge in degrees and the centre.
fn placed(s: &Session, id: LayerId) -> ([f64; 2], f64, [f64; 2]) {
    let doc = &s.active().unwrap().doc;
    let sm = smart(doc, id).unwrap();
    let [x0, y0, x1, y1] = source_box(doc, sm).unwrap();
    let h = placement(sm);
    let (a, b, c) = (h.apply(x0, y0), h.apply(x1, y0), h.apply(x0, y1));
    let (cx, cy) = h.apply((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    ([(b.0 - a.0).hypot(b.1 - a.1), (c.0 - a.0).hypot(c.1 - a.1)], (b.1 - a.1).atan2(b.0 - a.0).to_degrees(), [cx, cy])
}

fn assert_placed(s: &Session, id: LayerId, size: [f64; 2], angle: f64, centre: [f64; 2], what: &str) {
    let (got_size, got_angle, got_centre) = placed(s, id);
    let close = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6;
    assert!(close(got_size, size) && close(got_centre, centre), "{what}: {got_size:?} around {got_centre:?}, not {size:?} around {centre:?}");
    assert!((got_angle - angle).abs() < 1e-6, "{what}: at {got_angle} degrees, not {angle}");
}

fn replace(s: &mut Session, id: LayerId, bytes: Vec<u8>) {
    replace_contents_bytes(s, id, "new.png", bytes).unwrap();
}

/// Scales and turns the object around its centre, as Free Transform does.
fn transform(s: &mut Session, id: LayerId, k: f64, degrees: f64) {
    s.edit("transform", |doc, _| {
        let sm = smart_mut(doc, id)?;
        let (sin, cos) = degrees.to_radians().sin_cos();
        let turn = Affine { m: [k * cos, k * sin, -k * sin, k * cos, 0.0, 0.0] };
        sm.transform = Affine::translate(CENTRE[0], CENTRE[1]).mul(&turn).mul(&Affine::translate(-CENTRE[0], -CENTRE[1])).mul(&sm.transform);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_300_ppi_file_takes_its_physical_size_around_the_old_centre() {
    let (mut s, id) = session(72.0);
    assert_placed(&s, id, [100.0, 60.0], 0.0, CENTRE, "before");
    replace(&mut s, id, file_at(100, 60, 300.0));
    assert_placed(&s, id, [24.0, 14.4], 0.0, CENTRE, "after");
    let shown = smart(&s.active().unwrap().doc, id).unwrap().cache.as_ref().unwrap().content_bounds();
    assert_eq!((shown.x0, shown.x1), (188, 212), "the rendered pixels");
    assert!((14..=16).contains(&shown.height()), "{shown:?}");
}

#[test]
fn the_scale_and_rotation_of_the_user_stay_on_top() {
    let (mut s, id) = session(72.0);
    transform(&mut s, id, 0.5, 30.0);
    assert_placed(&s, id, [50.0, 30.0], 30.0, CENTRE, "before");
    replace(&mut s, id, file_at(100, 60, 300.0));
    assert_placed(&s, id, [12.0, 7.2], 30.0, CENTRE, "after");
}

#[test]
fn a_72_ppi_file_takes_its_own_size_in_place_of_a_300_ppi_file() {
    for (w, h) in [(100, 60), (50, 80)] {
        let (mut s, id) = session(300.0);
        assert_placed(&s, id, [24.0, 14.4], 0.0, CENTRE, "before");
        replace(&mut s, id, file_at(w, h, 72.0));
        assert_placed(&s, id, [f64::from(w), f64::from(h)], 0.0, CENTRE, "after");
    }
}

/// Every copy keeps its own centre and scale.
#[test]
fn each_instance_is_placed_around_its_own_centre() {
    let (mut s, first) = session(72.0);
    let copy = LayerId(s.execute("layer.duplicate", json!({"layer": first.0})).unwrap()["layer"].as_u64().unwrap());
    transform(&mut s, copy, 2.0, 0.0);
    s.execute("layer.translate", json!({"layer": copy.0, "dx": 30, "dy": -20})).unwrap();
    replace(&mut s, first, file_at(100, 60, 300.0));
    assert_placed(&s, first, [24.0, 14.4], 0.0, CENTRE, "first");
    assert_placed(&s, copy, [48.0, 28.8], 0.0, [CENTRE[0] + 30.0, CENTRE[1] - 20.0], "copy");
}

/// The command takes the resolution into account only without `fit`; the explicit choices are unchanged.
#[test]
fn an_explicit_fit_ignores_the_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.png");
    std::fs::write(&path, file_at(200, 60, 300.0)).unwrap();
    for (fit, size) in [
        (Value::Null, [48.0, 14.4]),
        (json!("contents"), [100.0, 60.0]),
        (json!("cover"), [200.0, 60.0]),
        (json!("contain"), [100.0, 30.0]),
        (json!("none"), [200.0, 60.0]),
    ] {
        let (mut s, id) = session(72.0);
        s.execute(REPLACE, json!({"layer": id.0, "path": path, "fit": fit})).unwrap();
        assert_eq!(placed(&s, id).0.map(|v| (v * 1e6).round() / 1e6), size, "{fit}");
    }
}

/// Not measured, so unchanged: the new contents fill the old frame. Passes without the fix too.
#[test]
fn files_that_place_at_their_pixel_size_still_fill_the_frame() {
    for ppi in [72.0, 36.0] {
        let (mut s, id) = session(72.0);
        replace(&mut s, id, file_at(200, 120, ppi));
        assert_placed(&s, id, [100.0, 60.0], 0.0, CENTRE, &format!("{ppi} ppi"));
    }
}

/// Not measured either; passes without the fix too.
#[test]
fn a_warped_object_still_fills_its_frame() {
    use photocraft_geom::warp::{Warp, WarpStyle};
    let (mut s, id) = session(72.0);
    s.edit("warp", |doc, _| {
        smart_mut(doc, id)?.warp = Some(Warp::preset(WarpStyle::Arc, 40.0, [0.0, 0.0, 100.0, 60.0]));
        Ok(())
    })
    .unwrap();
    replace(&mut s, id, file_at(100, 60, 300.0));
    assert_placed(&s, id, [100.0, 60.0], 0.0, CENTRE, "warped");
}

/// Makes the object of [`session`] a link to `path`, in a document saved in `dir`.
fn linked(dir: &std::path::Path, path: &str) -> (Session, LayerId) {
    let (mut s, id) = session(72.0);
    s.edit("link", |doc, _| {
        smart_mut(doc, id)?.source = SmartSource::Linked { path: path.into() };
        Ok(())
    })
    .unwrap();
    s.active_mut().unwrap().path = Some(dir.join("document.pcraft").to_string_lossy().into_owned());
    (s, id)
}

/// A relative link means the document's folder.
#[test]
fn contents_linked_by_a_relative_path_count_with_their_resolution() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("old.png"), file_at(100, 60, 72.0)).unwrap();
    let (mut s, id) = linked(dir.path(), "old.png");
    replace(&mut s, id, file_at(100, 60, 300.0));
    assert_placed(&s, id, [24.0, 14.4], 0.0, CENTRE, "after");
}

/// A link the session refuses fills the frame, as a missing one does. Passes without the fix too.
#[test]
fn a_link_the_session_may_not_read_fills_the_frame() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old.png");
    std::fs::write(&old, file_at(100, 60, 72.0)).unwrap();
    let old = old.to_string_lossy();
    for (refused, size) in [(false, [24.0, 14.4]), (true, [100.0, 60.0])] {
        let (mut s, id) = linked(dir.path(), &old);
        if refused {
            s.authorize = Some(|_, p| if p.get("path").is_some() { Err(EngineError::Other("outside the read roots".into())) } else { Ok(()) });
        }
        replace(&mut s, id, file_at(100, 60, 300.0));
        assert_placed(&s, id, size, 0.0, CENTRE, if refused { "refused" } else { "allowed" });
    }
}

/// Comparing the resolutions reads the linked file once more than `fit` "contents", which compares nothing, and that read
/// asks the session's gate like the others.
#[test]
fn reading_the_old_resolution_asks_the_gate() {
    thread_local!(static ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old.png");
    std::fs::write(&old, file_at(100, 60, 72.0)).unwrap();
    let old = old.to_string_lossy();
    let asked = |fit: Fit| {
        let (mut s, id) = linked(dir.path(), &old);
        s.authorize = Some(|_, p| {
            if p.get("path").is_some() {
                ASKED.set(ASKED.get() + 1);
            }
            Ok(())
        });
        ASKED.set(0);
        replace_contents_fit(&mut s, id, "new.png", file_at(100, 60, 300.0), fit).unwrap();
        ASKED.get()
    };
    assert!(asked(Fit::Physical) > asked(Fit::Contents));
}
