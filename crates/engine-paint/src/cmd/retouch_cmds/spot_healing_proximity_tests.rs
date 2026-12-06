//! #12585: a Proximity Match spot heal must not tint the healed dab with the colour of the spot it
//! removes. The dab is filled from a translated patch of clean surroundings, so what is left in it
//! is that texture; nothing of the removed spot may survive, whatever offset the match picks.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::Size;

use super::*;

fn rgb(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn fill(s: &mut Session, rect: (i32, i32, i32, i32), color: &str) {
    let (x, y, width, height) = rect;
    s.execute("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
}

/// A grey/green document with a grey-checker patch holding one red spot, as in the report.
fn document(spot_colour: (u8, u8, u8)) -> Session {
    let mut s = crate::session();
    s.add_document(
        Document::with_background("t", Size::new(800, 600), ColorMode::Rgb, SampleType::U8, Color::rgb(128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0)),
        None,
    );
    fill(&mut s, (400, 0, 400, 600), &rgb(40, 160, 60));
    for cx in 0..16 {
        for cy in 0..12 {
            let grey = if (cx + cy) % 2 == 0 { 60 } else { 200 };
            fill(&mut s, (440 + 10 * cx, 420 + 10 * cy, 10, 10), &rgb(grey, grey, grey));
        }
    }
    fill(&mut s, (510, 470, 20, 20), &rgb(spot_colour.0, spot_colour.1, spot_colour.2));
    s.execute("select.deselect", json!({})).unwrap();
    s
}

fn heal(s: &mut Session) {
    s.execute("paint.spotHealing", json!({"points": [[520, 480]], "size": 40, "hardness": 100, "type": "proximityMatch"})).unwrap();
}

/// Largest spread between a pixel's colour channels (0..=255) over the rectangle.
fn max_channel_spread(s: &Session, x0: i32, y0: i32, x1: i32, y1: i32) -> f32 {
    let surf = s.active().unwrap().doc.layers[0].surface().unwrap();
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| {
            let p = surf.pixel(x, y);
            let (lo, hi) = p.iter().take(3).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
            (hi - lo) * 255.0
        })
        .fold(0.0, f32::max)
}

#[test]
fn proximity_match_takes_no_colour_the_surroundings_do_not_have() {
    let mut s = document((220, 30, 30));
    // The clean checker above the spot sets what "no colour of its own" means here.
    let clean = max_channel_spread(&s, 440, 420, 600, 470);
    heal(&mut s);
    let spread = max_channel_spread(&s, 496, 470, 544, 490);
    assert!(spread <= clean + 1.0, "the dab has colour the clean checker lacks: spread {spread}, checker {clean}");
}

#[test]
fn proximity_match_on_a_flat_area_still_heals_to_the_flat_colour() {
    let mut s = document((220, 30, 30));
    fill(&mut s, (190, 190, 20, 20), "#000000");
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("paint.spotHealing", json!({"points": [[200, 200]], "size": 40, "hardness": 100, "type": "proximityMatch"})).unwrap();
    let surf = s.active().unwrap().doc.layers[0].surface().unwrap();
    let flat = surf.pixel(100, 100);
    for y in [192, 200] {
        for x in 176..224 {
            let p = surf.pixel(x, y);
            assert!(p.iter().zip(&flat).take(3).all(|(v, f)| (v - f).abs() < 1.5 / 255.0), "({x},{y}) is {p:?}, the flat area is {flat:?}");
        }
    }
}
