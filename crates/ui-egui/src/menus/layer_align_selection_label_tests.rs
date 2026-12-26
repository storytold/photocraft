use craft::menu::{MenuBar, Node};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;

use super::model;

const ALIGN_COMMANDS: [&str; 7] = [
    "layer.align.topEdges",
    "layer.align.verticalCenters",
    "layer.align.bottomEdges",
    "---",
    "layer.align.leftEdges",
    "layer.align.horizontalCenters",
    "layer.align.rightEdges",
];

fn align_rows<'a>(bar: &'a MenuBar, title: &str) -> Result<Vec<(&'a str, bool)>, String> {
    let layer = bar.menus.iter().find(|menu| menu.title == "Layer").ok_or("Layer menu missing")?;
    let children = layer
        .children
        .iter()
        .find_map(|node| match node {
            Node::Submenu { label, children, .. } if label == title => Some(children),
            _ => None,
        })
        .ok_or_else(|| format!("{title} submenu missing"))?;
    children
        .iter()
        .map(|node| match node {
            Node::Item(item) => Ok((item.command.id.as_str(), item.enabled)),
            Node::Separator => Ok(("---", false)),
            _ => Err(format!("unexpected row in {title}: {node:?}")),
        })
        .collect()
}

#[test]
fn the_title_changes_without_changing_the_alignment_commands() -> Result<(), String> {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    let ctx = app.ctx().clone();
    // The held model the menus draw, so a title kept from before the selection changed fails too.
    let rows = align_rows(&model(&mut app, &ctx).bar, "Align")?;
    assert_eq!(rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ALIGN_COMMANDS);
    assert!(rows.iter().all(|(_, enabled)| !enabled), "no document: all commands are greyed");

    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("select.rect", json!({"x": 4, "y": 4, "width": 20, "height": 16})).unwrap();
    let rows = align_rows(&model(&mut app, &ctx).bar, "Align Layers to Selection")?;
    assert_eq!(rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ALIGN_COMMANDS);
    assert!(rows.iter().filter(|(id, _)| *id != "---").all(|(_, enabled)| *enabled));

    app.run("select.deselect", json!({})).unwrap();
    assert_eq!(align_rows(&model(&mut app, &ctx).bar, "Align")?.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ALIGN_COMMANDS);
    Ok(())
}
