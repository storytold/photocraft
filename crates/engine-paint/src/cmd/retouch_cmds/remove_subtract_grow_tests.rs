//! How far the hole reaches: no further than the brush (#9987), and never into a Subtract
//! footprint (#12543), so the pixels under it stay as they were.

use super::*;

/// The Remove Tool's test document strokes: three Add drags across the red square at y 250, 280
/// and 310 (x 290..370 each) and the Alt-drag subtracting x 345..375 at y 280, all with the 30 px
/// hard brush. The Subtract footprint is the capsule x 330..390, y 265..295, plus its coverage
/// edge at a hair more.
fn plan_of(s: &Session) -> Plan {
    let p = json!({
        "strokes": [
            {"points": [[290, 250], [330, 250], [370, 250]], "size": 30.0, "hardness": 100.0},
            {"points": [[290, 280], [330, 280], [370, 280]], "size": 30.0, "hardness": 100.0},
            {"points": [[290, 310], [330, 310], [370, 310]], "size": 30.0, "hardness": 100.0},
            {"points": [[345, 280], [375, 280]], "size": 30.0, "hardness": 100.0, "subtract": true},
        ],
    });
    super::plan(s, &p).unwrap()
}

/// A session on the empty 800 x 600 canvas the strokes are drawn on.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    s
}

/// Whether the document pixel (`x`, `y`) is in the mask of the window.
fn in_hole(m: &[bool], win: Rect, x: i32, y: i32) -> bool {
    m[usize::try_from(y - win.y0).unwrap() * (win.width() as usize) + usize::try_from(x - win.x0).unwrap()]
}

#[test]
fn the_hole_never_reaches_into_a_subtracted_footprint() {
    let s = session();
    let plan = plan_of(&s);
    let m = hole(&plan, None).unwrap();
    let win = plan.window;

    // The subtracted area itself stays out of the hole, and the Add area is a hole as before.
    assert!(!in_hole(&m, win, 350, 280), "the middle of the subtracted footprint is not in the hole");
    assert!(in_hole(&m, win, 300, 280), "the Add area between the square's edge and the subtracted footprint is in the hole");

    // The fringe: pixels inside the subtracted footprint next to the surviving Add hole around it.
    // A hole that grew after the cut would take them back in, and the apply would change them.
    for at in [(329, 280), (350, 264), (350, 296)] {
        assert!(!in_hole(&m, win, at.0, at.1), "({},{}) is inside the subtracted footprint next to the Add edge and stays out of the hole", at.0, at.1);
    }
}

/// #9987: a removal changes what the brush covers, its soft rim included, and nothing further out;
/// what lies under the brush is gone.
#[test]
fn a_removal_stays_within_the_brush() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 120})).unwrap();
    // A black disc as wide as the brush: any of it left would show.
    s.execute("paint.pencil", json!({"points": [[60, 60]], "size": 40, "color": "#000000"})).unwrap();
    s.execute("paint.remove", json!({"points": [[60, 60]], "size": 40, "hardness": 100, "newLayer": true})).unwrap();
    let st = s.active().unwrap();
    let fill = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap().surface().unwrap();
    for (y, x) in (0..120).flat_map(|y| (0..120).map(move |x| (y, x))) {
        let from_centre = (f64::from(x) + 0.5 - 60.0).hypot(f64::from(y) + 0.5 - 60.0);
        let c = fill.rgba(x, y);
        if from_centre <= 20.0 {
            assert!(c[3] > 0.99 && c[0] > 0.95, "({x}, {y}) is under the brush and still shows the disc: {c:?}");
        } else if from_centre > 22.5 {
            assert_eq!(c[3], 0.0, "({x}, {y}) is {from_centre:.1} px from the centre of a 40 px brush and changed");
        }
    }
}

/// A Subtract stroke far from every Add stroke cuts nothing, so it neither widens the window nor makes a small removal
/// too large; Subtract strokes alone have nothing to remove.
#[test]
fn a_distant_subtract_stroke_neither_widens_nor_refuses_the_removal() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 6000, "height": 4000})).unwrap();
    let add = json!({"points": [[100, 100]], "size": 12.0});
    let far = json!({"points": [[5900, 3900]], "size": 12.0, "subtract": true});
    let alone = super::plan(&s, &json!({"strokes": [add.clone()]})).unwrap();
    let with_far = super::plan(&s, &json!({"strokes": [add, far.clone()]})).expect("the distant Subtract stroke does not make it too large");
    assert_eq!(with_far.window, alone.window, "nor does it widen the window");
    let err = super::plan(&s, &json!({"strokes": [far]})).err().expect("Subtract strokes alone remove nothing").to_string();
    assert!(err.contains("nothing to remove"), "{err}");
}

#[test]
fn queued_remove_keeps_each_pressure_size_choice_and_accepts_older_entries() {
    let mut s = session();
    s.tools.brush.pressure_size = true;
    let p = json!({
        "strokes": [
            {"points": [[12, 12, 0.25]], "size": 20.0, "pressureSize": false},
            {"points": [[32, 12, 0.25]], "size": 20.0, "pressureSize": true},
            {"points": [[52, 12, 0.25]], "size": 20.0}
        ]
    });
    let (strokes, _, _) = parse_strokes(&s, &p).unwrap();
    assert!(!strokes[0].brush.pressure_size);
    assert!(strokes[1].brush.pressure_size && strokes[2].brush.pressure_size);
    let mut malformed = p;
    malformed["strokes"][0]["pressureSize"] = json!("true");
    assert!(parse_strokes(&s, &malformed).is_err());
}
