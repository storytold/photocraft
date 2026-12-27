use super::{LayerId, Rect, Session, json};
use crate::layer_multi_cmds::set_selection;

fn rectangle(s: &mut Session, bounds: Rect) -> LayerId {
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("Paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(bounds, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds()
}

#[test]
fn distribute_rounds_half_pixels_right_and_down_in_either_direction() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    let a = rectangle(&mut s, Rect::new(20, 30, 60, 70));
    let b = rectangle(&mut s, Rect::new(150, 100, 211, 131));
    let c = rectangle(&mut s, Rect::new(250, 150, 280, 230));
    let d = rectangle(&mut s, Rect::new(330, 60, 350, 110));

    set_selection(&mut s, vec![a, b, c, d], Some(d), Some(a)).unwrap();
    s.execute("layer.distribute.horizontalCenters", json!({})).unwrap();
    // Centres 40, 140, 240, 340 put B's left at 109.5 and C's at 225.
    assert_eq!(bounds(&s, b).x0, 110);
    assert_eq!(bounds(&s, c).x0, 225);

    set_selection(&mut s, vec![a, b, c], Some(c), Some(a)).unwrap();
    s.execute("layer.distribute.verticalCenters", json!({})).unwrap();
    assert_eq!(bounds(&s, b).y0, 105, "centre 120 puts the top at 104.5");
}
