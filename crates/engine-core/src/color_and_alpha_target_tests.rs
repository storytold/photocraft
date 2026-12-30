//! The composite or colour channels targeted together with an alpha channel (#28560).
use serde_json::{Value, json};

use crate::Session;

fn extend(s: &mut Session, from: Value, to: Value) -> crate::Result<Value> {
    s.execute("channel.target", json!({"channel": from})).unwrap();
    s.execute("channel.target", json!({"channel": to, "extend": true}))
}

/// On the Background either order gives the same target; on a pixel layer the two cannot be combined.
#[test]
fn an_alpha_channel_joins_the_colour_channels_on_the_background_only() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    let (rgb, green, alpha) = (json!("composite"), json!("green"), json!({"alpha": 0}));
    for (color, kind, selected) in [(&rgb, "composite", Value::Null), (&green, "color", json!([1]))] {
        for (from, to) in [(color, &alpha), (&alpha, color)] {
            let list = extend(&mut s, from.clone(), to.clone()).unwrap();
            assert_eq!((&list["target"]["kind"], &list["selectedColors"], &list["jointAlpha"]), (&json!(kind), &selected, &json!(0)), "{from} then {to}");
            assert_eq!(list["alpha"][0]["visible"], json!(true));
        }
    }
    // Green and Alpha 1 are targeted: taking Green out leaves the alpha channel.
    let list = s.execute("channel.target", json!({"channel": green, "extend": true})).unwrap();
    assert_eq!((&list["target"], &list["jointAlpha"]), (&json!({"kind": "alpha", "index": 0}), &Value::Null));

    extend(&mut s, rgb.clone(), alpha.clone()).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_eq!(s.execute("channel.list", json!({})).unwrap()["jointAlpha"], Value::Null, "a pixel layer is active");
    assert!(extend(&mut s, rgb, alpha).is_err());
}

/// Moving the targeted alpha channel past a spot channel moves its joint target with it. The spot channel is above it.
#[test]
fn the_joint_alpha_channel_follows_a_channel_order_move() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.newSpot", json!({"color": "#ff00ff", "solidity": 100})).unwrap();
    extend(&mut s, json!("composite"), json!({"alpha": 1})).unwrap();
    s.execute("channel.move", json!({"channel": 1, "to": 0})).unwrap();
    assert_eq!(s.execute("channel.list", json!({})).unwrap()["jointAlpha"], json!(0));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.execute("channel.list", json!({})).unwrap()["jointAlpha"], json!(1));
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.execute("channel.list", json!({})).unwrap()["jointAlpha"], json!(0));
}
