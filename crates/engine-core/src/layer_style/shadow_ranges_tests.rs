//! #14893, #14940: the Drop Shadow and Inner Shadow pages' ranges on the command side. The pages
//! type Distance 0..30000 px, Size 0..250 px and an Angle of -360..360; the commands keep those
//! values inside the pages' ranges and wrap an Angle past half a turn into -180..180 when they
//! store it. Values already inside are stored exactly as given.

use super::*;
use serde_json::json;

#[test]
fn shadow_commands_keep_the_page_ranges() {
    for kind in ["dropShadow", "innerShadow"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        // Each call replaces the shadow the one before made.
        let mut stored = |params: Value| {
            s.execute(&format!("layer.layerStyle.{kind}"), params).unwrap();
            let d = s.active().unwrap();
            match d.doc.layer(d.active_layer.unwrap()).unwrap().effects.items.as_slice() {
                [Effect::DropShadow(sh)] if kind == "dropShadow" => sh.clone(),
                [Effect::InnerShadow(sh)] if kind == "innerShadow" => sh.clone(),
                other => panic!("not one {kind}: {other:?}"),
            }
        };
        // 200 becomes -160; past the field's ±360 the value is clamped first (400 -> 360 -> 0).
        for (typed, kept) in [(200.0, -160.0), (-200.0, 160.0), (270.0, -90.0), (360.0, 0.0), (400.0, 0.0), (-400.0, 0.0)] {
            let angle = stored(json!({"angle": typed, "useGlobalLight": false})).angle;
            assert!((angle - kept).abs() < 1e-4, "{kind}: angle {typed} stored as {angle}, not {kept}");
        }
        assert!((stored(json!({"angle": 200.0, "useGlobalLight": true})).angle + 160.0).abs() < 1e-4, "{kind}: wrapped with the global light on too");
        for angle in [-45.5, 179.5, 180.0, -180.0] {
            assert_eq!(stored(json!({"angle": angle})).angle, angle, "{kind}: an angle inside half a turn is kept exactly");
        }
        for (sent, kept) in [(40000.0, 30000.0), (-5.0, 0.0), (1234.5, 1234.5)] {
            assert_eq!(stored(json!({"distance": sent})).distance, kept, "{kind}: distance {sent}");
        }
        for (sent, kept) in [(300.0, 250.0), (-3.0, 0.0), (17.5, 17.5)] {
            assert_eq!(stored(json!({"size": sent})).size, kept, "{kind}: size {sent}");
        }
    }
}
