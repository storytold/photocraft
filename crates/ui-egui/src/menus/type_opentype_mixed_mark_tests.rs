//! Type › OpenType: the mark of an item with several type layers selected (#32341).

use craft::menu::ItemKind;
use photocraft_doc::LayerId;
use serde_json::json;

use super::*;

const ID: &str = "type.openType.fractions";

/// #32341: on in only some of the selected type layers is a dash, whichever layer is active; the same value in both is
/// a plain check or no mark.
#[test]
fn an_item_on_in_some_selected_type_layers_shows_the_dash() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 120, "height": 60})).unwrap();
    let [a, b] = ["1/2", "3/4"].map(|text| app.run("type.create", json!({"text": text, "x": 5, "y": 30, "size": 20})).unwrap()["layer"].as_u64().unwrap());
    app.sync_views();
    let ctx = app.ctx().clone();
    for (on_a, on_b, want) in [(true, false, ItemKind::Mixed), (true, true, ItemKind::Check(true)), (false, false, ItemKind::Check(false))] {
        app.run(ID, json!({"layer": a, "on": on_a})).unwrap();
        app.run(ID, json!({"layer": b, "on": on_b})).unwrap();
        for active in [a, b] {
            let st = app.session.active_mut().unwrap();
            st.set_active_layer(Some(LayerId(active)));
            *st.selection_mut() = vec![LayerId(a), LayerId(b)];
            assert_eq!(row(&menu_rows(&app), ID).unwrap().kind, want, "{a}: {on_a}, {b}: {on_b}, active {active}");

            let (request, _reply) = crate::control::ControlRequest::new("ui.menu.list", json!({}));
            let crate::control::Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &request) else { panic!("ui.menu.list replies at once") };
            let listed = reply["result"].as_array().unwrap().iter().find(|r| r["id"] == ID).unwrap();
            assert_eq!(listed["mixed"] == true, want == ItemKind::Mixed, "{listed}");
            assert_eq!(listed["checked"] == true, want != ItemKind::Check(false), "{listed}");
        }
    }
}
