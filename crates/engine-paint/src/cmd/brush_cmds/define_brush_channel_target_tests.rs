//! #18233: Define Brush Preset reads the targeted channel as greyscale (dark = density) instead of the merged colour
//! image: one colour channel (the first targeted one in panel order), an alpha channel or the Quick Mask. The composite
//! target keeps the merged-image tip. None of it adds a History state.

use super::*;

fn tip(s: &Session) -> &GrayTile {
    let TipShape::Sampled(tip) = &*s.tools.brush.tip else { panic!("expected a sampled tip") };
    tip
}

/// 200 x 150 white document with a black 40 x 30 and a grey 30 x 30 rectangle on one layer, and (with `square`) a pure red
/// 20 x 20 square at (10, 100): the issue's measurement document.
fn source(square: Option<[f32; 4]>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 150, "background": "#ffffff"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Tip"})).unwrap();
    s.edit("Shapes", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::new(50, 40, 90, 70), &[0.0, 0.0, 0.0, 1.0]);
        surf.fill_rect(Rect::new(120, 60, 150, 90), &[0.5, 0.5, 0.5, 1.0]);
        if let Some(c) = square {
            surf.fill_rect(Rect::new(10, 100, 30, 120), &c);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn define(s: &mut Session) -> Result<Value> {
    let history = s.active().unwrap().history.past_len();
    let made = s.execute("brush.defineFromSelection", json!({"name": "Tip"}));
    assert_eq!(s.active().unwrap().history.past_len(), history, "no history state");
    made
}

fn size(made: &Value) -> (u64, u64) {
    (made["width"].as_u64().unwrap(), made["height"].as_u64().unwrap())
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

#[test]
fn a_colour_channel_makes_the_tip_from_that_channels_values() {
    // Without the square the tip is the two rectangles, 100 x 50.
    let mut s = source(None);
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    assert_eq!(size(&define(&mut s).unwrap()), (100, 50));

    // The square is 255 in Red: no density there, so it leaves the bounding box.
    let mut s = source(Some(RED));
    assert_eq!(size(&define(&mut s).unwrap()), (140, 80), "the composite still includes the square");
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    assert_eq!(size(&define(&mut s).unwrap()), (100, 50), "Red: the square drops out");

    // The square is 0 in Green: full density, and it widens the tip.
    s.execute("channel.target", json!({"channel": "green"})).unwrap();
    assert_eq!(size(&define(&mut s).unwrap()), (140, 80), "Green: the square is in");
    let t = tip(&s);
    assert_eq!(t.get(5, 70), 1.0, "the square is at full density");
    assert!(t.get(125, 30) > 0.0 && t.get(125, 30) < 1.0, "the grey rectangle keeps its own grey");
}

#[test]
fn with_several_colour_channels_the_first_in_panel_order_is_used() {
    let mut s = source(Some(RED));
    s.execute("channel.target", json!({"colors": [0, 1]})).unwrap();
    assert_eq!(size(&define(&mut s).unwrap()), (100, 50), "Red + Green behaves as Red");
    s.execute("channel.target", json!({"colors": [1, 2]})).unwrap();
    assert_eq!(size(&define(&mut s).unwrap()), (140, 80), "Green + Blue behaves as Green");
}

/// The left half white, the right half black.
fn with_half_black_alpha(s: &mut Session) {
    s.execute("channel.new", json!({})).unwrap();
    s.edit("Halves", |doc, _| {
        let ch = &mut doc.channels[0].surface;
        ch.fill_rect(Rect::new(0, 0, 100, 150), &[1.0]);
        ch.fill_rect(Rect::new(100, 0, 200, 150), &[0.0]);
        Ok(())
    })
    .unwrap();
}

#[test]
fn an_alpha_channel_is_the_tip_and_the_image_is_ignored() {
    let mut s = source(Some(RED));
    with_half_black_alpha(&mut s);
    s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    assert_eq!(size(&define(&mut s).unwrap()), (100, 150), "the black half, whatever the image holds");
    assert_eq!(tip(&s).get(0, 0), 1.0);
    assert_eq!(tip(&s).get(99, 149), 1.0);
}

#[test]
fn quick_mask_is_the_source_and_an_all_white_one_is_an_empty_area() {
    let mut s = source(Some(RED));
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let before = (*s.tools.brush).clone();
    assert!(define(&mut s).is_err(), "no selection: the Quick Mask is all white");
    assert!(*s.tools.brush == before, "a refusal leaves the brush alone");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();

    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 150, "antiAlias": false})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    // The Quick Mask is the source, not the image: its unselected (black) right half is the tip.
    assert_eq!(size(&define(&mut s).unwrap()), (100, 150), "the unselected right half");
    assert_eq!(tip(&s).get(0, 0), 1.0);
}

#[test]
fn an_active_quick_mask_stays_the_source_when_a_colour_channel_is_targeted() {
    let mut s = source(Some(RED));
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    let before = (*s.tools.brush).clone();
    assert!(define(&mut s).is_err(), "no selection: the all-white Quick Mask is an empty area, not the red channel of the image");
    assert!(*s.tools.brush == before, "a refusal leaves the brush alone");
}

/// A 32-bit document whose alpha channel is white except for a hole holding `hole`.
fn float_alpha_with(hole: f32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 60, "depth": 32, "background": "#ffffff"})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    s.edit("Hole", |doc, _| {
        let ch = &mut doc.channels[0].surface;
        ch.fill_rect(Rect::new(0, 0, 60, 60), &[1.0]);
        ch.fill_rect(Rect::new(20, 20, 30, 30), &[0.0]);
        ch.fill_rect(Rect::new(24, 24, 26, 26), &[hole]);
        Ok(())
    })
    .unwrap();
    s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    s
}

#[test]
fn a_non_finite_alpha_channel_sample_is_refused_not_turned_into_a_hole() {
    let mut s = float_alpha_with(f32::NAN);
    assert!(s.active().unwrap().doc.channels[0].surface.rgba(24, 24)[0].is_nan(), "the fixture holds a NaN");
    let before = (*s.tools.brush).clone();
    let err = define(&mut s).unwrap_err();
    assert!(err.to_string().contains("non-finite"), "{err}");
    assert!(*s.tools.brush == before, "a refusal leaves the brush alone");
    // A finite value in the same place is fine, and a NaN the selection leaves out is not read.
    assert!(define(&mut float_alpha_with(0.5)).is_ok());
    let mut s = float_alpha_with(f32::NAN);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 22, "height": 60, "antiAlias": false})).unwrap();
    assert!(define(&mut s).is_ok(), "a sample outside the selection contributes nothing");
}
