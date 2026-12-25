//! #29464: with transparent pixels locked Darken Only and Lighten Only of Diffuse keep the opacity, and an opaque shape its
//! colour.

use photocraft_geom::Rect;
use serde_json::json;

#[test]
fn the_shape_and_its_colour_stay() {
    for mode in ["darkenOnly", "lightenOnly"] {
        for locked in [false, true] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 60, "height": 60})).unwrap();
            s.execute("layer.new.layer", json!({})).unwrap();
            let square = Rect::new(14, 14, 46, 46);
            let red = [1.0, 0.0, 0.0, 1.0];
            s.edit("square", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(square, &red);
                Ok(())
            })
            .unwrap();
            s.execute("layer.setProps", json!({"locks": {"transparency": locked}})).unwrap();
            s.execute("filter.stylize.diffuse", json!({"mode": mode, "seed": 7})).unwrap();
            let st = s.active().unwrap();
            let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
            let kept = (0..60).flat_map(|y| (0..60).map(move |x| (x, y))).all(|(x, y)| {
                let pixel = surface.rgba(x, y);
                if square.contains(x, y) { pixel == red } else { pixel[3] == 0.0 }
            });
            assert_eq!(kept, locked, "{mode}, locked: {locked}");
        }
    }
}
