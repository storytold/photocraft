//! #29973: Image Assets is the one entry of a submenu of File > Automate, right below Create Droplet.

use craft::menu::Node;
use serde_json::json;

use crate::PhotocraftApp;

const ASSETS: &str = "file.generate.imageAssets";

fn app(document: bool, generator: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "plugIns.generatorEnabled", "value": generator})).unwrap();
    if document {
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    }
    app
}

/// The entries of the submenu at `path` of the File menu, and whether it is available itself.
fn submenu(app: &PhotocraftApp, path: &[&str]) -> Option<(Vec<Node>, bool)> {
    let bar = super::fresh_bar(app);
    let mut nodes = bar.menus.iter().find(|menu| menu.title == "File")?.children.clone();
    let mut available = true;
    for name in path {
        let (children, enabled) = nodes.iter().find_map(|node| match node {
            Node::Submenu { label, children, enabled, .. } if label == name => Some((children.clone(), *enabled)),
            _ => None,
        })?;
        (nodes, available) = (children, enabled);
    }
    Some((nodes, available))
}

#[test]
fn it_is_the_only_entry_right_after_create_droplet() {
    let app = app(true, true);
    assert!(submenu(&app, &["Generate"]).is_none(), "File > Generate is gone");
    let (automate, _) = submenu(&app, &["Automate"]).unwrap();
    let droplet = automate.iter().position(|node| matches!(node, Node::Item(item) if item.command.id == "file.automate.createDroplet")).unwrap();
    assert!(matches!(&automate[droplet + 1], Node::Submenu { label, .. } if label == "Generator Plug-Ins"));
    assert!(matches!(automate[droplet + 2], Node::Separator), "before the first separator");
    let (rows, available) = submenu(&app, &["Automate", "Generator Plug-Ins"]).unwrap();
    assert!(available && matches!(&rows[..], [Node::Item(item)] if item.command.id == ASSETS && item.enabled));
}

#[test]
fn the_submenu_is_greyed_with_no_document_and_with_the_generator_off() {
    for (document, generator) in [(false, true), (true, false), (false, false)] {
        let (_, available) = submenu(&app(document, generator), &["Automate", "Generator Plug-Ins"]).unwrap();
        assert!(!available, "document {document}, generator {generator}");
    }
}
