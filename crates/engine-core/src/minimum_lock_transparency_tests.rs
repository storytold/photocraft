//! #30887: with transparent pixels locked Minimum keeps the opacity, and transparent neighbours do not turn edges black.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// A layer with locked transparent pixels: an opaque red square, a single opaque green pixel, and a half transparent
/// blue square with an opaque yellow pixel at (45, 15).
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 30})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(4, 4, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
        surface.write_pixel(26, 8, &[0.0, 1.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(35, 5, 55, 25), &[0.0, 0.0, 1.0, 128.0 / 255.0]);
        surface.write_pixel(45, 15, &[1.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    s
}

/// Every pixel of the layer in levels.
fn pixels(s: &Session) -> Vec<[i32; 4]> {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..30).flat_map(|y| (0..60).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y).map(|v| (v * 255.0).round() as i32)).collect()
}

/// Beside transparent pixels Maximum would leave nothing of an edge. Locked, it changes by half in a half selected area.
#[test]
fn a_soft_selection_mixes_the_edges_too() {
    let mut s = session();
    s.edit("selection", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(4, 4, 5, 20), &[0.2, 0.0, 0.0, 1.0]);
        let mut half = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
        half.fill_rect(Rect::new(0, 0, 60, 30), &[128.0 / 255.0]);
        doc.selection = Some(half);
        Ok(())
    })
    .unwrap();
    let before = pixels(&s);
    let at = |pixels: &[[i32; 4]], x: usize| pixels[10 * 60 + x];
    s.execute("filter.other.maximum", json!({"radius": 1})).unwrap();
    let after = pixels(&s);
    assert_eq!((at(&before, 4), at(&after, 5), at(&after, 3)[3]), ([51, 0, 0, 255], [255, 0, 0, 255], 0));
    let [red, green, blue, alpha] = at(&after, 4);
    assert!((red - 153).abs() <= 2 && (green, blue, alpha) == (0, 0, 255), "{:?} is halfway from 51 to 255", at(&after, 4));
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    s.execute("filter.other.maximum", json!({"radius": 1})).unwrap();
    assert_eq!(at(&pixels(&s), 4), at(&after, 4), "the red channel alone");
}

/// In 32 bits a mix of two equal numbers can round to another one.
#[test]
fn a_soft_selection_leaves_the_opacity_and_other_channels_exactly_alone() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 30, "depth": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for i in 0..60 * 30 {
            let v = |k: i32| (i * k % 997) as f32 / 997.0;
            surface.write_pixel(i % 60, i / 60, &[v(31), v(57), v(83), v(71)]);
        }
        let mut soft = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
        for x in 0..60 {
            soft.fill_rect(Rect::new(x, 0, x + 1, 30), &[(x * 4) as f32 / 255.0]);
        }
        doc.selection = Some(soft);
        Ok(())
    })
    .unwrap();
    s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    let exact = |s: &Session| {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 60, 30))
    };
    let before = exact(&s);
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    s.execute("filter.other.minimum", json!({"radius": 2})).unwrap();
    let after = exact(&s);
    assert!(after.chunks(4).zip(before.chunks(4)).all(|(new, old)| new[1..] == old[1..]), "green, blue and the opacity");
    assert!(after.chunks(4).zip(before.chunks(4)).any(|(new, old)| new[0] != old[0]), "red changes");
}

#[test]
fn the_edges_keep_their_colour_and_the_opacity_stays() {
    // What the yellow pixel and its neighbours become.
    for (id, spread) in [("filter.other.minimum", 0), ("filter.other.maximum", 255)] {
        for preserve in ["squareness", "roundness"] {
            let mut s = session();
            let before = pixels(&s);
            s.execute(id, json!({"radius": 1, "preserve": preserve})).unwrap();
            for (i, (now, old)) in pixels(&s).into_iter().zip(before).enumerate() {
                let (x, y) = (i as i32 % 60, i as i32 / 60);
                let near_yellow = (44..=46).contains(&x) && (14..=16).contains(&y);
                assert_eq!(now[3], old[3], "{id} {preserve}: the opacity at ({x}, {y})");
                let fits = |c: usize| match (near_yellow, preserve) {
                    (false, _) => now[c] == old[c],
                    // The disc of Roundness may cover a neighbour only in part.
                    (true, "roundness") if (x, y) != (45, 15) => (now[c] - old[c]).signum() == (spread - old[c]).signum(),
                    (true, _) => now[c] == spread,
                };
                assert!(old[3] == 0 || (0..3).all(fits), "{id} {preserve}: ({x}, {y}) is {now:?} and was {old:?}");
            }
        }
    }
}

/// A locked layer with a one pixel wide, mostly transparent column (x = 20) between opaque pixels of another grey.
fn sharpen_session(selected: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 40, 8), &[0.45, 0.45, 0.45, 1.0]);
        surface.fill_rect(Rect::new(20, 0, 21, 8), &[0.5, 0.5, 0.5, 0.2]);
        if selected {
            let mut half = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
            half.fill_rect(Rect::new(0, 0, 40, 8), &[128.0 / 255.0]);
            doc.selection = Some(half);
        }
        Ok(())
    })
    .unwrap();
    s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    s
}

fn sharpen_column(s: &Session) -> [i32; 4] {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    surface.rgba(20, 4).map(|v| (v * 255.0).round() as i32)
}

/// #32082: Smart Sharpen changes the opacity of an edge. Locked, the opacity stays and a soft selection still mixes the
/// colour change by its coverage.
#[test]
fn a_soft_selection_mixes_the_colour_change_by_its_coverage_and_the_opacity_stays() {
    let params = json!({"amount": 150, "radius": 1, "reduceNoise": 10});
    let mut whole = sharpen_session(false);
    let start = sharpen_column(&whole);
    whole.execute("filter.sharpen.smartSharpen", params.clone()).unwrap();
    let full = sharpen_column(&whole);
    let mut half = sharpen_session(true);
    half.execute("filter.sharpen.smartSharpen", params).unwrap();
    let mixed = sharpen_column(&half);
    assert!(full[0] > start[0] + 8, "the colour is sharpened: {start:?} to {full:?}");
    assert_eq!((full[3], mixed[3]), (start[3], start[3]), "the opacity stays");
    let middle = (start[0] + full[0]) as f32 / 2.0;
    assert!((mixed[0] as f32 - middle).abs() <= 2.0, "{mixed:?} is halfway from {start:?} to {full:?}");
}

/// An opaque grey column (x = 20) among opaque black, under a soft selection, with transparency locked or not.
fn overshoot_session(locked: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 40, 8), &[0.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(20, 0, 21, 8), &[128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
        let mut half = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
        half.fill_rect(Rect::new(0, 0, 40, 8), &[128.0 / 255.0]);
        doc.selection = Some(half);
        Ok(())
    })
    .unwrap();
    if locked {
        s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    }
    s
}

/// A colour that overshoots the range is mixed with the soft selection before it is clipped, locked or not.
#[test]
fn a_locked_layer_mixes_the_overshoot_of_a_colour_before_it_is_clipped() {
    let params = json!({"amount": 500, "radius": 1, "reduceNoise": 0});
    let mut unlocked = overshoot_session(false);
    unlocked.execute("filter.sharpen.smartSharpen", params.clone()).unwrap();
    let mut locked = overshoot_session(true);
    locked.execute("filter.sharpen.smartSharpen", params).unwrap();
    let (free, kept) = (sharpen_column(&unlocked), sharpen_column(&locked));
    assert!(kept[0] > 200, "the overshoot reaches past the clipped halfway: {kept:?}");
    assert_eq!(kept, free, "locking the opacity changes nothing where it stays 255");
}
