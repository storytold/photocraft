//! #31971: Selection Edges, left out in Show Extras Options, stands in angle brackets in View › Show.

use photocraft_engine::Session;
use serde_json::{Value, json};

use super::invoke;
use crate::view_cmds::checked;
use crate::{PhotocraftApp, Services};

/// The labels `ui.menu.list` reports for Selection Edges and Layer Edges.
fn labels(app: &mut PhotocraftApp) -> [String; 2] {
    let ctx = app.ctx().clone();
    let (request, _rx) = crate::control::ControlRequest::new("ui.menu.list", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("ui.menu.list replies at once") };
    let rows = reply["result"].as_array().expect("a list of rows");
    ["view.show.selectionEdges", "view.show.layerEdges"]
        .map(|id| rows.iter().find(|row| row["id"] == id).and_then(|row| row["label"].as_str()).expect("a listed item").to_owned())
}

fn menu(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    invoke(app, &ctx, id, params).unwrap();
}

#[test]
fn an_item_left_out_of_extras_stands_in_brackets_until_it_is_included_again() {
    const OPTIONS: &str = "view.show.showExtrasOptions";
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    let german = || crate::i18n::language_scope(crate::i18n::Lang::from_code("de").expect("German is a language"));
    let plain_german = {
        let _german = german();
        labels(&mut app)
    };
    let _english = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let plain = labels(&mut app);
    let left_out = [format!("<{}>", plain[0]), plain[1].clone()];

    // Greyed, with no document open. Layer Edges was not measured and keeps its plain label.
    menu(&mut app, OPTIONS, json!({"selection_edges": false, "layer_edges": false}));
    assert_eq!(labels(&mut app), left_out, "no document");
    {
        let _german = german();
        assert_eq!(labels(&mut app), [format!("<{}>", plain_german[0]), plain_german[1].clone()], "around the translated name");
    }
    // The menu bar's own entry, which the command search reads too: it is still found by its plain name.
    let ctx = app.ctx().clone();
    let entries = super::help_entries(&mut app, &ctx);
    let entry = entries.iter().find(|e| e.command().id == "view.show.selectionEdges").expect("a searched item");
    assert_eq!((entry.label().as_str(), entry.english().map(|name| name.as_str())), (left_out[0].as_str(), Some(plain[0].as_str())));

    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.sync_views();
    // Extras on and off, with the item on and off.
    let mut states = std::collections::BTreeSet::new();
    for step in ["view.extras", "view.show.selectionEdges", "view.extras", "view.show.selectionEdges"] {
        menu(&mut app, step, json!({}));
        assert_eq!(labels(&mut app), left_out, "after {step}");
        states.insert((app.ui.view.extras, checked(&app, "view.show.selectionEdges")));
    }
    assert_eq!(states.len(), 4, "every combination was seen: {states:?}");

    menu(&mut app, OPTIONS, json!({"selection_edges": true}));
    assert_eq!(labels(&mut app), plain, "included again");
}
