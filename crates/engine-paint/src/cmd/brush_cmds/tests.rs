use super::*;
use crate::brush_cmds::LiveStrokeExt;

fn session(w: u32, h: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "background": "transparent"})).unwrap();
    s
}

fn surface(s: &Session) -> Surface {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

fn rgba(s: &Session, x: i32, y: i32) -> [f32; 4] {
    surface(s).rgba(x, y)
}

fn same_pixels(a: &Surface, b: &Surface, r: Rect) -> bool {
    (r.y0..r.y1).all(|y| (r.x0..r.x1).all(|x| a.pixel(x, y) == b.pixel(x, y)))
}

#[test]
fn stroke_backwards_compatible() {
    let mut s = session(80, 40);
    let r = s.execute("paint.stroke", json!({"points": [[4, 20], [60, 20]], "size": 6, "color": "#0000ff"})).unwrap();
    assert_eq!(r["damage"].as_array().unwrap().len(), 4);
    assert_eq!(rgba(&s, 30, 20), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(rgba(&s, 30, 30)[3], 0.0);
    // [x, y, pressure] with Pressure for Size on: light pressure → a thinner line. The default
    // brush has it off since #11809, so this stroke asks for it.
    s.execute("paint.stroke", json!({"points": [[4, 5, 0.2], [60, 5, 0.2]], "size": 10, "brush": {"pressureSize": true}})).unwrap();
    assert!(rgba(&s, 30, 5)[3] > 0.9 && rgba(&s, 30, 8)[3] < 0.01);
}

#[test]
fn a_stroke_from_far_off_the_canvas_paints_only_what_reaches_it() {
    // Dabs that cannot reach the canvas are not rasterized (their coverage is never read).
    let mut s = session(80, 80);
    let r = s
        .execute(
            "paint.stroke",
            json!({"points": [[-100_000, 20], [70, 20], [70, 60]], "size": 6, "color": "#0000ff", "brush": {"hardness": 0.5, "smoothing": {"amount": 0.0}}}),
        )
        .unwrap();
    assert!(rgba(&s, 40, 20)[3] > 0.9, "the part on the canvas is painted: {:?} {r}", rgba(&s, 40, 20));
    assert!(rgba(&s, 70, 50)[3] > 0.9);
    assert_eq!(rgba(&s, 40, 40)[3], 0.0);
    let d: Vec<i64> = r["damage"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
    assert!(d[0] > -100, "the damage does not span the off-canvas path: {r}");
}

#[test]
fn fill_fills_the_enclosed_region_not_the_outline() {
    // #3659: a closed gesture with `fill` paints the interior, not a ring.
    let mut s = session(60, 60);
    s.execute(
        "paint.stroke",
        json!({"points": [[10, 10], [50, 10], [50, 50], [10, 50]], "fill": true, "size": 4, "color": "#ff0000", "brush": {"hardness": 1.0}}),
    )
    .unwrap();
    assert!(rgba(&s, 30, 30)[0] > 0.9 && rgba(&s, 30, 30)[3] > 0.9, "interior filled: {:?}", rgba(&s, 30, 30));
    assert_eq!(rgba(&s, 5, 30)[3], 0.0, "outside untouched");
    assert_eq!(rgba(&s, 30, 5)[3], 0.0, "outside untouched");
    // A soft brush feathers the edge outside the polygon; a hard one keeps a crisp edge.
    let mut soft = session(60, 60);
    soft.execute(
        "paint.stroke",
        json!({"points": [[10, 10], [50, 10], [50, 50], [10, 50]], "fill": true, "size": 40, "color": "#ff0000", "brush": {"hardness": 0.0}}),
    )
    .unwrap();
    assert!(rgba(&soft, 8, 30)[3] > 0.0, "a soft edge paints outside the polygon: {:?}", rgba(&soft, 8, 30));
    // Graceful failures: fewer than three points, and the Eraser.
    assert!(s.execute("paint.stroke", json!({"points": [[10, 10], [50, 10]], "fill": true})).is_err());
    assert!(s.execute("paint.stroke", json!({"points": [[10, 10], [50, 10], [50, 50]], "fill": true, "erase": true})).is_err());
    // One history step, like a normal stroke.
    let before = s.active().unwrap().history.past_len();
    s.execute("paint.stroke", json!({"points": [[12, 12], [48, 12], [48, 48], [12, 48]], "fill": true, "color": "#0000ff"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), before + 1, "fill is one history step");
}

#[test]
fn a_soft_brush_region_fill_keeps_the_final_gaussian_coverage_level() {
    let mut s = session(64, 64);
    s.execute(
        "paint.stroke",
        json!({"points": [[16, 16], [48, 16], [48, 48], [16, 48]], "fill": true, "size": 4, "color": "#ff0000", "brush": {"hardness": 0.0}}),
    )
    .unwrap();
    // Sigma 2 puts the last Gaussian sample above half a coverage level, where it rounds to one.
    assert_eq!(rgba(&s, 10, 32)[3], 1.0 / 255.0);
    assert_eq!(rgba(&s, 9, 32)[3], 0.0);
}

#[test]
fn fill_is_rejected_with_clear_mode() {
    // #3659 review: `"mode":"clear"` maps onto the eraser, so a clear fill would erase the region
    // the outline encloses. Reject it; a selection + delete does that deliberately.
    let mut s = session(60, 60);
    let poly = json!([[10, 10], [50, 10], [50, 50], [10, 50]]);
    assert!(s.execute("paint.stroke", json!({"points": poly.clone(), "fill": true, "mode": "clear"})).is_err());
    // `clear` without `fill` still erases along the outline (main's behaviour), unchanged.
    s.execute("paint.stroke", json!({"points": poly, "fill": true, "size": 4, "color": "#ff0000"})).unwrap();
    assert!(rgba(&s, 30, 30)[3] > 0.9, "the region is filled first");
    s.execute("paint.stroke", json!({"points": [[30, 2], [30, 58]], "size": 10, "mode": "clear"})).unwrap();
    assert!(rgba(&s, 30, 30)[3] < 0.01, "a clear stroke erased what it crossed");
    assert!(rgba(&s, 12, 30)[3] > 0.9, "pixels the clear stroke missed remain");
}

#[test]
fn fill_soft_edge_has_no_step() {
    // #3779: the feather (σ = 20 here) reaches 3σ = 60 px past the square; the fill's working
    // bounds must reach as far, or the soft edge ends in a hard step where they clip it.
    let mut s = session(200, 200);
    s.execute(
        "paint.stroke",
        json!({"points": [[80, 80], [120, 80], [120, 120], [80, 120]], "fill": true, "size": 40, "color": "#ff0000", "brush": {"hardness": 0.0}}),
    )
    .unwrap();
    assert!(rgba(&s, 57, 100)[3] > 0.0, "the fade continues past 1σ: {:?}", rgba(&s, 57, 100));
    for x in 0..199 {
        let (a, b) = (rgba(&s, x, 100)[3], rgba(&s, x + 1, 100)[3]);
        assert!((a - b).abs() < 0.03, "step between x={x} ({a}) and x={} ({b})", x + 1);
    }
}

#[test]
fn fill_paints_a_cmyk_pick_with_the_picked_inks() {
    // #3779: like a plain stroke (#4344), a fill paints a colour picked as CMYK as its inks.
    let cyan = [1.0f32, 0.0, 0.0, 0.0];
    let mut s = session(16, 16);
    s.execute("image.mode.cmyk", json!({})).unwrap();
    let rgb = photocraft_color::convert::cmyk_to_rgb(cyan).map(|c| c.clamp(0.0, 1.0));
    s.execute("tools.setColors", json!({"foreground": rgb, "foregroundCmyk": cyan})).unwrap();
    s.execute("paint.stroke", json!({"points": [[2, 2], [14, 2], [14, 14], [2, 14]], "fill": true, "hardness": 1.0})).unwrap();
    let st = s.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let got: Vec<f32> = surf.read_region(Rect::new(8, 8, 9, 9)).into_iter().take(4).collect();
    assert!(got.iter().zip(cyan).all(|(a, b)| (a - b).abs() < 0.02), "{got:?}");
}

#[test]
fn fill_works_on_cmyk_and_16_and_32_bit() {
    for (mode, depth) in [("cmyk", 8), ("rgb", 16), ("grayscale", 32)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 60, "height": 30, "mode": mode, "depth": depth})).unwrap();
        s.execute("paint.stroke", json!({"points": [[10, 5], [50, 5], [50, 25], [10, 25]], "fill": true, "color": "#000000", "hardness": 1.0})).unwrap();
        assert!(rgba(&s, 30, 15)[0] < 0.2, "{mode}/{depth}: {:?}", rgba(&s, 30, 15));
        assert!(rgba(&s, 5, 15)[0] > 0.8, "{mode}/{depth} outside: {:?}", rgba(&s, 5, 15));
    }
}

#[test]
fn stroke_accepts_full_points_brush_and_preset() {
    let mut s = session(200, 100);
    // 7-tuples plus a brush object with tilt-driven angle on a flat tip.
    let brush = json!({"size": 30, "roundness": 0.2, "pressureSize": false, "spacing": 0.1,
        "shapeDynamics": {"enabled": true, "angle": {"control": "penTilt"}}});
    s.execute("paint.stroke", json!({"points": [[50, 50, 1, 0, -45, 0, 0], [52, 50, 1, 0, -45, 0, 16]], "brush": brush})).unwrap();
    // Tilt up gives a 180° horizontal long axis, across the pen's lean (#17627).
    assert!(rgba(&s, 40, 50)[3] > 0.9 && rgba(&s, 60, 50)[3] > 0.9);
    assert!(rgba(&s, 50, 40)[3] < 0.01 && rgba(&s, 50, 60)[3] < 0.01);
    // Object points.
    s.execute("paint.stroke", json!({"points": [{"x": 150, "y": 20}, {"x": 180, "y": 20, "pressure": 1.0}], "size": 4, "brush": {"pressureSize": false}}))
        .unwrap();
    assert!(rgba(&s, 165, 20)[3] > 0.9);
    // Presets by name.
    s.execute("paint.stroke", json!({"points": [[20, 80], [120, 80]], "preset": "Hard Round"})).unwrap();
    assert!(rgba(&s, 70, 80)[3] > 0.99);
    assert!(s.execute("paint.stroke", json!({"points": [[1, 1]], "preset": "Nope"})).is_err());
    assert!(s.execute("paint.stroke", json!({"points": [[1, 1]], "brush": {"size": "big"}})).is_err());
}

#[test]
fn paint_commands_bound_hostile_time_and_reject_oversized_brushes() {
    let mut s = session(32, 32);
    let timed = s.execute(
        "paint.stroke",
        json!({
            "points": [[16, 16, 1, 0, 0, 0, 0], [16, 16, 1, 0, 0, 0, 1.7976931348623157e308]],
            "brush": {"buildUp": true, "buildUpRate": 1000, "size": 4, "pressureSize": false}
        }),
    );
    assert!(timed.is_ok(), "the bounded airbrush catch-up should still commit: {timed:?}");

    for command in ["paint.stroke", "paint.pencil"] {
        let result = s.execute(command, json!({"points": [[8, 8]], "size": 1e30}));
        assert!(result.is_err(), "{command} must reject an oversized brush before rasterizing");
    }
    let result = s.execute("paint.stroke", json!({"points": [[8, 8]], "brush": {"dualBrush": {"enabled": true, "size": 1e30}}}));
    assert!(result.is_err(), "enabled dual brush dimensions are bounded too");

    s.execute("tools.setBrush", json!({"size": 5000})).expect("the shared brush limit is accepted");
    assert!(s.execute("tools.setBrush", json!({"size": 5001})).is_err(), "tools.setBrush must reject sizes above the shared limit");
    assert_eq!(s.tools.brush.size, 5000.0, "a rejected brush update must not change the session brush");
}

#[test]
fn brush_size_and_spacing_below_or_above_their_range_are_refused_everywhere() {
    let mut s = session(40, 40);
    let before = s.tools.brush.clone();
    // tools.setBrush, top level and nested: size below 0.5 px, spacing outside 1..1000 %.
    for patch in [
        json!({"size": -5}),
        json!({"size": 0}),
        json!({"size": 0.4}),
        json!({"spacing": 99999}),
        json!({"spacing": 0}),
        json!({"spacing": -1}),
        json!({"brush": {"size": -5}}),
        json!({"brush": {"spacing": 99999}}),
        json!({"brush": {"dualBrush": {"enabled": true, "size": 0}}}),
        json!({"brush": {"dualBrush": {"enabled": true, "spacing": 99999}}}),
    ] {
        let err = s.execute("tools.setBrush", patch.clone()).expect_err(&format!("{patch} must be refused"));
        assert!(err.to_string().contains("between"), "{patch}: {err}");
    }
    assert_eq!(s.tools.brush.size, before.size, "a refused update leaves the session brush alone");
    assert_eq!(s.tools.brush.spacing, before.spacing);
    // The ends of the ranges stay valid.
    s.execute("tools.setBrush", json!({"size": 0.5, "spacing": 0.01})).unwrap();
    s.execute("tools.setBrush", json!({"size": 5000, "spacing": 10})).unwrap();

    // Every preset write refuses them too, and nothing is stored.
    let count = s.execute("brush.presets.list", json!({})).unwrap().to_string();
    for brush in [json!({"size": -5, "spacing": 99999}), json!({"size": 0}), json!({"spacing": 99999})] {
        assert!(s.execute("brush.presets.save", json!({"name": "Neg", "brush": brush})).is_err(), "{brush}");
    }
    assert_eq!(s.execute("brush.presets.list", json!({})).unwrap().to_string(), count, "no bad preset was stored");
    s.execute("brush.presets.save", json!({"name": "Fine", "brush": {"size": 12, "spacing": 0.5}})).unwrap();
    assert!(s.execute("brush.presets.update", json!({"name": "Fine", "brush": {"size": -5}})).is_err());
    assert!(s.execute("paint.stroke", json!({"points": [[8, 8]], "brush": {"size": -5}})).is_err(), "strokes refuse them as well");
}

#[test]
fn replay_is_deterministic() {
    let params = json!({"points": [[10, 50], [60, 30, 0.7], [120, 60, 0.9], [180, 40]], "preset": "Spatter", "color": "#ff8800"});
    let run = || {
        let mut s = session(200, 100);
        s.execute("paint.stroke", params.clone()).unwrap();
        s.execute("tools.setBrush", json!({"preset": "Confetti"})).unwrap();
        s.execute("paint.stroke", json!({"points": [[10, 80], [190, 80]]})).unwrap();
        s
    };
    let (a, b) = (run(), run());
    let r = Rect::new(0, 0, 200, 100);
    assert!(same_pixels(&surface(&a), &surface(&b), r));
    // Replaying the journal into a fresh session reproduces the pixels.
    let mut c = session(200, 100);
    for (id, p) in a.journal.iter().skip(1) {
        c.execute(id, p.clone()).unwrap();
    }
    assert!(same_pixels(&surface(&a), &surface(&c), r));
    // A different explicit seed changes the scatter.
    let mut d = session(200, 100);
    let mut p2 = params.clone();
    p2["seed"] = json!(12345);
    d.execute("paint.stroke", p2).unwrap();
    let mut e = session(200, 100);
    e.execute("paint.stroke", params).unwrap();
    assert!(!same_pixels(&surface(&d), &surface(&e), r));
}

#[test]
fn pencil_is_aliased_and_auto_erases() {
    let mut s = session(60, 30);
    s.execute("paint.pencil", json!({"points": [[5, 10.3], [50, 10.3]], "size": 5, "color": "#000000"})).unwrap();
    let surf = surface(&s);
    for y in 0..30 {
        for x in 0..60 {
            let a = surf.rgba(x, y)[3];
            assert!(a == 0.0 || a == 1.0);
        }
    }
    s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    // Starting on a foreground pixel: paints background.
    s.execute("paint.pencil", json!({"points": [[20, 10], [20, 25]], "size": 3, "autoErase": true})).unwrap();
    assert_eq!(rgba(&s, 20, 22), [1.0, 1.0, 1.0, 1.0]);
    // Starting elsewhere: paints foreground.
    s.execute("paint.pencil", json!({"points": [[40, 25], [40, 28]], "size": 3, "autoErase": true})).unwrap();
    assert_eq!(rgba(&s, 40, 26), [0.0, 0.0, 0.0, 1.0]);
}

/// #17769: the Pencil's Flow Jitter block is locked in Brush Settings, so a saved Flow Jitter
/// must not change a Pencil stroke; the saved brush keeps it for the Brush.
#[test]
fn pencil_ignores_a_saved_flow_jitter() {
    let stroke = json!({"points": [[5, 10.3], [50, 10.3]], "size": 5, "color": "#000000", "seed": 7});
    let jitter = json!({"transfer": {"enabled": true, "flow": {"jitter": 1.0, "control": "fade", "fadeSteps": 5, "minimum": 0.0}}});
    let r = Rect::new(0, 0, 60, 30);
    let mut plain = session(60, 30);
    plain.execute("paint.pencil", stroke.clone()).unwrap();
    let mut jittered = session(60, 30);
    jittered.execute("tools.setBrush", jitter.clone()).unwrap();
    jittered.execute("paint.pencil", stroke.clone()).unwrap();
    assert!(same_pixels(&surface(&plain), &surface(&jittered), r), "a saved Flow Jitter changed a Pencil stroke");
    let saved = jittered.execute("brush.get", json!({})).unwrap();
    assert_eq!(saved["transfer"]["flow"]["jitter"], json!(1.0), "the saved brush must keep its Flow Jitter");
    // The Brush still uses it.
    let mut brush_plain = session(60, 30);
    brush_plain.execute("paint.stroke", stroke.clone()).unwrap();
    let mut brush_jittered = session(60, 30);
    brush_jittered.execute("tools.setBrush", jitter).unwrap();
    brush_jittered.execute("paint.stroke", stroke).unwrap();
    assert!(!same_pixels(&surface(&brush_plain), &surface(&brush_jittered), r), "the Brush must still honour Flow Jitter");
}

/// #13060: in a CMYK document a foreground picked as CMYK inks (a rich black, which its sRGB
/// stand-in does not convert back to) is painted as those inks, and Pencil Auto Erase recognises
/// them: a stroke that starts on it paints the background colour, live and committed.
#[test]
fn pencil_auto_erase_probes_a_cmyk_pick_with_the_picked_inks() {
    let rich_black = [0.6f32, 0.4, 0.4, 1.0];
    let rgb = photocraft_color::convert::cmyk_to_rgb(rich_black).map(|c| c.clamp(0.0, 1.0));
    let mut s = session(40, 20);
    s.execute("image.mode.cmyk", json!({})).unwrap();
    s.execute("tools.setColors", json!({"foreground": rgb, "foregroundCmyk": rich_black, "background": "#ffffff"})).unwrap();
    s.execute("paint.pencil", json!({"points": [[5, 10], [35, 10]], "size": 5})).unwrap();
    let pixel = |s: &Session, x: i32, y: i32| -> Vec<f32> { surface(s).read_region(Rect::new(x, y, x + 1, y + 1)).into_iter().take(4).collect() };
    let painted = pixel(&s, 20, 10);
    assert!(painted.iter().zip(rich_black).all(|(a, b)| (a - b).abs() < 0.01), "the stroke paints the picked inks: {painted:?}");
    let white = [1.0f32, 1.0, 1.0, 1.0];

    // Live: the stroke that starts on the rich black paints the background.
    let p = json!({"points": [[12, 10]], "autoErase": true, "smoothing": 0.0});
    let mut live = LiveStroke::begin_with(&s, "paint.pencil", &p).unwrap();
    live.push(&[StrokePoint::new(12.0, 18.0, 1.0)]).unwrap();
    let shown = live.doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().rgba(12, 17);
    assert!(shown.iter().zip(white).all(|(a, b)| (a - b).abs() < 1e-3), "live: {shown:?}");

    // Committed: the same.
    s.execute("paint.pencil", json!({"points": [[20, 10], [20, 18]], "size": 3, "autoErase": true})).unwrap();
    let erased = rgba(&s, 20, 17);
    assert!(erased.iter().zip(white).all(|(a, b)| (a - b).abs() < 1e-3), "committed: {erased:?}");
}

#[test]
fn mixer_brush_reservoir_and_cleaning() {
    // The load lasts for a length of stroke (390 px at the lowest Load), so the stroke is longer.
    let mut s = session(800, 30);
    s.execute("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    s.execute(
        "paint.mixerBrush",
        json!({"points": [[5, 15], [795, 15]], "size": 8, "wet": 0, "load": 0, "mix": 0, "brush": {"pressureSize": false, "spacing": 0.25}}),
    )
    .unwrap();
    assert!(rgba(&s, 10, 15)[3] > 0.95 && rgba(&s, 790, 15)[3] < 0.5, "low load dries out");
    assert!(s.tools.mixer.pickup.is_none(), "cleaned after stroke");
    // Wet, not cleaned: the pickup persists into the session.
    s.execute("paint.mixerBrush", json!({"points": [[5, 5], [100, 5]], "size": 8, "wet": 100, "mix": 80, "cleanAfterStroke": false})).unwrap();
    assert!(s.tools.mixer.pickup.is_some());
    // Sample All Layers path runs.
    s.execute("paint.mixerBrush", json!({"points": [[5, 25], [50, 25]], "size": 6, "sampleAllLayers": true})).unwrap();
}

#[test]
fn color_replacement_modes() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "#33993f"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    let before = rgba(&s, 30, 20);
    s.execute("paint.colorReplacement", json!({"points": [[10, 20], [50, 20]], "size": 20, "mode": "color", "tolerance": 20})).unwrap();
    let c = rgba(&s, 30, 20);
    let lum = |c: [f32; 4]| photocraft_color::blend::lum([c[0], c[1], c[2]]);
    assert!(c[0] > c[1], "{c:?}");
    assert!((lum(c) - lum(before)).abs() < 0.02);
    s.execute("paint.colorReplacement", json!({"points": [[10, 5], [50, 5]], "size": 6, "mode": "luminosity", "sampling": "once", "limits": "discontiguous"}))
        .unwrap();
    assert!((lum(rgba(&s, 30, 5)) - 0.3).abs() < 0.02);
    assert!(s.execute("paint.colorReplacement", json!({"points": [[1, 1]], "mode": "bogus"})).is_err());
}

/// The live Color Replacement stroke shows what `paint.colorReplacement` commits, at 8 and 16
/// bits: red-left/blue-right halves, a stroke from red into blue in each sampling mode. The live
/// working copy is stored at the layer's depth between dabs, so 8 bits may round a level apart.
#[test]
fn live_color_replacement_matches_the_commit() {
    for depth in [8, 16] {
        for sampling in ["continuous", "once", "backgroundSwatch"] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 80, "height": 40, "background": "#ff0000", "depth": depth})).unwrap();
            s.execute("select.rect", json!({"x": 40, "y": 0, "width": 40, "height": 40})).unwrap();
            s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
            s.execute("select.deselect", json!({})).unwrap();
            s.execute("tools.setColors", json!({"foreground": "#00ff00", "background": "#0000ff"})).unwrap();
            let all = [[10.0, 20.0], [30.0, 20.0], [50.0, 20.0], [70.0, 22.0]];
            let pts = |v: &[[f64; 2]]| v.iter().map(|q| StrokePoint::new(q[0], q[1], 1.0)).collect::<Vec<_>>();
            let opts = |p: &[[f64; 2]]| json!({"points": p, "size": 12, "hardness": 50, "sampling": sampling, "tolerance": 30, "target": "pixels"});
            let mut live = live_color_replacement(&s, &opts(&all[..1])).unwrap();
            live.push(&pts(&all[1..3])).unwrap();
            live.push(&pts(&all[3..])).unwrap();
            let shown = live.doc.clone();
            s.execute("paint.colorReplacement", opts(&all)).unwrap();
            let id = s.active().unwrap().active_layer.unwrap();
            let (a, b) = (shown.layer(id).unwrap().surface().unwrap(), s.active().unwrap().doc.layer(id).unwrap().surface().unwrap());
            let mut worst = 0.0f32;
            // Everywhere, the stroke's finishing dab included (the live stroke previews it).
            for y in 0..40 {
                for x in 0..80 {
                    let (got, want) = (a.rgba(x, y), b.rgba(x, y));
                    worst = (0..4).map(|c| (got[c] - want[c]).abs()).fold(worst, f32::max);
                }
            }
            assert!(b.rgba(10, 20)[1] > 0.5 || sampling == "backgroundSwatch", "{depth}-bit {sampling}: recoloured");
            assert!(worst <= 2.0 / 255.0 + 1e-6, "{depth}-bit {sampling}: live and commit differ by {worst}");
        }
    }
}

/// A stroke that ends where spacing puts a dab leaves that dab out, in the preview as in the commit
/// (#12524): a pixel only that dab reaches keeps its colour.
#[test]
fn the_live_color_replacement_ends_where_the_commit_does() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 40, "background": "#ff0000"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#00ff00"})).unwrap();
    let opts = |p: Value| json!({"points": p, "size": 20, "hardness": 100, "spacing": 0.5, "target": "pixels"});
    let mut live = live_color_replacement(&s, &opts(json!([[20, 20]]))).unwrap();
    live.push(&[StrokePoint::new(60.0, 20.0, 1.0)]).unwrap();
    let shown = live.doc.clone();
    s.execute("paint.colorReplacement", opts(json!([[20, 20], [60, 20]]))).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    for (what, doc) in [("preview", &shown), ("commit", &s.active().unwrap().doc)] {
        let surf = doc.layer(id).unwrap().surface().unwrap();
        assert!(surf.rgba(55, 20)[1] > 0.4, "{what}: the last dab inside the stroke");
        assert_eq!(surf.rgba(65, 20), [1.0, 0.0, 0.0, 1.0], "{what}: no dab on the end");
    }
}

/// #33306: with Contiguous and Find Edges a dab whose centre is outside the selection replaces
/// nothing, in the preview as in the commit; Discontiguous still does. From a selected centre the
/// connected area reaches a second selected strip across the unselected gap.
#[test]
fn a_connected_color_replacement_starts_only_inside_the_selection() {
    let left = json!({"x": 0, "y": 20, "width": 85, "height": 90});
    let strips = [json!({"x": 60, "y": 20, "width": 28, "height": 90}), json!({"x": 92, "y": 20, "width": 48, "height": 90})];
    let (one, two) = (std::slice::from_ref(&left), &strips[..]);
    // (Limits, selected rectangles, the stroke, a selected pixel under the tip, whether it is replaced)
    let table = [
        ("contiguous", one, json!([[95.5, 60.5]]), (80, 60), false),
        ("findEdges", one, json!([[95.5, 60.5]]), (80, 60), false),
        ("contiguous", one, json!([[95.5, 75.5], [95.5, 100.5]]), (80, 90), false),
        ("discontiguous", one, json!([[95.5, 60.5]]), (80, 60), true),
        ("contiguous", one, json!([[80.5, 60.5]]), (84, 60), true),
        ("contiguous", two, json!([[102.5, 60.5]]), (86, 60), true),
    ];
    for (limits, selected, points, (x, y), replaced) in table {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 160, "height": 120, "background": "#dc1e1e"})).unwrap();
        s.execute("tools.setColors", json!({"foreground": "#0000ff"})).unwrap();
        for (i, r) in selected.iter().enumerate() {
            let mut r = r.clone();
            r["mode"] = json!(if i == 0 { "replace" } else { "add" });
            s.execute("select.rect", r).unwrap();
        }
        let before = rgba(&s, x, y);
        let p = json!({"points": points, "size": 40, "hardness": 100, "limits": limits, "target": "pixels"});
        let shown = live_color_replacement(&s, &p).unwrap().doc.clone();
        s.execute("paint.colorReplacement", p).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        for (what, doc) in [("preview", &shown), ("commit", &s.active().unwrap().doc)] {
            let got = doc.layer(id).unwrap().surface().unwrap().rgba(x, y);
            assert_eq!(got != before, replaced, "{what}, {limits} at {points}: {got:?}");
        }
    }
}

/// The Anti-alias-off preview modulates its first dabs like the commit: `with_footprint_mods`
/// decides how a footprint is rasterised, per dab, so the points the live stroke starts with must
/// not be rendered before it is set. With Wet Edges on a soft tip the commit leaves half strength
/// inside the tip; the dabs rendered from the starting points keep the dab's strength flat there,
/// and with a wide spacing no later dab covers them again (#13160).
#[test]
fn the_live_anti_alias_off_preview_modulates_its_first_dab_like_the_commit() {
    let all = [[10.0, 20.0], [30.0, 20.0], [50.0, 20.0], [70.0, 22.0]];
    let pts = |v: &[[f64; 2]]| v.iter().map(|q| StrokePoint::new(q[0], q[1], 1.0)).collect::<Vec<_>>();
    let opts = |v: &[[f64; 2]], wet: bool| json!({"points": v, "size": 24, "hardness": 0.0, "tolerance": 60, "mode": "color", "antiAlias": false, "spacing": 1.0, "target": "pixels", "brush": {"wetEdges": wet}});
    let fresh = |depth: u32| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 80, "height": 40, "background": "#ff0000", "depth": depth})).unwrap();
        s.execute("tools.setColors", json!({"foreground": "#00ff00"})).unwrap();
        s
    };
    let shown = |s: &Session| {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone()
    };
    for depth in [8u32, 16u32] {
        // The setup: this brush and this stroke carry a Wet Edges modulation at all - the same
        // stroke with Wet Edges off leaves different pixels.
        let (mut on, mut off) = (fresh(depth), fresh(depth));
        on.execute("paint.colorReplacement", opts(&all, true)).unwrap();
        off.execute("paint.colorReplacement", opts(&all, false)).unwrap();
        let (a, b) = (shown(&on), shown(&off));
        assert!((0..40).any(|y| (0..80).any(|x| a.rgba(x, y) != b.rgba(x, y))), "{depth}-bit: this stroke carries no Wet Edges modulation to compare");
        // The live stroke takes the points as the canvas route hands them out and shows the
        // finishing dabs as well: every pixel of the preview is the pixel the commit paints.
        let mut s = fresh(depth);
        let mut live = live_color_replacement(&s, &opts(&all[..2], true)).unwrap();
        live.push(&pts(&all[2..3])).unwrap();
        live.push(&pts(&all[3..])).unwrap();
        let doc = live.doc.clone();
        s.execute("paint.colorReplacement", opts(&all, true)).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        let (a, b) = (doc.layer(id).unwrap().surface().unwrap(), shown(&s));
        let (mut worst, mut at) = (0.0f32, [0, 0]);
        for y in 0..40 {
            for x in 0..80 {
                let (g, w) = (a.rgba(x, y), b.rgba(x, y));
                let d = (0..4).map(|c| (g[c] - w[c]).abs()).fold(0.0f32, f32::max);
                if d > worst {
                    worst = d;
                    at = [x, y];
                }
            }
        }
        assert!(
            worst <= 2.0 / 255.0 + 1e-6,
            "{depth}-bit: live preview and commit differ by {worst} at {:?} ({:?} vs {:?})",
            at,
            a.rgba(at[0], at[1]),
            b.rgba(at[0], at[1])
        );
    }
}
/// Color Replacement recolours layer pixels only: a mask, channel or Quick Mask target is
/// refused (it would otherwise recolour the layer behind the user's back).
#[test]
fn color_replacement_refuses_non_pixel_targets() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 20, "background": "#ff0000"})).unwrap();
    let steps = s.active().unwrap().history.entries().len();
    for t in [json!("mask"), json!("quickMask"), json!({"channel": 0}), json!(3)] {
        let p = json!({"points": [[10, 10]], "size": 6, "target": t});
        assert!(s.execute("paint.colorReplacement", p.clone()).is_err(), "{t}");
        assert!(live_color_replacement(&s, &p).is_err(), "{t}");
    }
    assert_eq!(s.active().unwrap().history.entries().len(), steps);
    s.execute("paint.colorReplacement", json!({"points": [[10, 10]], "size": 6, "target": "pixels"})).unwrap();
    assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);
}

#[test]
fn presets_save_load_delete_round_trip() {
    let mut s = session(10, 10);
    let n0 = s.execute("brush.presets.list", json!({})).unwrap()["presets"].as_array().unwrap().len();
    assert!(n0 >= 12);
    s.execute("brush.presets.save", json!({"name": "Mine", "brush": {"size": 77, "scattering": {"enabled": true, "count": 3}}})).unwrap();
    let list = s.execute("brush.presets.list", json!({"full": true})).unwrap();
    let mine = list["presets"].as_array().unwrap().iter().find(|p| p["name"] == "Mine").unwrap().clone();
    assert_eq!(mine["brush"]["size"], 77.0);
    assert_eq!(mine["brush"]["scattering"]["count"], 3);
    // Round trip: select it, read it back.
    let b = s.execute("tools.setBrush", json!({"preset": "mine"})).unwrap();
    assert_eq!(b["size"], 77.0);
    let back: BrushSettings = serde_json::from_value(s.execute("brush.get", json!({})).unwrap()).unwrap();
    assert_eq!(back, *s.tools.brush);
    // Overwrite, then delete.
    s.execute("brush.presets.save", json!({"name": "Mine"})).unwrap();
    assert_eq!(s.tools.presets.len(), n0 + 1);
    s.execute("brush.presets.delete", json!({"name": "Mine"})).unwrap();
    assert_eq!(s.tools.presets.len(), n0);
    assert!(s.execute("brush.presets.delete", json!({"name": "Mine"})).is_err());
    assert!(s.execute("brush.presets.save", json!({})).is_err());
}

/// Saving or updating a preset checks the brush as `tools.setBrush` does, so a preset that could
/// never be picked again is refused and nothing is stored.
#[test]
fn presets_save_and_update_refuse_brushes_set_brush_refuses() {
    let mut s = session(10, 10);
    s.execute("brush.presets.save", json!({"name": "Mine"})).unwrap();
    let too_big = f64::from(photocraft_paint::MAX_BRUSH_SIZE) * 2.0;
    let too_far = f64::from(photocraft_paint::MAX_SCATTER) * 2.0;
    let bad = [
        json!({"size": too_big}),
        json!({"dualBrush": {"enabled": true, "size": too_big}}),
        json!({"scattering": {"enabled": true, "scatter": {"jitter": too_far}}}),
        json!({"scattering": {"enabled": true, "scatter": {"jitter": -0.5}}}),
        json!({"dualBrush": {"enabled": true, "scatter": too_far}}),
    ];
    for patch in bad {
        assert!(s.execute("tools.setBrush", json!({"brush": patch.clone()})).is_err(), "setBrush refuses {patch}");
        let (presets, current, brush) = (s.tools.presets.clone(), s.tools.current_preset.clone(), s.tools.brush.clone());
        assert!(s.execute("brush.presets.save", json!({"name": "Bad", "brush": patch.clone()})).is_err(), "save refuses {patch}");
        assert!(s.execute("brush.presets.save", json!({"name": "Mine", "brush": patch.clone()})).is_err(), "replace refuses {patch}");
        assert!(s.execute("brush.presets.update", json!({"name": "Mine", "brush": patch.clone()})).is_err(), "update refuses {patch}");
        assert_eq!((&s.tools.presets, &s.tools.current_preset, &s.tools.brush), (&presets, &current, &brush), "nothing changed for {patch}");
    }
    // The limits themselves still save, and a disabled section's values are not checked.
    let at_limit = json!({"size": photocraft_paint::MAX_BRUSH_SIZE, "dualBrush": {"enabled": false, "size": too_big}});
    s.execute("brush.presets.save", json!({"name": "Edge", "brush": at_limit})).unwrap();
    s.execute("tools.setBrush", json!({"preset": "Edge"})).unwrap();
}

/// The New Brush Preset dialog's boxes (#4490): a preset saved without Capture Brush Size or
/// Include Tool Settings leaves the tool's size, mode, opacity, flow and pressure buttons as they
/// are when picked; one saved with Include Color brings its colour back as the foreground. A preset
/// saved without the boxes picks as it always did.
#[test]
fn presets_save_captures_size_tool_settings_and_color_as_asked() {
    let mut s = session(10, 10);
    s.execute("tools.setBrush", json!({"size": 40, "opacity": 0.5, "flow": 0.25, "mode": "Multiply", "pressureSize": false})).unwrap();
    s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    s.execute("brush.presets.save", json!({"name": "Legacy"})).unwrap();
    s.execute("brush.presets.save", json!({"name": "Bare", "captureSize": false, "toolSettings": false})).unwrap();
    s.execute("brush.presets.save", json!({"name": "Red", "color": true})).unwrap();
    let caps = |n: &str| s.tools.presets.iter().find(|p| p.name == n).unwrap().captures.clone();
    assert!(caps("Legacy").is_default(), "no boxes, the captures of any other preset");
    assert_eq!(caps("Bare"), PresetCaptures { size: false, tool_settings: false, color: false, pattern: None, eraser_mode: None });
    assert!(caps("Red").color);

    // Change the tool, then pick each.
    let other = json!({"size": 9, "opacity": 1.0, "flow": 1.0, "mode": "Normal", "pressureSize": true});
    s.execute("tools.setBrush", other.clone()).unwrap();
    s.tools.foreground = [0.0, 0.0, 1.0, 1.0];
    s.execute("tools.setBrush", json!({"preset": "Legacy"})).unwrap();
    let b = &s.tools.brush;
    assert_eq!((b.size, b.opacity, b.flow, b.mode, b.pressure_size), (40.0, 0.5, 0.25, photocraft_color::BlendMode::Multiply, false), "everything it saved");
    assert_eq!(s.tools.foreground, [0.0, 0.0, 1.0, 1.0], "a preset without Include Color leaves the foreground");

    s.execute("tools.setBrush", other.clone()).unwrap();
    s.execute("tools.setBrush", json!({"preset": "Bare"})).unwrap();
    let b = &s.tools.brush;
    assert_eq!((b.size, b.opacity, b.flow, b.mode, b.pressure_size), (9.0, 1.0, 1.0, photocraft_color::BlendMode::Normal, true), "the tool's own");
    assert_eq!(s.tools.current_preset.as_deref(), Some("Bare"));

    s.execute("tools.setBrush", json!({"preset": "Red"})).unwrap();
    assert_eq!(s.tools.foreground, [1.0, 0.0, 0.0, 1.0], "Include Color sets the foreground");
    // A stroke naming the preset takes the same brush.
    let r = resolve_brush(&s, &json!({"preset": "Bare"}), "paint.brush").unwrap();
    assert_eq!(r.size, s.tools.brush.size);
}

#[test]
fn presets_save_appends_at_the_end_and_update_overwrites_in_place() {
    let mut s = session(10, 10);
    s.execute("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    assert_eq!(s.tools.current_preset.as_deref(), Some("Chalk"));
    let n = s.tools.presets.len();
    let chalk_at = s.tools.presets.iter().position(|p| p.name == "Chalk").unwrap();
    // A new preset appends at the end, picked preset or not.
    s.execute("brush.presets.save", json!({"name": "Mine"})).unwrap();
    assert_eq!(s.tools.presets.last().unwrap().name, "Mine");
    s.execute("brush.presets.save", json!({"name": "Tail"})).unwrap();
    assert_eq!(s.tools.presets.last().unwrap().name, "Tail");
    // A reset clears the picked preset.
    s.execute("tools.setBrush", json!({"reset": true})).unwrap();
    assert_eq!(s.tools.current_preset, None);
    // Editing the brush keeps the picked preset current; update overwrites it in place.
    s.execute("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    s.execute("tools.setBrush", json!({"size": 55})).unwrap();
    assert_eq!(s.tools.current_preset.as_deref(), Some("Chalk"));
    let r = s.execute("brush.presets.update", json!({})).unwrap();
    assert_eq!(r["name"], "Chalk");
    assert_eq!(s.tools.presets.len(), n + 2, "no new preset (the two saves added two)");
    assert_eq!(s.tools.presets.iter().position(|p| p.name == "Chalk"), Some(chalk_at));
    let chalk = s.tools.presets.iter().find(|p| p.name == "Chalk").unwrap();
    assert_eq!(chalk.brush.size, 55.0);
    assert!(!chalk.builtin, "an updated built-in becomes the user's preset");
    // A named update of another preset.
    s.execute("brush.presets.update", json!({"name": "Mine", "brush": {"size": 9}})).unwrap();
    assert_eq!(s.tools.presets.iter().find(|p| p.name == "Mine").unwrap().brush.size, 9.0);
    // Errors: no such preset, and no preset to update after a reset.
    assert!(s.execute("brush.presets.update", json!({"name": "Nope"})).is_err());
    s.execute("tools.setBrush", json!({"reset": true})).unwrap();
    assert!(s.execute("brush.presets.update", json!({})).is_err());
    // Deleting the current preset clears it, so a later update fails rather than guessing.
    s.execute("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    s.execute("brush.presets.delete", json!({"name": "Chalk"})).unwrap();
    assert_eq!(s.tools.current_preset, None);
    assert!(s.execute("brush.presets.update", json!({})).is_err());
}

#[test]
fn a_failed_set_brush_leaves_no_current_preset_behind() {
    let mut s = session(10, 10);
    let before = (*s.tools.brush).clone();
    // A rejected brush (a wrong-typed size) must not record the preset it came with.
    assert!(s.execute("tools.setBrush", json!({"preset": "Chalk", "brush": {"size": "big"}})).is_err());
    assert_eq!(s.tools.current_preset, None);
    assert_eq!(*s.tools.brush, before);
    // Once the brush is accepted, the preset is recorded.
    s.execute("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    assert_eq!(s.tools.current_preset.as_deref(), Some("Chalk"));
    // A `reset` wins over a `preset` in the same call.
    s.execute("tools.setBrush", json!({"preset": "Chalk", "reset": true})).unwrap();
    assert_eq!(s.tools.current_preset, None);
}

#[test]
fn set_brush_merges_fields() {
    let mut s = session(10, 10);
    s.execute("tools.setBrush", json!({"size": 55, "shapeDynamics": {"enabled": true, "size": {"jitter": 0.5}}})).unwrap();
    s.execute("tools.setBrush", json!({"shapeDynamics": {"angle": {"jitter": 0.25}}})).unwrap();
    let b = &s.tools.brush;
    assert_eq!(b.size, 55.0);
    assert!(b.shape_dynamics.enabled && b.shape_dynamics.size.jitter == 0.5 && b.shape_dynamics.angle.jitter == 0.25);
    s.execute("tools.setBrush", json!({"reset": true})).unwrap();
    assert_eq!(*s.tools.brush, BrushSettings::default());
    // Protect texture carries the pattern across textured presets.
    s.execute("tools.setBrush", json!({"preset": "Chalk", "protectTexture": true})).unwrap();
    let chalk_pattern = s.tools.brush.texture.pattern.clone();
    s.execute("tools.setBrush", json!({"preset": "Canvas Texture"})).unwrap();
    assert_eq!(s.tools.brush.texture.pattern, chalk_pattern);
}

#[test]
fn resizing_a_brush_resizes_its_enabled_secondary_tip() {
    let mut s = session(64, 64);
    s.execute("tools.setBrush", json!({"size": 40, "dualBrush": {"enabled": true, "size": 12}})).unwrap();
    s.execute("tools.setBrush", json!({"size": 80})).unwrap();
    assert_eq!((s.tools.brush.size, s.tools.brush.dual_brush.size), (80.0, 24.0));

    s.execute("tools.setBrush", json!({"brush": {"size": 20}})).unwrap();
    assert_eq!((s.tools.brush.size, s.tools.brush.dual_brush.size), (20.0, 6.0));

    // Editing both diameters in the same patch is an explicit secondary-tip size.
    s.execute("tools.setBrush", json!({"size": 40, "dualBrush": {"size": 18}})).unwrap();
    assert_eq!((s.tools.brush.size, s.tools.brush.dual_brush.size), (40.0, 18.0));
    s.execute("tools.setBrush", json!({"dualBrush": {"size": 9}})).unwrap();
    assert_eq!(s.tools.brush.dual_brush.size, 9.0);

    // The stroke-level size override must use the same proportional dimensions.
    let for_stroke = resolve_brush(&s, &json!({"size": 80, "points": [[10, 10]]}), "paint.stroke").unwrap();
    assert_eq!((for_stroke.size, for_stroke.dual_brush.size), (80.0, 18.0));
    assert_eq!((s.tools.brush.size, s.tools.brush.dual_brush.size), (40.0, 9.0));
}

/// Every way of changing the main size scales the Dual Brush tip as Photoshop does (#4809): `[` /
/// `]`, the options bar / Brushes panel / Alt+right-drag (`tools.setBrush` with only a size), down
/// to 1 px and back without losing the proportion to a floor.
#[test]
fn every_size_change_scales_the_dual_tip_and_keeps_its_proportion() {
    let mut s = session(32, 32);
    s.execute("tools.setBrush", json!({"brush": {"size": 100, "dualBrush": {"enabled": true, "size": 20}}})).unwrap();
    let sizes = |s: &Session| (s.tools.brush.size, s.tools.brush.dual_brush.size);
    s.execute("tools.decreaseBrushSize", json!({})).unwrap();
    assert_eq!(sizes(&s), (90.0, 18.0));
    s.execute("tools.increaseBrushSize", json!({})).unwrap();
    assert_eq!(sizes(&s), (100.0, 20.0));
    // A coalesced drag (options bar slider, Alt+right-drag) is a run of size-only patches.
    for size in [60, 10, 1] {
        s.execute("tools.setBrush", json!({"brush": {"size": size}, "coalesce": "drag"})).unwrap();
    }
    assert_eq!(s.tools.brush.size, 1.0);
    assert!((s.tools.brush.dual_brush.size - 0.2).abs() < 1e-5, "no 0.5 px floor: {}", s.tools.brush.dual_brush.size);
    s.execute("tools.setBrush", json!({"brush": {"size": 100}})).unwrap();
    assert_eq!(s.tools.brush.size, 100.0);
    assert!((s.tools.brush.dual_brush.size - 20.0).abs() < 1e-3, "back to 20 px: {}", s.tools.brush.dual_brush.size);
    // Painting with the sub-pixel dual tip works (the renderer bounds it).
    s.execute("tools.setBrush", json!({"brush": {"size": 1}})).unwrap();
    s.execute("paint.stroke", json!({"points": [[4, 16], [28, 16]]})).unwrap();
}

/// The size range check has no floor for the dual tip: a 1000 px brush with a 5 px dual tip shrunk
/// to 1 px (0.005 px dual tip) is accepted and grows back to 5 px, while a typed 0 or negative dual
/// size is still refused (#26499, #4809).
#[test]
fn a_tiny_scaled_dual_tip_is_accepted_and_grows_back() {
    let mut s = session(32, 32);
    s.execute("tools.setBrush", json!({"brush": {"size": 1000, "dualBrush": {"enabled": true, "size": 5}}})).unwrap();
    s.execute("tools.setBrush", json!({"brush": {"size": 1}})).unwrap();
    assert_eq!(s.tools.brush.size, 1.0);
    assert!(s.tools.brush.dual_brush.size < 0.01, "scaled below the old floor: {}", s.tools.brush.dual_brush.size);
    s.execute("paint.stroke", json!({"points": [[4, 16], [28, 16]], "size": 1})).unwrap();
    s.execute("tools.setBrush", json!({"brush": {"size": 1000}})).unwrap();
    assert!((s.tools.brush.dual_brush.size - 5.0).abs() < 1e-3, "back to 5 px: {}", s.tools.brush.dual_brush.size);
    for typed in [0.0, -3.0] {
        assert!(s.execute("tools.setBrush", json!({"brush": {"dualBrush": {"size": typed}}})).is_err(), "{typed}");
    }
}

/// Picking a preset that captured its size sets both diameters from the preset: the dual tip is
/// not scaled on top of that.
#[test]
fn a_captured_preset_size_is_not_scaled_twice() {
    let mut s = session(32, 32);
    s.execute("tools.setBrush", json!({"size": 40, "dualBrush": {"enabled": true, "size": 10}})).unwrap();
    s.execute("brush.presets.save", json!({"name": "Dual40"})).unwrap();
    s.execute("tools.setBrush", json!({"size": 200})).unwrap();
    assert_eq!(s.tools.brush.dual_brush.size, 50.0);
    s.execute("tools.setBrush", json!({"preset": "Dual40"})).unwrap();
    assert_eq!((s.tools.brush.size, s.tools.brush.dual_brush.size), (40.0, 10.0));
}

#[test]
fn bad_sizes_fail_and_leave_the_dual_tip_alone() {
    let mut s = session(32, 32);
    s.execute("tools.setBrush", json!({"brush": {"size": 100, "dualBrush": {"enabled": true, "size": 20}}})).unwrap();
    for bad in [json!(1e30), json!("big"), json!([1]), json!({"x": 1}), json!(null)] {
        let _ = s.execute("tools.setBrush", json!({"brush": {"size": bad}}));
        assert_eq!(s.tools.brush.dual_brush.size, 20.0, "{bad}");
        assert_eq!(s.tools.brush.size, 100.0, "{bad}");
    }
    assert!(s.execute("tools.setBrush", json!({"brush": {"size": 1e30}})).is_err());
}

#[test]
fn an_uncaptured_preset_size_keeps_dual_brush_proportions() {
    let mut s = session(32, 32);
    s.execute("tools.setBrush", json!({"size": 40, "dualBrush": {"enabled": true, "size": 10}})).unwrap();
    s.execute("brush.presets.save", json!({"name": "Dual", "captureSize": false})).unwrap();
    s.execute("tools.setBrush", json!({"size": 80})).unwrap();
    s.execute("tools.setBrush", json!({"preset": "Dual"})).unwrap();
    assert_eq!((s.tools.brush.size, s.tools.brush.dual_brush.size), (80.0, 20.0));
}

#[test]
fn set_brush_keeps_untouched_bitmaps_and_replaces_touched_ones() {
    let tile = |w, h, k: u32| GrayTile::from_fn(w, h, move |x, y| ((x * k + y) % 5) as f32 / 4.0);
    let base = BrushSettings {
        tip: TipShape::Sampled(tile(900, 700, 3)).into(),
        dual_brush: photocraft_paint::DualBrush { tip: TipShape::Sampled(tile(30, 20, 2)), ..Default::default() },
        texture: photocraft_paint::Texture { pattern: photocraft_paint::Pattern::Tile(tile(64, 64, 1)), ..Default::default() },
        ..Default::default()
    };
    let cmd = "tools.setBrush";
    // Untouched bitmaps survive any patch that doesn't name them.
    for patch in [json!({"size": 12}), json!({"dualBrush": {"size": 9}}), json!({"texture": {"depth": 0.5}}), json!({})] {
        let b = merge_brush(&base, &patch, cmd).unwrap();
        assert_eq!((&b.tip, &b.dual_brush.tip, &b.texture.pattern), (&base.tip, &base.dual_brush.tip, &base.texture.pattern), "{patch}");
    }
    let b = merge_brush(&base, &json!({"size": 12, "dualBrush": {"size": 9}}), cmd).unwrap();
    assert_eq!((b.size, b.dual_brush.size), (12.0, 9.0));
    // Named ones are replaced.
    let b = merge_brush(
        &base,
        &json!({"tip": "round", "dualBrush": {"tip": "round"}, "texture": {"pattern": {"procedural": {"style": "dots", "size": 32, "seed": 2}}}}),
        cmd,
    )
    .unwrap();
    assert_eq!((&*b.tip, &b.dual_brush.tip), (&TipShape::Round, &TipShape::Round));
    assert!(matches!(b.texture.pattern, photocraft_paint::Pattern::Procedural { size: 32, .. }));
    // A section replaced by a non-object is an error, not a silently kept bitmap.
    assert!(merge_brush(&base, &json!({"dualBrush": 3}), cmd).is_err());
    assert!(merge_brush(&base, &json!(null), cmd).is_err());
    // Speed: a panel edit on a big imported tip doesn't base64 the tip.
    let big = BrushSettings { tip: TipShape::Sampled(tile(2500, 2500, 7)).into(), ..Default::default() };
    let t0 = std::time::Instant::now();
    for i in 0..10 {
        merge_brush(&big, &json!({"size": 10 + i}), cmd).unwrap();
    }
    let ms = t0.elapsed().as_secs_f64() * 100.0;
    eprintln!("merge_brush on a 2500 px tip: {ms:.2} ms per edit");
}

#[test]
fn define_brush_from_selection() {
    let mut s = session(40, 40);
    assert!(s.execute("brush.defineFromSelection", json!({"name": "Blob"})).is_err(), "needs a selection");
    // A black 6×4 block inside a larger selection.
    s.edit("setup", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 12, 16, 16), &[0.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 20})).unwrap();
    let r = s.execute("brush.defineFromSelection", json!({"name": "Blob"})).unwrap();
    assert_eq!((r["width"].as_u64(), r["height"].as_u64()), (Some(6), Some(4)));
    assert_eq!(s.tools.brush.size, 6.0);
    assert!(matches!(&*s.tools.brush.tip, TipShape::Sampled(t) if t.width == 6 && t.height == 4 && t.get(0, 0) == 1.0));
    assert!(s.tools.presets.iter().any(|p| p.name == "Blob"));
    // Paint with it.
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("paint.stroke", json!({"points": [[30, 32]], "color": "#ff0000"})).unwrap();
    assert!(rgba(&s, 30, 32)[3] > 0.9);
}

#[test]
fn fill_survives_allocation_failure() {
    // CodeRabbit on #9775: a fill's buffers span the region, up to the whole canvas. Their peak is
    // reserved through the fallible allocator before any of them is built, so running out of
    // memory is the fill's own error, leaving the pixels and history alone, never an abort.
    let mut s = session(60, 60);
    let pixels_before = surface(&s);
    let history_before = s.active().unwrap().history.past_len();
    crate::allocation::fail_next_for_test();
    let result = s.execute("paint.stroke", json!({"points": [[10, 10], [50, 10], [50, 50], [10, 50]], "fill": true, "color": "#ff0000"}));
    let _ = crate::allocation::capacity::<u8>(0, "reset failpoint");
    let err = result.expect_err("an allocation failure must be reported, not panic").to_string();
    assert!(err.contains("filling a painted region"), "the fill reserves its buffers first: {err}");
    assert_eq!(surface(&s), pixels_before, "no pixels changed");
    assert_eq!(s.active().unwrap().history.past_len(), history_before, "no history step was recorded");
}

#[test]
fn define_brush_from_selection_survives_allocation_failure() {
    // The sampled tip is one f32 buffer over the whole selection, and the selection mask is a
    // second of the same size. Both are reserved through the fallible allocator, so an allocation
    // failure must be a graceful error (brush, presets, history and document untouched), never a
    // panic or an OOM abort.
    let mut s = session(40, 40);
    s.execute("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 20})).unwrap();
    let brush_before = (*s.tools.brush).clone();
    let presets_before = (*s.tools.presets).clone();
    let history_before = s.active().unwrap().history.past_len();
    crate::allocation::fail_next_for_test();
    let result = s.execute("brush.defineFromSelection", json!({"name": "Blob"}));
    let _ = crate::allocation::capacity::<u8>(0, "reset failpoint");
    assert!(result.is_err(), "an allocation failure must be reported, not panic");
    assert_eq!(*s.tools.brush, brush_before, "the current brush is unchanged");
    assert_eq!(*s.tools.presets, presets_before, "the preset list is unchanged");
    assert_eq!(s.active().unwrap().history.past_len(), history_before, "no history step was recorded");
}

#[test]
fn define_brush_from_selection_survives_failure_of_the_second_allocation() {
    // Review of #5469: fail_next_for_test trips on the first buffer, so the second fallible
    // call (the selection-mask read) did not have its own regression. Count the tip buffer as
    // a clean attempt and fail the mask read instead; both report the same command purpose,
    // and the command must still bow out before touching anything.
    let mut s = session(40, 40);
    s.execute("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 20})).unwrap();
    let pixels_before = surface(&s);
    let brush_before = (*s.tools.brush).clone();
    let presets_before = (*s.tools.presets).clone();
    let history_before = s.active().unwrap().history.past_len();
    crate::allocation::fail_after_for_test(1);
    let result = s.execute("brush.defineFromSelection", json!({"name": "Blob"}));
    let _ = crate::allocation::capacity::<u8>(0, "reset failpoint");
    assert!(result.is_err(), "an allocation failure must be reported, not panic");
    assert!(result.as_ref().is_err_and(|e| e.to_string().contains("not enough memory for defining a brush from the selection")));
    assert_eq!(*s.tools.brush, brush_before, "the current brush is unchanged");
    assert_eq!(*s.tools.presets, presets_before, "the preset list is unchanged");
    assert_eq!(s.active().unwrap().history.past_len(), history_before, "no history step was recorded");
    assert!(same_pixels(&pixels_before, &surface(&s), s.active().unwrap().doc.bounds()), "the document pixels are unchanged");
}

#[test]
fn define_brush_from_selection_propagates_compositor_allocation_error_transactionally() {
    let mut s = session(40, 40);
    s.execute("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 20})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let brush_before = (*s.tools.brush).clone();
    let presets_before = (*s.tools.presets).clone();
    let history_before = s.active().unwrap().history.past_len();
    let result = define_from_selection_with_renderer(&mut s, &json!({"name": "Blob"}), |_, _, _| {
        Err(photocraft_compose::RenderBandsError::Allocation(photocraft_raster::AllocationError::NotEnoughMemory { bytes: 64 }))
    });
    assert!(result.is_err_and(|e| e.to_string().contains("defining a brush from the selection")));
    assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
    assert_eq!(*s.tools.brush, brush_before);
    assert_eq!(*s.tools.presets, presets_before);
    assert_eq!(s.active().unwrap().history.past_len(), history_before);
}

#[test]
fn works_on_cmyk_and_16_bit() {
    for (mode, depth) in [("cmyk", 8), ("rgb", 16), ("grayscale", 32)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 60, "height": 30, "mode": mode, "depth": depth})).unwrap();
        s.execute("paint.stroke", json!({"points": [[5, 15], [55, 15]], "preset": "Chalk", "color": "#000000"})).unwrap();
        // Size 9: a 2 px Pencil paints nothing in 32 bit, as in the reference (#17560).
        s.execute("paint.pencil", json!({"points": [[5, 5], [55, 5]], "size": 9, "color": "#000000"})).unwrap();
        assert!(rgba(&s, 30, 5)[0] < 0.2, "{mode}/{depth}: {:?}", rgba(&s, 30, 5));
    }
}

#[test]
fn brush_blend_mode_multiply() {
    // Painting with a blend mode (options-bar "Mode"): blue × yellow = black (Multiply).
    let fill = |s: &mut Session| {
        s.edit("bg", |doc, a| {
            doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 40, 40), &[1.0, 1.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    };
    let mut s = session(40, 40);
    fill(&mut s);
    s.execute("paint.stroke", json!({"points": [[5, 20], [35, 20]], "size": 12, "color": "#0000ff", "mode": "multiply", "brush": {"hardness": 1.0}})).unwrap();
    let c = rgba(&s, 20, 20);
    assert!(c[0] < 0.1 && c[1] < 0.1 && c[2] < 0.1, "multiply blue×yellow ≈ black: {c:?}");
    // Normal mode paints opaque blue at the same spot.
    let mut s2 = session(40, 40);
    fill(&mut s2);
    s2.execute("paint.stroke", json!({"points": [[5, 20], [35, 20]], "size": 12, "color": "#0000ff", "brush": {"hardness": 1.0}})).unwrap();
    let n = rgba(&s2, 20, 20);
    assert!(n[2] > 0.9 && n[0] < 0.1, "normal paints blue: {n:?}");
}

#[test]
fn eraser_on_background_layer_paints_the_background_colour() {
    // Issue #15: erasing the Background layer (locked transparency) must paint the background
    // colour, not silently do nothing (opacity can't be removed there).
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 20, "background": "white"})).unwrap();
    s.execute("tools.setColors", json!({"background": "#ff0000"})).unwrap();
    s.execute("paint.stroke", json!({"points": [[2, 10], [18, 10]], "size": 8, "erase": true, "brush": {"hardness": 1.0}})).unwrap();
    let st = s.active().unwrap();
    let c = st.doc.layers[0].surface().unwrap().rgba(10, 10);
    assert!(c[0] > 0.9 && c[1] < 0.1 && c[2] < 0.1 && c[3] > 0.99, "erased to opaque background red: {c:?}");
    // A corner the stroke didn't touch stays white.
    let w = st.doc.layers[0].surface().unwrap().rgba(10, 2);
    assert!(w[0] > 0.9 && w[1] > 0.9 && w[2] > 0.9, "untouched stays white: {w:?}");
}

#[test]
fn replacing_a_stroke_with_background_replaces_its_native_inks() {
    for depth in [8, 16, 32] {
        for auto_erase in [false, true] {
            for native_background in [false, true] {
                let fg_inks = [0.6, 0.4, 0.4, 1.0];
                let bg_inks = [0.0, 0.0, 0.0, 1.0];
                let rgb = photocraft_color::convert::cmyk_to_rgb(fg_inks).map(|v| v.clamp(0.0, 1.0));
                let mut s = crate::session();
                s.execute("file.new", json!({"width": 20, "height": 20, "mode": "cmyk", "depth": depth, "background": "white"})).unwrap();
                let mut colors = json!({"foreground": rgb, "foregroundCmyk": fg_inks, "background": rgb});
                if native_background {
                    colors["backgroundCmyk"] = json!(bg_inks);
                }
                s.execute("tools.setColors", colors).unwrap();
                if auto_erase {
                    s.execute("paint.pencil", json!({"points": [[10, 10]], "size": 8})).unwrap();
                }
                let cmd = if auto_erase { "paint.pencil" } else { "paint.stroke" };
                let p = json!({"points": [[10, 10]], "size": 8, "erase": !auto_erase, "autoErase": auto_erase, "smoothing": 0.0});
                let expected = if native_background { bg_inks } else { photocraft_color::convert::rgb_to_cmyk(rgb) };
                let live = LiveStroke::begin_with(&s, cmd, &p).unwrap();
                let check = |surf: &Surface| {
                    let got = surf.read_region(Rect::new(10, 10, 11, 11));
                    let tolerance = if depth == 8 { 0.005 } else { 0.0001 };
                    assert!(
                        got.iter().take(4).zip(expected).all(|(a, b)| (a - b).abs() < tolerance),
                        "depth {depth}, auto {auto_erase}, native {native_background}: {got:?}"
                    );
                };
                check(live.doc.layers[0].surface().unwrap());
                s.execute(cmd, p).unwrap();
                check(&surface(&s));
            }
        }
    }
}

#[test]
fn live_stroke_matches_the_committed_stroke() {
    // The canvas previews strokes with `LiveStroke`; it must show what `paint.stroke` commits
    // (soft edge, scatter seed), not a stand-in.
    let mut s = session(200, 100);
    let pts = [[10.0, 50.0, 1.0], [60.0, 30.0, 0.7], [120.0, 60.0, 0.9], [180.0, 40.0, 1.0]];
    let p = json!({"points": [pts[0]], "preset": "Spatter", "brush": {"hardness": 0.0}, "smoothing": 0.0, "target": "pixels"});
    let mut live = LiveStroke::begin(&s, &p).unwrap();
    for c in pts[1..].chunks(2) {
        let sp: Vec<StrokePoint> = c.iter().map(|q| StrokePoint::new(q[0], q[1], q[2] as f32)).collect();
        assert!(!live.push(&sp).unwrap().is_empty());
    }
    let mut commit = p.clone();
    commit["points"] = json!(pts);
    commit["seed"] = json!(live.seed);
    s.execute("paint.stroke", commit).unwrap();
    let shown = live.doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().clone();
    assert!(same_pixels(&shown, &surface(&s), Rect::new(0, 0, 200, 100)));
    assert!((0..100).any(|y| (0..200).any(|x| (0.05..0.95).contains(&shown.rgba(x, y)[3]))), "soft edge previewed");
    // Bad input is an error, not a panic.
    assert!(LiveStroke::begin(&s, &json!({"points": []})).is_err());
    assert!(LiveStroke::begin(&s, &json!({"points": [[1, 1]], "target": {"channel": 9}})).is_err());
    assert!(LiveStroke::begin(&crate::session(), &json!({"points": [[1, 1]]})).is_err());
}

#[test]
fn stroke_coordinate_validation_keeps_the_existing_bounds() {
    let edges = [StrokePoint::new(-MAX_COORD, MAX_COORD, 1.0), StrokePoint::new(MAX_COORD, -MAX_COORD, 1.0)];
    assert!(check_coords(&edges, "paint.stroke").is_ok());
    assert!(check_coords(&[], "paint.stroke").is_ok(), "an empty live update is allowed");
    for (x, y) in [(MAX_COORD + 1.0, 0.0), (0.0, -MAX_COORD - 1.0), (f64::NAN, 0.0), (0.0, f64::INFINITY)] {
        assert!(check_coords(&[StrokePoint::new(x, y, 1.0)], "paint.stroke").is_err());
    }
    // The command parser still rejects empty strokes and shares the same inclusive boundary.
    assert!(parse_points(&json!({"points": []}), "paint.stroke").is_err());
    assert!(parse_points(&json!({"points": [[MAX_COORD, -MAX_COORD]]}), "paint.stroke").is_ok());
}

/// #32204: a stroke over the canvas edge ends at that edge, live and committed, a second stroke
/// over the same edge too. On a layer that reaches past the canvas it ends at the layer's bounds,
/// in the rows the layer does not reach as well.
#[test]
fn a_stroke_over_the_canvas_edge_ends_at_the_edge() {
    let mut s = session(64, 64);
    let canvas = s.active().unwrap().doc.bounds();
    let stroke = json!({"points": [[-20, 32], [84, 32]], "size": 11, "seed": 7});
    let live = LiveStroke::begin(&s, &stroke).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let shown = live.doc.layer(id).unwrap().surface().unwrap().covered_bounds();
    for _ in 0..2 {
        s.execute("paint.stroke", stroke.clone()).unwrap();
        let painted = surface(&s).covered_bounds();
        assert_eq!((painted.x0, painted.x1), (canvas.x0, canvas.x1), "the stroke crosses the whole canvas and stops at its edges");
        assert_eq!(shown, painted, "the live stroke shows what the commit paints");
    }

    s.execute("layer.translate", json!({"dx": 30, "dy": 0})).unwrap();
    let moved = surface(&s).covered_bounds();
    s.execute("paint.stroke", json!({"points": [[40, 10], [150, 10]], "size": 11})).unwrap();
    let painted = surface(&s);
    assert_eq!(painted.covered_bounds().x1, moved.x1, "the paint ends where the layer did");
    assert!(painted.rgba(moved.x1 - 5, 10)[3] > 0.0, "and reaches past the canvas up to there");
}

#[test]
fn live_brush_and_pencil_reject_invalid_batches_without_changing_the_preview() {
    for depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 32, "depth": depth, "background": "transparent"})).unwrap();
        let st = s.active().unwrap();
        let (doc, revision, history) = (st.doc.clone(), st.revision, st.history.past_len());
        let id = st.active_layer.unwrap();
        for (cmd, erase) in [("paint.stroke", false), ("paint.stroke", true), ("paint.pencil", false)] {
            let p = json!({"points": [[8, 16]], "size": 4, "erase": erase, "seed": 7});
            let mut live = LiveStroke::begin_with(&s, cmd, &p).unwrap();
            let mut control = LiveStroke::begin_with(&s, cmd, &p).unwrap();
            // NaN first: on an unguarded renderer this fails without starting the enormous segment.
            for (x, y) in [(f64::NAN, 16.0), (16.0, f64::NAN), (f64::INFINITY, 16.0), (16.0, f64::NEG_INFINITY), (1e300, 16.0), (16.0, -MAX_COORD - 1.0)] {
                let shown = live.doc.clone();
                let bounds = live.bounds();
                let batch = [StrokePoint::new(12.0, 18.0, 1.0), StrokePoint::new(x, y, 1.0)];
                let err = live.push(&batch).unwrap_err();
                assert!(matches!(err, EngineError::BadParams { cmd: ref actual, ref msg }
                    if actual == cmd && msg.contains("point coordinates must be finite")));
                assert!(std::sync::Arc::ptr_eq(&shown, &live.doc), "reject the whole batch before touching the preview");
                assert_eq!(live.bounds(), bounds);
            }
            // A rejected batch must not advance the renderer; resuming is identical to never
            // receiving it. Ordinary off-canvas points remain valid too.
            let next = [StrokePoint::new(-4.0, 16.0, 1.0), StrokePoint::new(24.0, 16.0, 1.0)];
            assert_eq!(live.push(&next).unwrap(), control.push(&next).unwrap());
            assert_eq!(live.bounds(), control.bounds());
            let (got, want) = (live.doc.layer(id).unwrap().surface().unwrap(), control.doc.layer(id).unwrap().surface().unwrap());
            assert!(same_pixels(got, want, live.bounds()));
            assert_eq!(got.content_bounds(), want.content_bounds());
        }
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&doc, &st.doc));
        assert_eq!((st.revision, st.history.past_len()), (revision, history));
    }
}

#[test]
fn live_pencil_matches_the_committed_pencil_and_auto_erases() {
    let mut s = session(80, 40);
    s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    // A soft, low-flow session brush: the Pencil is still hard, aliased and full flow.
    s.execute("tools.setBrush", json!({"brush": {"size": 3, "hardness": 0.0, "flow": 0.3}})).unwrap();
    let pts = [[5.0, 5.0, 1.0], [30.2, 17.7, 0.6], [70.0, 33.0, 1.0]];
    for (auto, start) in [(false, pts[0]), (true, [30.4, 17.2, 1.0])] {
        let p = json!({"points": [start], "autoErase": auto, "smoothing": 0.0});
        let mut live = LiveStroke::begin_with(&s, "paint.pencil", &p).unwrap();
        let rest: Vec<StrokePoint> = pts.iter().map(|q| StrokePoint::new(q[0], q[1], q[2] as f32)).collect();
        live.push(&rest).unwrap();
        let mut commit = p.clone();
        let mut all = vec![start];
        all.extend(pts);
        commit["points"] = json!(all);
        commit["seed"] = json!(live.seed);
        s.execute("paint.pencil", commit).unwrap();
        let shown = live.doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().clone();
        assert!(same_pixels(&shown, &surface(&s), Rect::new(0, 0, 80, 40)), "auto erase {auto}");
        for y in 0..40 {
            for x in 0..80 {
                let a = shown.rgba(x, y)[3];
                assert!(a == 0.0 || a == 1.0, "partial alpha {a} at ({x},{y})");
            }
        }
    }
    // The second stroke started on the first one's black: Auto Erase painted white.
    assert_eq!(rgba(&s, 70, 33), [1.0, 1.0, 1.0, 1.0]);
    // Only the Brush and the Pencil stroke live.
    assert!(LiveStroke::begin_with(&s, "paint.mixerBrush", &json!({"points": [[1, 1]]})).is_err());
    assert!(LiveStroke::begin_with(&s, "paint.pencil", &json!({"points": "none"})).is_err());
}

/// Pencil latency on a 24 MP document: the time to start a live stroke, per pointer move, and
/// to commit. `cargo test -p photocraft-engine --release --lib pencil_latency -- --ignored --nocapture`
#[test]
#[ignore]
fn pencil_latency_24mp() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 6000, "height": 4000, "background": "white"})).unwrap();
    for size in [1.0f64, 9.0, 40.0] {
        let p = json!({"points": [[100.0, 100.0]], "size": size, "smoothing": 0.0});
        let t = std::time::Instant::now();
        let mut live = LiveStroke::begin_with(&s, "paint.pencil", &p).unwrap();
        let begin = t.elapsed().as_secs_f64() * 1000.0;
        let mut steps = Vec::new();
        let mut all = vec![[100.0, 100.0]];
        for i in 1..=300 {
            let q = [100.0 + i as f64 * 15.0, 100.0 + (i as f64 * 0.07).sin() * 900.0 + 1000.0];
            all.push(q);
            let t = std::time::Instant::now();
            live.push(&[StrokePoint::new(q[0], q[1], 1.0)]).unwrap();
            steps.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let mut commit = p.clone();
        commit["points"] = json!(all);
        commit["seed"] = json!(live.seed);
        let t = std::time::Instant::now();
        s.execute("paint.pencil", commit).unwrap();
        let done = t.elapsed().as_secs_f64() * 1000.0;
        steps.sort_by(f64::total_cmp);
        println!(
            "pencil {size:>4} px: begin {begin:.2} ms, per move p50 {:.3} ms p95 {:.3} ms max {:.3} ms, commit {done:.1} ms",
            steps[steps.len() / 2],
            steps[steps.len() * 95 / 100],
            steps[steps.len() - 1]
        );
    }
}

/// Native channel restoration must scale with stroke damage, rather than the 24 MP canvas.
#[test]
#[ignore]
fn colour_channel_brush_latency_24mp() {
    for target in ["composite", "green"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width":6000,"height":4000,"background":"#000000"})).unwrap();
        s.execute("channel.target", json!({"channel":target})).unwrap();
        let mut p = json!({"points":[[100,1000]],"color":"#ffffff","seed":17,
            "brush":{"size":32,"hardness":1.0,"smoothing":{"amount":0.0}}});
        let t = std::time::Instant::now();
        let mut live = LiveStroke::begin(&s, &p).unwrap();
        let begin = t.elapsed().as_secs_f64() * 1000.0;
        let mut points = vec![[100.0, 1000.0]];
        let mut steps = Vec::new();
        for i in 1..=300 {
            let q = [100.0 + f64::from(i) * 15.0, 1000.0 + (f64::from(i) * 0.07).sin() * 200.0];
            points.push(q);
            let t = std::time::Instant::now();
            live.push(&[StrokePoint::new(q[0], q[1], 1.0)]).unwrap();
            steps.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        p["points"] = json!(points);
        p["seed"] = json!(live.seed);
        let t = std::time::Instant::now();
        s.offer_live_stroke(live).unwrap();
        assert_eq!(s.execute("paint.stroke", p).unwrap()["fromLive"], true);
        let commit = t.elapsed().as_secs_f64() * 1000.0;
        steps.sort_by(f64::total_cmp);
        println!(
            "24 MP {target}: begin {begin:.3} ms, move p50 {:.3} ms p95 {:.3} ms max {:.3} ms, live commit {commit:.3} ms",
            steps[steps.len() / 2],
            steps[steps.len() * 95 / 100],
            steps[steps.len() - 1]
        );
    }
}

#[test]
fn live_stroke_equals_the_commit_at_every_zoom_with_smoothing() {
    // #189: the preview while dragging must be the committed stroke (within 1/255), with a soft
    // brush on an opaque Background with content, at any zoom (the smoothing string scales with
    // it), with smoothing on, pressure, 8 and 16 bits, and points fed one pointer move at a time.
    let pts: Vec<[f64; 3]> = (0..40)
        .map(|i| {
            let t = f64::from(i) / 39.0;
            [40.0 + 120.0 * t, 60.0 + 30.0 * (t * 7.0).sin(), 0.3 + 0.7 * t]
        })
        .collect();
    for depth in [8, 16] {
        for zoom in [0.25, 1.0, 4.0, 16.0] {
            for (amount, pulled) in [(0.1, false), (0.5, false), (0.3, true)] {
                let mut s = crate::session();
                s.execute("file.new", json!({"width": 200, "height": 120, "depth": depth, "background": "white"})).unwrap();
                s.execute("edit.fill", json!({"color": "#1a2550"})).unwrap();
                s.execute("paint.stroke", json!({"points": [[20, 20], [180, 100]], "size": 8, "hardness": 1.0, "color": "#ffffff"})).unwrap();
                s.tools.foreground = [0.0, 0.0, 0.0, 1.0];
                let brush = json!({"size": 40, "hardness": 0.0, "pressureSize": true, "smoothing": {"amount": amount, "pulledString": pulled}});
                let p = json!({"points": [pts[0]], "brush": brush, "zoom": zoom, "target": "pixels"});
                let mut live = LiveStroke::begin(&s, &p).unwrap();
                for q in &pts[1..] {
                    live.push(&[StrokePoint::new(q[0], q[1], q[2] as f32)]).unwrap();
                }
                let mut commit = p.clone();
                commit["points"] = json!(pts);
                commit["seed"] = json!(live.seed);
                s.execute("paint.stroke", commit).unwrap();
                let shown = live.doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().clone();
                let done = surface(&s);
                let worst = (0..120).flat_map(|y| (0..200).map(move |x| (x, y))).map(|(x, y)| {
                    let (a, b) = (shown.rgba(x, y), done.rgba(x, y));
                    (0..4).map(|i| (a[i] - b[i]).abs()).fold(0.0f32, f32::max)
                });
                let worst = worst.fold(0.0f32, f32::max);
                let label = format!("depth {depth}, zoom {zoom}, smoothing {amount} (pulled string {pulled})");
                assert!(worst <= 1.0 / 255.0, "{label}: preview differs from the commit by {worst}");
                // Not two blank canvases: the soft stroke is there, edge included.
                assert!(done.rgba(40, 60)[0] < 0.1 && (0.05..0.9).contains(&done.rgba(40, 60 - 14)[2]), "{label}: soft stroke");
            }
        }
    }
}

#[test]
fn pose_axes_commands_keep_minimal_patches_legacy_alias_and_preset_replay() {
    let mut s = session(100, 80);
    let input = StrokePoint { tilt_x: 13.0, tilt_y: -27.0, pressure: 0.71, rotation: 67.0, ..Default::default() };
    s.execute("tools.setBrush", json!({"brush": {"pose": {"enabled": true, "tiltX": 45, "tiltY": -18, "overrideTilt": true}}})).unwrap();
    assert_eq!(photocraft_paint::dynamics::apply_pose(&s.tools.brush, input), StrokePoint { tilt_x: 45.0, tilt_y: -18.0, ..input });
    let before = (*s.tools.brush).clone();
    s.execute("tools.setBrush", json!({"pose": {"overrideTiltX": false}})).unwrap();
    assert_eq!(
        photocraft_paint::dynamics::apply_pose(&s.tools.brush, input),
        StrokePoint { tilt_y: -18.0, ..input },
        "turning X off retains Y override and live X input"
    );
    let mixed = (*s.tools.brush).clone();
    assert_eq!(brush_patch(&before, &mixed), json!({"pose": {"overrideTiltX": false}}), "the derived combined flag must not enter an axis-only patch");
    let wire = s.execute("brush.get", json!({})).unwrap();
    assert_eq!(wire["pose"]["overrideTiltX"], false);
    assert_eq!(wire["pose"]["overrideTiltY"], true);
    assert_eq!(wire["pose"]["overrideTilt"], false, "legacy readback reports whether both axes are overridden");
    s.execute("brush.presets.save", json!({"name": "Independent pose"})).unwrap();
    s.execute("tools.setBrush", json!({"brush": {"pose": {"overrideTilt": false}}})).unwrap();
    assert_eq!(photocraft_paint::dynamics::apply_pose(&s.tools.brush, input), input, "legacy false clears both axes even after axis editing");
    s.execute("tools.setBrush", json!({"preset": "Independent pose"})).unwrap();
    assert_eq!(s.tools.brush.pose, mixed.pose, "preset picking preserves independent state");
    // Explicit axis keys win over a legacy combined key in the same command.
    s.execute("tools.setBrush", json!({"brush": {"pose": {"overrideTilt": true, "overrideTiltY": false}}})).unwrap();
    assert_eq!(photocraft_paint::dynamics::apply_pose(&s.tools.brush, input), StrokePoint { tilt_x: 45.0, ..input });
    let mut replay = crate::session();
    for (id, params) in &s.journal {
        replay.execute(id, params.clone()).unwrap();
    }
    assert_eq!(*replay.tools.brush, *s.tools.brush, "recorded commands reproduce the same axes");
}

#[test]
fn pose_axes_invalid_flags_fail_atomically() {
    let mut s = session(100, 80);
    let before = (*s.tools.brush).clone();
    let n = s.journal.len();
    for pose in [
        json!({"overrideTiltX": "yes"}),
        json!({"overrideTiltY": null}),
        json!({"overrideTiltX": true, "overrideTiltY": 1}),
        json!({"overrideTilt": "yes", "overrideTiltX": false}),
    ] {
        assert!(s.execute("tools.setBrush", json!({"brush": {"pose": pose}})).is_err());
        assert_eq!(*s.tools.brush, before);
        assert_eq!(s.journal.len(), n, "a failed update records no command");
    }
}

#[test]
fn new_brush_controls_round_trip_through_set_brush() {
    let mut s = session(40, 40);
    let patch = json!({
        "spacingEnabled": false,
        "shapeDynamics": {"tiltScale": 1.5, "brushProjection": true},
        "transfer": {"wetness": {"jitter": 0.3, "control": "penPressure"}, "mix": {"jitter": 0.6, "minimum": 0.2}},
        "locks": {"shapeDynamics": true, "texture": true, "noise": true},
        "mixer": {"wet": 0.8, "load": 0.25, "mix": 0.4, "flow": 0.9, "sampleAllLayers": true},
    });
    s.execute("tools.setBrush", json!({ "brush": patch })).unwrap();
    let b = &s.tools.brush;
    assert!(!b.spacing_enabled && b.shape_dynamics.brush_projection && b.shape_dynamics.tilt_scale == 1.5);
    assert_eq!(b.transfer.wetness.control, photocraft_paint::Control::PenPressure);
    assert_eq!((b.transfer.mix.jitter, b.transfer.mix.minimum), (0.6, 0.2));
    assert!(b.locks.shape_dynamics && b.locks.texture && b.locks.noise && !b.locks.scattering);
    assert_eq!((b.mixer.wet, b.mixer.load, b.mixer.mix, b.mixer.flow, b.mixer.sample_all_layers), (0.8, 0.25, 0.4, 0.9, true));
    // brush.get reports them, and a fresh session gets the same brush from the reported JSON.
    let got = s.execute("brush.get", json!({})).unwrap();
    for (path, want) in [
        ("/spacingEnabled", json!(false)),
        ("/shapeDynamics/tiltScale", json!(1.5)),
        ("/shapeDynamics/brushProjection", json!(true)),
        ("/transfer/wetness/control", json!("penPressure")),
        ("/locks/texture", json!(true)),
        ("/mixer/sampleAllLayers", json!(true)),
        ("/mixer/load", json!(0.25)),
    ] {
        assert_eq!(got.pointer(path), Some(&want), "{path}");
    }
    let mut t = session(40, 40);
    t.execute("tools.setBrush", json!({ "brush": got })).unwrap();
    assert_eq!(*t.tools.brush, *s.tools.brush);
    // Locked sections survive picking a preset through the command.
    s.execute("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    assert!(s.tools.brush.shape_dynamics.brush_projection && s.tools.brush.locks.texture);
    // Wrong types are errors and leave the brush alone.
    let before = (*s.tools.brush).clone();
    for bad in
        [json!({"spacingEnabled": 3}), json!({"locks": {"texture": "yes"}}), json!({"mixer": {"wet": "wet"}}), json!({"shapeDynamics": {"tiltScale": []}})]
    {
        assert!(s.execute("tools.setBrush", json!({ "brush": bad })).is_err());
    }
    assert_eq!(*s.tools.brush, before);
}

#[test]
fn mixer_brush_uses_the_brush_mixer_settings() {
    // The load lasts for a length of stroke (390 px at the lowest Load), so the stroke is longer.
    let mut s = session(800, 30);
    s.execute("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    // No wet/load params: the brush's Mixer settings (a dry brush with 0 % Load) apply.
    s.execute(
        "tools.setBrush",
        json!({"brush": {"pressureSize": false, "spacing": 0.25, "mixer": {"wet": 0, "load": 0, "mix": 0}, "smoothing": {"catchUpOnEnd": true}}}),
    )
    .unwrap();
    s.execute("paint.mixerBrush", json!({"points": [[5, 15], [795, 15]], "size": 8})).unwrap();
    assert!(rgba(&s, 10, 15)[3] > 0.95 && rgba(&s, 790, 15)[3] < 0.5, "the brush's 0 % Load dries out");
    // A param still overrides the brush.
    s.execute("paint.mixerBrush", json!({"points": [[5, 5], [795, 5]], "size": 8, "load": 100})).unwrap();
    assert!(rgba(&s, 790, 5)[3] > 0.95);
}

/// A red image with an empty layer above it, a blue foreground, and a Mixer Brush that samples all
/// layers, keeps its paint along the stroke (Load 100 %) and has the automatic Load off.
fn mixer_over_red() -> Session {
    let mut s = session(200, 30);
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#0000ff"})).unwrap();
    let mixer = json!({"load": 1, "sampleAllLayers": true, "loadAfterStroke": false});
    s.execute("tools.setBrush", json!({"brush": {"pressureSize": false, "spacing": 0.25, "mixer": mixer}})).unwrap();
    s
}

fn mixer_row(s: &mut Session, y: i32) -> [f32; 4] {
    s.execute("paint.mixerBrush", json!({"points": [[5, y], [195, y]], "size": 6})).unwrap();
    rgba(s, 100, y)
}

#[test]
fn clean_brush_keeps_the_foreground_out_of_the_next_stroke() {
    let mut s = mixer_over_red();
    s.execute("brush.mixer.load", json!({})).unwrap();
    let state = s.execute("brush.mixer.clean", json!({})).unwrap();
    assert_eq!((state["reservoir"].clone(), state["pickup"].clone()), (Value::Null, Value::Null));
    let c = mixer_row(&mut s, 15);
    assert!(c[3] > 0.1 && c[0] > 0.99 && c[2] < 0.01, "the clean brush lays down only the red it picks up: {c:?}");
}

#[test]
fn the_automatic_clean_empties_the_reservoir() {
    let mut s = mixer_over_red();
    // The brush was never loaded, so the first stroke takes the foreground.
    assert!(mixer_row(&mut s, 5)[2] > 0.2);
    assert_eq!((s.tools.mixer.reservoir, s.tools.mixer.pickup), (None, None));
    let c = mixer_row(&mut s, 15);
    assert!(c[3] > 0.1 && c[2] < 0.01, "the cleaned brush lays down no blue: {c:?}");
    // With the automatic Load on as well (the default), the brush is cleaned and then refilled
    // after the stroke, so the next one starts with a full reservoir and no pickup.
    s.execute("tools.setBrush", json!({"brush": {"mixer": {"loadAfterStroke": true}}})).unwrap();
    mixer_row(&mut s, 25);
    assert_eq!((s.tools.mixer.reservoir, s.tools.mixer.amount, s.tools.mixer.pickup), (Some([0.0, 0.0, 1.0, 1.0]), 1.0, None));
}

/// #15327: with both automatic options on, a stroke after Clean Brush loaded the foreground again.
#[test]
fn clean_brush_stays_clean_after_a_stroke_with_the_automatic_load_and_clean_on() {
    let mut s = mixer_over_red();
    s.execute("tools.setBrush", json!({"brush": {"mixer": {"loadAfterStroke": true, "cleanAfterStroke": true}}})).unwrap();
    s.execute("brush.mixer.load", json!({})).unwrap();
    s.execute("brush.mixer.clean", json!({})).unwrap();
    assert_eq!(s.tools.mixer.next_load(s.tools.foreground), None);
    for y in [5, 15] {
        let c = mixer_row(&mut s, y);
        assert!(c[3] > 0.1 && c[2] < 0.01, "the clean brush lays down no blue: {c:?}");
        assert_eq!(s.tools.mixer.next_load(s.tools.foreground), None, "the swatch stays empty after the stroke");
    }
    // Load Brush brings the automatic Load back.
    s.execute("brush.mixer.load", json!({})).unwrap();
    assert!(mixer_row(&mut s, 25)[2] > 0.2);
    assert_eq!(s.tools.mixer.next_load(s.tools.foreground), Some([0.0, 0.0, 1.0, 1.0]));
}

#[test]
fn load_brush_after_a_clean_paints_the_foreground_again() {
    let mut s = mixer_over_red();
    s.execute("brush.mixer.clean", json!({})).unwrap();
    assert!(mixer_row(&mut s, 5)[2] < 0.01);
    let state = s.execute("brush.mixer.load", json!({})).unwrap();
    assert_eq!(state["reservoir"], json!([0.0, 0.0, 1.0, 1.0]));
    assert!(mixer_row(&mut s, 15)[2] > 0.2, "the loaded brush paints blue");
    // A color param loads that color instead of the foreground, and the next stroke paints it.
    s.execute("brush.mixer.load", json!({"color": [0.0, 1.0, 0.0]})).unwrap();
    assert_eq!((s.tools.mixer.reservoir, s.tools.mixer.amount), (Some([0.0, 1.0, 0.0, 1.0]), 1.0));
    assert_eq!(s.tools.mixer.next_load(s.tools.foreground), Some([0.0, 1.0, 0.0, 1.0]));
    let c = mixer_row(&mut s, 25);
    assert!(c[1] > 0.2 && c[2] < 0.01, "the stroke paints the loaded green, not the blue foreground: {c:?}");
}

#[test]
fn with_the_automatic_load_off_a_new_foreground_loads_at_the_next_stroke() {
    let mut s = mixer_over_red();
    assert!(mixer_row(&mut s, 5)[2] > 0.2);
    s.execute("tools.setColors", json!({"foreground": "#00ff00"})).unwrap();
    let c = mixer_row(&mut s, 15);
    assert!(c[1] > 0.2, "the new foreground is loaded: {c:?}");
    // The automatic Clean emptied it again, and the foreground did not change.
    let c = mixer_row(&mut s, 25);
    assert!(c[3] > 0.1 && c[1] < 0.01 && c[2] < 0.01, "{c:?}");
}

#[test]
fn load_and_clean_brush_refuse_bad_params_and_keep_the_paint() {
    let mut s = mixer_over_red();
    s.execute("brush.mixer.load", json!({"color": "#336699"})).unwrap();
    let before = s.tools.mixer.clone();
    for bad in [
        json!({"color": 5}),
        json!({"color": "#zz0000"}),
        json!({"color": "#ff"}),
        json!({"color": [2, 0, 0]}),
        json!({"color": [0, 0]}),
        json!({"color": [0, 0, 0, 0, 0]}),
        json!({"color": {"r": 1}}),
        json!({"color": ["a", 0, 0]}),
    ] {
        assert!(s.execute("brush.mixer.load", bad.clone()).is_err(), "{bad}");
        assert_eq!(s.tools.mixer, before, "{bad}");
    }
    // Clean Brush takes no params: anything extra is refused (#7596), without a document too.
    let mut empty = crate::session();
    assert!(empty.execute("brush.mixer.clean", json!({"color": [], "junk": {"x": null}})).is_err());
    empty.execute("brush.mixer.clean", json!({})).unwrap();
    empty.execute("brush.mixer.load", json!({"color": null})).unwrap();
    assert_eq!(empty.tools.mixer.reservoir, Some(empty.tools.foreground));
}

#[test]
fn coalesced_set_brush_calls_journal_once_per_gesture() {
    let mut s = session(20, 20);
    let n = s.journal.len();
    for k in 1..=10 {
        s.execute("tools.setBrush", json!({"brush": {"opacity": k as f32 / 20.0}, "coalesce": "bar:1"})).unwrap();
        s.execute("brush.get", json!({})).unwrap();
    }
    s.execute("tools.setBrush", json!({"brush": {"shapeDynamics": {"tiltScale": 0.5}}, "coalesce": "bar:1"})).unwrap();
    assert_eq!(s.journal.len(), n + 1, "one gesture, one entry");
    let (id, p) = s.journal.last().unwrap();
    assert_eq!(id, "tools.setBrush");
    assert_eq!(p["brush"], json!({"opacity": 0.5, "shapeDynamics": {"tiltScale": 0.5}}));
    // A new gesture is a new entry; so is an uncoalesced call.
    s.execute("tools.setBrush", json!({"brush": {"flow": 0.5}, "coalesce": "bar:2"})).unwrap();
    s.execute("tools.setBrush", json!({"brush": {"flow": 0.4}, "coalesce": "bar:2"})).unwrap();
    s.execute("tools.setBrush", json!({"brush": {"size": 33}})).unwrap();
    assert_eq!(s.journal.len(), n + 3);
    // Another command in between ends the gesture.
    s.execute("tools.setBrush", json!({"brush": {"size": 34}, "coalesce": "bar:3"})).unwrap();
    s.execute("paint.stroke", json!({"points": [[2, 2], [10, 10]]})).unwrap();
    s.execute("tools.setBrush", json!({"brush": {"size": 35}, "coalesce": "bar:3"})).unwrap();
    assert_eq!(s.journal.len(), n + 6);
    // Replay gives the same brush.
    let mut t = session(20, 20);
    for (id, p) in s.journal.iter().skip(1) {
        t.execute(id, p.clone()).unwrap();
    }
    assert_eq!(*t.tools.brush, *s.tools.brush);
}

/// A Scatter amount beyond the 1000 % maximum (the issue's 1e38, just above the maximum, or one
/// that only fits as infinity) is rejected naming the value, before the session brush changes, by
/// `tools.setBrush` and by a stroke's own brush patch; the maximum itself and an ordinary amount
/// above 100 % still paint (#977).
#[test]
fn out_of_range_scatter_is_rejected_and_the_maximum_still_paints() {
    let new = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s
    };
    let scatter = |j: f64| json!({"scattering": {"enabled": true, "bothAxes": true, "scatter": {"jitter": j}}});
    let dual = |j: f64| json!({"dualBrush": {"enabled": true, "bothAxes": true, "size": 6, "scatter": j}});
    let stroke = json!({"points": [[10, 10]]});
    for (j, shown) in [(1e38, "1e38"), (10.01, "10.01"), (1e39, "inf"), (-1.0, "-1.0")] {
        for (patch, what) in [(scatter(j), "scatter"), (dual(j), "dual brush scatter")] {
            let mut s = new();
            let before = (*s.tools.brush).clone();
            let err = s.execute("tools.setBrush", json!({ "brush": patch.clone() })).unwrap_err();
            let msg = err.to_string();
            assert!(matches!(err, EngineError::BadParams { .. }) && msg.contains(what) && msg.contains(shown), "{j}: {msg}");
            assert_eq!(*s.tools.brush, before, "a rejected scatter must not change the session brush");
            let (doc, revision) = (s.active().unwrap().doc.clone(), s.active().unwrap().revision);
            let err = paint_stroke(&mut s, &json!({"points": [[10, 10]], "brush": patch})).unwrap_err();
            assert!(matches!(err, EngineError::BadParams { .. }) && err.to_string().contains(shown), "{j}: {err}");
            assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc) && s.active().unwrap().revision == revision);
        }
    }
    // The issue's repro, end to end: a stroke after the rejected update still paints normally.
    let mut s = new();
    assert!(s.execute("tools.setBrush", json!({ "brush": scatter(1e38) })).is_err());
    assert!(s.execute("paint.stroke", stroke.clone()).is_ok());
    // The maximum (1000 %) is accepted and paints a finite, well-formed dab.
    for (patch, primary_on_canvas) in [(scatter(10.0), false), (dual(10.0), true)] {
        let mut s = new();
        s.execute("tools.setBrush", json!({ "brush": patch })).unwrap();
        let r = s.execute("paint.stroke", stroke.clone()).unwrap();
        let d: Vec<i64> = r["damage"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
        // A dab scattered clear of the canvas is not rasterized, so its damage is empty. The dual
        // brush scatters only its own tip: the primary dab stays on the canvas and always paints.
        let off_canvas = !primary_on_canvas && d[2] == 0 && d[3] == 0;
        assert!(off_canvas || (d[0].abs() < 1000 && d[1].abs() < 1000 && d[2] > 0 && d[3] > 0), "{r}");
    }
    // Control: 200 % scatter paints where it did before the cap (the soft default tip reaches a
    // little past its radius), on a canvas that holds the whole dab: paint ends at its edge.
    let mut s = session(64, 64);
    s.execute("tools.setBrush", json!({ "brush": scatter(2.0) })).unwrap();
    assert_eq!(s.execute("paint.stroke", stroke).unwrap(), json!({"damage": [15, 12, 27, 27]}));
}

#[test]
fn strokes_convert_through_the_documents_cmyk_profile() {
    // A synthetic uncoated-like profile: heavier dot gain than the built-in coated CMYK (whose
    // params are the defaults here), so painted ink differs from the default conversion. The
    // compositors and composite exports enter the document's space; the stroke must too (#583).
    let profile = craft_cms::synth::cmyk_profile(&craft_cms::synth::CmykParams {
        description: "Stroke Test Uncoated".into(),
        tvi: [0.26, 0.26, 0.26, 0.3],
        grid_a2b: 5,
        grid_b2a: 9,
        ..Default::default()
    })
    .unwrap()
    .to_bytes();
    let cmyk_session = |tagged: bool| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 32, "mode": "cmyk", "background": "white"})).unwrap();
        if tagged {
            s.edit("icc", |doc, _| {
                doc.icc_profile = Some(profile.clone());
                Ok(())
            })
            .unwrap();
        }
        s
    };
    let params = json!({"points": [[4, 16], [28, 16]], "size": 8, "hardness": 1, "opacity": 1, "flow": 1, "color": "#cc3366", "smoothing": 0});
    let mut s = cmyk_session(true);
    // The live preview enters the same space, so it commits the pixels it shows.
    let mut live =
        LiveStroke::begin(&s, &json!({"points": [[4, 16]], "size": 8, "hardness": 1, "opacity": 1, "flow": 1, "color": "#cc3366", "smoothing": 0})).unwrap();
    live.push(&[StrokePoint::new(28.0, 16.0, 1.0)]).unwrap();
    let mut commit = params.clone();
    commit["seed"] = json!(live.seed);
    s.execute("paint.stroke", commit).unwrap();
    let shown = live.doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().clone();
    assert!(same_pixels(&shown, &surface(&s), Rect::new(0, 0, 32, 32)), "the preview commits the pixels it shows");
    // The stroke's ink differs from the same stroke without the embedded profile.
    let ink = |surf: &Surface| surf.read_region(Rect::new(15, 16, 17, 18));
    let tagged = ink(&surface(&s));
    let mut plain = cmyk_session(false);
    plain.execute("paint.stroke", params).unwrap();
    let untagged = ink(&surface(&plain));
    assert!(tagged != untagged, "the document's CMYK profile must convert the painted ink: {tagged:?} vs {untagged:?}");
}

/// A live stroke over `pts` (pushed in chunks, as the canvas does) and its commit params.
fn live_and_commit(s: &Session, cmd: &str, base: Value, pts: &[[f64; 3]]) -> (LiveStroke, Value) {
    let mut p = base;
    p["points"] = json!([pts[0]]);
    let mut live = LiveStroke::begin_with(s, cmd, &p).unwrap();
    for c in pts[1..].chunks(2) {
        // Match the command's axis-presence semantics, including omitted rotation.
        let sp = parse_points(&json!({"points": c}), cmd).unwrap();
        live.push(&sp).unwrap();
    }
    p["points"] = json!(pts);
    p["seed"] = json!(live.seed);
    (live, p)
}

#[test]
fn a_commit_takes_the_live_strokes_pixels_and_they_equal_a_fresh_render() {
    let pts = [[10.0, 50.0, 1.0], [60.0, 30.0, 0.7], [120.0, 60.0, 0.9], [180.0, 40.0, 0.4], [150.0, 80.0, 1.0]];
    for (cmd, base) in [
        ("paint.stroke", json!({"brush": {"size": 18, "hardness": 0.0, "flow": 0.5}, "smoothing": 0.5, "target": "pixels"})),
        ("paint.stroke", json!({"preset": "Spatter", "smoothing": 0.0, "target": "pixels"})),
        ("paint.stroke", json!({"brush": {"size": 12}, "erase": true, "target": "pixels"})),
        ("paint.pencil", json!({"smoothing": 0.0})),
    ] {
        let mut s = session(200, 100);
        let (live, p) = live_and_commit(&s, cmd, base.clone(), &pts);
        let steps = s.active().unwrap().history.past_len();
        s.offer_live_stroke(live).unwrap();
        let r = s.execute(cmd, p.clone()).unwrap();
        s.clear_live_stroke();
        assert_eq!(r["fromLive"], true, "{cmd} {base}: the commit took the live pixels");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one undo step");
        // The journal's replay renders from scratch and must give the same pixels.
        let mut fresh = session(200, 100);
        let r = fresh.execute(cmd, p).unwrap();
        assert!(r.get("fromLive").is_none());
        assert!(same_pixels(&surface(&s), &surface(&fresh), Rect::new(0, 0, 200, 100)), "{cmd} {base}");
        // Undo restores the pre-stroke pixels.
        s.undo();
        assert!(same_pixels(&surface(&s), &surface(&session(200, 100)), Rect::new(0, 0, 200, 100)));
    }
}

#[test]
fn colour_channel_live_strokes_preserve_native_samples_and_match_replay() {
    use crate::channel_cmds::ChannelTarget;
    use photocraft_color::{Color, ColorMode, SampleType};
    use photocraft_doc::{Document, LayerContent, Size};
    let points = [[12.0, 25.0, 1.0], [110.0, 50.0, 0.6], [252.0, 30.0, 1.0], [290.0, 45.0, 0.8]];
    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for k in 0..mode.color_channels() {
                for (cmd, selected) in [("paint.stroke", false), ("paint.stroke", true), ("paint.pencil", true)] {
                    let mut doc = Document::with_background("paint channels", Size::new(320, 80), mode, depth, Color::WHITE);
                    let fmt = doc.pixel_format();
                    let mut pixels = Surface::new(fmt);
                    for y in 0..80 {
                        for x in 0..320 {
                            let mut p: Vec<f32> = (0..fmt.channels()).map(|c| ((x + y + c as i32) % 19) as f32 / 24.0).collect();
                            // Untargeted signed/HDR colour and non-opaque alpha must survive bit for bit.
                            if depth == SampleType::F32 {
                                for (c, v) in p.iter_mut().enumerate().take(mode.color_channels()) {
                                    if c != k {
                                        *v = if c % 2 == 0 { -0.75 } else { 3.5 };
                                    }
                                }
                            }
                            *p.last_mut().unwrap() = 0.625;
                            pixels.write_pixel(x, y, &p);
                        }
                    }
                    doc.layers[0].content = LayerContent::Raster(pixels);
                    let mut s = crate::session();
                    s.add_document(doc, None);
                    if selected {
                        s.execute("select.rect", json!({"x":20,"y":10,"width":260,"height":55})).unwrap();
                        s.execute("select.modify.feather", json!({"radius":4})).unwrap();
                        s.execute("paint.setSymmetry", json!({"mode":"vertical","center":[160,40]})).unwrap();
                    }
                    s.execute("channel.target", json!({"channel":{"color":k}})).unwrap();
                    let original = s.active().unwrap().doc.clone();
                    let before = surface(&s).try_to_interleaved(original.bounds()).unwrap();
                    let base = json!({"points":[points[0]],"color":"#ffffff","seed":17,"target":{"color":k},
                        "brush":{"size":14,"hardness":0.3,"pressureSize":true,"smoothing":{"amount":if selected {0.3} else {0.0}}}});
                    let mut live = LiveStroke::begin_with(&s, cmd, &base).unwrap();
                    let mut params = base;
                    for n in 1..points.len() {
                        let q = points[n];
                        live.push(&[StrokePoint::new(q[0], q[1], q[2] as f32)]).unwrap();
                        params["points"] = json!(&points[..=n]);
                        params["seed"] = json!(live.seed);
                        let preview = live.doc.layers[0].surface().unwrap().try_to_interleaved(original.bounds()).unwrap();
                        for (a, b) in preview.chunks_exact(fmt.bytes_per_pixel()).zip(before.chunks_exact(fmt.bytes_per_pixel())) {
                            for c in 0..fmt.channels() {
                                if c != k {
                                    let r = c * depth.bytes()..(c + 1) * depth.bytes();
                                    assert_eq!(a[r.clone()], b[r], "{mode:?}/{depth:?}/{k}/{cmd}/{selected}: native component {c}");
                                }
                            }
                        }
                        let mut replay = crate::session();
                        replay.add_document((*original).clone(), None);
                        replay.active_mut().unwrap().channel_view.target = ChannelTarget::Color(k);
                        replay.active_mut().unwrap().symmetry = s.active().unwrap().symmetry.clone();
                        replay.execute(cmd, params.clone()).unwrap();
                        assert_eq!(
                            preview,
                            surface(&replay).try_to_interleaved(original.bounds()).unwrap(),
                            "{mode:?}/{depth:?}/{k}/{cmd}/{selected}: each live update matches replay"
                        );
                        assert!(std::sync::Arc::ptr_eq(&original, &s.active().unwrap().doc));
                    }
                    let preview = live.doc.layers[0].surface().unwrap().try_to_interleaved(original.bounds()).unwrap();
                    assert_ne!(preview, before, "targeted component changed");
                    let history = s.active().unwrap().history.past_len();
                    s.offer_live_stroke(live).unwrap();
                    assert_eq!(s.execute(cmd, params).unwrap()["fromLive"], true);
                    assert_eq!(surface(&s).try_to_interleaved(original.bounds()).unwrap(), preview);
                    assert_eq!(s.active().unwrap().history.past_len(), history + 1);
                    s.undo();
                    assert_eq!(surface(&s).try_to_interleaved(original.bounds()).unwrap(), before);
                    s.redo();
                    assert_eq!(surface(&s).try_to_interleaved(original.bounds()).unwrap(), preview);
                }
            }
        }
    }
}

#[test]
fn colour_channel_live_offer_cannot_be_reused_for_a_different_component() {
    use crate::channel_cmds::ChannelTarget;
    let mut s = session(80, 40);
    s.active_mut().unwrap().channel_view.target = ChannelTarget::Color(1);
    let (live, p) = live_and_commit(&s, "paint.stroke", json!({"size":8,"color":"#ffffff"}), &[[10.0, 20.0, 1.0], [70.0, 20.0, 1.0]]);
    s.offer_live_stroke(live).unwrap();
    // Simulate a target change without a document revision, so matching must check the component.
    s.active_mut().unwrap().channel_view.target = ChannelTarget::Color(0);
    let result = s.execute("paint.stroke", p).unwrap();
    assert!(result.get("fromLive").is_none());
    assert_eq!(surface(&s).pixel(40, 20), vec![1.0, 0.0, 0.0, 0.0]);
}

#[test]
fn colour_channel_restore_rejects_bad_indices_and_allocation_failures_transactionally() {
    let mut s = session(80, 40);
    s.execute("channel.target", json!({"channel":"green"})).unwrap();
    let original = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    crate::allocation::fail_next_for_test();
    assert!(LiveStroke::begin(&s, &json!({"points":[[20,20]],"size":8})).is_err());
    assert!(std::sync::Arc::ptr_eq(&original, &s.active().unwrap().doc));
    crate::allocation::fail_next_for_test();
    assert!(s.execute("paint.stroke", json!({"points":[[20,20]],"size":8})).is_err());
    assert!(std::sync::Arc::ptr_eq(&original, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    let old = surface(&s);
    let mut new = old.clone();
    assert!(
        crate::color_channels::ColorChannels::from_indices([usize::MAX], old.format().mode.color_channels())
            .and_then(|colors| crate::color_channels::restrict_region(&old, &mut new, colors, Rect::new(0, 0, 1, 1)))
            .is_err()
    );
    assert_eq!(new, old);
}

#[test]
fn an_offer_that_does_not_match_the_commit_is_ignored() {
    let pts = [[10.0, 50.0, 1.0], [60.0, 30.0, 0.7], [120.0, 60.0, 0.9]];
    let base = json!({"brush": {"size": 10}, "smoothing": 0.0, "target": "pixels"});
    // Different points.
    let mut s = session(200, 100);
    let (live, mut p) = live_and_commit(&s, "paint.stroke", base.clone(), &pts);
    p["points"] = json!([[10.0, 50.0, 1.0], [190.0, 90.0, 1.0]]);
    s.offer_live_stroke(live).unwrap();
    let r = s.execute("paint.stroke", p.clone()).unwrap();
    s.clear_live_stroke();
    assert!(r.get("fromLive").is_none());
    let mut fresh = session(200, 100);
    fresh.execute("paint.stroke", p).unwrap();
    assert!(same_pixels(&surface(&s), &surface(&fresh), Rect::new(0, 0, 200, 100)));
    // The document changed after the stroke began.
    let mut s = session(200, 100);
    let (live, p) = live_and_commit(&s, "paint.stroke", base.clone(), &pts);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.offer_live_stroke(live).unwrap();
    let r = s.execute("paint.stroke", p).unwrap();
    s.clear_live_stroke();
    assert!(r.get("fromLive").is_none(), "a stale offer is never used");
    // Another command leaves an offer untaken, and a later unrelated stroke can't use it.
    let mut s = session(200, 100);
    let (live, _) = live_and_commit(&s, "paint.stroke", base.clone(), &pts);
    s.offer_live_stroke(live).unwrap();
    let mut other = base;
    other["points"] = json!([[5.0, 5.0, 1.0], [40.0, 5.0, 1.0]]);
    let r = s.execute("paint.stroke", other).unwrap();
    assert!(r.get("fromLive").is_none());
}

#[test]
fn set_brush_takes_a_per_dynamic_curve_and_a_patch_resets_it() {
    let mut s = session(20, 20);
    let curve = json!([[0.0, 0.0], [0.5, 0.2], [1.0, 1.0]]);
    s.execute("tools.setBrush", json!({"shapeDynamics": {"enabled": true, "size": {"control": "penPressure", "curve": curve}}})).unwrap();
    let with = (*s.tools.brush).clone();
    assert_eq!(with.shape_dynamics.size.curve.points(), vec![[0.0, 0.0], [0.5, 0.2], [1.0, 1.0]]);
    assert!(with.transfer.opacity.curve.is_linear(), "other dynamics keep their own curve");
    // The panel's diff back to linear is a real patch, and applying it restores the linear curve.
    let mut linear = with.clone();
    linear.shape_dynamics.size.curve = photocraft_paint::ResponseCurve::LINEAR;
    let patch = brush_patch(&with, &linear);
    assert_eq!(patch["shapeDynamics"]["size"]["curve"], json!([[0.0, 0.0], [1.0, 1.0]]));
    s.execute("tools.setBrush", patch).unwrap();
    assert!(s.tools.brush.shape_dynamics.size.curve.is_linear());
}

#[test]
fn last_brush_is_remembered_when_the_revision_moves_only() {
    let mut s = session(8, 8);
    restore_brush(&mut s);
    // A restore is already in the preferences: nothing to write, no clone or serialise.
    s.prefs.edit(|p| p.last_brush = json!("sentinel"));
    remember_brush(&mut s);
    assert_eq!(s.prefs().last_brush, json!("sentinel"), "an unchanged brush must not serialise");
    s.execute("tools.setBrush", json!({"size": 23})).unwrap();
    assert!(s.tools.brush_rev > s.tools.brush_saved_rev);
    remember_brush(&mut s);
    assert_eq!(s.prefs().last_brush["brush"]["size"].as_f64(), Some(23.0));
    assert_eq!(s.tools.brush_saved_rev, s.tools.brush_rev, "the revision is marked saved");
    // Revision unchanged: even a hand-written value stays (the gate is a counter compare).
    s.prefs.edit(|p| p.last_brush = json!("sentinel"));
    remember_brush(&mut s);
    assert_eq!(s.prefs().last_brush, json!("sentinel"));
}

#[test]
fn rejected_brush_changes_do_not_move_the_revision() {
    let mut s = session(8, 8);
    let rev = s.tools.brush_rev;
    assert!(s.execute("tools.setBrush", json!({"size": "big"})).is_err());
    assert_eq!(s.tools.brush_rev, rev, "a rejected brush leaves no change behind");
    s.execute("tools.setBrush", json!({"size": 31})).unwrap();
    assert!(s.tools.brush_rev > rev);
}

#[test]
fn the_revision_tracks_the_picked_preset_too() {
    let mut s = session(8, 8);
    s.execute("tools.setBrush", json!({"preset": "Hard Round"})).unwrap();
    let rev = s.tools.brush_rev;
    s.execute("brush.presets.setCurrent", json!({"name": "Soft Round"})).unwrap();
    assert!(s.tools.brush_rev > rev, "the remembered preset name follows the picked preset");
    remember_brush(&mut s);
    assert_eq!(s.prefs().last_brush["preset"].as_str(), Some("Soft Round"));
}

#[test]
fn the_remembered_brush_restores_at_launch() {
    let mut s = session(8, 8);
    s.execute("tools.setBrush", json!({"preset": "Hard Round", "size": 44, "hardness": 0.3})).unwrap();
    remember_brush(&mut s);
    let stored = s.prefs().last_brush.clone();
    assert_eq!(stored["preset"].as_str(), Some("Hard Round"));
    let mut t = crate::session();
    assert_ne!(t.tools.brush.size, 44.0, "a fresh session starts on the default brush");
    t.prefs.edit(|p| p.last_brush = stored);
    restore_brush(&mut t);
    assert_eq!(t.tools.brush.size, 44.0);
    assert_eq!(t.tools.brush.hardness, 0.3);
    assert_eq!(t.tools.current_preset.as_deref(), Some("Hard Round"));
    assert_eq!(t.tools.brush_saved_rev, t.tools.brush_rev, "the restored value is already stored");
    // A malformed remembered brush keeps the default (never an error, never a panic).
    let mut bad = crate::session();
    bad.prefs.edit(|p| p.last_brush = json!({"brush": {"size": "huge"}}));
    restore_brush(&mut bad);
    assert_eq!(bad.tools.brush.size, crate::session().tools.brush.size);
}

/// #6212: a remembered brush reads back clamped to its controls' ranges; one that fails the
/// `tools.setBrush` checks, or isn't a brush at all, doesn't read back.
#[test]
fn restored_brush_settings_are_clamped_or_rejected() {
    let s = crate::session();
    let b = restored_settings(&s, &json!({"size": -4.0, "opacity": 7.0, "flow": -1.0, "hardness": 0.25, "smoothing": {"amount": 9.0}})).unwrap();
    assert_eq!((b.size, b.opacity, b.flow, b.hardness, b.smoothing.amount), (1.0, 1.0, 0.0, 0.25, 1.0));
    let round = restored_settings(&s, &remembered_settings(&b).unwrap()).unwrap();
    assert_eq!(round, b, "a remembered brush reads back as it was");
    let low = restored_settings(&s, &json!({"spacing": 0.0})).unwrap();
    assert!(low.spacing > 0.0, "a spacing remembered below its range reads back at the minimum");
    let dual = restored_settings(&s, &json!({"dualBrush": {"enabled": true, "spacing": 0.0, "size": 0.0}})).unwrap();
    assert!(dual.dual_brush.enabled && dual.dual_brush.spacing > 0.0 && dual.dual_brush.size > 0.0, "a dual tip remembered below its range reads back lifted");
    for bad in [json!({"spacing": 99999}), json!({"size": 1e30}), json!({"size": "big"}), json!(null), json!([1]), json!("brush")] {
        assert!(restored_settings(&s, &bad).is_none(), "{bad}");
    }
}

/// #11812: a brush remembered at 0 % opacity (saved before the 1 % floor) reads back at 1 %, the
/// value its options-bar field shows, so it paints instead of laying down nothing.
#[test]
fn restored_brush_opacity_floors_at_one_percent() {
    let s = crate::session();
    for opacity in [0.0, -1.0, 0.004] {
        let b = restored_settings(&s, &json!({"opacity": opacity})).unwrap();
        assert_eq!(b.opacity, 0.01, "{opacity}");
    }
    assert_eq!(restored_settings(&s, &json!({"opacity": 0.37})).unwrap().opacity, 0.37, "values above the floor are kept");
    let mut t = crate::session();
    t.prefs.edit(|p| p.last_brush = json!({"brush": {"opacity": 0.0}}));
    restore_brush(&mut t);
    assert_eq!(t.tools.brush.opacity, 0.01, "the remembered session brush");
}

#[test]
fn remembered_brushes_never_embed_large_bitmaps() {
    use std::sync::Arc;
    let big = GrayTile::from_fn(PREVIEW_SIDE + 1, 8, |_, _| 1.0);
    assert!(ref_tip(&TipShape::Sampled(big)).is_none(), "a big sampled tip cannot be embedded");
    let small = GrayTile::from_fn(8, 8, |_, _| 1.0);
    assert!(ref_tip(&TipShape::Sampled(small.clone())).is_some(), "small tiles embed");
    let stored =
        StoredTile { key: "k".into(), width: 300, height: 200, preview: Arc::new(small), full: Some(Arc::new(GrayTile::from_fn(300, 200, |_, _| 1.0))) };
    let t = ref_tip(&TipShape::Stored(stored)).expect("stored tips are remembered as references");
    assert!(matches!(t, TipShape::Stored(r) if r.full.is_none()), "a loaded full bitmap is dropped");
    assert!(ref_pattern(&Pattern::Tile(GrayTile::from_fn(PREVIEW_SIDE + 1, 4, |_, _| 1.0))).is_none());
}

/// Photoshop's Clear painting mode (#3439): a Brush or Pencil stroke in `"mode": "clear"` erases
/// with that brush, and History still names the tool rather than the Eraser.
#[test]
fn clear_mode_erases_with_the_brush_or_pencil() {
    for (cmd, label) in [("paint.stroke", "Brush Tool"), ("paint.pencil", "Pencil")] {
        let mut s = session(40, 20);
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute(cmd, json!({"points": [[2, 10], [38, 10]], "size": 6, "mode": "clear", "brush": {"hardness": 1.0}})).unwrap();
        assert_eq!(rgba(&s, 20, 10)[3], 0.0, "{cmd}: cleared to transparency");
        assert_eq!(rgba(&s, 20, 2), [1.0, 0.0, 0.0, 1.0], "{cmd}: untouched pixels stay");
        assert_eq!(s.active().unwrap().history.undo_label(), Some(label), "{cmd}");
    }
}

#[test]
fn behind_brush_and_pencil_preserve_foreground_and_round_trip_history() {
    for cmd in ["paint.stroke", "paint.pencil"] {
        let mut s = session(40, 20);
        s.execute(cmd, json!({"points": [[10, 10]], "size": 6, "color": "#ff0000", "hardness": 1.0})).unwrap();
        let before = surface(&s);
        s.execute(cmd, json!({"points": [[2, 10], [38, 10]], "size": 6, "color": "#0000ff", "mode": "behind", "hardness": 1.0})).unwrap();
        assert_eq!(rgba(&s, 10, 10), [1.0, 0.0, 0.0, 1.0], "{cmd}: existing opaque paint");
        assert_eq!(rgba(&s, 25, 10), [0.0, 0.0, 1.0, 1.0], "{cmd}: transparent pixels");
        let painted = surface(&s);
        s.execute("edit.undo", json!({})).unwrap();
        assert!(same_pixels(&surface(&s), &before, Rect::new(0, 0, 40, 20)));
        s.execute("edit.redo", json!({})).unwrap();
        assert!(same_pixels(&surface(&s), &painted, Rect::new(0, 0, 40, 20)));
    }
}

/// #4344: a foreground picked as CMYK 100/0/0/0 is painted into a CMYK document as those inks by
/// the Brush and the Pencil, not as whatever its sRGB stand-in converts back to (100/28/0/17).
#[test]
fn brush_and_pencil_paint_a_cmyk_pick_with_the_picked_inks() {
    let cyan = [1.0f32, 0.0, 0.0, 0.0];
    for cmd in ["paint.stroke", "paint.pencil"] {
        let mut s = session(16, 16);
        s.execute("image.mode.cmyk", json!({})).unwrap();
        let rgb = photocraft_color::convert::cmyk_to_rgb(cyan).map(|c| c.clamp(0.0, 1.0));
        s.execute("tools.setColors", json!({"foreground": rgb, "foregroundCmyk": cyan})).unwrap();
        s.execute(cmd, json!({"points": [[8.0, 8.0]], "size": 6.0, "hardness": 1.0})).unwrap();
        let st = s.active().unwrap();
        let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        let got: Vec<f32> = surf.read_region(Rect::new(8, 8, 9, 9)).into_iter().take(4).collect();
        assert!(got.iter().zip(cyan).all(|(a, b)| (a - b).abs() < 0.02), "{cmd}: {got:?}");
    }
}

/// The `paint.stroke` result's `warnings`, as strings (an absent list reads as empty).
fn stroke_warnings(r: &Value) -> Vec<String> {
    r["warnings"].as_array().map(|w| w.iter().filter_map(|m| m.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// #8389: `spacing` multiplies the brush diameter, so `size: 150, spacing: 5` steps dabs 750 px
/// apart and a 320 px stroke gets its first dab only. The result reports that pitch and warns
/// instead of losing the rest of the stroke's coverage silently.
#[test]
fn a_stroke_shorter_than_its_dab_pitch_reports_the_pitch_and_warns() {
    let mut s = session(400, 400);
    let r = s.execute("paint.stroke", json!({"points": [[200, 40], [200, 360]], "size": 150, "spacing": 5, "color": "#ff0000"})).unwrap();
    assert_eq!(r["pitch"].as_f64(), Some(750.0), "{r}");
    let warnings = stroke_warnings(&r);
    assert_eq!(warnings.len(), 1, "{r}");
    assert!(warnings[0].contains("750") && warnings[0].contains("320"), "names the pitch and the path length: {r}");
    // Only the first dab landed: the far end of the stroke is untouched.
    assert_eq!(rgba(&s, 200, 330)[3], 0.0);
}

/// #8389: the warning is only for strokes that lose coverage, and their result keeps its old
/// shape (no `pitch`, no `warnings`). A normal spacing, a tap (a path the first dab already
/// covers) and Spacing turned off (dabs follow the stroke's speed, so there is no pitch) all
/// paint without one.
#[test]
fn strokes_that_keep_their_coverage_do_not_warn() {
    let mut s = session(400, 400);
    let quiet = |r: &Value| r.get("pitch").is_none() && r.get("warnings").is_none();
    let r = s.execute("paint.stroke", json!({"points": [[200, 40], [200, 360]], "size": 150, "spacing": 0.25})).unwrap();
    assert!(quiet(&r), "{r}");
    let tap = s.execute("paint.stroke", json!({"points": [[100, 100], [130, 100]], "size": 150, "spacing": 5})).unwrap();
    assert!(quiet(&tap), "the first dab covers the whole path: {tap}");
    let timed = s.execute("paint.stroke", json!({"points": [[20, 20], [380, 20]], "size": 10, "spacing": 5, "brush": {"spacingEnabled": false}})).unwrap();
    assert!(quiet(&timed), "{timed}");
}

/// #8389: whether the first dab covers the path is judged by that dab's diameter, not the brush
/// size. With the default pressure sizing, a first point at pressure 0.2 makes a `size: 150` dab
/// 30 px wide, so `spacing: 5` steps 150 px and a 50 px path reaches past the dab and still warns.
#[test]
fn a_light_first_point_is_judged_by_its_own_dab_diameter() {
    let mut s = session(400, 400);
    s.execute("tools.setBrush", json!({"brush": {"pressureSize": true}})).unwrap();
    let r = s.execute("paint.stroke", json!({"points": [[100, 200, 0.2], [150, 200, 0.2]], "size": 150, "spacing": 5, "color": "#ff0000"})).unwrap();
    assert_eq!(r["pitch"].as_f64(), Some(150.0), "{r}");
    let warnings = stroke_warnings(&r);
    assert_eq!(warnings.len(), 1, "{r}");
    assert!(warnings[0].contains("30.0 px") && warnings[0].contains("150.0 px apart") && warnings[0].contains("50.0 px path"), "{r}");
}

#[test]
fn mixer_load_fills_the_reservoir_from_the_canvas_and_keeps_the_foreground() {
    let mut s = session(80, 40);
    s.execute("paint.stroke", json!({"points": [[4, 20], [60, 20]], "size": 6, "color": "#0000ff"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    // Over transparency nothing is loaded.
    let r = s.execute("paint.mixerLoad", json!({"x": 30, "y": 5})).unwrap();
    assert_eq!(r["loaded"], json!(false));
    assert!(s.tools.mixer.reservoir.is_none());
    // On the blue stroke the reservoir takes its colour; the foreground stays red.
    let r = s.execute("paint.mixerLoad", json!({"x": 30, "y": 20})).unwrap();
    assert_eq!(r["loaded"], json!(true));
    assert_eq!(s.tools.mixer.reservoir, Some([0.0, 0.0, 1.0, 1.0]));
    assert_eq!(s.tools.foreground, [1.0, 0.0, 0.0, 1.0]);
    // The next dry stroke paints the sampled blue, not the foreground.
    let brush = json!({"pressureSize": false, "spacing": 0.25});
    let dry = |y: i32, size: u32| json!({"points": [[5, y], [40, y]], "size": size, "wet": 0, "load": 100, "mix": 0, "brush": brush});
    s.execute("paint.mixerBrush", dry(30, 8)).unwrap();
    assert_eq!(rgba(&s, 20, 30), [0.0, 0.0, 1.0, 1.0]);
    // A new foreground colour takes the reservoir back.
    s.execute("tools.setColors", json!({"foreground": "#00ff00"})).unwrap();
    s.execute("paint.mixerBrush", dry(36, 4)).unwrap();
    assert_eq!(rgba(&s, 20, 36), [0.0, 1.0, 0.0, 1.0]);
    // Bad coordinates are an error, not a panic, and leave the reservoir, the foreground and the
    // document untouched.
    let (mixer, foreground) = (s.tools.mixer.clone(), s.tools.foreground);
    let revision = s.active().unwrap().revision;
    assert!(s.execute("paint.mixerLoad", json!({"x": "a", "y": 1})).is_err());
    assert_eq!(s.tools.mixer, mixer);
    assert_eq!(s.tools.foreground, foreground);
    assert_eq!(s.active().unwrap().revision, revision);
}

#[test]
fn retained_paint_captures_the_complete_colour_set_and_layer() {
    let mut s = session(80, 40);
    s.execute("channel.target", json!({"colors":[0,2]})).unwrap();
    let (live, mut params) = live_and_commit(&s, "paint.stroke", json!({"size":8,"color":"#ffffff"}), &[[10.0, 20.0, 1.0], [70.0, 20.0, 1.0]]);
    let offer = live.into_commit().unwrap();
    params["target"] = json!({"colors":[0,2]});
    let points = parse_points(&params, "paint.stroke").unwrap();
    assert!(offer.matches(&s, "paint.stroke", &params, &points));
    let first = s.active().unwrap().active_layer.unwrap();
    s.active_mut().unwrap().set_active_layer(Some(photocraft_doc::LayerId(u64::MAX)));
    assert!(!offer.matches(&s, "paint.stroke", &params, &points));
    s.active_mut().unwrap().set_active_layer(Some(first));
    params["target"] = json!({"colors":[0,1]});
    assert!(!offer.matches(&s, "paint.stroke", &params, &points));
}

/// The review on #9644: a soft 2048 px stroke along the diagonal whose input points pass the point
/// estimate (6956 x 6956 px) but whose dab rectangles render over 8192 x 8192 px (a soft tip reaches
/// further than half its size), which `apply_dab_stroke` would read and clone whole. That is still
/// inside the paint crate's own 4 GiB working-copy budget, so only the pixel budget refuses it. Color
/// Replacement and the Background Eraser refuse it up front, document untouched; a stroke that fits
/// still paints.
#[test]
fn color_replacement_and_background_eraser_refuse_a_stroke_whose_dabs_render_too_large() {
    let mut s = session(64, 64);
    let points: Vec<[u32; 2]> = (0..=4900).step_by(500).chain([4900]).map(|v| [v, v]).collect();
    for cmd in ["paint.colorReplacement", "paint.backgroundEraser"] {
        let steps = s.active().unwrap().history.past_len();
        let params = json!({"points": points, "size": 2048, "hardness": 0});
        let err = s.execute(cmd, params).unwrap_err().to_string();
        assert!(err.contains("stroke too large"), "{cmd}: {err}");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{cmd} leaves History alone");
        s.execute(cmd, json!({"points": [[8, 8], [40, 40]], "size": 8, "hardness": 50})).unwrap_or_else(|e| panic!("{cmd}: a normal stroke must paint: {e}"));
    }
}

/// Picking a preset whose stored tip file can no longer be read fails with the tip's name and
/// leaves the current brush as it was.
#[test]
fn picking_a_preset_whose_tip_file_is_broken_keeps_the_current_brush() {
    use crate::preset_store::{MemBackend, PresetBackend, TIP_EXT, TIPS_DIR, open};
    let store = MemBackend::default();
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(store.clone())));
    // A 16-bit tip: the store keeps an 8-bit preview beside it, so the preset still opens when the
    // full tip's file is broken, and the tip fails only when it is loaded.
    let data = (0..81u32).map(|i| (i.wrapping_mul(2654435761).wrapping_add(2) >> 16) as u16).collect();
    let tip = GrayTile { width: 9, height: 9, data };
    let brush = BrushSettings { size: 42.0, tip: TipShape::Sampled(tip).into(), ..Default::default() };
    let preset = BrushPreset { name: "Lost".into(), brush, builtin: false, group: "Broken tip".into(), folder: Vec::new(), captures: Default::default() };
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(preset);
    s.brush_presets_changed();
    s.sync_preset_store();
    // The sync keeps a preview in the preset and the full tip in its own file.
    let TipShape::Stored(stored) = &*photocraft_paint::presets::find(&s.tools.presets, "Lost").unwrap().brush.tip else { panic!("the tip is stored") };
    let key = stored.key.clone();
    let tip_file = format!("{TIPS_DIR}/{key}.{TIP_EXT}");
    store.write(&tip_file, b"PCTIP1\x10garbage").unwrap();

    // A new session lists the preset; its tip is read only when the preset is picked (#1843).
    let mut t = crate::session();
    t.attach_preset_store(open(Box::new(store)));
    let before = (*t.tools.brush).clone();
    let err = t.execute("tools.setBrush", json!({"preset": "Lost"})).unwrap_err().to_string();
    assert!(err.contains(&key), "{err}");
    assert_eq!(*t.tools.brush, before, "a failed pick leaves the brush alone");

    // A tip grid's click names the preset before it sets the brush.
    let current = t.tools.current_preset.clone();
    assert!(t.execute("brush.presets.setCurrent", json!({"name": "Lost"})).is_err());
    assert_eq!(t.tools.current_preset, current, "nor does it become the current preset");

    // The click copies the tip alone, so a texture or dual tip that can't be loaded does not matter.
    let lib = std::sync::Arc::make_mut(&mut *t.tools.presets);
    let lost = lib.iter_mut().find(|p| p.name == "Lost").unwrap();
    lost.brush.dual_brush.tip = std::mem::replace(&mut *lost.brush.tip, TipShape::Round);
    t.execute("brush.presets.setCurrent", json!({"name": "Lost"})).unwrap();
    assert_eq!(t.tools.current_preset.as_deref(), Some("Lost"));
}

#[test]
fn pose_pressure_uses_missing_command_pressure_but_preserves_explicit_one() {
    let render = |points, override_pressure| {
        let mut s = session(160, 80);
        s.execute(
            "paint.stroke",
            json!({
                "points": points, "size": 30, "color": "#000000", "seed": 17,
                "brush": {"hardness": 1, "spacing": 1.5, "pressureSize": false,
                    "smoothing": {"enabled": false},
                    "shapeDynamics": {"enabled": true, "size": {"control": "penPressure"}},
                    "pose": {"enabled": true, "pressure": 0.5, "overridePressure": override_pressure}}
            }),
        )
        .unwrap();
        surface(&s)
    };
    let missing = render(json!([[30, 40], [120, 40]]), false);
    let objects = render(json!([{"x": 30, "y": 40}, {"x": 120, "y": 40}]), false);
    let half = render(json!([[30, 40, 0.5], [120, 40, 0.5]]), false);
    let full = render(json!([[30, 40, 1], [120, 40, 1]]), false);
    let overridden = render(json!([[30, 40, 1], [120, 40, 1]]), true);
    let region = Rect::new(0, 0, 160, 80);
    assert!(same_pixels(&missing, &objects, region));
    assert!(same_pixels(&missing, &half, region));
    assert!(same_pixels(&missing, &overridden, region));
    assert!(!same_pixels(&missing, &full, region));
    assert!(missing.rgba(30, 40)[3] > 0.99, "the comparison contains painted pixels");
    // Mixer journals serialize point objects; their provenance must survive command replay too.
    let points = super::parse_points(&json!({"points": [[20, 30, 0.5, 0, 0, 0, 0, 1, 0], [100, 30, 0.5, 0, 0, 0, 0, 1, 0]]}), "paint.stroke").unwrap();
    let wire = serde_json::to_value(&points).unwrap();
    let replay = super::parse_points(&json!({"points": wire}), "paint.stroke").unwrap();
    assert_eq!(replay, points, "numeric absent-pressure samples survive the real command parser");
}

#[test]
fn explicit_null_pressure_is_rejected_even_beside_valid_command_points() {
    for invalid in [json!([20, 20, null]), json!({"x": 20, "y": 20, "pressure": null})] {
        let mut s = session(80, 40);
        assert!(s.execute("paint.stroke", json!({"points": [[10, 20], invalid]})).is_err());
        assert_eq!(rgba(&s, 10, 20)[3], 0.0, "an invalid pressure must not partially paint");
    }
}

#[test]
fn invalid_object_pressure_presence_rejects_the_whole_stroke_without_document_changes() {
    for cmd in ["paint.stroke", "paint.pencil", "paint.mixerBrush"] {
        let mut s = session(80, 40);
        s.execute("paint.stroke", json!({"points": [[5, 5], [70, 5]], "size": 4, "color": "#0000ff"})).unwrap();
        assert!(rgba(&s, 20, 5)[3] > 0.0, "the document already contains paint");
        let st = s.active().unwrap();
        let (doc, revision, history, layer) = (st.doc.clone(), st.revision, st.history.past_len(), st.active_layer);
        let journal = s.journal.len();
        for marker in [json!("false"), json!(0), json!(null), json!([]), json!({})] {
            let points = json!([
                {"x": 10, "y": 20, "pressure": 0.5, "pressurePresent": true},
                {"x": 40, "y": 20, "pressure": 0.5, "pressurePresent": marker},
                {"x": 70, "y": 20, "pressurePresent": false}
            ]);
            assert!(s.execute(cmd, json!({"points": points, "size": 8})).is_err(), "{cmd}: {marker}");
            let st = s.active().unwrap();
            assert!(std::sync::Arc::ptr_eq(&doc, &st.doc), "{cmd}: no part of the document may change");
            assert_eq!((st.revision, st.history.past_len(), st.active_layer), (revision, history, layer));
            assert_eq!(s.journal.len(), journal, "rejected metadata must not enter replay");
        }
    }
}

#[test]
fn light_pressure_brush_clear_matches_across_committed_and_live_symmetry() {
    let mut s = session(128, 64);
    s.execute("edit.fill", json!({"color": "#000000"})).unwrap();
    s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [64, 32]})).unwrap();

    let mut params = json!({
        "points": [[24.5, 12.5, 0.01]], "size": 13, "mode": "clear", "smoothing": 0.0,
        "brush": {"hardness": 1.0, "pressureSize": true}, "seed": 7
    });
    let mut live = LiveStroke::begin(&s, &params).unwrap();
    live.push(&[StrokePoint::new(24.5, 52.5, 0.01)]).unwrap();
    params["points"] = json!([[24.5, 12.5, 0.01], [24.5, 52.5, 0.01]]);
    s.execute("paint.stroke", params).unwrap();

    let committed = surface(&s);
    let preview = live.doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap();
    let original = committed.rgba(24, 32)[3];
    assert!(original < 0.75, "the original Clear stroke must reduce alpha at light pressure");
    let mirrored = committed.rgba(103, 32)[3];
    let alpha_step = 1.0 / 255.0 + f32::EPSILON;
    assert!((mirrored - original).abs() <= alpha_step, "the mirrored Clear stroke left alpha {mirrored}, painted side {original}");
    assert_eq!(committed.rgba(64, 32)[3], 1.0);
    assert!(same_pixels(&committed, preview, Rect::new(0, 0, 128, 64)), "the standalone commit must match the live preview");
}

#[test]
fn rotation_presence_survives_legacy_arrays_objects_and_command_replay() {
    for (point, expected) in [
        (json!([10, 20]), false),
        (json!([10, 20, 1]), false),
        (json!([10, 20, 1, 0, 0, 0]), true),
        (json!([10, 20, 1, 0, 0, 90]), true),
        (json!([10, 20, 1, 0, 0, 0, 16, 1, 0]), false),
        (json!([10, 20, 1, 0, 0, 0, 16, 1, 0, 1]), true),
        (json!({"x": 10, "y": 20}), false),
        (json!({"x": 10, "y": 20, "rotation": 0}), true),
        (json!({"x": 10, "y": 20, "rotation": 0, "pressurePresent": false}), false),
        (json!({"x": 10, "y": 20, "rotation": 0, "rotationPresent": true, "pressurePresent": false}), true),
    ] {
        let parsed = super::parse_points(&json!({"points": [point]}), "paint.mixerBrush").unwrap();
        assert_eq!(parsed[0].rotation_present.unwrap_or(false), expected);
        let replay = super::parse_points(&json!({"points": serde_json::to_value(&parsed).unwrap()}), "paint.mixerBrush").unwrap();
        assert_eq!(replay, parsed);
    }
}

#[test]
fn invalid_rotation_metadata_rejects_the_whole_stroke() {
    for invalid in [
        json!([20, 20, 1, 0, 0, null]),
        json!([20, 20, 1, 0, 0, 0, 0, 1, 0, 2]),
        json!({"x": 20, "y": 20, "rotation": null}),
        json!({"x": 20, "y": 20, "rotationPresent": "false"}),
    ] {
        let mut s = session(80, 40);
        let before = s.active().unwrap().doc.clone();
        assert!(s.execute("paint.mixerBrush", json!({"points": [[10, 20], invalid]})).is_err());
        assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
    }
}

#[test]
fn explicit_rotation_absence_and_unknown_survive_object_and_array_replay() {
    for (point, expected) in [
        (json!([10, 20, 1, 0, 0, 90, 0, 1, 1, 0]), Some(false)),
        (json!([10, 20, 1, 0, 0, 90, 0, 1, 1, -1]), None),
        (json!({"x": 10, "y": 20, "rotation": 90, "rotationPresent": false}), Some(false)),
        (json!({"x": 10, "y": 20, "rotation": 90, "rotationPresent": null}), None),
    ] {
        let points = super::parse_points(&json!({"points": [point]}), "paint.mixerBrush").unwrap();
        assert_eq!(points[0].rotation_present, expected);
        let replay = super::parse_points(&json!({"points": serde_json::to_value(&points).unwrap()}), "paint.mixerBrush").unwrap();
        assert_eq!(points, replay);
    }
}

#[test]
fn sampled_even_tip_symmetry_preserves_mirrored_geometry_in_live_and_committed_strokes() {
    for depth in [8, 16] {
        for mode in ["vertical", "horizontal", "dual"] {
            // Include an axis-coincident original: dropping duplicate passes must not change its anchor.
            for point in [[55.0, 45.0], [100.0, 80.0]] {
                let mut s = crate::session();
                s.execute("file.new", json!({"width":200,"height":160,"depth":depth,"background":"transparent"})).unwrap();
                s.execute("paint.setSymmetry", json!({"mode":mode,"center":[100,80]})).unwrap();
                let brush = BrushSettings { size: 40.0, tip: TipShape::Sampled(GrayTile::from_fn(4, 4, |_, _| 1.0)).into(), ..Default::default() };
                let params = json!({"points":[point],"brush":brush,"color":"#000000","seed":7});
                let live = LiveStroke::begin(&s, &params).unwrap();
                s.execute("paint.stroke", params).unwrap();
                let actual = surface(&s);
                let st = s.active().unwrap();
                let preview = live.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
                let tolerance = if depth == 8 { 1.0 / 255.0 + 1e-6 } else { 1.0 / 65535.0 + 1e-6 };
                assert!(actual.rgba(point[0] as i32, point[1] as i32)[3] > 0.9);
                for y in 0..160 {
                    for x in 0..200 {
                        let alpha = actual.rgba(x, y)[3];
                        assert!((alpha - preview.rgba(x, y)[3]).abs() <= tolerance, "preview {depth} {mode} {point:?} {x},{y}");
                        let (mx, my) = match mode {
                            "vertical" => (199 - x, y),
                            "horizontal" => (x, 159 - y),
                            _ => (199 - x, 159 - y),
                        };
                        assert!((alpha - actual.rgba(mx, my)[3]).abs() <= tolerance, "mirror {depth} {mode} {point:?} {x},{y}");
                    }
                }
            }
        }
    }
}

#[test]
fn enlarged_odd_tip_fringe_stays_clipped_while_shifted_even_tip_survives_live_and_commit() {
    // Original solid sampled masks; odd output preserves the geometric-anchor crop while
    // the even source retains the earlier shifted-hotspot fringe fix.
    for depth in [8, 16] {
        for source in [1, 4] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width":260,"height":260,"depth":depth,"background":"transparent"})).unwrap();
            let brush = BrushSettings { size: 128.0, tip: TipShape::Sampled(GrayTile::from_fn(source, source, |_, _| 1.0)).into(), ..Default::default() };
            let params = json!({"points":[[128.5,128.5]],"brush":brush,"color":"#000000","seed":7});
            let live = LiveStroke::begin(&s, &params).unwrap();
            s.execute("paint.stroke", params).unwrap();
            let actual = surface(&s);
            let st = s.active().unwrap();
            let preview = live.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
            assert!(same_pixels(&actual, preview, Rect::new(0, 0, 260, 260)), "live/commit {source}×{source} depth{depth}");
            for (x, y) in [(34, 128), (128, 34)] {
                let fringe = actual.rgba(x, y)[3];
                if source == 1 {
                    assert_eq!(fringe, 0.0, "an unchanged odd hotspot keeps the original crop");
                } else {
                    assert!(fringe > 0.0, "the shifted even hotspot keeps its bilinear fringe");
                }
            }
            assert!(actual.rgba(128, 128)[3] > 0.9);
        }
    }
}

#[test]
fn color_replacement_and_background_eraser_keep_the_corners_of_a_fast_stroke() {
    // Neither has Smoothing in the reference application: a fast zigzag keeps its corners even
    // while the brush has Smoothing ticked at 0 %, which rounds them for the Brush (#2138).
    let zigzag = json!([[10, 40], [30, 10], [50, 40], [70, 10], [90, 40]]);
    let paint = |cmd: &str, smoothing: bool| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 50, "background": "#33993f"})).unwrap();
        s.execute("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
        s.execute("tools.setBrush", json!({"brush": {"smoothing": {"enabled": smoothing, "amount": 0.0}}})).unwrap();
        s.execute(cmd, json!({"points": zigzag, "size": 4, "hardness": 1.0, "spacing": 0.1})).unwrap();
        surface(&s)
    };
    let all = Rect::new(0, 0, 100, 50);
    for cmd in ["paint.colorReplacement", "paint.backgroundEraser"] {
        assert!(same_pixels(&paint(cmd, true), &paint(cmd, false), all), "{cmd}: Smoothing at 0 % changed the stroke");
    }
    assert!(!same_pixels(&paint("paint.stroke", true), &paint("paint.stroke", false), all), "the Brush rounds the corners");
}

/// #11351: a Brush dab into a feathered layer mask changes the composite past the dab, as far as
/// the feather blurs it. The stroke's own (dab-tight) hint must not narrow the edit's damage back
/// to the dab, or the canvas redraws the stroke clipped to hard-edged blocks until something
/// (moving the Feather slider) redraws everything. A mask without a feather keeps the tight hint.
#[test]
fn a_brush_dab_into_a_feathered_mask_damages_the_feathers_halo() {
    use photocraft_doc::{Document, LayerMask};
    let composite = |d: &Document| photocraft_compose::render(d, d.bounds());
    // The composite of `after` equals `before`'s outside `damage`.
    let unchanged_outside = |before: &Document, after: &Document, damage: Rect| {
        let (x, y) = (composite(before), composite(after));
        let w = before.bounds().width() as i32;
        x.px.iter().zip(&y.px).enumerate().all(|(i, (p, q))| p == q || damage.contains(i as i32 % w, i as i32 / w))
    };
    let mut s = session(1024, 768);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": [0.4, 0.5, 0.6, 1.0]})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("mask", |doc, _| {
        doc.layer_mut(id).unwrap().mask = Some(LayerMask { feather: 10.0, ..LayerMask::reveal_all() });
        Ok(())
    })
    .unwrap();
    let dab_at = |s: &mut Session, x: i32, y: i32| {
        let r = s.execute("paint.stroke", json!({"points": [[x, y]], "size": 20, "hardness": 100, "color": "#000000", "target": "mask"})).unwrap();
        let v = |i: usize| r["damage"][i].as_i64().unwrap() as i32;
        Rect::new(v(0), v(1), v(0) + v(2), v(1) + v(3))
    };
    let before = s.active().unwrap().doc.clone();
    let reach = photocraft_compose::masks::pixel_feather_reach(before.layer(id).unwrap());
    assert!(reach > 30, "three sigmas of a 10 px feather: {reach}");
    let dab = dab_at(&mut s, 500, 400);
    let after = s.active().unwrap().doc.clone();
    assert!(!dab.is_empty() && composite(&before).px != composite(&after).px, "the dab painted the mask");
    assert_eq!(s.damage_misses, 0);
    let d = s.active().unwrap().last_damage.expect("a bounded dab");
    // The damage reaches past the dab on every side (the feather's halo) ...
    assert!(d.x0 < dab.x0 && d.y0 < dab.y0 && d.x1 > dab.x1 && d.y1 > dab.y1, "damage {d:?} misses the feather around {dab:?}");
    // ... without covering the whole canvas, and no changed pixel escapes it.
    assert!(d.size().area() < after.bounds().size().area() / 4, "still a local redraw: {d:?}");
    assert!(unchanged_outside(&before, &after, d), "the feathered stroke changed pixels outside {d:?}");

    // Without a feather the composite changes only under the dab: the hint stays tight.
    s.edit("no feather", |doc, _| {
        doc.layer_mut(id).unwrap().mask.as_mut().unwrap().feather = 0.0;
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    let dab = dab_at(&mut s, 200, 200);
    assert_eq!(s.active().unwrap().last_damage, Some(dab));
    assert!(unchanged_outside(&before, &s.active().unwrap().doc, dab));
}

/// A transparent (or, for erasing, black-filled) layer with Pressure for Opacity on and an Opacity Jitter of 100 %
/// stored under an unchecked Transfer (#23682).
fn jitter_session(filled: bool) -> Session {
    let mut s = session(200, 20);
    s.execute("layer.new.layer", json!({})).unwrap();
    if filled {
        s.execute("edit.fill", json!({"contents": "color", "color": [0.0, 0.0, 0.0, 1.0]})).unwrap();
    }
    s.execute("tools.setBrush", json!({"brush": {"pressureOpacity": true, "opacity": 1.0, "transfer": {"enabled": false, "opacity": {"jitter": 1.0}}}}))
        .unwrap();
    s
}

/// The alpha under the centre of each of 24 separate clicks at a constant pen pressure of 0.8.
fn click_alphas(s: &mut Session, command: &str, extra: &Value) -> Vec<f32> {
    for i in 0..24 {
        let mut p = json!({"points": [[5.0 + 8.0 * f64::from(i), 10.0, 0.8]], "size": 3, "color": "#000000"});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        s.execute(command, p).unwrap();
    }
    (0..24).map(|i| rgba(s, 5 + 8 * i, 10)[3]).collect()
}

fn alpha_spread(v: &[f32]) -> f32 {
    v.iter().fold(f32::MIN, |m, x| m.max(*x)) - v.iter().fold(f32::MAX, |m, x| m.min(*x))
}

/// #23682: Pressure for Opacity shows Transfer as on in Brush Settings for the Pencil, so its Opacity Jitter
/// varies the dabs even while the stored Transfer check is off.
#[test]
fn pressure_for_opacity_applies_the_opacity_jitter_with_transfer_unchecked() {
    let mut s = jitter_session(false);
    let alphas = click_alphas(&mut s, "paint.pencil", &json!({}));
    assert!(alpha_spread(&alphas) > 0.1, "the jitter varies the clicks at a constant pressure: {alphas:?}");
}

/// Brush Settings shows Transfer on for Pressure for Opacity only with the Pencil, so the Eraser's Pencil mode and a
/// Brush with an aliased preset paint as their panel says: no jitter.
#[test]
fn other_tips_keep_the_stored_transfer_check_with_pressure_for_opacity() {
    let mut s = jitter_session(true);
    let erased = click_alphas(&mut s, "paint.pencil", &json!({"erase": true}));
    assert!(alpha_spread(&erased) < 1e-4, "the Eraser's Pencil mode: every click erases alike: {erased:?}");
    let mut s = jitter_session(false);
    let painted = click_alphas(&mut s, "paint.stroke", &json!({"brush": {"aliased": true, "hardness": 1.0}}));
    assert!(alpha_spread(&painted) < 1e-4, "an aliased Brush preset: every click paints alike: {painted:?}");
}
