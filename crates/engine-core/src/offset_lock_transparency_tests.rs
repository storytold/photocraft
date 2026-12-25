//! #31292: a lock of the transparent pixels does not keep a layer from the clear pixels Offset leaves.

use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

/// A pixel layer after an offset of 5 / 3. It is opaque, or with `gap` clear from x = 20 to 25.
fn offset(undefined: &str, locked: bool, gap: bool) -> Surface {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, y) in (0..20).flat_map(|y| (0..40).map(move |x| (x, y))) {
            surface.write_pixel(x, y, &[x as f32 / 51.0, y as f32 / 51.0, 0.4, 1.0]);
        }
        if gap {
            surface.fill_rect(Rect::new(20, 0, 26, 20), &[0.0; 4]);
        }
        Ok(())
    })
    .unwrap();
    s.execute("layer.setProps", json!({"locks": {"transparency": locked}})).unwrap();
    s.execute("filter.other.offset", json!({"horizontal": 5, "vertical": 3, "undefinedAreas": undefined})).unwrap();
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(layer.locks.transparency, locked, "the lock stays as it was");
    layer.surface().unwrap().clone()
}

#[test]
fn the_lock_makes_no_difference_to_transparent_undefined_areas() {
    let area = Rect::new(0, 0, 40, 20);
    for gap in [false, true] {
        let (free, locked) = (offset("transparent", false, gap), offset("transparent", true, gap));
        assert!(free.to_interleaved(area) == locked.to_interleaved(area), "gap: {gap}");
        for (x, y) in [(0, 0), (4, 3), (5, 2), (0, 19)] {
            assert_eq!(locked.rgba(x, y), [0.0; 4], "({x}, {y})");
        }
        assert_eq!(locked.rgba(5, 3), [0.0, 0.0, 0.4, 1.0], "the old first pixel");
    }
}

#[test]
fn the_other_undefined_areas_still_keep_the_opacity() {
    for undefined in ["wrap", "repeat"] {
        let (free, locked) = (offset(undefined, false, true), offset(undefined, true, true));
        assert_eq!((free.rgba(22, 10)[3], locked.rgba(22, 10)[3]), (1.0, 0.0), "{undefined}: the gap stays under the lock");
        assert_eq!((free.rgba(28, 10)[3], locked.rgba(28, 10)[3]), (0.0, 1.0), "{undefined}: and does not move");
    }
}
