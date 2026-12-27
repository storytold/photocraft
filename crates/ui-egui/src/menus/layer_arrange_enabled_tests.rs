//! #30465: which Layer › Arrange entries are enabled follows the place of the selected layers in the document.

use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::menus::is_enabled;

/// Bottom to top: the Background, A, B, a group of G1 and G2, C and D.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    for name in ["A", "B", "G1", "G2"] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
    }
    select(&mut app, &["G1", "G2"]);
    let group = app.run("layer.groupLayers", json!({})).unwrap()["layer"].clone();
    app.run("layer.setProps", json!({"layer": group, "name": "Grp"})).unwrap();
    for name in ["C", "D"] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
    }
    app
}

/// Selects the named layers, the last one active.
fn select(app: &mut PhotocraftApp, names: &[&str]) {
    let doc = &app.session.active().unwrap().doc;
    let id = |name: &&str| doc.walk().iter().find(|(_, _, l)| l.name == **name).map(|(_, _, l)| l.id).unwrap();
    let ids: Vec<LayerId> = names.iter().map(id).collect();
    let active = ids.last().copied();
    photocraft_engine::layer_multi_cmds::set_selection(&mut app.session, ids, active, None).unwrap();
}

#[test]
fn arrange_entries_follow_the_place_of_the_selected_layers() {
    let mut app = app();
    // Enabled: Bring to Front, Bring Forward, Send Backward, Send to Back (measured in the reference application).
    let cases: [(&[&str], [bool; 4]); 14] = [
        (&["D"], [false, false, true, true]),
        (&["A"], [true, true, false, false]),
        (&["G2"], [true; 4]),
        (&["G1"], [true; 4]),
        (&["Grp"], [true; 4]),
        (&["B", "C"], [true; 4]),
        (&["A", "C"], [true, true, true, false]),
        (&["A", "G1"], [true, true, true, false]),
        (&["D", "A"], [true, false, true, false]),
        (&["C", "D"], [true, false, true, true]),
        (&["A", "B"], [true, true, true, false]),
        (&["Background"], [false; 4]),
        (&["Background", "B"], [false; 4]),
        (&["B", "Background"], [false; 4]),
    ];
    for (names, want) in cases {
        select(&mut app, names);
        let got = ["bringToFront", "bringForward", "sendBackward", "sendToBack"].map(|entry| is_enabled(&app, &format!("layer.arrange.{entry}")));
        assert_eq!(got, want, "{names:?}");
        // Reverse is in the submenu too: with two ordinary layers of one parent it is enabled (#30466), and greyed
        // when one of them is inside the group and the other is not.
        let inside = |name: &&str| matches!(*name, "G1" | "G2");
        let one_parent = names.iter().all(|n| inside(n) == inside(&names[0]));
        let reverse = names.len() > 1 && !names.contains(&"Background") && one_parent;
        assert_eq!(is_enabled(&app, "layer.arrange.reverse"), reverse, "Reverse, {names:?}");
    }
}
