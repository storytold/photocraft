//! #17683: in an Indexed Color document the Eraser writes only the palette entry nearest the
//! background colour, with Opacity and soft edges acting as a 50 % switch.

use serde_json::json;

use crate::Session;

fn indexed_web() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 80, "background": "white"})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "web", "dither": "none", "forced": "none"})).unwrap();
    s.execute("tools.setColors", json!({"background": "#00c800"})).unwrap();
    s
}

fn erase(s: &mut Session, opacity: f32, hardness: f32, size: f32, x: i32, y: i32) {
    erase_with_flow(s, opacity, 1.0, hardness, size, x, y);
}

fn erase_with_flow(s: &mut Session, opacity: f32, flow: f32, hardness: f32, size: f32, x: i32, y: i32) {
    s.execute(
        "paint.stroke",
        json!({
            "points": [[x, y]],
            "size": size,
            "hardness": hardness,
            "opacity": opacity,
            "flow": flow,
            "erase": true,
            "spacing": 1.0,
            "spacingEnabled": false,
        }),
    )
    .unwrap();
}

fn pixel(s: &Session, x: i32, y: i32) -> [u8; 3] {
    let st = s.active().unwrap();
    let id = st.active_layer.unwrap();
    let c = st.doc.layer(id).unwrap().surface().unwrap().rgba(x, y);
    [(c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8]
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn opacity_below_fifty_percent_changes_no_pixel_and_still_adds_history() {
    for opacity in [0.01, 0.20, 0.49] {
        let mut s = indexed_web();
        // Grey half of the Web palette document: fill then erase.
        s.execute("edit.fill", json!({"color": "#999999"})).unwrap();
        let before = pixel(&s, 40, 40);
        let history = steps(&s);
        erase(&mut s, opacity, 1.0, 13.0, 40, 40);
        assert_eq!(pixel(&s, 40, 40), before, "opacity {opacity}");
        assert_eq!(steps(&s), history + 1, "opacity {opacity}: Eraser history");
    }
}

#[test]
fn opacity_at_and_above_fifty_percent_paints_the_nearest_background_entry() {
    // Web palette, background 0,200,0 → nearest entry 0,204,0.
    for opacity in [0.50, 0.51, 1.0] {
        let mut s = indexed_web();
        s.execute("edit.fill", json!({"color": "#999999"})).unwrap();
        erase(&mut s, opacity, 1.0, 13.0, 40, 40);
        assert_eq!(pixel(&s, 40, 40), [0, 204, 0], "opacity {opacity} on grey");

        let mut s = indexed_web();
        s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
        erase(&mut s, opacity, 1.0, 13.0, 40, 40);
        assert_eq!(pixel(&s, 40, 40), [0, 204, 0], "opacity {opacity} on blue");
    }
}

#[test]
fn a_soft_tip_becomes_a_hard_disc_of_one_entry() {
    let mut soft = indexed_web();
    soft.execute("edit.fill", json!({"color": "#999999"})).unwrap();
    erase(&mut soft, 1.0, 0.0, 40.0, 40, 40);
    let mut hard = indexed_web();
    hard.execute("edit.fill", json!({"color": "#999999"})).unwrap();
    erase(&mut hard, 1.0, 1.0, 40.0, 40, 40);
    let row = |s: &Session| (0..80).map(|x| pixel(s, x, 40)).collect::<Vec<_>>();
    let soft_row = row(&soft);
    let hard_row = row(&hard);
    assert_eq!(soft_row, hard_row, "hardness 0 and 100 paint the same disc");
    let changed: Vec<_> = soft_row.iter().enumerate().filter(|(_, c)| **c == [0, 204, 0]).map(|(x, _)| x).collect();
    assert!(!changed.is_empty(), "the disc paints the background entry");
    assert_eq!(changed.len(), 40, "a 40 px tip paints a 40 px wide disc on its centre row");
    assert!(changed.windows(2).all(|w| w[1] == w[0] + 1), "one contiguous disc: {changed:?}");
    // No intermediate colours on the click row.
    for (x, c) in soft_row.iter().enumerate() {
        assert!(*c == [0, 204, 0] || *c == [153, 153, 153], "x {x}: only bg entry or unchanged grey, got {c:?}");
    }
}

#[test]
fn flow_below_full_keeps_the_blended_erase() {
    // Not measured: Flow below 100 % keeps today's blend snapped to the table, so a click
    // (40 % opacity, 50 % flow) still changes the grey pixel instead of being switched off.
    let mut s = indexed_web();
    s.execute("edit.fill", json!({"color": "#999999"})).unwrap();
    let before = pixel(&s, 40, 40);
    erase_with_flow(&mut s, 0.40, 0.5, 1.0, 13.0, 40, 40);
    assert_ne!(pixel(&s, 40, 40), before, "flow below 100 % is not thresholded");
}

#[test]
fn rgb_keeps_partial_opacity() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 80, "background": "white"})).unwrap();
    s.execute("tools.setColors", json!({"background": "#00c800"})).unwrap();
    let before = pixel(&s, 40, 40);
    erase(&mut s, 0.25, 1.0, 21.0, 40, 40);
    let after = pixel(&s, 40, 40);
    assert_ne!(after, before, "RGB still erases at 25% opacity");
    assert_ne!(after, [0, 200, 0], "RGB still blends, not a full snap to the background");
}

#[test]
fn erasing_never_adds_a_palette_entry() {
    let mut s = indexed_web();
    s.execute("edit.fill", json!({"color": "#999999"})).unwrap();
    let before = s.active().unwrap().doc.color_table.clone().expect("an Indexed document has a palette");
    for opacity in [0.2, 0.5, 1.0] {
        erase(&mut s, opacity, 0.0, 40.0, 40, 40);
    }
    let after = s.active().unwrap().doc.color_table.clone().expect("still Indexed");
    assert_eq!(after.colors.len(), before.colors.len(), "the palette keeps its length");
}

#[test]
fn a_palette_with_a_transparent_entry_keeps_the_soft_edge() {
    // A transparent entry keeps today's erase: the switch and the hard disc do not apply, so a soft
    // tip still changes fewer pixels on its centre row than a hard tip of the same size.
    let erased_row = |hardness: f32| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 80, "height": 80, "background": "transparent"})).unwrap();
        s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
        s.execute("select.rect", json!({"x": 70, "y": 0, "width": 10, "height": 10, "antiAlias": false})).unwrap();
        s.execute("edit.clear", json!({})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "transparency": true})).unwrap();
        s.execute("tools.setColors", json!({"background": "#00c800"})).unwrap();
        assert!(s.active().unwrap().doc.color_table.as_ref().is_some_and(|t| t.transparent.is_some()), "the table has a transparent entry");
        let before: Vec<_> = (0..80).map(|x| pixel(&s, x, 40)).collect();
        erase(&mut s, 1.0, hardness, 40.0, 40, 40);
        (0..80).filter(|&x| pixel(&s, x, 40) != before[x as usize]).count()
    };
    let (soft, hard) = (erased_row(0.0), erased_row(1.0));
    assert!(soft > 0, "the soft tip erases its centre");
    assert!(soft < hard, "the soft tip keeps a soft edge: {soft} changed pixels vs {hard} for the hard tip");
}

/// An opaque two-colour Indexed document (blue left, red right). With `blue_clear`, Color Table then clears the
/// blue entry, which sets no artboard lock; else the transparent entry stays unused. With `to_layer` the Background
/// becomes a layer with Lock Transparent Pixels. Returns the pixels a 20 px tip of `hardness` changes on the
/// red half's centre row.
fn red_half_erased(blue_clear: bool, to_layer: bool, hardness: f32) -> usize {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 80, "background": "transparent"})).unwrap();
    s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
    s.execute("select.rect", json!({"x": 40, "y": 0, "width": 40, "height": 80, "antiAlias": false})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    if blue_clear {
        s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "transparency": false})).unwrap();
        let blue = s.active().unwrap().doc.color_table.as_ref().unwrap().colors.iter().position(|c| *c == [0, 0, 255]).unwrap();
        s.execute("image.mode.colorTable", json!({"transparent": blue})).unwrap();
    } else {
        s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "transparency": true})).unwrap();
    }
    if to_layer {
        // Layer from Background is not available in Indexed Color, so the layer is made directly: its transparency
        // stays locked, its position is free, and it is no longer the Background.
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("free position", |doc, _| {
            doc.layer_mut(id).unwrap().locks.position = false;
            Ok(())
        })
        .unwrap();
        assert!(s.active().unwrap().doc.background().is_none());
    }
    s.execute("tools.setColors", json!({"background": "#0000c8"})).unwrap();
    let before: Vec<_> = (40..80).map(|x| pixel(&s, x, 40)).collect();
    erase(&mut s, 1.0, hardness, 20.0, 60, 40);
    (40..80).filter(|&x| pixel(&s, x, 40) != before[(x - 40) as usize]).count()
}

#[test]
fn a_color_table_cleared_background_keeps_the_soft_edge() {
    // The Background holds clear pixels, so it is the Index layer (no artboard lock): today's erase, not the switch.
    let (soft, hard) = (red_half_erased(true, false, 0.0), red_half_erased(true, false, 1.0));
    assert!(soft > 0, "the soft tip erases its centre");
    assert!(soft < hard, "{soft} changed pixels vs {hard} for the hard tip");
}

#[test]
fn a_locked_layer_with_a_transparent_entry_keeps_the_soft_edge() {
    // Only the opaque Background gets the switch: a layer that cannot take transparency keeps today's erase.
    let (soft, hard) = (red_half_erased(false, true, 0.0), red_half_erased(false, true, 1.0));
    assert!(soft > 0, "the soft tip erases its centre");
    assert!(soft < hard, "{soft} changed pixels vs {hard} for the hard tip");
}
