//! Several inks, spot channels and alpha channels targeted together, as Shift-click does (#28470).
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params).unwrap()
}

fn extend(s: &mut Session, first: &Value, second: &Value) -> crate::Result<Value> {
    s.execute("channel.target", json!({"channel": first}))?;
    s.execute("channel.target", json!({"channel": second, "extend": true}))
}

fn new_document() -> Session {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 4, "height": 4, "background": "white"}));
    s
}

/// Channels 0 to 2 are the inks, 3 is "Alpha 1".
fn multichannel() -> Session {
    let mut s = new_document();
    run(&mut s, "channel.new", json!({"name": "Alpha 1"}));
    run(&mut s, "channel.target", json!({"channel": "composite"}));
    run(&mut s, "image.mode.multichannel", json!({}));
    s
}

/// The channels targeted together, as `channel.list` reports them.
fn several(s: &mut Session) -> Value {
    run(s, "channel.list", json!({}))["selectedAlphas"].take()
}

#[test]
fn inks_and_alpha_channels_join_in_any_combination() {
    let mut s = multichannel();
    let [cyan, magenta, yellow, alpha] = [0, 1, 2, 3].map(|i| json!({"alpha": i}));
    for (first, second, both) in [(&cyan, &yellow, json!([0, 2])), (&yellow, &cyan, json!([0, 2])), (&cyan, &alpha, json!([0, 3]))] {
        let list = extend(&mut s, first, second).unwrap();
        assert_eq!(list["selectedAlphas"], both, "{first} then {second}");
        let shown: Vec<_> = (0..4).filter(|i| list["alpha"][i]["visible"] == json!(true)).collect();
        assert_eq!(json!(shown), both);
    }
    // Taking the ink out leaves the alpha channel; the last target stays.
    for _ in 0..2 {
        let left = if several(&mut s) == Value::Null { &alpha } else { &cyan };
        let list = run(&mut s, "channel.target", json!({"channel": left, "extend": true}));
        assert_eq!((&list["target"], &list["selectedAlphas"]), (&json!({"kind": "alpha", "index": 3}), &Value::Null));
    }
    // Every ink is the target the composite stands for, and one of them can be taken out again.
    extend(&mut s, &cyan, &yellow).unwrap();
    run(&mut s, "channel.target", json!({"channel": magenta, "extend": true}));
    assert!(s.active().unwrap().channel_view.all_inks);
    run(&mut s, "channel.target", json!({"channel": cyan, "extend": true}));
    assert!(!s.active().unwrap().channel_view.all_inks);
    assert_eq!(several(&mut s), json!([1, 2]));
}

#[test]
fn a_spot_channel_joins_the_colour_channels_of_a_flat_document_only() {
    let mut s = new_document();
    run(&mut s, "channel.newSpot", json!({"name": "Ink", "color": "#ff0000"}));
    run(&mut s, "channel.new", json!({"name": "Alpha 1"}));
    let (rgb, red, ink, alpha) = (json!("composite"), json!("red"), json!({"alpha": 0}), json!({"alpha": 1}));
    for (color, kind) in [(&rgb, "composite"), (&red, "color")] {
        for (first, second) in [(color, &ink), (&ink, color)] {
            let list = extend(&mut s, first, second).unwrap();
            assert_eq!((&list["target"]["kind"], &list["jointAlpha"]), (&json!(kind), &json!(0)), "{first} then {second}");
        }
    }
    run(&mut s, "layer.new.layer", json!({}));
    assert!(extend(&mut s, &rgb, &ink).is_err(), "a pixel layer is active");
    run(&mut s, "layer.select", json!({"layer": {"background": true}}));
    assert!(extend(&mut s, &rgb, &ink).is_err(), "the Background of a layered document is active");
    assert!(extend(&mut s, &ink, &rgb).is_err());
    assert_eq!(extend(&mut s, &ink, &alpha).unwrap()["selectedAlphas"], json!([0, 1]), "without colour channels they join on any layer");
}

#[test]
fn the_set_follows_its_channels() {
    let mut s = multichannel();
    extend(&mut s, &json!({"alpha": 0}), &json!({"alpha": 2})).unwrap();
    run(&mut s, "channel.move", json!({"channel": 0, "to": 3}));
    assert_eq!(several(&mut s), json!([1, 3]), "Yellow and Cyan");
    run(&mut s, "select.editInQuickMaskMode", json!({"on": true}));
    assert_eq!(several(&mut s), Value::Null);
    run(&mut s, "select.editInQuickMaskMode", json!({"on": false}));
    assert_eq!(several(&mut s), json!([1, 3]), "back after Quick Mask");
    assert!(s.execute("channel.delete", json!({})).is_err(), "no single channel is named");
    // Yellow and Cyan are every ink once Magenta is gone.
    run(&mut s, "channel.delete", json!({"channel": 0}));
    assert!(s.active().unwrap().channel_view.all_inks);

    let mut s = new_document();
    run(&mut s, "channel.newSpot", json!({"name": "Ink"}));
    run(&mut s, "channel.new", json!({"name": "Alpha 1"}));
    extend(&mut s, &json!({"alpha": 0}), &json!({"alpha": 1})).unwrap();
    run(&mut s, "image.mode.cmyk", json!({}));
    assert_eq!(several(&mut s), json!([0, 1]), "another colour mode keeps the channels");
    // Black comes first; the old numbers, 0 and 1, are now every ink.
    run(&mut s, "image.mode.grayscale", json!({}));
    run(&mut s, "image.mode.multichannel", json!({}));
    assert_eq!(several(&mut s), json!([1, 2]), "Ink and Alpha 1");
}

/// Grayscale keeps the one targeted channel as the picture (#29064); with several it converts the picture.
#[test]
fn grayscale_keeps_every_channel_while_several_are_targeted() {
    for (first, second) in [(json!({"alpha": 0}), json!({"alpha": 1})), (json!("red"), json!({"alpha": 0}))] {
        let mut s = new_document();
        run(&mut s, "channel.newSpot", json!({"name": "Ink"}));
        run(&mut s, "channel.new", json!({"name": "Alpha 1"}));
        extend(&mut s, &first, &second).unwrap();
        run(&mut s, "image.mode.grayscale", json!({}));
        assert_eq!(s.active().unwrap().doc.channels.len(), 2, "{first} and {second}");
    }
}

/// A command that would change only the first of the channels says so instead.
#[test]
fn a_filter_on_several_channels_is_refused_and_one_channel_named_is_not() {
    let mut s = multichannel();
    extend(&mut s, &json!({"alpha": 0}), &json!({"alpha": 2})).unwrap();
    for (id, params) in [("image.adjustments.invert", json!({})), ("edit.clear", json!({})), ("edit.transform", json!({"dx": 1}))] {
        let refused = s.execute(id, params).unwrap_err().to_string();
        assert!(refused.contains("several channels are targeted"), "{id}: {refused}");
    }
    run(&mut s, "image.adjustments.invert", json!({"target": {"channel": 1}}));
}
