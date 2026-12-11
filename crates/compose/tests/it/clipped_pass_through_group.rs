//! A pass-through group clipped to a layer or group: its adjustment layers act on the clipping
//! base beneath it, inside the base's shape (#12612).
use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_compose::render;
use photocraft_doc::{Adjustment, Document, Layer, LayerContent, Rect};
use photocraft_geom::Size;

const GREY: [f32; 4] = [0.4, 0.4, 0.4, 1.0];
const RED: [f32; 4] = [0.8, 0.2, 0.2, 1.0];

/// A grey background, a red base over the left half (a pixel layer, or a group holding one) and,
/// clipped to it, a group holding an Invert adjustment layer.
fn fixture(base_is_group: bool, clip: impl FnOnce(&mut Layer)) -> Document {
    let mut doc = Document::new("clipped group", Size::new(4, 2), ColorMode::Rgb, SampleType::U8);
    let mut background = Layer::raster("background", PixelFormat::RGBA8);
    background.surface_mut().unwrap().fill_rect(doc.bounds(), &GREY);
    let mut red = Layer::raster("red", PixelFormat::RGBA8);
    red.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &RED);
    let base = if base_is_group { Layer::group("A", vec![red]) } else { red };
    let mut group = Layer::group("B", vec![Layer::new("invert", LayerContent::Adjustment(Adjustment::Invert))]);
    group.clipped = true;
    clip(&mut group);
    doc.layers = vec![background, base, group].into();
    doc
}

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1.5 / 255.0)
}

/// Inside the base the colour is inverted; outside it the background is left alone.
#[test]
fn adjustments_in_a_clipped_pass_through_group_reach_the_base() {
    for base_is_group in [true, false] {
        let doc = fixture(base_is_group, |_| {});
        let out = render(&doc, doc.bounds());
        let inverted = [1.0 - RED[0], 1.0 - RED[1], 1.0 - RED[2], 1.0];
        assert!(close(out.px[0], inverted), "group base {base_is_group}: inside the base {:?} is the inverted red", out.px[0]);
        assert!(close(out.px[3], GREY), "group base {base_is_group}: outside the base {:?} keeps the background", out.px[3]);
    }
}

/// The group's opacity mixes the adjusted base with the unadjusted one.
#[test]
fn a_clipped_pass_through_groups_opacity_mixes_its_adjustment() {
    let full = render(&fixture(true, |_| {}), Rect::new(0, 0, 1, 1)).px[0];
    let half = render(&fixture(true, |g| g.opacity = 0.5), Rect::new(0, 0, 1, 1)).px[0];
    for c in 0..3 {
        let (lo, hi) = (RED[c].min(full[c]), RED[c].max(full[c]));
        assert!(half[c] > lo + 0.1 && half[c] < hi - 0.1, "channel {c}: {} lies between the base {} and the inverted {}", half[c], RED[c], full[c]);
    }
}

/// An isolated (Normal) group renders on its own: its adjustment has nothing beneath it.
#[test]
fn an_isolated_clipped_group_keeps_its_adjustment_to_itself() {
    let doc = fixture(true, |g| g.blend = BlendMode::Normal);
    let out = render(&doc, doc.bounds());
    assert!(close(out.px[0], RED), "inside the base {:?} stays red", out.px[0]);
}
